//! Provider-neutral ticket contract (`docs/16`).
//!
//! Provider-native ids stay strings at this boundary. The built-in git provider is
//! the only adapter that translates them to ULIDs and delegates to [`crate::ops`].

mod machine_config;
#[cfg(test)]
mod settled_read_tests;
mod source_observation;
#[cfg(test)]
mod text_search_tests;
#[cfg(test)]
mod token_lock_tests;
#[cfg(test)]
mod transfer_create_tests;
pub(crate) use machine_config::seed_before_untrack;
pub use machine_config::{
    MACHINE_STORE_CONFIG_DIR, PROVIDER_CONFIG_FILE, PROVIDER_MIGRATION_FILE, ProviderConfigSeed,
    ProviderMigrationEntry, ProviderMigrationLedger, ProviderMigrationReport,
    ProviderMigrationStore, ProviderMigrationWarning, ProviderMigrationWarningKind,
    legacy_store_provider_config_path, machine_provider_config_path,
    migrate_machine_provider_config, provider_migration_ledger_path, store_config_key,
};
pub use source_observation::ProviderConfigurationProof;

use hotsheet_sync::LockExt;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

pub use hotsheet_model::ProjectTicketRef;
use hotsheet_model::{
    CloseReason, Confidence, NoteKind, Priority, ReviewRequest, Status, Timestamp, Ulid,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::advisory_claim::{AdvisoryClaimEvent, AdvisoryClaimProjection};
use crate::checkout_order::{self, MergeKey};
use crate::ops::{self, NewTicket, NoteMetadataInput, TicketPatch, TicketQuery, TimestampRange};
use crate::provider_kind::{ProviderIdentity, ProviderKind};
use crate::wire::{ApiAttachment, ApiTicket};
use crate::{FsStore, OpError, StoreError};

/// A ticket's durable identity. Native ids are meaningful only within a connection.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TicketRef {
    pub connection_id: String,
    pub native_id: String,
}

impl TicketRef {
    pub fn qualified(&self) -> String {
        format!("{}:{}", self.connection_id, self.native_id)
    }
}

/// Check identity when a provider accepts more than one spelling of a native id.
pub fn canonical_native_id_matches(provider: &str, requested: &str, returned: &str) -> bool {
    // For numeric providers the issue number defines identity in its repository.
    !matches!(
        ProviderKind::from_name(provider),
        ProviderKind::GitHub | ProviderKind::GitLab
    ) || requested
        .parse::<u64>()
        .is_ok_and(|id| returned.parse::<u64>().ok() == Some(id))
}

/// Verify resolved detail belongs to the requested source and native ticket.
pub fn validate_resolved_ticket_detail(
    connection_id: &str,
    provider: &str,
    requested: &str,
    ticket: &ApiTicket,
) -> Result<(), ProviderError> {
    if ticket.connection_id != connection_id
        || ticket.native_id.trim().is_empty()
        || !canonical_native_id_matches(provider, requested, &ticket.native_id)
    {
        return Err(ProviderError::Conflict {
            ticket: requested.into(),
            message: "provider returned an unrelated native id".into(),
        });
    }
    Ok(())
}

/// Stable connection id for a git store, shared by CLI/MCP/server surfaces.
pub fn git_connection_id(store: &FsStore) -> String {
    git_connection_id_for_root(store.root())
}

/// The connection id a Git store at `root` has, also for a store that cannot be opened
/// right now, so a read can name it as unavailable (HS2-KAG7HJ).
pub fn git_connection_id_for_root(root: &std::path::Path) -> String {
    let root = hotsheet_sync::paths::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let mut hash = Sha256::new();
    hash.update(root.to_string_lossy().as_bytes());
    format!("{:x}", hash.finalize())[..16].to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderDescriptor {
    pub connection_id: String,
    pub provider: String,
    pub display_name: String,
    pub locator: String,
    pub default: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// This Git source was recovered without proof that its moved predecessor was the same store.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unverified_recovery: bool,
    /// Legacy Git link has no recorded identity; review is required before ticket access.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub identity_review_required: bool,
    /// The linked path holds a valid Git store with a different recorded identity.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub identity_mismatch: bool,
    /// A recorded Git source cannot be verified because its path is missing or unreadable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub store_unavailable: bool,
    /// A Git source's display prefix for new ticket slugs (HS2-8QJ6W3); other providers omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_prefix: Option<String>,
    pub capabilities: ProviderCapabilities,
}

/// Durable, non-secret project configuration for one provider connection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConnection {
    /// Empty on a create request asks the host to generate one ([`generate_connection_id`]).
    #[serde(default)]
    pub id: String,
    pub provider: String,
    pub locator: String,
    pub name: Option<String>,
    #[serde(default)]
    pub default: bool,
    #[serde(default)]
    pub settings: serde_json::Value,
    /// Temporarily switched off: Hot Sheet neither reads from nor writes to the provider,
    /// and its tickets are not shown until it is enabled again (HS2-SF6W34).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ProviderConnectionsFile {
    #[serde(default)]
    connections: Vec<ProviderConnection>,
}

/// File-backed project connection registry. It stores locators/settings only; secret
/// values remain in [`crate::KeyRegistry`] and settings carry references.
#[derive(Debug, Clone)]
pub struct ProviderConfigRegistry {
    path: PathBuf,
}

enum Publication {
    Always,
    IfChanged,
}

impl ProviderConfigRegistry {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn load(&self) -> Result<Vec<ProviderConnection>, ProviderError> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(StoreError::Io(e).into()),
        };
        let file: ProviderConnectionsFile =
            serde_json::from_str(&text).map_err(|e| ProviderError::Conflict {
                ticket: self.path.display().to_string(),
                message: format!("invalid provider configuration: {e}"),
            })?;
        validate_connections(&file.connections)?;
        Ok(file.connections)
    }

    pub fn save(&self, connections: &[ProviderConnection]) -> Result<(), ProviderError> {
        self.update_domain_with_publication(Publication::Always, |current| {
            let before = current.clone();
            *current = connections.to_vec();
            guard_ordinary_connections(&before, current)
        })
    }

    // HS2-6H8ZY6: only the domain owner publishes, after its lock and validation.
    fn publish_unlocked(&self, connections: &[ProviderConnection]) -> Result<(), ProviderError> {
        validate_connections(connections)?;
        let text = serde_json::to_string_pretty(&ProviderConnectionsFile {
            connections: connections.to_vec(),
        })
        .expect("provider connection config is serializable");
        self.publish_bytes_unlocked(format!("{text}\n").as_bytes())
    }

    /// Atomically replace the configuration file with `bytes`. The caller holds the
    /// configuration lock.
    fn publish_bytes_unlocked(&self, bytes: &[u8]) -> Result<(), ProviderError> {
        use std::io::Write;

        let parent = self
            .path
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent).map_err(StoreError::Io)?;
        let permissions = match std::fs::metadata(&self.path) {
            Ok(metadata) => Some(metadata.permissions()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(StoreError::Io(error).into()),
        };
        // HS2-GBSPP8: Create/Modify can wake readers before fs::write publishes any JSON.
        // Only expose a complete sibling on rename, preserving the existing config's mode.
        let mut builder = tempfile::Builder::new();
        builder.prefix(".providers-").suffix(".tmp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o666));
        }
        let mut staged = builder.tempfile_in(parent).map_err(StoreError::Io)?;
        if let Some(permissions) = permissions {
            staged
                .as_file()
                .set_permissions(permissions)
                .map_err(StoreError::Io)?;
        }
        staged.write_all(bytes).map_err(StoreError::Io)?;
        staged.as_file().sync_all().map_err(StoreError::Io)?;
        hotsheet_sync::files::persist(staged, &self.path).map_err(StoreError::Io)?;
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Atomically change provider configuration across processes. Every production
    /// read-modify-write path uses the stable sibling lock, so a webhook setup
    /// cannot overwrite a concurrent connection edit (HS2-SGQ183).
    /// The closure's generic result is provisional: use `update_connection` when
    /// returning an authoritative normalized connection (HS2-6H8ZY6).
    pub fn update<T>(
        &self,
        change: impl FnOnce(&mut Vec<ProviderConnection>) -> Result<T, ProviderError>,
    ) -> Result<T, ProviderError> {
        self.update_ordinary_domain(change)
    }

    /// HS2-6H8ZY6: preserve domain eligibility errors before checking the actual
    /// ordinary candidate. T remains provisional, not normalized record authority.
    pub(crate) fn update_ordinary_domain<T, E: From<ProviderError>>(
        &self,
        change: impl FnOnce(&mut Vec<ProviderConnection>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.update_domain(|connections| {
            let before = connections.clone();
            let result = change(connections)?;
            guard_ordinary_connections(&before, connections).map_err(E::from)?;
            Ok(result)
        })
    }

    /// HS2-6H8ZY6: normalize all touched records before returning this target
    /// under the same owner. An absent target may still be created by the closure.
    pub fn update_connection(
        &self,
        connection_id: &str,
        change: impl FnOnce(&mut Vec<ProviderConnection>) -> Result<(), ProviderError>,
    ) -> Result<Option<ProviderConnection>, ProviderError> {
        self.update_connection_domain(connection_id, change)
            .map(|((), connection)| connection)
    }

    /// Precheck the actual target before a domain callback can unlink checkout
    /// metadata. The same batch guard normalizes the final target under this owner.
    pub(crate) fn update_connection_domain<T, E: From<ProviderError>>(
        &self,
        connection_id: &str,
        change: impl FnOnce(&mut Vec<ProviderConnection>) -> Result<T, E>,
    ) -> Result<(T, Option<ProviderConnection>), E> {
        self.update_domain(|connections| {
            if let Some(connection) = connections.iter().find(|item| item.id == connection_id) {
                require_ordinary_target(connection).map_err(E::from)?;
            }
            let before = connections.clone();
            let result = change(connections)?;
            guard_ordinary_connections(&before, connections).map_err(E::from)?;
            Ok((
                result,
                connections
                    .iter()
                    .find(|item| item.id == connection_id)
                    .cloned(),
            ))
        })
    }

    /// HS2-6H8ZY6: typed domain refusals reuse this exact transaction owner.
    /// Typed endpoint operations own their validation; ordinary callers use the guards above.
    pub(crate) fn update_domain<T, E: From<ProviderError>>(
        &self,
        change: impl FnOnce(&mut Vec<ProviderConnection>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.update_domain_with_publication(Publication::IfChanged, change)
    }

    fn update_domain_with_publication<T, E: From<ProviderError>>(
        &self,
        publication: Publication,
        change: impl FnOnce(&mut Vec<ProviderConnection>) -> Result<T, E>,
    ) -> Result<T, E> {
        let _guard = self.lock_configuration().map_err(E::from)?;
        let mut connections = self.load().map_err(E::from)?;
        let before = connections.clone();
        let result = change(&mut connections)?;
        validate_connections(&connections).map_err(E::from)?;
        if matches!(publication, Publication::Always) || connections != before {
            self.publish_unlocked(&connections).map_err(E::from)?;
        }
        Ok(result)
    }

    /// The stable sibling lock shared by every configuration writer and by the
    /// held source-observation proof (HS2-4J6V46).
    pub(crate) fn lock_configuration(&self) -> Result<crate::file_lock::FileLock, ProviderError> {
        use std::fs::OpenOptions;
        let lock_path = self.path.with_extension("json.lock");
        if let Some(parent) = lock_path.parent() {
            std::fs::create_dir_all(parent).map_err(StoreError::Io)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)
            .map_err(StoreError::Io)?;
        crate::file_lock::FileLock::acquire(file).map_err(|error| StoreError::Io(error).into())
    }

    /// Disable or re-enable one connection (HS2-SF6W34). Idempotent; `None` when no such
    /// connection exists. Shared by the server route and the headless CLI.
    pub fn set_disabled(
        &self,
        connection_id: &str,
        disabled: bool,
    ) -> Result<Option<ProviderConnection>, ProviderError> {
        self.update_connection(connection_id, |connections| {
            let Some(connection) = connections
                .iter_mut()
                .find(|connection| connection.id == connection_id)
            else {
                return Ok(());
            };
            connection.disabled = disabled;
            Ok(())
        })
    }

    /// The connection's record when it is disabled; lets hosts refuse before contacting it.
    pub fn disabled(&self, connection_id: &str) -> Result<bool, ProviderError> {
        Ok(self
            .load()?
            .iter()
            .any(|connection| connection.id == connection_id && connection.disabled))
    }
}

pub(crate) fn require_ordinary_target(
    connection: &ProviderConnection,
) -> Result<(), ProviderError> {
    if connection.is_provider(ProviderKind::GitHub)
        && crate::github_endpoint::State::load(connection)?.is_some_and(|state| state.is_pending())
    {
        return Err(crate::github_endpoint::EndpointError::Pending.into());
    }
    Ok(())
}

// HS2-6H8ZY6: exact IDs only. No URL/credential heuristic transfers authority to a new ID.
fn guard_ordinary_connections(
    before: &[ProviderConnection],
    incoming: &mut [ProviderConnection],
) -> Result<(), ProviderError> {
    use crate::github_endpoint::{EndpointError, guard_ordinary};
    validate_connections(incoming)?;
    for old in before {
        let next = incoming.iter_mut().find(|item| item.id == old.id);
        match next {
            Some(next) if *next == *old => {}
            Some(next)
                if old.is_provider(ProviderKind::GitHub)
                    || next.is_provider(ProviderKind::GitHub) =>
            {
                if old.is_provider(ProviderKind::GitHub) {
                    require_ordinary_target(old)?;
                }
                if old.provider != next.provider {
                    return Err(EndpointError::Conflict.into());
                }
                guard_ordinary(old, next)?;
            }
            None if old.is_provider(ProviderKind::GitHub) => require_ordinary_target(old)?,
            _ => {}
        }
    }
    for next in incoming {
        // Raw legacy creation remains unmarked, even for incomplete old metadata shapes.
        // Reserved authority can only be created through the typed endpoint owner.
        if next.is_provider(ProviderKind::GitHub)
            && !before.iter().any(|old| old.id == next.id)
            && next.settings.get("github_endpoint").is_some()
        {
            return Err(EndpointError::Invalid.into());
        }
    }
    Ok(())
}

/// A readable, unique connection id for a new `provider` connection to `locator`
/// (`github-small-tale-hotsheet2`, then `-2`, `-3`, … on collision). Users never have to
/// invent one (HS2-48GA17).
pub fn generate_connection_id(
    existing: &[ProviderConnection],
    provider: &str,
    locator: &str,
) -> String {
    let mut base = String::new();
    for c in format!("{provider}-{locator}").chars() {
        if c.is_ascii_alphanumeric() {
            base.push(c.to_ascii_lowercase());
        } else if !base.ends_with('-') {
            base.push('-');
        }
    }
    let mut base = base.trim_matches('-').chars().take(48).collect::<String>();
    while base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() {
        base = "connection".into();
    }
    let taken = |id: &str| existing.iter().any(|connection| connection.id == id);
    if !taken(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|candidate| !taken(candidate))
        .expect("an unbounded suffix search always finds a free id")
}

fn validate_connections(connections: &[ProviderConnection]) -> Result<(), ProviderError> {
    let mut ids = std::collections::HashSet::new();
    let mut defaults = 0;
    for connection in connections {
        if connection.id.is_empty()
            || !connection
                .id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            return Err(ProviderError::Conflict {
                ticket: connection.id.clone(),
                message: "connection id must contain only letters, digits, '.', '_' or '-'".into(),
            });
        }
        if !ids.insert(&connection.id) {
            return Err(ProviderError::Conflict {
                ticket: connection.id.clone(),
                message: "duplicate provider connection id".into(),
            });
        }
        defaults += usize::from(connection.default);
    }
    if defaults > 1 {
        return Err(ProviderError::Conflict {
            ticket: "providers".into(),
            message: "at most one provider connection may be the default".into(),
        });
    }
    Ok(())
}

/// Structured feature discovery. A client must not infer support from provider id.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    /// Hot Sheet's own Markdown/Git ticket store (HS2-ADTBCY): local files the host reads
    /// and writes directly, with leases, store identity, and repository maintenance. Every
    /// connection-backed provider, built in or installed, reports false. Clients branch on
    /// this instead of the provider id.
    #[serde(default)]
    pub native_store: bool,
    pub create: bool,
    pub update: bool,
    pub close: bool,
    pub notes: bool,
    pub note_edit: bool,
    /// Intentional atomic note-kind correction (HS2-CV5NMC).
    #[serde(default)]
    pub note_kind_edit: bool,
    /// Link an existing note as the response to a feedback request (HS2-J4G9GB).
    /// Providers without Hot Sheet response metadata reject the edit explicitly.
    #[serde(default)]
    pub note_response_link: bool,
    pub note_delete: bool,
    pub attachments: bool,
    /// Existing attachments can be renamed, deleted, re-labelled, and annotated
    /// (HS2-HSA64D). A provider that can only append evidence (GitHub's assets
    /// repository) reports `attachments` without this.
    #[serde(default)]
    pub attachment_edit: bool,
    /// Existing attachments can be deleted ([`TicketProvider::delete_attachment`],
    /// HS2-51ADSG). Finer-grained than `attachment_edit`: Jira deletes natively but cannot
    /// rename. A provider with `attachment_edit` also reports this.
    #[serde(default)]
    pub attachment_delete: bool,
    /// Existing image attachments support reversible crop metadata and renditions.
    #[serde(default)]
    pub attachment_crop: bool,
    pub assignment: bool,
    pub review_requests: bool,
    pub dependencies: bool,
    pub up_next: bool,
    pub close_reasons: bool,
    pub claims: bool,
    /// Provider-native best-effort process markers; never an exclusive lease.
    #[serde(default)]
    pub advisory_claims: bool,
    pub atomic_batch: bool,
    /// One all-or-nothing note/evidence/reopen operation.
    #[serde(default)]
    pub not_working_report: bool,
    /// Notes can carry a structured completion confidence score (HS2-DWTJ43).
    /// Providers without Hot Sheet note metadata reject a score explicitly.
    #[serde(default)]
    pub note_confidence: bool,
    /// Structured, revisable AI ratings and provider-scoped feedback retrieval.
    #[serde(default)]
    pub ai_feedback: bool,
    pub offline_mutation: bool,
    /// Supports durable provisional field edits when the host enables its outbox.
    #[serde(default)]
    pub write_behind: bool,
    pub history: bool,
    pub watch: bool,
    pub provider_idempotency: bool,
    /// Tickets carry an optional `group`, and the connection lists, renames, and clears
    /// groups (HS2-PDSHNN). A provider without it rejects a group write explicitly.
    #[serde(default)]
    pub groups: bool,
    /// Tickets carry, change, and are filtered by a project milestone id (HS2-A820C1,
    /// docs/38 §38.5). A provider without it rejects a milestone write explicitly and
    /// reports every ticket unlinked.
    #[serde(default)]
    pub milestones: bool,
    /// Tickets carry and change their own `due_on` date (HS2-A820C1, docs/38 §38.5).
    #[serde(default)]
    pub due_dates: bool,
    pub query_fields: Vec<String>,
}

/// One current feedback source for review and synthesis. A correction keeps the
/// same `(connection_id, ticket_id, note_id)` key; a withdrawal has no rating.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AiFeedbackRecord {
    pub connection_id: String,
    pub ticket_id: String,
    pub slug: String,
    pub note_id: String,
    pub target: String,
    pub rating: Option<hotsheet_model::AiFeedbackRating>,
    pub explanation: Option<String>,
    pub rater: Option<hotsheet_model::NoteActor>,
    pub created_at: String,
    pub edited_at: String,
    pub legacy: bool,
}

impl ProviderCapabilities {
    pub fn git() -> Self {
        Self {
            native_store: true,
            create: true,
            update: true,
            close: true,
            notes: true,
            note_kind_edit: true,
            note_response_link: true,
            note_edit: true,
            note_delete: true,
            attachments: true,
            attachment_edit: true,
            attachment_delete: true,
            attachment_crop: true,
            assignment: true,
            review_requests: true,
            dependencies: true,
            up_next: true,
            close_reasons: true,
            claims: true,
            advisory_claims: false,
            atomic_batch: true,
            not_working_report: true,
            note_confidence: true,
            ai_feedback: true,
            offline_mutation: true,
            write_behind: false,
            history: true,
            watch: true,
            provider_idempotency: false,
            groups: true,
            milestones: true,
            due_dates: true,
            query_fields: vec![
                "status",
                "priority",
                "category",
                "tags",
                "text",
                "up_next",
                "close_reason",
                "assignee",
                "review",
                "claimed",
                "blocked",
                "group",
                "milestone",
                "due_on",
                "created_at",
                "updated_at",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderDraft {
    pub title: String,
    pub category: String,
    pub priority: Priority,
    pub status: Status,
    pub details: String,
    pub tags: Vec<String>,
    pub up_next: bool,
    pub blocked_by: Vec<String>,
    pub transfer: Option<TransferProvenance>,
    /// Who is creating the ticket (HS2-9FPHWY). Providers that can record it store it as the
    /// ticket's creator; `None` is an unspecified caller.
    pub created_by: Option<hotsheet_model::NoteActor>,
    /// The group to create the ticket in (HS2-PDSHNN). A provider without the `groups`
    /// capability rejects a present value.
    pub group: Option<String>,
    /// The milestone id to create the ticket in (HS2-A820C1). A provider without the
    /// `milestones` capability rejects a present value before any request.
    pub milestone: Option<String>,
    /// The ticket's own due date (HS2-A820C1). A provider without `due_dates` rejects it.
    pub due_on: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferProvenance {
    pub operation_id: String,
    pub source: TicketRef,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderPatch {
    pub expected_token: Option<String>,
    pub title: Option<String>,
    pub details: Option<String>,
    pub category: Option<String>,
    pub priority: Option<Priority>,
    pub status: Option<Status>,
    pub started_phase: Option<Option<hotsheet_model::StartedPhase>>,
    pub tags: Option<Vec<String>>,
    pub up_next: Option<bool>,
    pub blocked_by: Option<Vec<String>>,
    pub blocked_reason: Option<Option<String>>,
    /// Set, clear (`Some(None)`), or leave the ticket's group (HS2-PDSHNN).
    #[serde(default)]
    pub group: Option<Option<String>>,
    /// Set, clear (`Some(None)`), or leave the ticket's milestone id (HS2-A820C1).
    #[serde(default)]
    pub milestone: Option<Option<String>>,
    /// Set, clear (`Some(None)`), or leave the ticket's own due date (HS2-A820C1).
    #[serde(default)]
    pub due_on: Option<Option<String>>,
    /// Who is making the change (HS2-32QDZ3). The git provider attributes the status
    /// activity it appends; external trackers attribute changes to their own account.
    pub actor: Option<hotsheet_model::NoteActor>,
}

/// Redacted phase durations for one synchronous provider update. No ticket content,
/// credentials, URLs, or provider identifiers are retained in this value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProviderMutationTiming {
    pub remote_read: Duration,
    pub token_check: Duration,
    pub remote_write: Duration,
    pub acknowledgement: Duration,
    pub queue_wait: Duration,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderTicketSummary {
    pub total: u64,
    pub queued: u64,
    pub backlog: u64,
    pub archive: u64,
    /// Soft-deleted tickets; clients show the Trash view only while this is non-zero.
    pub trash: u64,
    pub open: u64,
    pub up_next: u64,
    pub active: u64,
    /// Live claims on another host, excluded from this host’s tab ring (HS2-J5HH6J).
    pub remote_active: u64,
    pub started: u64,
    pub verified: u64,
    pub completed_today: u64,
    pub completion_trend: Vec<u64>,
}

impl ProviderTicketSummary {
    pub fn add_ticket(&mut self, ticket: &ApiTicket, now: &str, day_starts: &[String]) {
        if ticket.status == Status::Moved {
            // Moved tombstones remain excluded from the live-ticket total, but Archive
            // surfaces them and its navigation count must match those visible rows.
            self.archive += 1;
            return;
        }
        self.total += 1;
        if ticket.status != Status::Backlog
            && !matches!(
                ticket.status,
                Status::Archive | Status::Deleted | Status::Moved
            )
        {
            self.queued += 1;
        }
        if ticket.status == Status::Backlog {
            self.backlog += 1;
        }
        if ticket.status == Status::Archive {
            self.archive += 1;
        }
        if ticket.status == Status::Deleted {
            self.trash += 1;
        }
        if matches!(ticket.status, Status::NotStarted | Status::Started) {
            self.open += 1;
        }
        if ticket.status == Status::Started {
            self.started += 1;
        }
        if ticket.status == Status::Verified {
            self.verified += 1;
        }
        if ticket.up_next && matches!(ticket.status, Status::NotStarted | Status::Started) {
            self.up_next += 1;
        }
        if ticket.claimed_by.is_some()
            && ticket
                .claim_lease_expires_at
                .as_ref()
                .is_some_and(|expiry| expiry.as_str() > now)
            && matches!(ticket.status, Status::NotStarted | Status::Started)
        {
            self.active += 1;
            if ticket.claim_origin == Some(crate::claim_host::ClaimOrigin::Remote) {
                self.remote_active += 1;
            }
        }
        if let Some(completed) = ticket.completed_at.as_deref() {
            if day_starts
                .get(day_starts.len().saturating_sub(2))
                .zip(day_starts.last())
                .is_some_and(|(today, tomorrow)| {
                    completed >= today.as_str() && completed < tomorrow.as_str()
                })
            {
                self.completed_today += 1;
            }
            if self.completion_trend.len() < day_starts.len().saturating_sub(1) {
                self.completion_trend.resize(day_starts.len() - 1, 0);
            }
            if let Some(index) = day_starts.windows(2).position(|bounds| {
                completed >= bounds[0].as_str() && completed < bounds[1].as_str()
            }) {
                self.completion_trend[index] += 1;
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProviderTicketPage {
    pub items: Vec<ApiTicket>,
    pub next_cursor: Option<String>,
}

/// One row of a value-keyset provider read (HS2-74H84S). `resume` is a provider-owned hint
/// positioned at or before this row; passing it back lets the adapter skip rows it already
/// scanned, but adapters must stay correct when the hint is stale.
#[derive(Debug, Clone)]
pub struct ProviderKeysetItem {
    pub ticket: ApiTicket,
    pub resume: Option<String>,
}

/// A bounded value-keyset read: rows strictly after the requested key, in checkout order.
/// `exhausted` means no further matching row existed after the last returned item.
#[derive(Debug, Clone, Default)]
pub struct ProviderKeysetPage {
    pub items: Vec<ProviderKeysetItem>,
    pub exhausted: bool,
}

fn after_matches(ticket: &ApiTicket, after: Option<&MergeKey>, query: &TicketQuery) -> bool {
    after.is_none_or(|after| {
        checkout_order::compare(
            &MergeKey::from_ticket(ticket),
            after,
            query.sort,
            query.descending,
        )
        .is_gt()
    })
}

fn provider_expression_matches(
    ticket: &ApiTicket,
    query: &TicketQuery,
    lifecycle_now: time::OffsetDateTime,
) -> bool {
    query.expression.as_ref().is_none_or(|(_, expression)| {
        let contains = |needle: &str| provider_text_matches(ticket, Some(needle));
        let subject = crate::search_expression::SearchSubject {
            lifecycle: crate::LifecycleFacts {
                status: ticket.status,
                up_next: ticket.up_next,
                needs_review: ticket.needs_review,
                ai_created: ticket
                    .created_by
                    .as_ref()
                    .is_some_and(hotsheet_model::NoteActor::ai_initiated),
                blocked_reason: ticket.blocked_reason.as_deref(),
                close_reason: ticket.close_reason,
                lease_active: crate::lifecycle::lease_active(
                    ticket.status,
                    ticket.claimed_by.is_some(),
                    ticket.claim_lease_expires_at.as_deref(),
                    lifecycle_now,
                ),
            },
            feedback_needed: ticket.feedback_needed,
            tags: &ticket.tags,
            group: ticket.group.as_deref(),
            milestone: ticket.milestone.as_deref(),
            due_on: ticket.due_on.as_deref(),
            slug: &ticket.slug,
            category: &ticket.category,
            created_by: ticket.created_by.as_ref(),
            priority: ticket.priority,
            attachment_names: ticket
                .attachments
                .iter()
                .map(|attachment| attachment.filename.as_str())
                .collect(),
            has_media_annotation: ticket
                .attachments
                .iter()
                .any(|attachment| !attachment.annotations.is_empty()),
            created_at: Some(ticket.created_at.as_str()),
            updated_at: Some(ticket.updated_at.as_str()),
            completed_at: ticket.completed_at.as_deref(),
            verified_at: ticket.verified_at.as_deref(),
            contains_text: &contains,
        };
        expression.matches(&subject, query.expression_context.as_deref())
    })
}

/// Value-keyset page over a complete provider result (the fallback for providers or sorts
/// without a native keyset): keep rows strictly after `after`, in checkout order.
#[must_use]
pub fn keyset_page_from_rows(
    rows: Vec<ApiTicket>,
    query: &TicketQuery,
    after: Option<&MergeKey>,
    limit: usize,
) -> ProviderKeysetPage {
    let lifecycle_now = query
        .lifecycle_now
        .unwrap_or_else(time::OffsetDateTime::now_utc);
    let mut rows = rows
        .into_iter()
        .filter(|ticket| {
            after_matches(ticket, after, query)
                && provider_expression_matches(ticket, query, lifecycle_now)
        })
        .collect::<Vec<_>>();
    rows.sort_by(|left, right| {
        checkout_order::compare(
            &MergeKey::from_ticket(left),
            &MergeKey::from_ticket(right),
            query.sort,
            query.descending,
        )
    });
    let exhausted = rows.len() <= limit;
    rows.truncate(limit);
    ProviderKeysetPage {
        items: rows
            .into_iter()
            .map(|ticket| ProviderKeysetItem {
                ticket,
                resume: None,
            })
            .collect(),
        exhausted,
    }
}

/// Value-keyset page over native pages already ordered by the checkout order for `query`.
///
/// `fetch(cursor)` returns one native page (unfiltered rows plus the next native cursor);
/// `None` is the first page. The walk starts at `resume` (the native cursor of the page that
/// held the last consumed row), drops rows at or before `after`, and applies provider-neutral
/// filters. Page cursors are positional, so an earlier deletion can shift unconsumed rows onto
/// earlier pages: when the resumed page's first row already sorts after `after` (or the page
/// vanished), the walk restarts from the first page. Rows are therefore never skipped or
/// repeated, whatever else was inserted or deleted.
pub fn keyset_page_from_native_pages(
    query: &TicketQuery,
    after: Option<&MergeKey>,
    resume: Option<&str>,
    limit: usize,
    mut fetch: impl FnMut(Option<&str>) -> Result<(Vec<ApiTicket>, Option<String>), ProviderError>,
) -> Result<ProviderKeysetPage, ProviderError> {
    let mut cursor = resume.map(str::to_owned);
    let mut first_fetch = true;
    let mut items = Vec::new();
    loop {
        let (rows, next) = fetch(cursor.as_deref())?;
        if first_fetch && cursor.is_some() {
            first_fetch = false;
            let resumed_past_key = match (after, rows.first()) {
                (_, None) => true,
                (Some(_), Some(head)) => after_matches(head, after, query),
                (None, Some(_)) => false,
            };
            if resumed_past_key {
                cursor = None;
                continue;
            }
        }
        first_fetch = false;
        let rows = rows
            .into_iter()
            .filter(|ticket| after_matches(ticket, after, query))
            .collect::<Vec<_>>();
        for ticket in filter_provider_ticket_page(rows, query) {
            if items.len() == limit {
                return Ok(ProviderKeysetPage {
                    items,
                    exhausted: false,
                });
            }
            items.push(ProviderKeysetItem {
                ticket,
                resume: cursor.clone(),
            });
        }
        match next {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => {
                if items.len() == limit {
                    return Ok(ProviderKeysetPage {
                        items,
                        exhausted: false,
                    });
                }
                cursor = Some(next);
            }
            Some(_) => {
                return Err(ProviderError::Conflict {
                    ticket: String::new(),
                    message: "provider returned a non-advancing ticket cursor".into(),
                });
            }
            None => {
                return Ok(ProviderKeysetPage {
                    items,
                    exhausted: true,
                });
            }
        }
    }
}

/// The `group` and `has_group` filters over a provider row (HS2-PDSHNN), and the
/// `milestone_ids`, `has_milestone` and `due_before` filters (HS2-A820C1). A provider
/// without the `groups`, `milestones` or `due_dates` capability reports every ticket
/// without one, so every adapter answers these filters through this one comparison
/// instead of rejecting them.
pub fn provider_group_matches(ticket: &ApiTicket, query: &TicketQuery) -> bool {
    let milestone = ticket.milestone.as_ref();
    let milestone_matches = query
        .milestone_ids
        .as_ref()
        .is_none_or(|ids| milestone.is_some_and(|id| ids.contains(id)))
        && query
            .has_milestone
            .is_none_or(|want| milestone.is_some() == want)
        && query.due_before.as_deref().is_none_or(|date| {
            crate::ops::due_on_or_before(ticket.due_on.as_deref(), date)
                || milestone.is_some_and(|id| query.due_milestone_ids.contains(id))
        });
    if !milestone_matches {
        return false;
    }
    let key = ticket.group.as_deref().map(hotsheet_model::group_value_key);
    query.group.as_deref().is_none_or(|input| {
        key.as_ref().is_some_and(|key| {
            hotsheet_model::group_filter_keys(input).contains(key) || query.group_ids.contains(key)
        })
    }) && query.has_group.is_none_or(|want| key.is_some() == want)
}

/// HS2-6QJ59C: whether a ticket timestamp lies in an inclusive range under the shared
/// HS2-7T5YT7 rule (RFC 3339 by instant, date-only and malformed values by text), for an
/// adapter's own post-filter of a full native listing.
#[must_use]
pub fn timestamp_in_range(value: &str, after: Option<&str>, before: Option<&str>) -> bool {
    crate::ops::TimestampRange::new(after, before).contains_text(value)
}

/// Apply provider-neutral filters to one bounded native page. Adapters remain responsible
/// for rejecting fields their native records cannot represent and for requesting a stable
/// native ordering before calling this helper.
pub fn filter_provider_ticket_page(
    mut tickets: Vec<ApiTicket>,
    query: &TicketQuery,
) -> Vec<ApiTicket> {
    let created = TimestampRange::new(
        query.created_after.as_deref(),
        query.created_before.as_deref(),
    );
    let updated = TimestampRange::new(
        query.updated_after.as_deref(),
        query.updated_before.as_deref(),
    );
    let completed = TimestampRange::new(
        query.completed_after.as_deref(),
        query.completed_before.as_deref(),
    );
    let verified = TimestampRange::new(
        query.verified_after.as_deref(),
        query.verified_before.as_deref(),
    );
    let lifecycle_now = query
        .lifecycle_now
        .unwrap_or_else(time::OffsetDateTime::now_utc);
    for ticket in &mut tickets {
        // One projection for every source (HS2-NVD36W): the notes as they stand now, which
        // may include overlaid pending appends, decide; the details marker only without an
        // exchange; an explicit regular note's marker text never opens one.
        ticket.needs_review = ticket.feedback_needed
            || !ticket.review_requests.is_empty()
            || crate::wire::api_feedback_needed(&ticket.notes, &ticket.details);
    }
    tickets.retain(|ticket| {
        provider_text_matches(ticket, query.text.as_deref())
            && provider_group_matches(ticket, query)
            && query.status.is_none_or(|value| ticket.status == value)
            && query
                .collection
                .is_none_or(|collection| collection.matches_status(ticket.status))
            && query.priority.is_none_or(|value| ticket.priority == value)
            && (!query.up_next_only || ticket.up_next)
            && query
                .category
                .as_deref()
                .is_none_or(|value| ticket.category == value)
            && query.tags.iter().all(|tag| ticket.tags.contains(tag))
            && (!query.open_only || matches!(ticket.status, Status::NotStarted | Status::Started))
            && query
                .close_reason
                .is_none_or(|value| ticket.close_reason == Some(value))
            && query
                .closed
                .is_none_or(|value| ticket.close_reason.is_some() == value)
            && query
                .assignee
                .as_deref()
                .is_none_or(|value| ticket.assignees.iter().any(|assignee| assignee == value))
            && query
                .needs_review
                .is_none_or(|want| ticket.needs_review == want)
            && query.ai_created.is_none_or(|want| {
                ticket
                    .created_by
                    .as_ref()
                    .is_some_and(hotsheet_model::NoteActor::ai_initiated)
                    == want
            })
            && query.lifecycles.iter().all(|state| {
                state.matches(&crate::LifecycleFacts {
                    lease_active: crate::lifecycle::lease_active(
                        ticket.status,
                        ticket.claimed_by.is_some(),
                        ticket.claim_lease_expires_at.as_deref(),
                        lifecycle_now,
                    ),
                    status: ticket.status,
                    up_next: ticket.up_next,
                    needs_review: ticket.needs_review,
                    ai_created: ticket
                        .created_by
                        .as_ref()
                        .is_some_and(hotsheet_model::NoteActor::ai_initiated),
                    blocked_reason: ticket.blocked_reason.as_deref(),
                    close_reason: ticket.close_reason,
                })
            })
            && provider_expression_matches(ticket, query, lifecycle_now)
            && created.contains_text(&ticket.created_at)
            && updated.contains_text(&ticket.updated_at)
            && completed.contains_optional_text(ticket.completed_at.as_deref())
            && verified.contains_optional_text(ticket.verified_at.as_deref())
            && crate::ops::confidence_in_range(
                ticket
                    .latest_confidence
                    .and_then(|score| Confidence::new(u64::from(score)).ok()),
                query.min_confidence,
                query.max_confidence,
            )
    });
    tickets
        .sort_by(|left, right| compare_provider_tickets(left, right, query.sort, query.descending));
    if let Some(limit) = query.limit {
        tickets.truncate(limit);
    }
    tickets
}

/// Match literal text within one field of a provider list response (HS2-ZXRWEP).
/// Detail-only notes are not fetched for lists.
pub fn provider_text_matches(ticket: &ApiTicket, text: Option<&str>) -> bool {
    let Some(needle) = text.filter(|text| !text.trim().is_empty()) else {
        return true;
    };
    let needle = needle.to_lowercase();
    std::iter::once(ticket.slug.as_str())
        .chain([ticket.title.as_str(), ticket.details.as_str()])
        .chain(ticket.tags.iter().map(String::as_str))
        .any(|field| field.to_lowercase().contains(&needle))
}

/// The query without paging or keyset limits, for adapters that read a complete result.
#[must_use]
pub fn unbounded_query(query: &TicketQuery) -> TicketQuery {
    let mut unbounded = query.clone();
    unbounded.limit = None;
    unbounded.page_after = None;
    unbounded.after_key = None;
    unbounded
}

/// Total provider order used by adapters and checkout-level k-way pagination. Categorical
/// directions affect only their primary key; ties stay recent-first and then use qualified
/// identity so different providers cannot compare equal.
pub fn compare_provider_tickets(
    left: &ApiTicket,
    right: &ApiTicket,
    sort: crate::SortKey,
    descending: bool,
) -> std::cmp::Ordering {
    use checkout_order::compare_timestamp_text;

    let directed = |order: std::cmp::Ordering| {
        if descending { order.reverse() } else { order }
    };
    let by_id = || {
        directed(left.native_id.cmp(&right.native_id))
            .then_with(|| directed(left.qualified_id.cmp(&right.qualified_id)))
    };
    let by_recency = || {
        compare_timestamp_text(&right.updated_at, &left.updated_at)
            .then_with(|| left.qualified_id.cmp(&right.qualified_id))
    };
    match sort {
        crate::SortKey::Id => by_id(),
        crate::SortKey::Created => {
            directed(compare_timestamp_text(&left.created_at, &right.created_at)).then_with(by_id)
        }
        crate::SortKey::Updated => {
            directed(compare_timestamp_text(&left.updated_at, &right.updated_at)).then_with(by_id)
        }
        crate::SortKey::Priority => {
            directed((left.priority as u8).cmp(&(right.priority as u8))).then_with(by_recency)
        }
        crate::SortKey::Status => {
            directed((left.status as u8).cmp(&(right.status as u8))).then_with(by_recency)
        }
        crate::SortKey::Title => directed(
            crate::checkout_order::title_fold(&left.title)
                .cmp(&crate::checkout_order::title_fold(&right.title)),
        )
        .then_with(by_recency),
        crate::SortKey::Confidence => directed(
            crate::checkout_order::confidence_rank(left.latest_confidence).cmp(
                &crate::checkout_order::confidence_rank(right.latest_confidence),
            ),
        )
        .then_with(by_recency),
    }
}

/// Caller-owned time/id inputs keep provider implementations deterministic in tests.
/// `generated_id` is also the provider-neutral idempotency key: adapters must return the
/// existing object when a create/note request with the same id is retried. Providers whose
/// remote API chooses ids should persist or recognize the caller id in remote provenance.
#[derive(Debug, Clone)]
pub struct MutationContext {
    pub now: Timestamp,
    pub generated_id: Ulid,
}

#[derive(Debug, Clone)]
pub struct ProviderEvidence {
    pub id: Ulid,
    pub filename: String,
    pub created_at: Timestamp,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct NotWorkingReport {
    pub expected_token: Option<String>,
    pub note: Option<(Ulid, String)>,
    pub evidence: Vec<ProviderEvidence>,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error(transparent)]
    Endpoint(#[from] crate::github_endpoint::EndpointError),
    #[error("ticket provider connection '{0}' was not found")]
    UnknownConnection(String),
    #[error("ticket '{native_id}' was not found in provider connection '{connection_id}'")]
    NotFound {
        connection_id: String,
        native_id: String,
    },
    #[error("provider connection '{connection_id}' does not support '{capability}'")]
    Unsupported {
        connection_id: String,
        capability: &'static str,
    },
    #[error("provider authentication failed for '{connection_id}': {message}")]
    Authentication {
        connection_id: String,
        message: String,
    },
    #[error("provider conflict for '{ticket}': {message}")]
    Conflict { ticket: String, message: String },
    #[error("provider '{connection_id}' is rate limited{retry}", retry = retry_after_seconds.map(|n| format!("; retry after {n}s")).unwrap_or_default())]
    RateLimited {
        connection_id: String,
        retry_after_seconds: Option<u64>,
    },
    #[error("provider '{connection_id}' is temporarily unavailable: {message}{retry}", retry = retry_after_seconds.map(|n| format!("; retry after {n}s")).unwrap_or_default())]
    Unavailable {
        connection_id: String,
        message: String,
        retry_after_seconds: Option<u64>,
    },
    #[error(
        "provider connection '{connection_id}' is disabled; enable it to read or change its tickets"
    )]
    Disabled { connection_id: String },
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Operation(#[from] OpError),
    /// `id` does not have the shape `provider` uses for native ids (e.g. a git ULID sent to
    /// GitHub, which numbers its issues), so it cannot name a ticket in that provider.
    #[error("invalid native id '{id}' for the {provider} provider")]
    InvalidNativeId { provider: &'static str, id: String },
}

/// The `Conflict` message for a ticket whose `expected_token` no longer matches (HS2-9S8CV1).
pub const TICKET_CHANGED_SINCE_READ: &str = "ticket changed since it was read";

/// The same expected-token mismatch, worded for a remote provider's issue (HS2-9S8CV1).
pub const ISSUE_CHANGED_SINCE_READ: &str = "issue changed since it was read";

/// Safe provider diagnostic for a note response linked to the wrong feedback request.
pub const INVALID_NOTE_RESPONSE_TARGET: &str =
    "response_to must name a feedback request on this ticket";

/// Refuse a git-provider write whose `expected_token` no longer matches `current`.
/// Call it on the ticket read inside the ticket transaction (HS2-W3JD5K).
fn expect_token(
    ticket: &str,
    expected: Option<&str>,
    current: &hotsheet_model::Ticket,
) -> Result<(), ProviderError> {
    if expected.is_some_and(|token| token != current.updated_at.as_str()) {
        return Err(ProviderError::Conflict {
            ticket: ticket.into(),
            message: TICKET_CHANGED_SINCE_READ.into(),
        });
    }
    Ok(())
}

impl ProviderError {
    /// Stable code carried by a managed Git store's lifecycle refusal.
    pub fn managed_lifecycle_code(&self) -> Option<&'static str> {
        match self {
            Self::Store(error) | Self::Operation(OpError::Store(error)) => {
                error.managed_lifecycle_code()
            }
            _ => None,
        }
    }

    /// A stale `expected_token`, which a client may resolve by re-reading and retrying; every
    /// other conflict is a refusal (HS2-9S8CV1).
    pub fn is_changed_since_read(&self) -> bool {
        matches!(
            self,
            Self::Conflict { message, .. }
                if message == TICKET_CHANGED_SINCE_READ || message == ISSUE_CHANGED_SINCE_READ
        )
    }
}

/// Synchronous domain boundary; async network adapters are wrapped at the host edge.
pub trait TicketProvider: Send + Sync {
    fn descriptor(&self) -> ProviderDescriptor;
    fn supports_note_edit(&self) -> bool {
        self.descriptor().capabilities.note_edit
    }
    fn supports_note_delete(&self) -> bool {
        self.descriptor().capabilities.note_delete
    }
    fn supports_note_confidence(&self) -> bool {
        self.descriptor().capabilities.note_confidence
    }
    fn query(&self, query: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError>;
    /// Every grouped ticket of the connection (HS2-PDSHNN). Only a provider with the
    /// `groups` capability answers.
    fn group_directory(&self) -> Result<crate::groups::GroupDirectory, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "groups",
        })
    }
    /// Move every member of the group with value key `from_key` to `to` (`None`
    /// ungroups) as one mutation (HS2-8CDFKR). `directory` is the namespace the caller
    /// validated against.
    fn set_group_of_members(
        &self,
        _directory: &crate::groups::GroupDirectory,
        _from_key: &str,
        _to: Option<&str>,
        _message: &str,
    ) -> Result<crate::groups::GroupWrite, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "groups",
        })
    }
    fn ai_feedback_records(&self) -> Result<Vec<AiFeedbackRecord>, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "ai_feedback",
        })
    }
    fn rate_ai_content(
        &self,
        _native_id: &str,
        _now: Timestamp,
        _feedback: hotsheet_model::AiFeedback,
        _actor: hotsheet_model::NoteActor,
        _expected_token: Option<&str>,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "ai_feedback",
        })
    }
    /// Return one bounded page. The cursor is provider-owned and opaque to the host.
    fn query_page(
        &self,
        query: &TicketQuery,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ProviderTicketPage, ProviderError> {
        let mut unbounded = query.clone();
        unbounded.limit = None;
        unbounded.page_after = None;
        let rows = self.query(&unbounded)?;
        let offset =
            cursor
                .unwrap_or("0")
                .parse::<usize>()
                .map_err(|_| ProviderError::Conflict {
                    ticket: self.descriptor().connection_id,
                    message: "invalid provider page cursor".into(),
                })?;
        let end = offset.saturating_add(limit).min(rows.len());
        Ok(ProviderTicketPage {
            items: rows[offset.min(rows.len())..end].to_vec(),
            next_cursor: (end < rows.len()).then(|| end.to_string()),
        })
    }
    /// Value-keyset read (HS2-74H84S): up to `limit` rows sorting strictly after `after` in
    /// the shared `checkout_order` total order. `resume` is a hint from a previous
    /// [`ProviderKeysetItem`]; implementations must remain correct when it is stale, so
    /// inserts, edits, and deletions elsewhere never skip or repeat an unchanged row.
    fn query_after(
        &self,
        query: &TicketQuery,
        after: Option<&MergeKey>,
        _resume: Option<&str>,
        limit: usize,
    ) -> Result<ProviderKeysetPage, ProviderError> {
        Ok(keyset_page_from_rows(
            self.query(&unbounded_query(query))?,
            query,
            after,
            limit,
        ))
    }
    /// Aggregate navigation counts without requiring the host to retain provider rows.
    fn summary(
        &self,
        now: &str,
        day_starts: &[String],
    ) -> Result<ProviderTicketSummary, ProviderError> {
        let mut summary = ProviderTicketSummary::default();
        for ticket in self.query(&TicketQuery::default())? {
            summary.add_ticket(&ticket, now, day_starts);
        }
        Ok(summary)
    }
    fn find_transfer(&self, operation_id: &str) -> Result<Option<ApiTicket>, ProviderError>;
    fn get(&self, native_id: &str) -> Result<ApiTicket, ProviderError>;
    /// Validate source retirement before a move creates its destination copy.
    fn check_source_retirement(&self, _native_id: &str) -> Result<(), ProviderError> {
        Ok(())
    }

    /// Read detail through an input spelling accepted by the provider.
    fn get_detail(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        self.get(native_id)
    }

    /// Return the source detail and the id to use for subsequent transfer operations.
    fn get_transfer_source(&self, native_id: &str) -> Result<(ApiTicket, String), ProviderError> {
        self.get(native_id).map(|ticket| (ticket, native_id.into()))
    }

    /// Resolve an input spelling through the provider before storing a qualified reference.
    fn resolve_native_id(&self, native_id: &str) -> Result<String, ProviderError> {
        let ticket = self.get(native_id)?;
        if ticket.connection_id != self.descriptor().connection_id
            || ticket.native_id.trim().is_empty()
        {
            return Err(ProviderError::Conflict {
                ticket: native_id.into(),
                message: "provider returned an unrelated ticket while resolving its native id"
                    .into(),
            });
        }
        Ok(ticket.native_id)
    }

    fn create(
        &self,
        ctx: MutationContext,
        draft: ProviderDraft,
    ) -> Result<ApiTicket, ProviderError>;
    fn update(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<ApiTicket, ProviderError>;
    /// Update through an input spelling accepted by the provider.
    fn update_resolved(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<ApiTicket, ProviderError> {
        self.update(native_id, now, patch)
    }
    /// Hosts can request phase timing without requiring every provider to instrument itself.
    fn update_timed(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<(ApiTicket, ProviderMutationTiming), ProviderError> {
        self.update(native_id, now, patch)
            .map(|ticket| (ticket, ProviderMutationTiming::default()))
    }
    fn add_note(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        text: String,
    ) -> Result<ApiTicket, ProviderError>;
    /// Append a note with a concise timeline headline when the provider can preserve
    /// Hot Sheet note metadata. External trackers may fall back to their ordinary
    /// comment representation without losing the full note body.
    fn add_note_with_summary(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        _summary: Option<String>,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_note(native_id, ctx, kind, text)
    }
    /// Append a note with every optional metadata field. A confidence score fails
    /// explicitly on a provider whose `note_confidence` capability is off rather than
    /// being silently dropped (HS2-DWTJ43); the summary keeps its best-effort fallback.
    fn add_note_with_metadata(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        metadata: NoteMetadataInput,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        if metadata.kind_explicit {
            return Err(ProviderError::Unsupported {
                connection_id: self.descriptor().connection_id,
                capability: "note_kind_intent",
            });
        }
        if metadata.confidence.is_some() && !self.supports_note_confidence() {
            return Err(ProviderError::Unsupported {
                connection_id: self.descriptor().connection_id,
                capability: "note_confidence",
            });
        }
        if metadata.ai_feedback.is_some() && !self.descriptor().capabilities.ai_feedback {
            return Err(ProviderError::Unsupported {
                connection_id: self.descriptor().connection_id,
                capability: "ai_feedback",
            });
        }
        self.add_note_with_summary(native_id, ctx, kind, metadata.summary, text)
    }
    fn report_not_working(
        &self,
        _native_id: &str,
        _now: Timestamp,
        _report: NotWorkingReport,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "not_working_report",
        })
    }
    fn edit_note(
        &self,
        _native_id: &str,
        _note_id: &str,
        _now: Timestamp,
        _text: String,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "note_edit",
        })
    }
    /// Edit a note's text and/or completion confidence (HS2-CY4CWC). A confidence change
    /// fails explicitly unless the provider overrides this to carry it; a text-only edit
    /// delegates to [`TicketProvider::edit_note`].
    fn edit_note_with_metadata(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
        edit: ops::NoteEditInput,
    ) -> Result<ApiTicket, ProviderError> {
        if edit.kind.is_some() {
            return Err(ProviderError::Unsupported {
                connection_id: self.descriptor().connection_id,
                capability: "note_kind_edit",
            });
        }
        if edit.confidence.is_some() {
            return Err(ProviderError::Unsupported {
                connection_id: self.descriptor().connection_id,
                capability: "note_confidence",
            });
        }
        if edit.response_to.is_some() {
            return Err(ProviderError::Unsupported {
                connection_id: self.descriptor().connection_id,
                capability: "note_response_link",
            });
        }
        match edit.text {
            Some(text) => self.edit_note(native_id, note_id, now, text),
            None => self.get(native_id),
        }
    }
    fn delete_note(
        &self,
        _native_id: &str,
        _note_id: &str,
        _now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "note_delete",
        })
    }
    fn attachment_bytes(
        &self,
        _native_id: &str,
        _attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "attachments",
        })
    }
    fn attachment_original_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        self.attachment_bytes(native_id, attachment_id)
    }
    fn set_attachment_markup(
        &self,
        _native_id: &str,
        _attachment_id: &str,
        _expected_revision: Option<&str>,
        _markup: crate::store::AttachmentMarkup,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "attachment_crop",
        })
    }
    fn add_attachment(
        &self,
        _native_id: &str,
        _attachment: ApiAttachment,
        _bytes: Vec<u8>,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "attachments",
        })
    }
    /// Delete one existing attachment and any provider-side metadata or renditions it owns
    /// (HS2-51ADSG). Providers without `attachment_delete` refuse by capability name.
    fn delete_attachment(
        &self,
        _native_id: &str,
        _attachment_id: &str,
        _now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "attachment_delete",
        })
    }
    fn close(
        &self,
        native_id: &str,
        now: Timestamp,
        reason: CloseReason,
        duplicate_of: Option<String>,
    ) -> Result<ApiTicket, ProviderError>;
    fn assign(
        &self,
        native_id: &str,
        now: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
    ) -> Result<ApiTicket, ProviderError>;
    /// [`TicketProvider::assign`] that also removes review requests, each named by its
    /// ULID or the requested person's email (HS2-GWT24J). A provider without removable
    /// review requests refuses a removal by capability name; with nothing to remove this
    /// is a plain assign.
    fn assign_changes(
        &self,
        native_id: &str,
        now: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
        remove_reviews: Vec<String>,
    ) -> Result<ApiTicket, ProviderError> {
        if remove_reviews.is_empty() {
            return self.assign(native_id, now, assignees, reviews);
        }
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "review_request_remove",
        })
    }
    fn claim_next(
        &self,
        now: Timestamp,
        lease_expires: Timestamp,
        worker: &str,
        label: Option<String>,
    ) -> Result<Option<ApiTicket>, ProviderError>;
    fn release(
        &self,
        native_id: &str,
        now: Timestamp,
        worker: &str,
        force: bool,
    ) -> Result<ApiTicket, ProviderError>;
    fn renew(
        &self,
        native_id: &str,
        now: Timestamp,
        lease_expires: Timestamp,
        worker: &str,
    ) -> Result<ApiTicket, ProviderError>;

    /// Move a Trash ticket back to the status it had before it was deleted (GH-5). A
    /// provider whose Delete is not a restorable Trash refuses by capability name, and a
    /// ticket outside Trash is [`OpError::NotInTrash`].
    fn restore(&self, _native_id: &str, _now: Timestamp) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "trash_restore",
        })
    }

    /// Permanently delete one Trash ticket from the provider (GH-5). Implementations must
    /// refuse a ticket outside Trash, report an already-removed ticket as purged, and return
    /// [`crate::provider_trash::ProviderPurgeOutcome::Retained`], never a silent success,
    /// when the connection's credentials do not allow permanent deletion.
    fn purge_trashed(
        &self,
        _native_id: &str,
    ) -> Result<crate::provider_trash::ProviderPurgeOutcome, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "permanent_delete",
        })
    }

    /// Assign the ticket to the provider account behind this connection's credential.
    fn assign_current_user(&self, _native_id: &str) -> Result<ApiTicket, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "assign_current_user",
        })
    }

    /// Read every provider-native process marker for one qualified ticket. A
    /// conflict must prevent automatic dispatch, even if this read succeeds.
    fn advisory_claims(
        &self,
        _native_id: &str,
        _now_unix_ms: i64,
        _skew_allowance_ms: i64,
    ) -> Result<AdvisoryClaimProjection, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "advisory_claims",
        })
    }

    /// Append an independent provider-native marker and re-read the projection.
    /// This is deliberately distinct from the exclusive Git claim methods.
    fn append_advisory_claim_event(
        &self,
        _native_id: &str,
        _event: &AdvisoryClaimEvent,
        _now_unix_ms: i64,
        _skew_allowance_ms: i64,
    ) -> Result<AdvisoryClaimProjection, ProviderError> {
        Err(ProviderError::Unsupported {
            connection_id: self.descriptor().connection_id,
            capability: "advisory_claims",
        })
    }
}

#[derive(Debug, Clone)]
pub struct GitProvider {
    connection_id: String,
    display_name: String,
    store: FsStore,
    /// ULID/slug lookups (HS2-HEKMKH): the store walk unless the owner of the store's
    /// index injects its index-backed resolver with [`GitProvider::with_resolver`].
    resolver: ops::TicketResolver,
    is_default: bool,
    #[cfg(test)]
    fail_close_once: Arc<std::sync::atomic::AtomicBool>,
    #[cfg(test)]
    test_capabilities: Option<ProviderCapabilities>,
    #[cfg(test)]
    before_ticket_lock: BeforeTicketLockHook,
    /// HS2-9WRDGP: runs once a read has missed, before it waits for the store's Git
    /// transaction.
    #[cfg(test)]
    before_settle: BeforeTicketLockHook,
    /// HS2-D8N1AD: runs inside a transfer create, after the existing-transfer lookup and
    /// before the creating write.
    #[cfg(test)]
    before_transfer_write: BeforeTicketLockHook,
    /// HS2-D8N1AD: runs right after a transfer create's write, where a process could stop.
    #[cfg(test)]
    after_transfer_write: BeforeTicketLockHook,
}

/// Test-only interleaving point between resolving a ticket and taking the store's ticket
/// transaction, so a test can land a competing write exactly there (HS2-W3JD5K).
#[cfg(test)]
type TestHookFn = Box<dyn FnOnce() + Send>;

#[cfg(test)]
#[derive(Clone, Default)]
struct BeforeTicketLockHook(Arc<Mutex<Option<TestHookFn>>>);

#[cfg(test)]
impl std::fmt::Debug for BeforeTicketLockHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BeforeTicketLockHook")
    }
}

#[cfg(test)]
impl BeforeTicketLockHook {
    fn run(&self) {
        let hook = self.0.lock_or_recover().take();
        if let Some(hook) = hook {
            hook();
        }
    }
}

impl GitProvider {
    pub fn new(connection_id: impl Into<String>, store: FsStore) -> Self {
        Self {
            connection_id: connection_id.into(),
            display_name: "Git tickets".into(),
            resolver: ops::TicketResolver::walk(store.clone()),
            store,
            is_default: false,
            #[cfg(test)]
            fail_close_once: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            #[cfg(test)]
            test_capabilities: None,
            #[cfg(test)]
            before_ticket_lock: BeforeTicketLockHook::default(),
            #[cfg(test)]
            before_settle: BeforeTicketLockHook::default(),
            #[cfg(test)]
            before_transfer_write: BeforeTicketLockHook::default(),
            #[cfg(test)]
            after_transfer_write: BeforeTicketLockHook::default(),
        }
    }

    pub fn with_default(mut self, is_default: bool) -> Self {
        self.is_default = is_default;
        self
    }

    /// Resolve this store's ULIDs and slugs (single-ticket lookups and `blocked_by`
    /// references) through `resolver` instead of the store walk. It must give the walk's
    /// answer for this store, as the index-backed verify-then-fallback resolver does.
    #[must_use]
    pub fn with_resolver(mut self, resolver: ops::TicketResolver) -> Self {
        self.resolver = resolver;
        self
    }

    pub fn store(&self) -> &FsStore {
        &self.store
    }

    #[cfg(test)]
    fn with_close_failure_once(self) -> Self {
        self.fail_close_once
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self
    }

    #[cfg(test)]
    fn with_test_capabilities(mut self, capabilities: ProviderCapabilities) -> Self {
        self.test_capabilities = Some(capabilities);
        self
    }

    /// Run `hook` once, the next time a token-checked write has resolved its ticket and
    /// is about to take the ticket transaction (HS2-W3JD5K).
    #[cfg(test)]
    fn before_next_ticket_lock(&self, hook: impl FnOnce() + Send + 'static) {
        *self.before_ticket_lock.0.lock_or_recover() = Some(Box::new(hook));
    }

    /// HS2-D8N1AD: run `hook` once inside the next transfer create, before its write.
    #[cfg(test)]
    fn before_next_transfer_write(&self, hook: impl FnOnce() + Send + 'static) {
        *self.before_transfer_write.0.lock_or_recover() = Some(Box::new(hook));
    }

    /// HS2-D8N1AD: run `hook` once right after the next transfer create's write.
    #[cfg(test)]
    fn after_next_transfer_write(&self, hook: impl FnOnce() + Send + 'static) {
        *self.after_transfer_write.0.lock_or_recover() = Some(Box::new(hook));
    }

    /// Run `hook` once, the next time a read has missed and is about to wait for the
    /// store's Git transaction (HS2-9WRDGP).
    #[cfg(test)]
    fn before_next_settle(&self, hook: impl FnOnce() + Send + 'static) {
        *self.before_settle.0.lock_or_recover() = Some(Box::new(hook));
    }

    fn ticket(&self, native_id: &str) -> Result<hotsheet_model::Ticket, ProviderError> {
        self.resolver
            .resolve(native_id)?
            .ok_or_else(|| ProviderError::NotFound {
                connection_id: self.connection_id.clone(),
                native_id: native_id.to_string(),
            })
    }

    fn blockers(
        &self,
        target: Option<&Ulid>,
        values: &[String],
    ) -> Result<Vec<Ulid>, ProviderError> {
        Ok(ops::resolve_blockers_with(target, values, |needle| {
            self.resolver.resolve(needle)
        })?)
    }

    fn capabilities(&self) -> ProviderCapabilities {
        #[cfg(test)]
        if let Some(capabilities) = &self.test_capabilities {
            return capabilities.clone();
        }
        ProviderCapabilities::git()
    }

    /// Refuse a milestone or due-date write the connection cannot hold (HS2-A820C1).
    fn require_milestone_fields(&self, milestone: bool, due_on: bool) -> Result<(), ProviderError> {
        let capabilities = self.capabilities();
        for (requested, supported, capability) in [
            (milestone, capabilities.milestones, "milestones"),
            (due_on, capabilities.due_dates, "due_dates"),
        ] {
            if requested && !supported {
                return Err(ProviderError::Unsupported {
                    connection_id: self.connection_id.clone(),
                    capability,
                });
            }
        }
        Ok(())
    }

    fn require_groups(&self) -> Result<(), ProviderError> {
        if self.capabilities().groups {
            return Ok(());
        }
        Err(ProviderError::Unsupported {
            connection_id: self.connection_id.clone(),
            capability: "groups",
        })
    }

    /// Validate a requested group (HS2-PDSHNN). A connection has no project registry, so
    /// it accepts a group id and refuses a name (HS2-9KZSD4); a checkout route resolves
    /// names to ids before calling the provider.
    fn group_change(
        &self,
        change: Option<Option<String>>,
    ) -> Result<Option<Option<String>>, ProviderError> {
        if change.is_none() {
            return Ok(None);
        }
        self.require_groups()?;
        Ok(
            crate::groups::resolve_group_change(None, change, crate::groups::unchecked_id)
                .map_err(crate::groups::GroupError::into_store_error)?,
        )
    }
}

impl TicketProvider for GitProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            ticket_prefix: None,
            color: None,
            unverified_recovery: false,
            identity_review_required: false,
            identity_mismatch: false,
            store_unavailable: false,
            connection_id: self.connection_id.clone(),
            provider: "git".into(),
            display_name: self.display_name.clone(),
            locator: self.store.root().display().to_string(),
            default: self.is_default,
            capabilities: self.capabilities(),
        }
    }

    fn supports_note_edit(&self) -> bool {
        true
    }

    fn query(&self, query: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError> {
        Ok(ops::query(&self.store, query)?
            .iter()
            .map(|ticket| ApiTicket::from_provider(ticket, &self.connection_id, None))
            .collect())
    }

    fn group_directory(&self) -> Result<crate::groups::GroupDirectory, ProviderError> {
        self.require_groups()?;
        Ok(crate::groups::GroupDirectory::scan(&self.store)?)
    }

    fn set_group_of_members(
        &self,
        directory: &crate::groups::GroupDirectory,
        from_key: &str,
        to: Option<&str>,
        message: &str,
    ) -> Result<crate::groups::GroupWrite, ProviderError> {
        self.require_groups()?;
        Ok(crate::groups::set_group_of_members(
            &self.store,
            directory,
            from_key,
            to,
            message,
        )?)
    }

    fn ai_feedback_records(&self) -> Result<Vec<AiFeedbackRecord>, ProviderError> {
        if !self.capabilities().ai_feedback {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "ai_feedback",
            });
        }
        let mut records = Vec::new();
        for ticket in self.store.list_tickets()? {
            for note in ticket.notes {
                let Some(feedback) = note.ai_feedback_value() else {
                    continue;
                };
                records.push(AiFeedbackRecord {
                    connection_id: self.connection_id.clone(),
                    ticket_id: ticket.id.to_string(),
                    slug: ticket.slug.clone(),
                    note_id: note.id.to_string(),
                    target: feedback.target,
                    rating: feedback.rating,
                    explanation: feedback.explanation,
                    rater: note.actor,
                    created_at: note.created_at.to_string(),
                    edited_at: note.edited_at.to_string(),
                    legacy: note.ai_feedback.is_none(),
                });
            }
        }
        records.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then(a.ticket_id.cmp(&b.ticket_id))
                .then(a.note_id.cmp(&b.note_id))
        });
        Ok(records)
    }

    fn rate_ai_content(
        &self,
        native_id: &str,
        now: Timestamp,
        feedback: hotsheet_model::AiFeedback,
        actor: hotsheet_model::NoteActor,
        expected_token: Option<&str>,
    ) -> Result<ApiTicket, ProviderError> {
        if !self.capabilities().ai_feedback {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "ai_feedback",
            });
        }
        let ticket = self.ticket(native_id)?;
        #[cfg(test)]
        self.before_ticket_lock.run();
        // Checked under the ticket transaction, as in `update` (HS2-W3JD5K).
        let updated = ops::rate_ai_content_if(
            &self.store,
            &ticket.id,
            now,
            ops::AiContentRating {
                target: &feedback.target,
                rating: feedback.rating,
                explanation: feedback.explanation,
                actor: Some(actor),
            },
            |current| expect_token(&ticket.slug, expected_token, current),
        )?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn find_transfer(&self, operation_id: &str) -> Result<Option<ApiTicket>, ProviderError> {
        Ok(self
            .store
            .list_tickets()?
            .into_iter()
            .find(|ticket| ticket.transfer_operation_id.as_deref() == Some(operation_id))
            .as_ref()
            .map(|ticket| ApiTicket::from_provider(ticket, &self.connection_id, None)))
    }

    fn get(&self, native_id: &str) -> Result<ApiTicket, ProviderError> {
        let ticket = match self.ticket(native_id) {
            // HS2-9WRDGP: a miss during a sync replay is not proof the ticket is gone. The
            // replay removes and rewrites changed ticket files, and an orchestrator that
            // read "not found" there failed a live run. A file read half-written fails to
            // parse the same way. Ask again once the store's Git transaction has ended.
            Err(missed @ (ProviderError::NotFound { .. } | ProviderError::Store(_))) => {
                #[cfg(test)]
                self.before_settle.run();
                if !self.store.settle_git_transaction() {
                    return Err(missed);
                }
                self.ticket(native_id)?
            }
            found => found?,
        };
        Ok(ApiTicket::from_provider(&ticket, &self.connection_id, None))
    }

    fn check_source_retirement(&self, native_id: &str) -> Result<(), ProviderError> {
        let ticket = self.ticket(native_id)?;
        Ok(ops::guard_ordinary_retirement(&self.store, &ticket)?)
    }

    fn create(
        &self,
        ctx: MutationContext,
        draft: ProviderDraft,
    ) -> Result<ApiTicket, ProviderError> {
        let prefix = self.store.metadata()?.ticket_prefix;
        let blocked_by = self.blockers(None, &draft.blocked_by)?;
        let group = self.group_change(draft.group.map(Some))?.flatten();
        self.require_milestone_fields(draft.milestone.is_some(), draft.due_on.is_some())?;
        let new = NewTicket {
            title: draft.title,
            category: draft.category,
            priority: draft.priority,
            status: draft.status,
            details: draft.details,
            tags: draft.tags,
            up_next: draft.up_next,
            blocked_by,
            group,
            milestone: draft.milestone,
            due_on: draft.due_on,
        };
        let Some(transfer) = draft.transfer else {
            let ticket = ops::create_by(
                &self.store,
                ctx.generated_id,
                &prefix,
                ctx.now,
                new,
                draft.created_by,
            )?;
            return Ok(ApiTicket::from_provider(&ticket, &self.connection_id, None));
        };
        let origin = transfer.source.qualified();
        let existing_or_conflict = |existing: ApiTicket| {
            if existing.transferred_from.as_deref() == Some(origin.as_str()) {
                Ok(existing)
            } else {
                Err(ProviderError::Conflict {
                    ticket: transfer.operation_id.clone(),
                    message: "transfer operation id is already associated with another source"
                        .into(),
                })
            }
        };
        // HS2-D8N1AD: a repeat of a finished transfer answers without the store lock.
        if let Some(existing) = self.find_transfer(&transfer.operation_id)? {
            return existing_or_conflict(existing);
        }
        // The lookup and the create are one store transaction, the store-wide lock every
        // ticket write in every process and provider instance takes, so two requests with
        // one operation id cannot both find nothing and both create. The operation id and
        // origin are part of the creating write: a crash cannot leave the ticket without
        // them, so a repeat always finds it.
        self.store.with_ticket_transaction(|| {
            if let Some(existing) = self.find_transfer(&transfer.operation_id)? {
                return existing_or_conflict(existing);
            }
            #[cfg(test)]
            self.before_transfer_write.run();
            let ticket = ops::create_prepared(
                &self.store,
                ctx.generated_id,
                &prefix,
                ctx.now,
                new,
                draft.created_by,
                |ticket| {
                    ticket.transfer_operation_id = Some(transfer.operation_id.clone());
                    ticket.transferred_from = Some(origin.clone());
                },
            )?;
            #[cfg(test)]
            self.after_transfer_write.run();
            Ok(ApiTicket::from_provider(&ticket, &self.connection_id, None))
        })
    }

    fn update(
        &self,
        native_id: &str,
        now: Timestamp,
        patch: ProviderPatch,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let blocked_by = patch
            .blocked_by
            .as_deref()
            // A ticket cannot block itself, matching the server route.
            .map(|v| self.blockers(Some(&ticket.id), v))
            .transpose()?;
        let group = self.group_change(patch.group)?;
        self.require_milestone_fields(patch.milestone.is_some(), patch.due_on.is_some())?;
        #[cfg(test)]
        self.before_ticket_lock.run();
        // The token is compared with the ticket read under the ticket transaction, so a
        // write landing after the resolve above is a conflict, not a lost update
        // (HS2-W3JD5K).
        let expected_token = patch.expected_token;
        let updated = ops::update_if(
            &self.store,
            &ticket.id,
            now,
            TicketPatch {
                actor: patch.actor,
                title: patch.title,
                details: patch.details,
                category: patch.category,
                priority: patch.priority,
                status: patch.status,
                started_phase: patch.started_phase,
                tags: patch.tags,
                up_next: patch.up_next,
                blocked_by,
                follow_ups: None,
                blocked_reason: patch.blocked_reason,
                group,
                milestone: patch.milestone,
                due_on: patch.due_on,
            },
            |current| expect_token(native_id, expected_token.as_deref(), current),
        )?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn add_note(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        if ticket.notes.iter().any(|note| note.id == ctx.generated_id) {
            return Ok(ApiTicket::from_provider(&ticket, &self.connection_id, None));
        }
        let updated = ops::add_note(
            &self.store,
            &ticket.id,
            ctx.generated_id,
            ctx.now,
            kind,
            text,
        )?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn add_note_with_summary(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        summary: Option<String>,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.add_note_with_metadata(
            native_id,
            ctx,
            kind,
            NoteMetadataInput {
                kind_explicit: false,
                human_edited: false,
                summary,
                confidence: None,
                actor: None,
                ai_feedback: None,
                response_to: None,
            },
            text,
        )
    }

    fn add_note_with_metadata(
        &self,
        native_id: &str,
        ctx: MutationContext,
        kind: NoteKind,
        metadata: NoteMetadataInput,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        if metadata.confidence.is_some() && !self.supports_note_confidence() {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "note_confidence",
            });
        }
        if metadata.ai_feedback.is_some() && !self.capabilities().ai_feedback {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "ai_feedback",
            });
        }
        let ticket = self.ticket(native_id)?;
        if ticket.notes.iter().any(|note| note.id == ctx.generated_id) {
            return Ok(ApiTicket::from_provider(&ticket, &self.connection_id, None));
        }
        let updated = ops::add_note_with_metadata(
            &self.store,
            &ticket.id,
            ctx.generated_id,
            ctx.now,
            kind,
            metadata,
            text,
        )?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn report_not_working(
        &self,
        native_id: &str,
        now: Timestamp,
        report: NotWorkingReport,
    ) -> Result<ApiTicket, ProviderError> {
        self.store.with_ticket_transaction(|| {
            if !self.capabilities().not_working_report {
                return Err(ProviderError::Unsupported {
                    connection_id: self.connection_id.clone(),
                    capability: "not_working_report",
                });
            }
            let mut ticket = self.ticket(native_id)?;
            if report
                .expected_token
                .as_deref()
                .is_some_and(|token| token != ticket.updated_at.as_str())
            {
                return Err(ProviderError::Conflict {
                    ticket: native_id.into(),
                    message: TICKET_CHANGED_SINCE_READ.into(),
                });
            }
            if report.evidence.iter().any(|item| {
                ticket
                    .attachments
                    .iter()
                    .any(|current| current.id == item.id)
            }) {
                return Err(ProviderError::Conflict {
                    ticket: native_id.into(),
                    message: "evidence attachment id already exists".into(),
                });
            }
            let reporter = crate::current_user_name(self.store.root());
            let evidence_batch = format!("batch-{}", hotsheet_model::Ulid::new());
            ops::prepare_not_working(
                &mut ticket,
                now,
                report.note,
                !report.evidence.is_empty(),
                reporter.as_deref(),
            )?;
            let evidence = report
                .evidence
                .into_iter()
                .map(|item| crate::store::AtomicAttachment {
                    id: item.id,
                    filename: item.filename,
                    created_at: item.created_at,
                    bytes: item.bytes,
                })
                .collect::<Vec<_>>();
            for item in &evidence {
                ticket.attachments.push(hotsheet_model::Attachment {
                    id: item.id,
                    filename: item.sanitized_filename(),
                    created_at: item.created_at.clone(),
                    batch_id: Some(evidence_batch.clone()),
                    batch_label: None,
                    actor: Some(hotsheet_model::AttachmentActor {
                        identity: None,
                        display_name: reporter.clone(),
                        role: hotsheet_model::AttachmentActorRole::Human,
                    }),
                    purpose: Some(hotsheet_model::AttachmentPurpose::ProblemEvidence),
                    annotations: Vec::new(),
                    crop: None,
                });
            }
            ticket.attachments.sort_by(|a, b| {
                a.created_at
                    .chronological_cmp(&b.created_at)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.id.cmp(&b.id))
            });
            ticket = self
                .store
                .write_ticket_with_attachments_atomic(&ticket, &evidence)?;
            Ok(ApiTicket::from_provider(&ticket, &self.connection_id, None))
        })
    }

    fn edit_note(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
        text: String,
    ) -> Result<ApiTicket, ProviderError> {
        self.edit_note_with_metadata(
            native_id,
            note_id,
            now,
            ops::NoteEditInput {
                kind: None,
                text: Some(text),
                summary: None,
                confidence: None,
                actor: None,
                allow_feedback_prompt_edit: false,
                response_to: None,
            },
        )
    }

    fn edit_note_with_metadata(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
        edit: ops::NoteEditInput,
    ) -> Result<ApiTicket, ProviderError> {
        if edit.kind.is_some() && !self.capabilities().note_kind_edit {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "note_kind_edit",
            });
        }
        if edit.summary.is_some() && !self.capabilities().note_kind_edit {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "note_summary_edit",
            });
        }
        if edit.confidence.is_some() && !self.supports_note_confidence() {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "note_confidence",
            });
        }
        if edit.response_to.is_some() && !self.capabilities().note_response_link {
            return Err(ProviderError::Unsupported {
                connection_id: self.connection_id.clone(),
                capability: "note_response_link",
            });
        }
        let ticket = self.ticket(native_id)?;
        let note_id = Ulid::from_string(note_id).map_err(|_| ProviderError::InvalidNativeId {
            provider: "git",
            id: note_id.into(),
        })?;
        let updated = ops::edit_note_with_metadata(&self.store, &ticket.id, &note_id, now, edit)?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn delete_note(
        &self,
        native_id: &str,
        note_id: &str,
        now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let note_id = Ulid::from_string(note_id).map_err(|_| ProviderError::InvalidNativeId {
            provider: "git",
            id: note_id.into(),
        })?;
        let updated = ops::delete_note(&self.store, &ticket.id, &note_id, now)?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn attachment_bytes(
        &self,
        native_id: &str,
        attachment_id: &str,
    ) -> Result<Vec<u8>, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let attachment_id =
            Ulid::from_string(attachment_id).map_err(|_| ProviderError::InvalidNativeId {
                provider: "git",
                id: attachment_id.into(),
            })?;
        let attachment = ticket
            .attachments
            .iter()
            .find(|item| item.id == attachment_id)
            .ok_or_else(|| ProviderError::NotFound {
                connection_id: self.connection_id.clone(),
                native_id: attachment_id.to_string(),
            })?;
        let path =
            self.store
                .attachment_payload_path(&ticket.id, &attachment.id, &attachment.filename)?;
        Ok(std::fs::read(path).map_err(StoreError::Io)?)
    }

    fn delete_attachment(
        &self,
        native_id: &str,
        attachment_id: &str,
        now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let parsed =
            Ulid::from_string(attachment_id).map_err(|_| ProviderError::InvalidNativeId {
                provider: "git",
                id: attachment_id.into(),
            })?;
        let updated = self
            .store
            .remove_attachment(&ticket.id, &parsed, now)
            .map_err(|error| {
                if error.is_io_kind(std::io::ErrorKind::NotFound) {
                    ProviderError::NotFound {
                        connection_id: self.connection_id.clone(),
                        native_id: attachment_id.into(),
                    }
                } else {
                    error.into()
                }
            })?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn add_attachment(
        &self,
        native_id: &str,
        attachment: ApiAttachment,
        bytes: Vec<u8>,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let attachment_id =
            Ulid::from_string(&attachment.id).map_err(|_| ProviderError::InvalidNativeId {
                provider: "git",
                id: attachment.id,
            })?;
        let (updated, _) = self.store.write_attachment_with_metadata(
            &ticket.id,
            attachment_id,
            Timestamp::new(attachment.created_at),
            &attachment.filename,
            &bytes,
            hotsheet_model::AttachmentMetadata {
                batch_id: attachment.batch_id,
                batch_label: attachment.batch_label,
                actor: attachment.actor,
                purpose: attachment.purpose,
            },
        )?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn close(
        &self,
        native_id: &str,
        now: Timestamp,
        reason: CloseReason,
        duplicate_of: Option<String>,
    ) -> Result<ApiTicket, ProviderError> {
        #[cfg(test)]
        if self
            .fail_close_once
            .swap(false, std::sync::atomic::Ordering::SeqCst)
        {
            return Err(ProviderError::Conflict {
                ticket: native_id.into(),
                message: "injected close failure".into(),
            });
        }
        let ticket = self.ticket(native_id)?;
        let duplicate = duplicate_of
            .map(|reference| {
                if !reference.starts_with('@') {
                    let native_id = reference
                        .strip_prefix(&format!("{}:", self.connection_id))
                        .unwrap_or(&reference);
                    self.ticket(native_id)?;
                }
                Ok::<_, ProviderError>(reference)
            })
            .transpose()?;
        let updated = ops::close(&self.store, &ticket.id, now, reason, duplicate)?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn assign(
        &self,
        native_id: &str,
        now: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
    ) -> Result<ApiTicket, ProviderError> {
        self.assign_changes(native_id, now, assignees, reviews, Vec::new())
    }

    fn assign_changes(
        &self,
        native_id: &str,
        now: Timestamp,
        assignees: Option<Vec<String>>,
        reviews: Vec<ReviewRequest>,
        remove_reviews: Vec<String>,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let updated = ops::assign_changes(
            &self.store,
            &ticket.id,
            now,
            assignees,
            reviews,
            &remove_reviews,
        )?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn claim_next(
        &self,
        now: Timestamp,
        lease_expires: Timestamp,
        worker: &str,
        label: Option<String>,
    ) -> Result<Option<ApiTicket>, ProviderError> {
        Ok(
            ops::claim_next(&self.store, &now, lease_expires, worker, label)?
                .as_ref()
                .map(|ticket| ApiTicket::from_provider(ticket, &self.connection_id, None)),
        )
    }

    fn release(
        &self,
        native_id: &str,
        now: Timestamp,
        worker: &str,
        force: bool,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let updated = ops::release(&self.store, &ticket.id, now, worker, force)?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }

    fn renew(
        &self,
        native_id: &str,
        now: Timestamp,
        lease_expires: Timestamp,
        worker: &str,
    ) -> Result<ApiTicket, ProviderError> {
        let ticket = self.ticket(native_id)?;
        let updated = ops::renew(&self.store, &ticket.id, now, lease_expires, worker)?;
        Ok(ApiTicket::from_provider(
            &updated,
            &self.connection_id,
            None,
        ))
    }
}

/// Project-scoped provider routing and aggregation.
#[derive(Clone, Default)]
pub struct ProviderRegistry {
    providers: Arc<Mutex<HashMap<String, Arc<dyn TicketProvider>>>>,
    transfer_locks: Arc<Mutex<HashMap<String, Weak<Mutex<()>>>>>,
}

impl ProviderRegistry {
    pub fn register(&self, provider: Arc<dyn TicketProvider>) -> Result<(), ProviderError> {
        let id = provider.descriptor().connection_id;
        let mut providers = self.providers.lock_or_recover();
        providers.insert(id, provider);
        Ok(())
    }

    pub fn get(&self, connection_id: &str) -> Result<Arc<dyn TicketProvider>, ProviderError> {
        self.providers
            .lock_or_recover()
            .get(connection_id)
            .cloned()
            .ok_or_else(|| ProviderError::UnknownConnection(connection_id.into()))
    }

    pub fn descriptors(&self) -> Vec<ProviderDescriptor> {
        let mut values = self
            .providers
            .lock_or_recover()
            .values()
            .map(|v| v.descriptor())
            .collect::<Vec<_>>();
        values.sort_by(|a, b| a.connection_id.cmp(&b.connection_id));
        values
    }

    pub fn query_all(&self, query: &TicketQuery) -> Vec<ProviderQueryResult> {
        self.descriptors()
            .into_iter()
            .map(|descriptor| {
                let result = self
                    .get(&descriptor.connection_id)
                    .and_then(|provider| provider.query(query));
                ProviderQueryResult { descriptor, result }
            })
            .collect()
    }

    /// Serialize a transfer, including any admission that must happen after waiting.
    /// Hosted callers building a fresh request registry use that registry for the
    /// subsequent copy or move.
    pub fn with_transfer_operation<T>(
        &self,
        operation_id: &str,
        transfer: impl FnOnce() -> T,
    ) -> T {
        let lock = self.transfer_lock(operation_id);
        let _guard = lock.lock_or_recover();
        transfer()
    }

    fn transfer_lock(&self, operation_id: &str) -> Arc<Mutex<()>> {
        let mut locks = self.transfer_locks.lock_or_recover();
        // Active transfers and waiters own strong references. Retire finished IDs.
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(operation_id).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(operation_id.into(), Arc::downgrade(&lock));
        lock
    }
}

pub struct ProviderQueryResult {
    pub descriptor: ProviderDescriptor,
    pub result: Result<Vec<ApiTicket>, ProviderError>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TransferOutcome {
    pub operation_id: String,
    pub source: TicketRef,
    pub destination: TicketRef,
    pub moved: bool,
    /// Fields the destination cannot hold, dropped rather than failing the transfer
    /// (HS2-A820C1: `milestone`, `due_on`; docs/38 §38.2 "Copy and move").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_fields: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum TransferError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("transfer operation id must not be empty")]
    EmptyOperationId,
    #[error("cross-provider dependencies require an explicit remap")]
    DependenciesNeedMapping,
    #[error("destination provider '{connection_id}' cannot represent source field '{field}'")]
    UnsupportedField {
        connection_id: String,
        field: &'static str,
    },
    /// The source can be neither closed nor moved to Trash, so a move could only leave a
    /// duplicate. Refused before the destination exists (HS2-DAG8P8).
    #[error(
        "provider '{connection_id}' can neither close nor trash its tickets, so they cannot be moved; copy instead"
    )]
    SourceRemovalUnsupported { connection_id: String },
    /// The destination exists but retiring the source (close or Trash) failed. Retrying the
    /// move with the same operation id reuses the destination and repeats only that step.
    #[error(
        "destination ticket {destination} was created, but retiring the source failed: {message}; retry the move with the same operation id to finish it"
    )]
    SourceCloseFailed {
        destination: String,
        message: String,
    },
}

impl TransferError {
    /// Preserve a source authority refusal through the transfer adapters.
    pub fn managed_lifecycle_code(&self) -> Option<&'static str> {
        match self {
            Self::Provider(error) => error.managed_lifecycle_code(),
            _ => None,
        }
    }
}

/// HS2-28BZE5: refuse a close the provider cannot record. A provider that reports
/// `close_reasons: false` keeps only a plain completed close, so another reason or a
/// duplicate target is refused as unsupported instead of being dropped (docs/16 §16.3:
/// report the capability unsupported, never emulate it).
pub fn check_close_capability(
    provider: &dyn TicketProvider,
    reason: CloseReason,
    duplicate_of: Option<&str>,
) -> Result<(), ProviderError> {
    close_capability(&provider.descriptor(), reason, duplicate_of)
}

/// [`check_close_capability`] on a descriptor.
pub fn close_capability(
    descriptor: &ProviderDescriptor,
    reason: CloseReason,
    duplicate_of: Option<&str>,
) -> Result<(), ProviderError> {
    // A provider that cannot close at all answers with its own explicit refusal (for
    // example Jira without a project workflow mapping), which names the real cause.
    if descriptor.capabilities.close
        && !descriptor.capabilities.close_reasons
        && (reason != CloseReason::Completed || duplicate_of.is_some())
    {
        return Err(ProviderError::Unsupported {
            connection_id: descriptor.connection_id.clone(),
            capability: "close_reasons",
        });
    }
    Ok(())
}

/// How a move retires its source once the destination exists (HS2-DAG8P8): close it where
/// the provider can close, otherwise move it to the provider's Trash (Jira's label-only
/// Trash, HS2-73Z1R8). Both steps are idempotent, so a retry repeats them safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceRemoval {
    Close,
    Trash,
}

impl SourceRemoval {
    fn for_provider(provider: &dyn TicketProvider) -> Option<Self> {
        let capabilities = provider.descriptor().capabilities;
        if capabilities.close {
            Some(Self::Close)
        } else if capabilities.update {
            Some(Self::Trash)
        } else {
            None
        }
    }

    fn apply(
        self,
        provider: &dyn TicketProvider,
        native_id: &str,
        now: Timestamp,
    ) -> Result<ApiTicket, ProviderError> {
        match self {
            // HS2-28BZE5: a source without close reasons records the move as a plain close.
            Self::Close => {
                let reason = if provider.descriptor().capabilities.close_reasons {
                    CloseReason::Obsolete
                } else {
                    CloseReason::Completed
                };
                provider.close(native_id, now, reason, None)
            }
            Self::Trash => provider.update(
                native_id,
                now,
                ProviderPatch {
                    status: Some(Status::Deleted),
                    ..ProviderPatch::default()
                },
            ),
        }
    }
}

fn transfer_ulid(operation_id: &str, suffix: &str) -> Ulid {
    let mut hash = Sha256::new();
    hash.update(operation_id.as_bytes());
    hash.update([0]);
    hash.update(suffix.as_bytes());
    let bytes: [u8; 16] = hash.finalize()[..16].try_into().expect("sha prefix");
    Ulid::from(u128::from_be_bytes(bytes))
}

pub fn copy_between(
    registry: &ProviderRegistry,
    source: TicketRef,
    destination_connection: &str,
    operation_id: &str,
    now: Timestamp,
) -> Result<TransferOutcome, TransferError> {
    copy_between_with(
        registry,
        source,
        destination_connection,
        operation_id,
        now,
        &CopyOptions::default(),
    )
}

/// How a user-initiated ticket copy (paste or drag, HS2-3AJS22) differs from a faithful
/// transfer. The defaults are [`copy_between`]'s behavior.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize)]
pub struct CopyOptions {
    /// The copy's title, when the caller de-duplicated it against the destination.
    #[serde(default)]
    pub title: Option<String>,
    /// Keep the source's Up Next flag on the not-started copy.
    #[serde(default)]
    pub keep_up_next: bool,
    /// Drop `blocked_by` (named in `dropped_fields`) instead of refusing: the copy's
    /// blockers would point into the source's store.
    #[serde(default)]
    pub drop_dependencies: bool,
}

/// [`copy_between`] with [`CopyOptions`].
pub fn copy_between_with(
    registry: &ProviderRegistry,
    source: TicketRef,
    destination_connection: &str,
    operation_id: &str,
    now: Timestamp,
    options: &CopyOptions,
) -> Result<TransferOutcome, TransferError> {
    if operation_id.trim().is_empty() {
        return Err(TransferError::EmptyOperationId);
    }
    registry.with_transfer_operation(operation_id, || {
        copy_locked(
            registry,
            source,
            destination_connection,
            operation_id,
            now,
            options,
        )
        .map(|(outcome, _)| outcome)
    })
}

/// The copy itself; the caller holds the operation's transfer lock.
fn copy_locked(
    registry: &ProviderRegistry,
    source: TicketRef,
    destination_connection: &str,
    operation_id: &str,
    now: Timestamp,
    options: &CopyOptions,
) -> Result<(TransferOutcome, String), TransferError> {
    let source_provider = registry.get(&source.connection_id)?;
    let destination = registry.get(destination_connection)?;
    let (ticket, source_native_id) = source_provider.get_transfer_source(&source.native_id)?;
    let destination_descriptor = destination.descriptor();
    let capabilities = destination_descriptor.capabilities;
    let attachments = ticket.attachments.clone();
    if attachments
        .iter()
        .any(|attachment| attachment.crop.is_some())
    {
        return Err(TransferError::UnsupportedField {
            connection_id: destination_connection.into(),
            field: "attachment crop",
        });
    }
    if !ticket.blocked_by.is_empty() && !options.drop_dependencies {
        return Err(TransferError::DependenciesNeedMapping);
    }
    for (present, supported, field) in [
        (!ticket.notes.is_empty(), capabilities.notes, "notes"),
        // Checked up front so an attachment-less destination fails before the copy exists
        // rather than after creating it (HS2-HSA64D).
        (
            !attachments.is_empty(),
            capabilities.attachments,
            "attachments",
        ),
        (
            !ticket.assignees.is_empty(),
            capabilities.assignment,
            "assignees",
        ),
        (
            !ticket.review_requests.is_empty(),
            capabilities.review_requests,
            "review_requests",
        ),
    ] {
        if present && !supported {
            return Err(TransferError::UnsupportedField {
                connection_id: destination_connection.into(),
                field,
            });
        }
    }
    if ticket
        .notes
        .iter()
        .any(|note| note.edited_at != note.created_at)
        && !destination.supports_note_edit()
    {
        return Err(TransferError::UnsupportedField {
            connection_id: destination_connection.into(),
            field: "edited notes",
        });
    }
    if ticket.notes.iter().any(|note| note.confidence.is_some())
        && !destination.supports_note_confidence()
    {
        return Err(TransferError::UnsupportedField {
            connection_id: destination_connection.into(),
            field: "note confidence",
        });
    }
    if ticket.notes.iter().any(|note| note.ai_feedback.is_some())
        && !destination.descriptor().capabilities.ai_feedback
    {
        return Err(TransferError::UnsupportedField {
            connection_id: destination_connection.into(),
            field: "AI feedback",
        });
    }
    if ticket.notes.iter().any(|note| {
        note.response_to.as_deref().is_some_and(|id| {
            !ticket
                .notes
                .iter()
                .any(|request| request.id == id && request.kind == NoteKind::FeedbackNeeded)
        })
    }) {
        return Err(TransferError::UnsupportedField {
            connection_id: destination_connection.into(),
            field: "orphaned feedback response",
        });
    }
    // A tracker may return comments newest-first. Copy request notes before their
    // linked replies so the destination can validate and remap each native id.
    let mut pending_notes = ticket.notes.clone();
    let mut ordered_notes = Vec::with_capacity(pending_notes.len());
    while !pending_notes.is_empty() {
        let next = pending_notes
            .iter()
            .position(|note| {
                note.response_to
                    .as_ref()
                    .is_none_or(|target| !pending_notes.iter().any(|pending| pending.id == *target))
            })
            .ok_or_else(|| TransferError::UnsupportedField {
                connection_id: destination_connection.into(),
                field: "cyclic feedback responses",
            })?;
        ordered_notes.push(pending_notes.remove(next));
    }
    let draft = ProviderDraft {
        title: options
            .title
            .as_deref()
            .map(str::trim)
            .filter(|title| !title.is_empty())
            .map_or(ticket.title, str::to_owned),
        category: ticket.category,
        priority: ticket.priority,
        status: Status::NotStarted,
        details: ticket.details,
        tags: ticket.tags,
        up_next: options.keep_up_next && ticket.up_next,
        blocked_by: vec![],
        transfer: Some(TransferProvenance {
            operation_id: operation_id.into(),
            source: source.clone(),
        }),
        // A copy or move keeps the original creator, as pasted notes keep their authors.
        created_by: ticket.created_by,
        // HS2-PDSHNN: the group travels only to a destination that has groups; elsewhere
        // it is dropped rather than failing the transfer. Only a group id travels: a
        // destination connection has no registry to name a legacy value (HS2-9KZSD4).
        group: ticket
            .group
            .filter(|value| capabilities.groups && hotsheet_model::is_group_id(value)),
        // HS2-A820C1: the milestone id and own due date travel only to a destination with
        // the capability; elsewhere they are dropped and named in the outcome.
        milestone: ticket.milestone.clone().filter(|_| capabilities.milestones),
        due_on: ticket.due_on.clone().filter(|_| capabilities.due_dates),
    };
    let dropped_fields: Vec<String> = [
        (
            "milestone",
            ticket.milestone.is_some() && !capabilities.milestones,
        ),
        ("due_on", ticket.due_on.is_some() && !capabilities.due_dates),
        ("blocked_by", !ticket.blocked_by.is_empty()),
    ]
    .into_iter()
    .filter(|(_, dropped)| *dropped)
    .map(|(field, _)| field.to_string())
    .collect();
    let created = destination.create(
        MutationContext {
            now: now.clone(),
            generated_id: transfer_ulid(operation_id, destination_connection),
        },
        draft,
    )?;
    let source_note_ids = ticket
        .notes
        .iter()
        .map(|note| note.id.clone())
        .collect::<Vec<_>>();
    let mut copied_note_ids = HashMap::<String, String>::new();
    for note in ordered_notes {
        let generated_id = transfer_ulid(operation_id, &format!("note:{}", note.id));
        let response_to = note.response_to.as_ref().map(|source_id| {
            copied_note_ids
                .get(source_id)
                .cloned()
                .unwrap_or_else(|| source_id.clone())
        });
        let mut ai_feedback = note.ai_feedback.clone();
        let mut copied_text = note.text.clone();
        if let Some(feedback) = &mut ai_feedback {
            for prefix in ["note:", "activity:"] {
                if let Some(source_id) = feedback.target.strip_prefix(prefix) {
                    if source_note_ids.iter().any(|id| id == source_id) {
                        let copied_id = transfer_ulid(operation_id, &format!("note:{source_id}"));
                        let old_target = feedback.target.clone();
                        feedback.target = format!("{prefix}{copied_id}");
                        copied_text = copied_text.replacen(
                            &format!("AI feedback for {old_target}:"),
                            &format!("AI feedback for {}:", feedback.target),
                            1,
                        );
                    }
                    break;
                }
            }
        }
        let copied = destination.add_note_with_metadata(
            &created.native_id,
            MutationContext {
                now: Timestamp::new(note.created_at.clone()),
                generated_id,
            },
            note.kind,
            NoteMetadataInput {
                kind_explicit: note.kind_explicit,
                summary: note.summary.clone(),
                confidence: note
                    .confidence
                    .and_then(|value| Confidence::new(u64::from(value)).ok()),
                actor: note.actor.clone(),
                ai_feedback,
                response_to,
                human_edited: note.human_edited,
            },
            copied_text.clone(),
        )?;
        let generated_id_text = generated_id.to_string();
        let destination_note_id = copied
            .notes
            .iter()
            .find(|candidate| {
                candidate.hotsheet_note_id.as_deref() == Some(generated_id_text.as_str())
            })
            .map(|candidate| candidate.id.clone())
            .ok_or_else(|| ProviderError::Conflict {
                ticket: created.native_id.clone(),
                message: format!("copied note {} could not be identified", note.id),
            })?;
        copied_note_ids.insert(note.id.clone(), destination_note_id.clone());
        if note.edited_at != note.created_at {
            destination.edit_note(
                &created.native_id,
                &destination_note_id,
                Timestamp::new(note.edited_at),
                copied_text,
            )?;
        }
    }
    for mut attachment in attachments {
        let bytes = source_provider.attachment_bytes(&source_native_id, &attachment.id)?;
        // Git can replay an existing ULID, but providers such as Jira expose
        // numeric attachment IDs. Keep the source lookup under its original ID.
        if destination_descriptor.provider.is_native_store()
            && Ulid::from_string(&attachment.id).is_err()
        {
            attachment.id = transfer_ulid(
                operation_id,
                &format!("attachment:{destination_connection}:{}", attachment.id),
            )
            .to_string();
        }
        destination.add_attachment(&created.native_id, attachment, bytes)?;
    }
    if !ticket.assignees.is_empty() || !ticket.review_requests.is_empty() {
        destination.assign(
            &created.native_id,
            now,
            Some(ticket.assignees),
            ticket.review_requests,
        )?;
    }
    Ok((
        TransferOutcome {
            operation_id: operation_id.into(),
            source,
            destination: TicketRef {
                connection_id: destination_connection.into(),
                native_id: created.native_id,
            },
            moved: false,
            dropped_fields,
        },
        source_native_id,
    ))
}

pub fn move_between(
    registry: &ProviderRegistry,
    source: TicketRef,
    destination_connection: &str,
    operation_id: &str,
    now: Timestamp,
) -> Result<TransferOutcome, TransferError> {
    if operation_id.trim().is_empty() {
        return Err(TransferError::EmptyOperationId);
    }
    // HS2-DAG8P8: decide how the source is retired before anything is copied. Closing
    // unconditionally failed for every Jira source (Jira cannot close) only after the
    // destination existed, so each attempt left a duplicate destination behind.
    let source_provider = registry.get(&source.connection_id)?;
    let removal = SourceRemoval::for_provider(source_provider.as_ref()).ok_or_else(|| {
        TransferError::SourceRemovalUnsupported {
            connection_id: source.connection_id.clone(),
        }
    })?;
    // One lock spans the copy and the source step, so a concurrent retry of the same
    // operation waits for the first attempt instead of interleaving with it.
    registry.with_transfer_operation(operation_id, || {
        source_provider.check_source_retirement(&source.native_id)?;
        let (mut outcome, source_native_id) = copy_locked(
            registry,
            source,
            destination_connection,
            operation_id,
            now.clone(),
            &CopyOptions::default(),
        )?;
        removal
            .apply(source_provider.as_ref(), &source_native_id, now)
            .map_err(|error| TransferError::SourceCloseFailed {
                destination: outcome.destination.qualified(),
                message: error.to_string(),
            })?;
        outcome.moved = true;
        Ok(outcome)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StoreMetadata;

    #[test]
    fn a_poisoned_registry_lock_still_registers_and_routes() {
        // HS2-B2RFSB: a panic while holding the registry lock must not turn every later
        // register/get/descriptors call into a spurious Conflict or UnknownConnection.
        let (_dir, git) = git_provider();
        let registry = ProviderRegistry::default();
        let providers = registry.providers.clone();
        let _ = std::thread::spawn(move || {
            let _guard = providers.lock().unwrap();
            panic!("poison the registry");
        })
        .join();
        assert!(registry.providers.is_poisoned());
        registry.register(Arc::new(git)).unwrap();
        assert!(registry.get("local").is_ok());
        assert_eq!(registry.descriptors().len(), 1);
    }

    fn git_provider() -> (tempfile::TempDir, GitProvider) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        (dir, GitProvider::new("local", store).with_default(true))
    }

    #[test]
    fn hs2_a9yr51_server_registry_holds_only_live_transfer_operations() {
        let server = ProviderRegistry::default();
        let retry = server.clone();
        let other_server = ProviderRegistry::default();
        server.with_transfer_operation("shared-operation", || {
            let same_operation = retry.transfer_lock("shared-operation");
            assert!(same_operation.try_lock().is_err());
            assert!(retry.transfer_lock("other-operation").try_lock().is_ok());
            assert!(
                other_server
                    .transfer_lock("shared-operation")
                    .try_lock()
                    .is_ok()
            );
        });
        retry.with_transfer_operation("next-operation", || {
            let locks = server.transfer_locks.lock().unwrap();
            assert_eq!(locks.len(), 1);
            assert!(locks["next-operation"].upgrade().is_some());
        });
    }

    /// HS2-SY15VS: a synced ticket whose attachment filename escapes the attachment
    /// directory cannot make the GitProvider read the outside file.
    #[test]
    fn hs2_sy15vs_git_provider_refuses_unsafe_synced_attachment_filename() {
        let (dir, provider) = git_provider();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let attachment_id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB0").unwrap();
        let outside = dir.path().join("outside.txt");
        std::fs::write(&outside, b"outside secret").unwrap();
        for name in [
            "../../outside.txt".to_string(),
            "01ARZ3NDEKTSV4RRFFQ69G5FB0/../../../outside.txt".to_string(),
            outside.display().to_string(),
            "..\\..\\outside.txt".to_string(),
        ] {
            let mut ticket = hotsheet_model::Ticket::new(
                id,
                hotsheet_model::derive_slug(&id, "HS"),
                "Synced",
                "bug",
                "2026-08-19T00:00:00Z",
                "2026-08-19T00:00:00Z",
            );
            ticket.attachments.push(hotsheet_model::Attachment {
                id: attachment_id,
                filename: name.clone(),
                created_at: Timestamp::new("2026-08-19T00:00:00Z"),
                batch_id: None,
                batch_label: None,
                actor: None,
                purpose: None,
                annotations: Vec::new(),
                crop: None,
            });
            let path = provider.store.ticket_path(&id);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, hotsheet_model::to_file_string(&ticket)).unwrap();
            let result = provider.attachment_bytes(&id.to_string(), &attachment_id.to_string());
            assert!(
                result.as_ref().is_err(),
                "{name:?} served {:?}",
                result.map(|bytes| bytes.len())
            );
            assert!(
                provider
                    .delete_attachment(
                        &id.to_string(),
                        &attachment_id.to_string(),
                        Timestamp::new("2026-08-20T00:00:00Z"),
                    )
                    .is_err(),
                "{name:?} delete"
            );
            assert_eq!(std::fs::read(&outside).unwrap(), b"outside secret");
        }
    }

    fn ctx(id: Ulid, at: &str) -> MutationContext {
        MutationContext {
            now: Timestamp::new(at),
            generated_id: id,
        }
    }

    fn draft(title: &str, blocked_by: Vec<String>) -> ProviderDraft {
        ProviderDraft {
            group: None,
            title: title.into(),
            category: "task".into(),
            priority: Priority::Default,
            status: Status::NotStarted,
            details: String::new(),
            tags: vec![],
            up_next: false,
            blocked_by,
            transfer: None,
            created_by: None,
            due_on: None,
            milestone: None,
        }
    }

    /// HS2-HEKMKH: an injected resolver answers every git-provider ULID/slug lookup —
    /// single-ticket reads and writes and `blocked_by` on create and update — so a
    /// server-built provider never walks the store.
    #[test]
    fn an_injected_resolver_answers_every_git_provider_lookup() {
        let (_dir, walking) = git_provider();
        let store = walking.store().clone();
        let blocker = walking
            .create(
                ctx(Ulid::new(), "2026-10-16T00:00:00Z"),
                draft("blocker", vec![]),
            )
            .unwrap();
        let blocker_id = Ulid::from_string(&blocker.id).unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let resolver = {
            let store = store.clone();
            let calls = calls.clone();
            ops::TicketResolver::new(move |needle| {
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // An alias only the injected resolver knows proves the lookup used it.
                if needle == "ALIAS" {
                    return Ok(Some(store.read_ticket(&blocker_id)?));
                }
                ops::resolve(&store, needle)
            })
        };
        let provider = GitProvider::new("local", store.clone()).with_resolver(resolver);

        assert!(matches!(
            walking.get("ALIAS"),
            Err(ProviderError::NotFound { .. })
        ));
        assert_eq!(provider.get("ALIAS").unwrap().id, blocker.id);
        let blocked = provider
            .create(
                ctx(Ulid::new(), "2026-10-16T00:01:00Z"),
                draft("blocked", vec!["ALIAS".into(), blocker.slug.clone()]),
            )
            .unwrap();
        // Both references name the same ticket: resolved through the injected lookup and
        // deduplicated.
        assert_eq!(blocked.blocked_by, vec![blocker.id.clone()]);
        let cleared = provider
            .update(
                "ALIAS",
                Timestamp::new("2026-10-16T00:02:00Z"),
                ProviderPatch {
                    title: Some("renamed via alias".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(cleared.title, "renamed via alias");
        let reblocked = provider
            .update(
                &blocked.slug,
                Timestamp::new("2026-10-16T00:03:00Z"),
                ProviderPatch {
                    blocked_by: Some(vec![]),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(reblocked.blocked_by.is_empty());
        assert!(calls.load(std::sync::atomic::Ordering::SeqCst) >= 5);

        // A self-reference resolved through the alias is still refused.
        let self_block = provider.update(
            &blocker.slug,
            Timestamp::new("2026-10-16T00:04:00Z"),
            ProviderPatch {
                blocked_by: Some(vec!["ALIAS".into()]),
                ..Default::default()
            },
        );
        assert!(self_block.is_err());
        // An unknown reference is an error, not a silently dropped blocker.
        assert!(
            provider
                .create(
                    ctx(Ulid::new(), "2026-10-16T00:05:00Z"),
                    draft("dangling", vec!["HS-NOSUCH".into()]),
                )
                .is_err()
        );
    }

    #[test]
    fn project_ticket_refs_round_trip_colon_bearing_native_ids() {
        let reference = ProjectTicketRef {
            project_id: "kerf-a1b2".into(),
            connection_id: "jira-eng".into(),
            native_id: "ENG:42".into(),
        };
        assert_eq!(reference.qualified(), "@kerf-a1b2/jira-eng:ENG:42");
        assert_eq!(
            ProjectTicketRef::from_qualified(&reference.qualified()),
            Some(reference)
        );
        assert!(ProjectTicketRef::from_qualified("01ARZ3NDEKTSV4RRFFQ69G5FC0").is_none());
    }

    /// Seven provider tickets in creation order, for keyset helper tests.
    fn created_rows() -> Vec<ApiTicket> {
        let (_dir, provider) = git_provider();
        for index in 1..=7 {
            provider
                .create(
                    ctx(Ulid::new(), &format!("2026-08-26T00:0{index}:00Z")),
                    ProviderDraft {
                        group: None,
                        title: format!("ticket {index}"),
                        category: "task".into(),
                        priority: Priority::Default,
                        status: Status::NotStarted,
                        details: String::new(),
                        tags: vec![],
                        up_next: false,
                        blocked_by: vec![],
                        transfer: None,
                        created_by: None,
                        due_on: None,
                        milestone: None,
                    },
                )
                .unwrap();
        }
        provider
            .query(&TicketQuery {
                sort: crate::SortKey::Created,
                ..Default::default()
            })
            .unwrap()
    }

    fn titles(page: &ProviderKeysetPage) -> Vec<String> {
        page.items
            .iter()
            .map(|item| item.ticket.title.clone())
            .collect()
    }

    /// HS2-F3WJ5Z: provider and plugin rows carry `created_by`, so the host evaluates
    /// `created-by:` over them like stored tickets; a row with no creator never matches.
    /// HS2-QZQQAD: provider and plugin rows carry their priority, so the host evaluates
    /// `priority:` over them like stored tickets, alone and inside Boolean expressions.
    #[test]
    fn hs2_qzqqad_provider_rows_match_priority_expressions() {
        let mut rows = created_rows();
        rows[1].priority = Priority::Highest;
        rows[2].priority = Priority::Low;
        let now = time::OffsetDateTime::now_utc();
        let page = |text: &str| {
            let query = TicketQuery {
                sort: crate::SortKey::Created,
                expression: Some((
                    text.to_owned(),
                    crate::saved_views::search_expression(text, now).unwrap(),
                )),
                ..Default::default()
            };
            titles(&keyset_page_from_rows(rows.clone(), &query, None, 10))
        };
        assert_eq!(page("priority:URGENT"), ["ticket 2"]);
        assert_eq!(
            page("priority:highest OR priority:low"),
            ["ticket 2", "ticket 3"]
        );
        assert_eq!(page("priority:default").len(), 5);
        assert_eq!(page("NOT priority:default"), ["ticket 2", "ticket 3"]);
    }

    #[test]
    fn hs2_f3wj5z_provider_rows_match_created_by_expressions() {
        let mut rows = created_rows();
        rows[1].created_by = Some(hotsheet_model::NoteActor::new(
            hotsheet_model::AttachmentActorRole::Human,
            Some("ux-review".into()),
        ));
        rows[2].created_by = Some(hotsheet_model::NoteActor::new(
            hotsheet_model::AttachmentActorRole::Ai,
            Some("claude-split".into()),
        ));
        let now = time::OffsetDateTime::now_utc();
        let page = |text: &str| {
            let query = TicketQuery {
                sort: crate::SortKey::Created,
                expression: Some((
                    text.to_owned(),
                    crate::saved_views::search_expression(text, now).unwrap(),
                )),
                ..Default::default()
            };
            titles(&keyset_page_from_rows(rows.clone(), &query, None, 10))
        };
        assert_eq!(page("created-by:UX-REVIEW"), ["ticket 2"]);
        assert_eq!(
            page("created-by:ai OR created-by:human"),
            ["ticket 2", "ticket 3"]
        );
        assert_eq!(page("NOT created-by:ai").len(), 6);
    }

    /// HS2-85XD8S: the provider-page fallback applies `completed_*`/`verified_*` bounds
    /// with the file scan's rule: inclusive bounds, and a missing stamp never matches a
    /// bounded range.
    #[test]
    fn hs2_85xd8s_provider_fallback_applies_completed_and_verified_bounds() {
        let mut rows = created_rows();
        rows[0].completed_at = Some("2026-12-01T10:00:00Z".into());
        rows[0].verified_at = Some("2026-12-02T10:00:00Z".into());
        rows[1].completed_at = Some("2026-12-03T10:00:00Z".into());
        rows[2].completed_at = Some("2026-12-05T10:00:00Z".into());
        rows[2].verified_at = Some("2026-12-06T10:00:00Z".into());
        let titles = |query: TicketQuery| {
            let mut titles = filter_provider_ticket_page(rows.clone(), &query)
                .into_iter()
                .map(|ticket| ticket.title)
                .collect::<Vec<_>>();
            titles.sort();
            titles
        };
        let at = |value: &str| Some(value.to_owned());
        assert_eq!(
            titles(TicketQuery {
                completed_after: at("2026-12-03T10:00:00Z"),
                ..Default::default()
            }),
            ["ticket 2", "ticket 3"]
        );
        assert_eq!(
            titles(TicketQuery {
                completed_before: at("2026-12-04T00:00:00Z"),
                ..Default::default()
            }),
            ["ticket 1", "ticket 2"]
        );
        assert_eq!(
            titles(TicketQuery {
                verified_after: at("2026-12-03T00:00:00Z"),
                ..Default::default()
            }),
            ["ticket 3"]
        );
        assert_eq!(
            titles(TicketQuery {
                verified_before: at("2026-12-02T10:00:00Z"),
                ..Default::default()
            }),
            ["ticket 1"]
        );
        assert_eq!(titles(TicketQuery::default()).len(), 7);
    }

    #[test]
    fn hs2_18qfj5_provider_filter_keeps_only_recorded_ai_creators() {
        let mut rows = created_rows();
        rows[1].created_by = Some(hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: None,
            on_behalf_of: None,
        });
        let matches = filter_provider_ticket_page(
            rows.clone(),
            &TicketQuery {
                ai_created: Some(true),
                ..Default::default()
            },
        );
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].title, rows[1].title);
        assert_eq!(
            filter_provider_ticket_page(
                rows,
                &TicketQuery {
                    ai_created: Some(false),
                    ..Default::default()
                }
            )
            .len(),
            6
        );
    }

    /// HS2-VGPV7R: provider pages apply the same `is:` states as the index, all at once.
    #[test]
    fn hs2_vgpv7r_provider_filter_applies_every_lifecycle_state() {
        use crate::TicketLifecycle as L;
        let mut rows = created_rows();
        rows[0].status = Status::Started;
        rows[0].up_next = true;
        rows[1].status = Status::Started;
        rows[1].blocked_reason = Some("waits on a release".into());
        rows[2].status = Status::Backlog;
        rows[2].close_reason = Some(hotsheet_model::CloseReason::NotPlanned);
        rows[3].status = Status::Completed;
        let titles = |states: Vec<L>| {
            filter_provider_ticket_page(
                rows.clone(),
                &TicketQuery {
                    lifecycles: states,
                    ..Default::default()
                },
            )
            .into_iter()
            .map(|ticket| ticket.title)
            .collect::<Vec<_>>()
        };
        assert_eq!(titles(vec![L::Started, L::UpNext]), [rows[0].title.clone()]);
        assert_eq!(titles(vec![L::Blocked]), [rows[1].title.clone()]);
        let mut closed = titles(vec![L::Closed]);
        closed.sort();
        let mut expected = vec![rows[2].title.clone(), rows[3].title.clone()];
        expected.sort();
        assert_eq!(closed, expected);
        assert!(titles(vec![L::Started, L::Completed]).is_empty());
        assert_eq!(titles(vec![]).len(), rows.len());
        // HS2-M9F08J: `active` reads the lease at the query's evaluation time.
        rows[0].claimed_by = Some("fixture-worker".into());
        rows[0].claim_lease_expires_at = Some("2026-12-03T12:00:01Z".into());
        rows[1].claimed_by = Some("fixture-worker".into());
        rows[1].claim_lease_expires_at = Some("2026-12-03T11:59:59Z".into());
        let at = |raw: &str| {
            filter_provider_ticket_page(
                rows.clone(),
                &TicketQuery {
                    lifecycles: vec![L::Active],
                    lifecycle_now: Timestamp::new(raw).instant(),
                    ..Default::default()
                },
            )
            .into_iter()
            .map(|ticket| ticket.title)
            .collect::<Vec<_>>()
        };
        assert_eq!(at("2026-12-03T12:00:00Z"), [rows[0].title.clone()]);
        assert!(at("2026-12-03T12:00:01Z").is_empty());
    }

    /// Serve `rows` as native pages of two, with `page:N` cursors, counting fetches.
    fn native_pages(
        rows: &[ApiTicket],
        fetches: &std::cell::Cell<usize>,
        cursor: Option<&str>,
    ) -> Result<(Vec<ApiTicket>, Option<String>), ProviderError> {
        fetches.set(fetches.get() + 1);
        let page = cursor.map_or(0, |cursor| {
            cursor["page:".len()..].parse::<usize>().unwrap()
        });
        let start = (page * 2).min(rows.len());
        let end = (start + 2).min(rows.len());
        Ok((
            rows[start..end].to_vec(),
            (end < rows.len()).then(|| format!("page:{}", page + 1)),
        ))
    }

    #[test]
    fn full_scan_keyset_pages_resume_strictly_after_a_value() {
        let rows = created_rows();
        let query = TicketQuery {
            sort: crate::SortKey::Created,
            ..Default::default()
        };
        let first = keyset_page_from_rows(rows.clone(), &query, None, 3);
        assert_eq!(titles(&first), ["ticket 1", "ticket 2", "ticket 3"]);
        assert!(!first.exhausted);
        let last = MergeKey::from_ticket(&first.items[2].ticket);
        // The boundary row is gone and an earlier row was deleted: the rest still follows.
        let shifted = rows
            .iter()
            .filter(|row| row.title != "ticket 3" && row.title != "ticket 1")
            .cloned()
            .collect::<Vec<_>>();
        let rest = keyset_page_from_rows(shifted, &query, Some(&last), 10);
        assert_eq!(
            titles(&rest),
            ["ticket 4", "ticket 5", "ticket 6", "ticket 7"]
        );
        assert!(rest.exhausted);
        let exact = keyset_page_from_rows(rows, &query, Some(&last), 4);
        assert!(
            exact.exhausted,
            "exactly `limit` remaining rows exhausts the source"
        );
    }

    #[test]
    fn hs2_6g4m4d_provider_fallback_resumes_in_timestamp_order() {
        let mut rows = created_rows();
        for (index, (row, timestamp)) in rows
            .iter_mut()
            .zip([
                "2026-08-19T12:35:53.788058-0800",
                "2026-08-19T20:35:53.7880581Z",
                "2026-08-19T20:35:53.788058Z",
                "2026-08-19T20:35:53.788Z",
                "z-legacy",
                "a-legacy",
                "1969-12-31T23:59:59.999999999Z",
            ])
            .enumerate()
        {
            row.native_id = index.to_string();
            row.qualified_id = format!("local:{index}");
            row.created_at = timestamp.into();
            row.updated_at = timestamp.into();
        }

        for (sort, descending, expected) in [
            (crate::SortKey::Created, false, [5, 4, 6, 3, 0, 2, 1]),
            (crate::SortKey::Updated, true, [1, 2, 0, 3, 6, 4, 5]),
            (crate::SortKey::Priority, false, [1, 0, 2, 3, 6, 4, 5]),
        ] {
            let query = TicketQuery {
                sort,
                descending,
                ..Default::default()
            };
            let direct = filter_provider_ticket_page(rows.clone(), &query);
            assert_eq!(
                direct
                    .iter()
                    .map(|row| row.native_id.as_str())
                    .collect::<Vec<_>>(),
                expected.map(|index| index.to_string())
            );
            let mut after = None;
            for (position, expected) in expected.iter().enumerate() {
                let page = keyset_page_from_rows(rows.clone(), &query, after.as_ref(), 1);
                assert_eq!(page.items.len(), 1);
                let ticket = &page.items[0].ticket;
                assert_eq!(ticket.native_id, expected.to_string());
                assert_eq!(page.exhausted, position + 1 == rows.len());
                after = Some(MergeKey::from_ticket(ticket));
            }
        }
    }

    #[test]
    fn native_review_filter_reaches_matching_ticket_after_first_provider_page() {
        let mut rows = created_rows();
        rows.last_mut().unwrap().details = "FEEDBACK NEEDED: decide".into();
        let query = TicketQuery {
            needs_review: Some(true),
            sort: crate::SortKey::Created,
            ..Default::default()
        };
        let fetches = std::cell::Cell::new(0);
        let page = keyset_page_from_native_pages(&query, None, None, 1, |cursor| {
            native_pages(&rows, &fetches, cursor)
        })
        .unwrap();
        assert_eq!(titles(&page), ["ticket 7"]);
        assert!(fetches.get() > 1);
    }

    #[test]
    fn native_keyset_pages_use_a_valid_hint_and_restart_from_a_stale_one() {
        let rows = created_rows();
        let query = TicketQuery {
            sort: crate::SortKey::Created,
            ..Default::default()
        };
        let fetches = std::cell::Cell::new(0);
        let first = keyset_page_from_native_pages(&query, None, None, 3, |cursor| {
            native_pages(&rows, &fetches, cursor)
        })
        .unwrap();
        assert_eq!(titles(&first), ["ticket 1", "ticket 2", "ticket 3"]);
        assert!(!first.exhausted);
        assert_eq!(first.items[2].resume.as_deref(), Some("page:1"));
        let last = MergeKey::from_ticket(&first.items[2].ticket);

        // A valid hint skips earlier pages entirely.
        fetches.set(0);
        let resumed =
            keyset_page_from_native_pages(&query, Some(&last), Some("page:1"), 10, |cursor| {
                native_pages(&rows, &fetches, cursor)
            })
            .unwrap();
        assert_eq!(
            titles(&resumed),
            ["ticket 4", "ticket 5", "ticket 6", "ticket 7"]
        );
        assert!(resumed.exhausted);
        assert_eq!(fetches.get(), 3, "pages 1..=3, never page 0");

        // Two earlier deletions move the successor before the hinted page: restart.
        let shifted = rows[2..].to_vec();
        fetches.set(0);
        let restarted =
            keyset_page_from_native_pages(&query, Some(&last), Some("page:1"), 10, |cursor| {
                native_pages(&shifted, &fetches, cursor)
            })
            .unwrap();
        assert_eq!(
            titles(&restarted),
            ["ticket 4", "ticket 5", "ticket 6", "ticket 7"]
        );
        assert_eq!(fetches.get(), 4, "stale page, then pages 0..=2");

        // A hinted page that no longer exists also restarts instead of ending the source.
        let short = rows[..4].to_vec();
        let vanished =
            keyset_page_from_native_pages(&query, Some(&last), Some("page:5"), 10, |cursor| {
                native_pages(&short, &fetches, cursor)
            })
            .unwrap();
        assert_eq!(titles(&vanished), ["ticket 4"]);
        assert!(vanished.exhausted);

        // A provider whose cursor does not advance is an error, not an endless loop.
        let repeating = keyset_page_from_native_pages(&query, None, None, 10, |_| {
            Ok((vec![], Some("page:0".into())))
        });
        assert!(matches!(repeating, Err(ProviderError::Conflict { .. })));
        let stuck = keyset_page_from_native_pages(&query, None, Some("page:0"), 10, |_| {
            Ok((rows[..1].to_vec(), Some("page:0".into())))
        });
        assert!(matches!(stuck, Err(ProviderError::Conflict { .. })));
    }

    #[test]
    fn only_expected_token_conflicts_are_changed_since_read() {
        // HS2-9S8CV1: clients retry these and refuse every other conflict.
        let conflict = |message: &str| ProviderError::Conflict {
            ticket: "HS2-1".into(),
            message: message.into(),
        };
        assert!(conflict(TICKET_CHANGED_SINCE_READ).is_changed_since_read());
        assert!(conflict(ISSUE_CHANGED_SINCE_READ).is_changed_since_read());
        assert!(!conflict("attachment changed during crop upload").is_changed_since_read());
        assert!(!conflict("response_to must name a feedback note").is_changed_since_read());
        let not_found = ProviderError::NotFound {
            connection_id: "git".into(),
            native_id: TICKET_CHANGED_SINCE_READ.into(),
        };
        assert!(!not_found.is_changed_since_read());
    }

    #[test]
    fn default_provider_pages_and_summaries_preserve_the_legacy_contract() {
        let (_dir, provider) = git_provider();
        for (index, status, up_next) in [
            (1, Status::NotStarted, true),
            (2, Status::Started, false),
            (3, Status::Backlog, false),
        ] {
            provider
                .create(
                    ctx(Ulid::new(), &format!("2026-08-26T00:0{index}:00Z")),
                    ProviderDraft {
                        group: None,
                        title: format!("ticket {index}"),
                        category: "task".into(),
                        priority: Priority::Default,
                        status,
                        details: String::new(),
                        tags: vec![],
                        up_next,
                        blocked_by: vec![],
                        transfer: None,
                        created_by: None,
                        due_on: None,
                        milestone: None,
                    },
                )
                .unwrap();
        }
        let first = provider
            .query_page(&TicketQuery::default(), None, 2)
            .unwrap();
        assert_eq!(first.items.len(), 2);
        assert_eq!(first.next_cursor.as_deref(), Some("2"));
        let second = provider
            .query_page(&TicketQuery::default(), first.next_cursor.as_deref(), 2)
            .unwrap();
        assert_eq!(second.items.len(), 1);
        assert!(second.next_cursor.is_none());
        let summary = provider.summary("2026-08-27T00:00:00Z", &[]).unwrap();
        assert_eq!(
            (
                summary.total,
                summary.queued,
                summary.backlog,
                summary.open,
                summary.started,
                summary.verified,
                summary.up_next
            ),
            (3, 2, 1, 2, 1, 0, 1)
        );
    }

    #[test]
    fn provider_categorical_pages_keep_recent_first_ties() {
        let (_dir, provider) = git_provider();
        for (title, at) in [
            ("same title", "2026-08-26T00:00:00Z"),
            ("Same Title", "2026-08-27T00:00:00Z"),
        ] {
            provider
                .create(
                    ctx(Ulid::new(), at),
                    ProviderDraft {
                        group: None,
                        title: title.into(),
                        category: "task".into(),
                        priority: Priority::High,
                        status: Status::Started,
                        details: String::new(),
                        tags: vec![],
                        up_next: false,
                        blocked_by: vec![],
                        transfer: None,
                        created_by: None,
                        due_on: None,
                        milestone: None,
                    },
                )
                .unwrap();
        }
        let mut query = TicketQuery {
            sort: crate::SortKey::Title,
            ..TicketQuery::default()
        };
        let rows =
            filter_provider_ticket_page(provider.query(&TicketQuery::default()).unwrap(), &query);
        assert_eq!(rows[0].updated_at, "2026-08-27T00:00:00Z");
        query.sort = crate::SortKey::Priority;
        query.descending = true;
        let rows =
            filter_provider_ticket_page(provider.query(&TicketQuery::default()).unwrap(), &query);
        assert_eq!(rows[0].updated_at, "2026-08-27T00:00:00Z");
    }

    /// HS2-FF9ZMS: prose that mentions the marker mid-line opens no request in the model, the
    /// provider wire projection, or the provider page's `needs_review`; a line-start marker does.
    #[test]
    fn hs2_ff9zms_provider_projection_ignores_a_mid_line_details_mention() {
        let (_dir, provider) = git_provider();
        for (id, details, expected) in [
            (
                "01ARZ3NDEKTSV4RRFFQ69G5FB1",
                "Shows FEEDBACK NEEDED and the needs-review flag when a note asks.",
                false,
            ),
            (
                "01ARZ3NDEKTSV4RRFFQ69G5FB2",
                "The derived `FEEDBACK NEEDED` state.",
                false,
            ),
            (
                "01ARZ3NDEKTSV4RRFFQ69G5FB3",
                "Context.\n\nFEEDBACK NEEDED: which?",
                true,
            ),
        ] {
            let id = Ulid::from_string(id).unwrap();
            provider
                .create(
                    ctx(id, "2026-08-26T00:00:00Z"),
                    ProviderDraft {
                        group: None,
                        title: "details mention".into(),
                        category: "task".into(),
                        priority: Priority::Default,
                        status: Status::NotStarted,
                        details: details.into(),
                        tags: vec![],
                        up_next: false,
                        blocked_by: vec![],
                        transfer: None,
                        created_by: None,
                        due_on: None,
                        milestone: None,
                    },
                )
                .unwrap();
            let api = provider.get(&id.to_string()).unwrap();
            assert_eq!(
                provider.store.read_ticket(&id).unwrap().feedback_needed(),
                expected,
                "{details:?}: model"
            );
            assert_eq!(
                crate::wire::api_feedback_needed(&api.notes, &api.details),
                expected,
                "{details:?}: wire"
            );
            let filtered = filter_provider_ticket_page(vec![api], &TicketQuery::default());
            assert_eq!(
                filtered[0].needs_review, expected,
                "{details:?}: needs_review"
            );
        }
    }

    /// HS2-NVD36W: the Markdown model, the provider-neutral wire projection used by GitHub,
    /// GitLab and Jira adapters, and the provider page filter agree at every step of a
    /// details-marker plus typed request exchange.
    #[test]
    fn hs2_nvd36w_provider_projection_matches_model_through_a_typed_exchange() {
        let (_dir, provider) = git_provider();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        provider
            .create(
                ctx(id, "2026-08-26T00:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "details pointer".into(),
                    category: "task".into(),
                    priority: Priority::High,
                    status: Status::Started,
                    details: "FEEDBACK NEEDED is on this ticket.".into(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let native = id.to_string();
        let check = |label: &str, expected: bool| {
            let model = provider.store.read_ticket(&id).unwrap().feedback_needed();
            let api = provider.get(&native).unwrap();
            let wire = crate::wire::api_feedback_needed(&api.notes, &api.details);
            let filtered = filter_provider_ticket_page(vec![api], &TicketQuery::default());
            assert_eq!(model, expected, "{label}: model");
            assert_eq!(wire, expected, "{label}: wire projection");
            assert_eq!(filtered[0].needs_review, expected, "{label}: needs_review");
        };
        check("details only", true);
        let note =
            |note_id: &str, at: &str, kind, explicit, response_to: Option<&str>, text: &str| {
                provider
                    .add_note_with_metadata(
                        &native,
                        ctx(Ulid::from_string(note_id).unwrap(), at),
                        kind,
                        NoteMetadataInput {
                            kind_explicit: explicit,
                            response_to: response_to.map(str::to_string),
                            ..Default::default()
                        },
                        text.into(),
                    )
                    .unwrap();
            };
        let first = "01ARZ3NDEKTSV4RRFFQ69G5FA1";
        note(
            first,
            "2026-08-26T00:01:00Z",
            NoteKind::FeedbackNeeded,
            true,
            None,
            "Pick one",
        );
        check("typed request open", true);
        note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA2",
            "2026-08-26T00:02:00Z",
            NoteKind::Regular,
            true,
            Some(first),
            "Option A",
        );
        check("typed request answered", false);
        let second = "01ARZ3NDEKTSV4RRFFQ69G5FA3";
        note(
            second,
            "2026-08-26T00:03:00Z",
            NoteKind::FeedbackNeeded,
            true,
            None,
            "And?",
        );
        check("second request open", true);
        note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA4",
            "2026-08-26T00:04:00Z",
            NoteKind::Regular,
            true,
            Some(second),
            "No response needed",
        );
        check("second request dismissed", false);
        note(
            "01ARZ3NDEKTSV4RRFFQ69G5FA5",
            "2026-08-26T00:05:00Z",
            NoteKind::Regular,
            true,
            None,
            "FEEDBACK NEEDED pointer kept explicitly regular",
        );
        check(
            "explicit regular marker never opens one (HS2-C1CFSH)",
            false,
        );
    }

    #[test]
    fn git_provider_conforms_to_create_get_query_update_note_close() {
        let (_dir, provider) = git_provider();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let created = provider
            .create(
                ctx(id, "2026-08-26T00:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "provider ticket".into(),
                    category: "task".into(),
                    priority: Priority::High,
                    status: Status::NotStarted,
                    details: "details".into(),
                    tags: vec!["provider".into()],
                    up_next: true,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        assert_eq!(created.connection_id, "local");
        assert_eq!(created.qualified_id, format!("local:{id}"));
        assert_eq!(
            provider.get(&id.to_string()).unwrap().title,
            "provider ticket"
        );
        assert_eq!(provider.query(&TicketQuery::default()).unwrap().len(), 1);

        provider
            .update(
                &id.to_string(),
                Timestamp::new("2026-08-26T00:01:00Z"),
                ProviderPatch {
                    status: Some(Status::Started),
                    ..Default::default()
                },
            )
            .unwrap();
        provider
            .add_note(
                &id.to_string(),
                ctx(Ulid::new(), "2026-08-26T00:02:00Z"),
                NoteKind::Regular,
                "worked".into(),
            )
            .unwrap();
        let closed = provider
            .close(
                &id.to_string(),
                Timestamp::new("2026-08-26T00:03:00Z"),
                CloseReason::Completed,
                None,
            )
            .unwrap();
        assert_eq!(closed.close_reason, Some(CloseReason::Completed));
        assert_eq!(closed.notes.len(), 4);
        assert_eq!(
            closed.notes[0].text,
            "Status changed from Not Started to Started"
        );
        assert_eq!(
            closed.notes[1].text,
            "Started phase changed from Unspecified to Analyzing"
        );
        assert_eq!(closed.notes[2].text, "worked");
        assert_eq!(
            closed.notes[3].text,
            "Status changed from Started to Completed"
        );

        let claim_id = Ulid::new();
        provider
            .create(
                ctx(claim_id, "2026-08-26T00:04:00Z"),
                ProviderDraft {
                    group: None,
                    title: "claimable".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: true,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let claimed = provider
            .claim_next(
                Timestamp::new("2026-08-26T00:05:00Z"),
                Timestamp::new("2026-08-26T00:35:00Z"),
                "worker-a",
                None,
            )
            .unwrap()
            .unwrap();
        assert_eq!(claimed.native_id, claim_id.to_string());
        provider
            .renew(
                &claimed.native_id,
                Timestamp::new("2026-08-26T00:06:00Z"),
                Timestamp::new("2026-08-26T00:36:00Z"),
                "worker-a",
            )
            .unwrap();
        assert!(
            provider
                .release(
                    &claimed.native_id,
                    Timestamp::new("2026-08-26T00:07:00Z"),
                    "worker-a",
                    false,
                )
                .unwrap()
                .claimed_by
                .is_none()
        );
    }

    /// HS2-51ADSG: the git provider deletes attachments through the provider surface, and
    /// a provider that does not override `delete_attachment` refuses by capability name.
    #[test]
    fn git_provider_deletes_attachments_and_the_default_refuses_by_capability() {
        let (_dir, provider) = git_provider();
        assert!(provider.descriptor().capabilities.attachment_delete);
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        provider
            .create(
                ctx(id, "2026-08-26T00:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "with evidence".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let attachment = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FB1").unwrap();
        let attached = provider
            .add_attachment(
                &id.to_string(),
                ApiAttachment {
                    id: attachment.to_string(),
                    filename: "proof.txt".into(),
                    created_at: "2026-08-26T00:01:00Z".into(),
                    batch_id: None,
                    batch_label: None,
                    actor: None,
                    purpose: None,
                    annotations: vec![],
                    crop: None,
                    revision: None,
                },
                b"proof".to_vec(),
            )
            .unwrap();
        assert_eq!(attached.attachments.len(), 1);
        let now = || Timestamp::new("2026-08-26T00:02:00Z");
        let deleted = provider
            .delete_attachment(&id.to_string(), &attachment.to_string(), now())
            .unwrap();
        assert!(deleted.attachments.is_empty());
        assert!(matches!(
            provider.delete_attachment(&id.to_string(), &attachment.to_string(), now()),
            Err(ProviderError::NotFound { .. })
        ));
        assert!(matches!(
            provider.delete_attachment(&id.to_string(), "10001", now()),
            Err(ProviderError::InvalidNativeId { .. })
        ));
    }

    /// HS2-GWT24J: the Git provider adds and removes review requests through one write.
    #[test]
    fn hs2_gwt24j_git_provider_removes_review_requests() {
        let (_dir, provider) = git_provider();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        crate::ops::create(
            &provider.store,
            id,
            "HS",
            Timestamp::new("2026-08-26T00:00:00Z"),
            crate::ops::NewTicket::default(),
        )
        .unwrap();
        let request = |who: &str| ReviewRequest {
            who: who.into(),
            kind: hotsheet_model::ReviewKind::Review,
            by: Ulid::new(),
            at: Timestamp::new("2026-08-26T00:00:01Z"),
            requested_by: None,
        };
        let native = id.to_string();
        let added = provider
            .assign(
                &native,
                Timestamp::new("2026-08-26T00:00:01Z"),
                None,
                vec![request("dana@example.com"), request("sam@example.com")],
            )
            .unwrap();
        assert_eq!(added.review_requests.len(), 2);
        let removed = provider
            .assign_changes(
                &native,
                Timestamp::new("2026-08-26T00:00:02Z"),
                None,
                Vec::new(),
                vec!["dana@example.com".into()],
            )
            .unwrap();
        assert_eq!(
            removed
                .review_requests
                .iter()
                .map(|r| r.who.as_str())
                .collect::<Vec<_>>(),
            ["sam@example.com"]
        );
        let on_disk = provider.store.read_ticket(&id).unwrap();
        assert_eq!(on_disk.review_requests.len(), 1);
    }

    #[test]
    fn git_provider_preserves_initial_backlog_status() {
        let (_dir, provider) = git_provider();
        let id = Ulid::from_string("01ARZ3NDEKTSV4RRFFQ69G5FAV").unwrap();
        let created = provider
            .create(
                ctx(id, "2026-08-26T00:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "deferred provider ticket".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::Backlog,
                    details: String::new(),
                    tags: vec![],
                    up_next: true,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        assert_eq!(created.status, Status::Backlog);
        assert!(!created.up_next);
        assert_eq!(
            provider.get(&id.to_string()).unwrap().status,
            Status::Backlog
        );
    }

    /// HS2-28BZE5: the host refuses a close reason or duplicate target only where the
    /// provider reports `close_reasons: false`; a provider with close reasons takes them all.
    #[test]
    fn hs2_28bze5_close_capability_check_follows_the_declared_capability() {
        struct Plain(bool);
        impl Plain {
            fn descriptor(&self) -> ProviderDescriptor {
                let mut capabilities = ProviderCapabilities::git();
                capabilities.close_reasons = self.0;
                ProviderDescriptor {
                    ticket_prefix: None,
                    color: None,
                    unverified_recovery: false,
                    identity_review_required: false,
                    identity_mismatch: false,
                    store_unavailable: false,
                    connection_id: "plain".into(),
                    provider: "fake".into(),
                    display_name: "Plain".into(),
                    locator: "test".into(),
                    default: false,
                    capabilities,
                }
            }
        }
        let check = |supports: bool, reason: CloseReason, duplicate: Option<&str>| {
            let descriptor = Plain(supports).descriptor();
            close_capability(&descriptor, reason, duplicate)
        };
        for reason in [
            CloseReason::NotPlanned,
            CloseReason::WorksAsDesigned,
            CloseReason::Obsolete,
            CloseReason::Duplicate,
        ] {
            assert!(matches!(
                check(false, reason, None),
                Err(ProviderError::Unsupported {
                    capability: "close_reasons",
                    ..
                })
            ));
            assert!(check(true, reason, None).is_ok());
        }
        assert!(check(false, CloseReason::Completed, None).is_ok());
        assert!(check(false, CloseReason::Completed, Some("git:A")).is_err());
        assert!(check(true, CloseReason::Duplicate, Some("git:A")).is_ok());
    }

    #[test]
    fn registry_aggregates_success_and_partial_provider_failure() {
        struct Failing;
        impl TicketProvider for Failing {
            fn descriptor(&self) -> ProviderDescriptor {
                ProviderDescriptor {
                    ticket_prefix: None,
                    color: None,
                    unverified_recovery: false,
                    identity_review_required: false,
                    identity_mismatch: false,
                    store_unavailable: false,
                    connection_id: "down".into(),
                    provider: "fake".into(),
                    display_name: "Down".into(),
                    locator: "test".into(),
                    default: false,
                    capabilities: ProviderCapabilities::git(),
                }
            }
            fn query(&self, _: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError> {
                Err(ProviderError::Authentication {
                    connection_id: "down".into(),
                    message: "denied".into(),
                })
            }
            fn find_transfer(&self, _: &str) -> Result<Option<ApiTicket>, ProviderError> {
                unreachable!()
            }
            fn get(&self, _: &str) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn create(
                &self,
                _: MutationContext,
                _: ProviderDraft,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn update(
                &self,
                _: &str,
                _: Timestamp,
                _: ProviderPatch,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn add_note(
                &self,
                _: &str,
                _: MutationContext,
                _: NoteKind,
                _: String,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn close(
                &self,
                _: &str,
                _: Timestamp,
                _: CloseReason,
                _: Option<String>,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn assign(
                &self,
                _: &str,
                _: Timestamp,
                _: Option<Vec<String>>,
                _: Vec<ReviewRequest>,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn claim_next(
                &self,
                _: Timestamp,
                _: Timestamp,
                _: &str,
                _: Option<String>,
            ) -> Result<Option<ApiTicket>, ProviderError> {
                unreachable!()
            }
            fn release(
                &self,
                _: &str,
                _: Timestamp,
                _: &str,
                _: bool,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
            fn renew(
                &self,
                _: &str,
                _: Timestamp,
                _: Timestamp,
                _: &str,
            ) -> Result<ApiTicket, ProviderError> {
                unreachable!()
            }
        }
        // HS2-51ADSG: a provider without its own delete refuses by capability name.
        assert!(matches!(
            Failing.delete_attachment("1", "2", Timestamp::new("2026-08-26T00:00:00Z")),
            Err(ProviderError::Unsupported {
                capability: "attachment_delete",
                ..
            })
        ));
        // HS2-GWT24J: so does a review-request removal it cannot perform.
        assert!(matches!(
            Failing.assign_changes(
                "1",
                Timestamp::new("2026-08-26T00:00:00Z"),
                None,
                Vec::new(),
                vec!["dana@example.com".into()],
            ),
            Err(ProviderError::Unsupported {
                capability: "review_request_remove",
                ..
            })
        ));

        let (_dir, git) = git_provider();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(git)).unwrap();
        registry.register(Arc::new(Failing)).unwrap();
        let results = registry.query_all(&TicketQuery::default());
        assert_eq!(results.len(), 2);
        assert!(
            results
                .iter()
                .any(|r| r.descriptor.connection_id == "local" && r.result.is_ok())
        );
        assert!(
            results
                .iter()
                .any(|r| r.descriptor.connection_id == "down" && r.result.is_err())
        );
    }

    #[test]
    fn generated_connection_ids_are_readable_valid_and_unique() {
        let connection = |id: &str| ProviderConnection {
            id: id.into(),
            provider: "github".into(),
            locator: "x/y".into(),
            name: None,
            default: false,
            settings: serde_json::Value::Null,
            disabled: false,
        };
        assert_eq!(
            generate_connection_id(&[], "github", "Small-Tale/hotsheet2"),
            "github-small-tale-hotsheet2"
        );
        let existing = [
            connection("github-small-tale-hotsheet2"),
            connection("github-small-tale-hotsheet2-2"),
        ];
        assert_eq!(
            generate_connection_id(&existing, "github", "small-tale/hotsheet2"),
            "github-small-tale-hotsheet2-3"
        );
        assert_eq!(generate_connection_id(&[], "jira", "OPS"), "jira-ops");
        assert_eq!(generate_connection_id(&[], "", "///"), "connection");
        let long = generate_connection_id(&[], "gitlab", &"group/".repeat(30));
        assert!(long.len() <= 48 && !long.ends_with('-'));
        // Every generated id passes the registry's own validation.
        for id in [long, generate_connection_id(&existing, "github", "a b/c.d")] {
            validate_connections(&[connection(&id)]).unwrap();
        }
    }

    #[test]
    fn hs2_gbspp8_provider_publication_keeps_open_readers_on_the_complete_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let registry = ProviderConfigRegistry::new(dir.path().join("providers.json"));
        registry.save(&[]).unwrap();
        let before = std::fs::read(registry.path()).unwrap();
        let mut previous = std::fs::File::open(registry.path()).unwrap();
        let connection = ProviderConnection {
            id: "synthetic-remote".into(),
            provider: "github".into(),
            locator: "synthetic/project".into(),
            name: None,
            default: false,
            settings: serde_json::json!({}),
            disabled: false,
        };
        registry.save(std::slice::from_ref(&connection)).unwrap();
        let mut still_complete = Vec::new();
        std::io::Read::read_to_end(&mut previous, &mut still_complete).unwrap();
        assert!(
            still_complete == before,
            "a published config must never truncate an existing reader's file"
        );
        assert_eq!(
            registry.load().unwrap().as_slice(),
            std::slice::from_ref(&connection)
        );
        assert!(
            registry
                .save(&[connection.clone(), connection.clone()])
                .is_err()
        );
        assert_eq!(registry.load().unwrap(), [connection]);
        // The stable sibling lock is retained for later provider transactions.
        let files: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(files.len(), 2);
        assert!(files.contains(&std::ffi::OsString::from("providers.json")));
        assert!(files.contains(&std::ffi::OsString::from("providers.json.lock")));
    }

    #[cfg(unix)]
    #[test]
    fn hs2_gbspp8_provider_publication_preserves_existing_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let registry = ProviderConfigRegistry::new(dir.path().join("providers.json"));
        registry.save(&[]).unwrap();
        for mode in [0o600, 0o640, 0o644] {
            std::fs::set_permissions(registry.path(), std::fs::Permissions::from_mode(mode))
                .unwrap();
            registry.save(&[]).unwrap();
            assert_eq!(
                std::fs::metadata(registry.path())
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                mode
            );
        }
    }

    #[test]
    fn config_registry_toggles_disabled_idempotently_and_omits_the_default_flag() {
        // HS2-SF6W34: disabled is off by default, round-trips, and never rewrites other fields.
        let dir = tempfile::tempdir().unwrap();
        let registry = ProviderConfigRegistry::new(dir.path().join("providers.json"));
        registry
            .save(&[ProviderConnection {
                id: "github-main".into(),
                provider: "github".into(),
                locator: "acme/repo".into(),
                name: Some("Issues".into()),
                default: true,
                settings: serde_json::json!({"credential": {"secret": "github-app-1"}}),
                disabled: false,
            }])
            .unwrap();
        let text = || std::fs::read_to_string(registry.path()).unwrap();
        assert!(
            !text().contains("disabled"),
            "an enabled connection omits the flag"
        );
        assert!(!registry.disabled("github-main").unwrap());
        for _ in 0..2 {
            let off = registry.set_disabled("github-main", true).unwrap().unwrap();
            assert!(off.disabled && off.default && off.locator == "acme/repo");
            assert!(registry.disabled("github-main").unwrap());
        }
        assert!(text().contains("\"disabled\": true"));
        let on = registry
            .set_disabled("github-main", false)
            .unwrap()
            .unwrap();
        assert!(!on.disabled);
        assert!(!text().contains("disabled"));
        assert!(registry.set_disabled("missing", true).unwrap().is_none());
        assert!(!registry.disabled("missing").unwrap());
    }

    #[test]
    fn config_registry_round_trips_non_secret_connections_and_rejects_ambiguity() {
        let dir = tempfile::tempdir().unwrap();
        let registry = ProviderConfigRegistry::new(dir.path().join("providers.json"));
        let connections = vec![ProviderConnection {
            id: "github-main".into(),
            provider: "github".into(),
            locator: "small-tale/hotsheet2".into(),
            name: Some("Public issues".into()),
            default: true,
            settings: serde_json::json!({"credential":{"secret":"github-small-tale"}}),
            disabled: false,
        }];
        registry.save(&connections).unwrap();
        assert_eq!(registry.load().unwrap(), connections);
        let text = std::fs::read_to_string(registry.path()).unwrap();
        assert!(!text.contains("token"));

        let mut duplicate_default = connections.clone();
        duplicate_default.push(ProviderConnection {
            id: "jira".into(),
            provider: "jira".into(),
            locator: "example.atlassian.net/ENG".into(),
            name: None,
            default: true,
            settings: serde_json::Value::Null,
            disabled: false,
        });
        assert!(registry.save(&duplicate_default).is_err());
    }

    #[test]
    fn concurrent_transfer_retries_create_one_destination_and_move_closes_source() {
        let (_source_dir, source) = git_provider();
        let destination_dir = tempfile::tempdir().unwrap();
        let destination_store =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let destination = GitProvider::new("destination", destination_store.clone());
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-08-26T01:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "transfer me".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::Started,
                    details: "body".into(),
                    tags: vec!["cross-provider".into()],
                    up_next: true,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let source_note_id = Ulid::new();
        let source_attachment_id = Ulid::new();
        source
            .store
            .write_attachment(
                &source_id,
                source_attachment_id,
                Timestamp::new("2026-08-26T01:00:05Z"),
                "provider-proof.txt",
                b"provider proof",
            )
            .unwrap();
        source
            .add_note_with_metadata(
                &source_id.to_string(),
                ctx(source_note_id, "2026-08-26T01:00:10Z"),
                NoteKind::Activity,
                NoteMetadataInput {
                    actor: Some(hotsheet_model::NoteActor {
                        role: hotsheet_model::AttachmentActorRole::Ai,
                        id: Some("codex".into()),
                        on_behalf_of: None,
                    }),
                    ..Default::default()
                },
                "preserve this note".into(),
            )
            .unwrap();
        source
            .edit_note_with_metadata(
                &source_id.to_string(),
                &source_note_id.to_string(),
                Timestamp::new("2026-08-26T01:00:15Z"),
                ops::NoteEditInput {
                    kind: None,
                    text: Some("preserve this edited note".into()),
                    summary: None,
                    confidence: None,
                    actor: Some(hotsheet_model::NoteActor {
                        role: hotsheet_model::AttachmentActorRole::Human,
                        id: None,
                        on_behalf_of: None,
                    }),
                    allow_feedback_prompt_edit: false,
                    response_to: None,
                },
            )
            .unwrap();
        source
            .assign(
                &source_id.to_string(),
                Timestamp::new("2026-08-26T01:00:20Z"),
                Some(vec!["dev@example.com".into()]),
                vec![],
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source.clone())).unwrap();
        registry.register(Arc::new(destination)).unwrap();
        let source_ref = TicketRef {
            connection_id: "local".into(),
            native_id: source_id.to_string(),
        };
        let (a, b) = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                copy_between(
                    &registry,
                    source_ref.clone(),
                    "destination",
                    "operation-1",
                    Timestamp::new("2026-08-26T01:01:00Z"),
                )
                .unwrap()
            });
            let second = scope.spawn(|| {
                copy_between(
                    &registry,
                    source_ref.clone(),
                    "destination",
                    "operation-1",
                    Timestamp::new("2026-08-26T01:02:00Z"),
                )
                .unwrap()
            });
            (first.join().unwrap(), second.join().unwrap())
        });
        assert_eq!(a.destination, b.destination);
        assert_eq!(destination_store.list_tickets().unwrap().len(), 1);
        let copied = registry
            .get("destination")
            .unwrap()
            .get(&a.destination.native_id)
            .unwrap();
        assert_eq!(copied.notes.len(), 1);
        assert_eq!(copied.attachments.len(), 1);
        assert_eq!(copied.attachments[0].id, source_attachment_id.to_string());
        assert_eq!(copied.attachments[0].created_at, "2026-08-26T01:00:05Z");
        assert_eq!(copied.notes[0].kind, NoteKind::Activity);
        assert_eq!(copied.notes[0].text, "preserve this edited note");
        assert_eq!(copied.notes[0].created_at, "2026-08-26T01:00:10Z");
        assert_eq!(copied.notes[0].edited_at, "2026-08-26T01:00:15Z");
        assert!(copied.notes[0].human_edited);
        assert_eq!(
            copied.notes[0].actor.as_ref().unwrap().role,
            hotsheet_model::AttachmentActorRole::Ai
        );
        assert_eq!(copied.assignees, ["dev@example.com"]);
        assert_eq!(copied.status, Status::NotStarted);
        assert!(!copied.up_next);
        let moved = move_between(
            &registry,
            source_ref.clone(),
            "destination",
            "operation-1",
            Timestamp::new("2026-08-26T01:03:00Z"),
        )
        .unwrap();
        assert!(moved.moved);
        assert_eq!(
            source.get(&source_id.to_string()).unwrap().close_reason,
            Some(CloseReason::Obsolete)
        );
    }

    #[test]
    fn move_reports_created_destination_and_retry_recovers_after_source_close_failure() {
        let (_source_dir, source) = git_provider();
        let source = source.with_close_failure_once();
        let destination_dir = tempfile::tempdir().unwrap();
        let destination_store =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-08-26T02:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "recoverable move".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source.clone())).unwrap();
        registry
            .register(Arc::new(GitProvider::new(
                "destination",
                destination_store.clone(),
            )))
            .unwrap();
        let source_ref = TicketRef {
            connection_id: "local".into(),
            native_id: source_id.to_string(),
        };
        let error = move_between(
            &registry,
            source_ref.clone(),
            "destination",
            "recover-op",
            Timestamp::new("2026-08-26T02:01:00Z"),
        )
        .unwrap_err();
        let TransferError::SourceCloseFailed { destination, .. } = error else {
            panic!("expected partial failure")
        };
        assert!(destination.starts_with("destination:"));
        assert_eq!(destination_store.list_tickets().unwrap().len(), 1);

        let recovered = move_between(
            &registry,
            source_ref,
            "destination",
            "recover-op",
            Timestamp::new("2026-08-26T02:02:00Z"),
        )
        .unwrap();
        assert_eq!(recovered.destination.qualified(), destination);
        assert_eq!(destination_store.list_tickets().unwrap().len(), 1);
        assert_eq!(
            source.get(&source_id.to_string()).unwrap().close_reason,
            Some(CloseReason::Obsolete)
        );
    }

    /// A source registry for HS2-DAG8P8 whose source reports `capabilities`.
    fn dag8p8_move_fixture(
        capabilities: ProviderCapabilities,
    ) -> (
        Vec<tempfile::TempDir>,
        ProviderRegistry,
        FsStore,
        TicketRef,
        Arc<dyn TicketProvider>,
    ) {
        let (source_dir, source) = git_provider();
        let source = source.with_test_capabilities(capabilities);
        let destination_dir = tempfile::tempdir().unwrap();
        let destination_store =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-11-26T00:00:00Z"),
                draft("leaves its provider", vec![]),
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        let source: Arc<dyn TicketProvider> = Arc::new(source);
        registry.register(source.clone()).unwrap();
        registry
            .register(Arc::new(GitProvider::new(
                "destination",
                destination_store.clone(),
            )))
            .unwrap();
        let source_ref = TicketRef {
            connection_id: "local".into(),
            native_id: source_id.to_string(),
        };
        (
            vec![source_dir, destination_dir],
            registry,
            destination_store,
            source_ref,
            source,
        )
    }

    #[test]
    fn hs2_dag8p8_a_source_that_cannot_close_is_trashed_once_and_retries_are_idempotent() {
        // Jira reports `close: false`; the move must retire the source through its Trash
        // instead of creating the destination and then failing to close.
        let mut capabilities = ProviderCapabilities::git();
        capabilities.close = false;
        let (_dirs, registry, destination_store, source_ref, source) =
            dag8p8_move_fixture(capabilities);
        for attempt in ["2026-11-26T00:01:00Z", "2026-11-26T00:02:00Z"] {
            let moved = move_between(
                &registry,
                source_ref.clone(),
                "destination",
                "dag8p8-op",
                Timestamp::new(attempt),
            )
            .unwrap();
            assert!(moved.moved);
            assert_eq!(destination_store.list_tickets().unwrap().len(), 1);
            let retired = source.get(&source_ref.native_id).unwrap();
            assert_eq!(retired.status, Status::Deleted);
            assert_eq!(retired.close_reason, None);
        }
    }

    #[test]
    fn hs2_dag8p8_a_source_that_can_neither_close_nor_trash_is_refused_before_copying() {
        let mut capabilities = ProviderCapabilities::git();
        capabilities.close = false;
        capabilities.update = false;
        let (_dirs, registry, destination_store, source_ref, source) =
            dag8p8_move_fixture(capabilities);
        let error = move_between(
            &registry,
            source_ref.clone(),
            "destination",
            "dag8p8-refused",
            Timestamp::new("2026-11-26T00:01:00Z"),
        )
        .unwrap_err();
        assert!(
            matches!(
                &error,
                TransferError::SourceRemovalUnsupported { connection_id } if connection_id == "local"
            ),
            "{error}"
        );
        assert!(destination_store.list_tickets().unwrap().is_empty());
        assert_eq!(
            source.get(&source_ref.native_id).unwrap().status,
            Status::NotStarted
        );
        // An empty operation id is still refused first, and nothing is written.
        assert!(matches!(
            move_between(
                &registry,
                source_ref,
                "destination",
                " ",
                Timestamp::new("2026-11-26T00:02:00Z"),
            ),
            Err(TransferError::EmptyOperationId)
        ));
        assert!(destination_store.list_tickets().unwrap().is_empty());
    }

    #[test]
    fn hs2_9kzsd4_git_provider_writes_group_ids_and_refuses_names() {
        let (_dir, provider) = git_provider();
        assert!(provider.descriptor().capabilities.groups);
        let first = provider
            .create(
                ctx(Ulid::new(), "2026-11-01T00:00:00Z"),
                ProviderDraft {
                    group: Some(" 7K3M9P2QXA ".into()),
                    ..draft("first", vec![])
                },
            )
            .unwrap();
        assert_eq!(first.group.as_deref(), Some("7K3M9P2QXA"));
        // A connection has no project registry, so a name is refused, not stored.
        assert!(matches!(
            provider.create(
                ctx(Ulid::new(), "2026-11-01T00:00:01Z"),
                ProviderDraft {
                    group: Some("Board Drag".into()),
                    ..draft("named", vec![])
                },
            ),
            Err(ProviderError::Store(StoreError::GroupRegistryRequired(name))) if name == "Board Drag"
        ));
        let second = provider
            .create(
                ctx(Ulid::new(), "2026-11-01T00:00:02Z"),
                draft("second", vec![]),
            )
            .unwrap();
        assert_eq!(second.group, None);
        let patch = |group: Option<&str>| ProviderPatch {
            group: Some(group.map(str::to_string)),
            ..Default::default()
        };
        let joined = provider
            .update(
                &second.id,
                Timestamp::new("2026-11-01T00:01:00Z"),
                patch(Some("7K3M9P2QXA")),
            )
            .unwrap();
        assert_eq!(joined.group.as_deref(), Some("7K3M9P2QXA"));
        let summaries = provider.group_directory().unwrap().summaries(None);
        assert_eq!(
            summaries
                .iter()
                .map(|g| (g.id.as_str(), g.name.as_str(), g.count, g.named))
                .collect::<Vec<_>>(),
            vec![("7K3M9P2QXA", "Group 7K3M9P2QXA", 2, false)]
        );
        assert!(matches!(
            provider.update(
                &second.id,
                Timestamp::new("2026-11-01T00:02:00Z"),
                patch(Some("a\nb"))
            ),
            Err(ProviderError::Store(StoreError::InvalidGroupName(_)))
        ));
        let cleared = provider
            .update(
                &second.id,
                Timestamp::new("2026-11-01T00:03:00Z"),
                patch(None),
            )
            .unwrap();
        assert_eq!(cleared.group, None);

        let directory = provider.group_directory().unwrap();
        let write = provider
            .set_group_of_members(&directory, "7K3M9P2QXA", Some("0000000001"), "Merge")
            .unwrap();
        assert_eq!(write.updated, 1);
        assert_eq!(
            provider.get(&first.id).unwrap().group.as_deref(),
            Some("0000000001")
        );
    }

    #[test]
    fn hs2_pdshnn_a_provider_without_groups_rejects_every_group_operation() {
        let (_dir, provider) = git_provider();
        let existing = provider
            .create(
                ctx(Ulid::new(), "2026-11-01T00:00:00Z"),
                draft("existing", vec![]),
            )
            .unwrap();
        let mut capabilities = ProviderCapabilities::git();
        capabilities.groups = false;
        let provider = provider.with_test_capabilities(capabilities);
        let unsupported = |result: Result<(), ProviderError>| {
            assert!(matches!(
                result,
                Err(ProviderError::Unsupported {
                    capability: "groups",
                    ..
                })
            ));
        };
        for group in [Some("Sprint".to_string()), None] {
            unsupported(
                provider
                    .update(
                        &existing.id,
                        Timestamp::new("2026-11-01T00:01:00Z"),
                        ProviderPatch {
                            group: Some(group),
                            ..Default::default()
                        },
                    )
                    .map(drop),
            );
        }
        unsupported(
            provider
                .create(
                    ctx(Ulid::new(), "2026-11-01T00:02:00Z"),
                    ProviderDraft {
                        group: Some("Sprint".into()),
                        ..draft("refused", vec![])
                    },
                )
                .map(drop),
        );
        unsupported(provider.group_directory().map(drop));
        unsupported(
            provider
                .set_group_of_members(
                    &crate::groups::GroupDirectory::default(),
                    "sprint",
                    None,
                    "Ungroup tickets",
                )
                .map(drop),
        );
        assert_eq!(provider.store.list_tickets().unwrap().len(), 1);
        // A patch that does not touch the group still works.
        provider
            .update(
                &existing.id,
                Timestamp::new("2026-11-01T00:04:00Z"),
                ProviderPatch {
                    title: Some("renamed".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        // An old descriptor without the field reads as unsupported.
        let mut json = serde_json::to_value(ProviderCapabilities::git()).unwrap();
        assert_eq!(json["groups"], true);
        json.as_object_mut().unwrap().remove("groups");
        assert!(
            !serde_json::from_value::<ProviderCapabilities>(json)
                .unwrap()
                .groups
        );
    }

    #[test]
    fn hs2_pdshnn_a_copy_carries_the_group_only_to_a_destination_with_groups() {
        for destination_has_groups in [true, false] {
            let (_source_dir, source) = git_provider();
            let destination_dir = tempfile::tempdir().unwrap();
            let destination_store =
                FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
            let mut capabilities = ProviderCapabilities::git();
            capabilities.groups = destination_has_groups;
            let destination = GitProvider::new("destination", destination_store.clone())
                .with_test_capabilities(capabilities);
            let source_id = Ulid::new();
            source
                .create(
                    ctx(source_id, "2026-11-01T00:00:00Z"),
                    ProviderDraft {
                        group: Some("7K3M9P2QXA".into()),
                        ..draft("grouped", vec![])
                    },
                )
                .unwrap();
            let registry = ProviderRegistry::default();
            registry.register(Arc::new(source)).unwrap();
            registry.register(Arc::new(destination)).unwrap();
            copy_between(
                &registry,
                TicketRef {
                    connection_id: "local".into(),
                    native_id: source_id.to_string(),
                },
                "destination",
                "group-copy",
                Timestamp::new("2026-11-01T00:01:00Z"),
            )
            .unwrap();
            let copied = destination_store.list_tickets().unwrap();
            assert_eq!(copied.len(), 1);
            assert_eq!(
                copied[0].group.as_deref(),
                destination_has_groups.then_some("7K3M9P2QXA")
            );
        }
    }

    #[test]
    fn hs2_a820c1_git_tickets_carry_milestones_and_due_dates_without_bumping_updated_at() {
        let (_dir, provider) = git_provider();
        let capabilities = provider.descriptor().capabilities;
        assert!(capabilities.milestones && capabilities.due_dates);
        let created = provider
            .create(
                ctx(Ulid::new(), "2026-11-01T00:00:00Z"),
                ProviderDraft {
                    milestone: Some(" 7K3M9P2QXA ".into()),
                    due_on: Some("2026-12-04".into()),
                    ..draft("linked", vec![])
                },
            )
            .unwrap();
        assert_eq!(created.milestone.as_deref(), Some("7K3M9P2QXA"));
        assert_eq!(created.due_on.as_deref(), Some("2026-12-04"));
        let patch = |milestone: Option<Option<&str>>, due: Option<Option<&str>>| ProviderPatch {
            milestone: milestone.map(|value| value.map(str::to_string)),
            due_on: due.map(|value| value.map(str::to_string)),
            ..Default::default()
        };
        let relinked = provider
            .update(
                &created.id,
                Timestamp::new("2026-11-02T00:00:00Z"),
                patch(Some(Some("4N8R2T6VWX")), Some(None)),
            )
            .unwrap();
        assert_eq!(relinked.milestone.as_deref(), Some("4N8R2T6VWX"));
        assert_eq!(relinked.due_on, None);
        assert_eq!(
            relinked.updated_at, created.updated_at,
            "not a content edit"
        );
        // Invalid values are refused before anything is written.
        for bad in [
            patch(Some(Some("Toolchain 2.0")), None),
            patch(None, Some(Some("2026-02-30"))),
        ] {
            assert!(
                provider
                    .update(&created.id, Timestamp::new("2026-11-03T00:00:00Z"), bad)
                    .is_err()
            );
        }
        assert_eq!(
            provider.get(&created.id).unwrap().milestone.as_deref(),
            Some("4N8R2T6VWX")
        );
    }

    #[test]
    fn hs2_a820c1_a_provider_without_the_capabilities_refuses_before_writing() {
        let (_dir, provider) = git_provider();
        let existing = provider
            .create(
                ctx(Ulid::new(), "2026-11-01T00:00:00Z"),
                draft("existing", vec![]),
            )
            .unwrap();
        let mut capabilities = ProviderCapabilities::git();
        capabilities.milestones = false;
        capabilities.due_dates = false;
        let provider = provider.with_test_capabilities(capabilities);
        let refused = |result: Result<ApiTicket, ProviderError>, expected: &str| {
            assert!(
                matches!(
                    &result,
                    Err(ProviderError::Unsupported { capability, .. }) if *capability == expected
                ),
                "{expected}: {result:?}"
            );
        };
        for clear in [Some("7K3M9P2QXA".to_string()), None] {
            refused(
                provider.update(
                    &existing.id,
                    Timestamp::new("2026-11-01T00:01:00Z"),
                    ProviderPatch {
                        milestone: Some(clear.clone()),
                        ..Default::default()
                    },
                ),
                "milestones",
            );
            refused(
                provider.update(
                    &existing.id,
                    Timestamp::new("2026-11-01T00:01:00Z"),
                    ProviderPatch {
                        due_on: Some(clear.map(|_| "2026-12-04".to_string())),
                        ..Default::default()
                    },
                ),
                "due_dates",
            );
        }
        refused(
            provider.create(
                ctx(Ulid::new(), "2026-11-01T00:02:00Z"),
                ProviderDraft {
                    milestone: Some("7K3M9P2QXA".into()),
                    ..draft("refused", vec![])
                },
            ),
            "milestones",
        );
        assert_eq!(provider.store.list_tickets().unwrap().len(), 1);
        // An old descriptor without the fields reads as unsupported.
        let mut json = serde_json::to_value(ProviderCapabilities::git()).unwrap();
        let object = json.as_object_mut().unwrap();
        object.remove("milestones");
        object.remove("due_dates");
        let old = serde_json::from_value::<ProviderCapabilities>(json).unwrap();
        assert!(!old.milestones && !old.due_dates);
    }

    #[test]
    fn hs2_a820c1_a_copy_carries_milestone_and_due_only_to_a_capable_destination() {
        for capable in [true, false] {
            let (_source_dir, source) = git_provider();
            let destination_dir = tempfile::tempdir().unwrap();
            let destination_store =
                FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
            let mut capabilities = ProviderCapabilities::git();
            capabilities.milestones = capable;
            capabilities.due_dates = capable;
            let destination = GitProvider::new("destination", destination_store.clone())
                .with_test_capabilities(capabilities);
            let source_id = Ulid::new();
            source
                .create(
                    ctx(source_id, "2026-11-01T00:00:00Z"),
                    ProviderDraft {
                        milestone: Some("7K3M9P2QXA".into()),
                        due_on: Some("2026-12-04".into()),
                        ..draft("linked", vec![])
                    },
                )
                .unwrap();
            let registry = ProviderRegistry::default();
            registry.register(Arc::new(source)).unwrap();
            registry.register(Arc::new(destination)).unwrap();
            let outcome = copy_between(
                &registry,
                TicketRef {
                    connection_id: "local".into(),
                    native_id: source_id.to_string(),
                },
                "destination",
                "milestone-copy",
                Timestamp::new("2026-11-01T00:01:00Z"),
            )
            .unwrap();
            let copied = destination_store.list_tickets().unwrap();
            assert_eq!(
                (copied[0].milestone.as_deref(), copied[0].due_on.as_deref()),
                if capable {
                    (Some("7K3M9P2QXA"), Some("2026-12-04"))
                } else {
                    (None, None)
                }
            );
            let expected: Vec<String> = if capable {
                Vec::new()
            } else {
                vec!["milestone".into(), "due_on".into()]
            };
            assert_eq!(outcome.dropped_fields, expected, "the drop is named");
        }
    }

    #[test]
    fn transfer_rejects_source_fields_the_destination_cannot_represent() {
        let (_source_dir, source) = git_provider();
        let destination_dir = tempfile::tempdir().unwrap();
        let destination_store =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let mut capabilities = ProviderCapabilities::git();
        capabilities.notes = false;
        let destination = GitProvider::new("destination", destination_store.clone())
            .with_test_capabilities(capabilities);
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-08-26T03:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "has unsupported note".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        source
            .add_note(
                &source_id.to_string(),
                ctx(Ulid::new(), "2026-08-26T03:01:00Z"),
                NoteKind::Regular,
                "must not disappear".into(),
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry.register(Arc::new(destination)).unwrap();
        let error = copy_between(
            &registry,
            TicketRef {
                connection_id: "local".into(),
                native_id: source_id.to_string(),
            },
            "destination",
            "unsupported-op",
            Timestamp::new("2026-08-26T03:02:00Z"),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            TransferError::UnsupportedField { field: "notes", .. }
        ));
        assert!(destination_store.list_tickets().unwrap().is_empty());
    }

    /// HS2-HSA64D: attachments are checked with the other fields, so a destination
    /// without attachment support refuses the copy before creating anything.
    #[test]
    fn transfer_rejects_attachments_before_creating_the_destination_ticket() {
        let (_source_dir, source) = git_provider();
        let source_store = source.store.clone();
        let destination_dir = tempfile::tempdir().unwrap();
        let destination_store =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let mut capabilities = ProviderCapabilities::git();
        capabilities.attachments = false;
        capabilities.attachment_edit = false;
        let destination = GitProvider::new("destination", destination_store.clone())
            .with_test_capabilities(capabilities);
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-08-26T03:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "has evidence".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        source
            .add_attachment(
                &source_id.to_string(),
                ApiAttachment {
                    id: Ulid::new().to_string(),
                    filename: "proof.txt".into(),
                    created_at: "2026-08-26T03:01:00Z".into(),
                    batch_id: None,
                    batch_label: None,
                    actor: None,
                    purpose: None,
                    crop: None,
                    annotations: vec![],
                    revision: None,
                },
                b"evidence".to_vec(),
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry.register(Arc::new(destination)).unwrap();
        let error = copy_between(
            &registry,
            TicketRef {
                connection_id: "local".into(),
                native_id: source_id.to_string(),
            },
            "destination",
            "attachment-op",
            Timestamp::new("2026-08-26T03:02:00Z"),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            TransferError::UnsupportedField {
                field: "attachments",
                ..
            }
        ));
        assert!(destination_store.list_tickets().unwrap().is_empty());
        let mut cropped = source_store.read_ticket(&source_id).unwrap();
        cropped.attachments[0].crop = Some(hotsheet_model::ImageCrop {
            x: 1,
            y: 1,
            width: 8,
            height: 8,
        });
        source_store.write_ticket(&cropped).unwrap();
        let crop_error = copy_between(
            &registry,
            TicketRef {
                connection_id: "local".into(),
                native_id: source_id.to_string(),
            },
            "destination",
            "crop-op",
            Timestamp::new("2026-08-26T03:03:00Z"),
        )
        .unwrap_err();
        assert!(matches!(
            crop_error,
            TransferError::UnsupportedField {
                field: "attachment crop",
                ..
            }
        ));
        assert!(destination_store.list_tickets().unwrap().is_empty());
    }

    /// HS2-DWTJ43: a confidence score is preserved by a capable provider (including
    /// across a transfer) and fails explicitly, never silently, everywhere else.
    #[test]
    fn hs2_j4g9gb_note_response_link_is_a_reported_capability() {
        assert!(ProviderCapabilities::git().note_response_link);
        // An older capability document without the field reads as unsupported.
        let mut legacy = serde_json::to_value(ProviderCapabilities::git()).unwrap();
        legacy.as_object_mut().unwrap().remove("note_response_link");
        let legacy: ProviderCapabilities = serde_json::from_value(legacy).unwrap();
        assert!(!legacy.note_response_link);

        let draft = || ProviderDraft {
            group: None,
            title: "synthetic link".into(),
            category: "task".into(),
            priority: Priority::Default,
            status: Status::NotStarted,
            details: String::new(),
            tags: vec![],
            up_next: false,
            blocked_by: vec![],
            transfer: None,
            created_by: None,
            due_on: None,
            milestone: None,
        };
        let request_and_decision = |provider: &GitProvider, id: Ulid| {
            provider
                .create(ctx(id, "2026-11-01T00:00:00Z"), draft())
                .unwrap();
            let request = provider
                .add_note_with_metadata(
                    &id.to_string(),
                    ctx(Ulid::new(), "2026-11-01T00:01:00Z"),
                    NoteKind::FeedbackNeeded,
                    NoteMetadataInput {
                        kind_explicit: true,
                        ..Default::default()
                    },
                    "FEEDBACK NEEDED: synthetic".into(),
                )
                .unwrap()
                .notes[0]
                .id
                .clone();
            let decision = provider
                .add_note_with_metadata(
                    &id.to_string(),
                    ctx(Ulid::new(), "2026-11-01T00:02:00Z"),
                    NoteKind::Regular,
                    NoteMetadataInput::default(),
                    "Synthetic decision".into(),
                )
                .unwrap()
                .notes[1]
                .id
                .clone();
            (request, decision)
        };
        let link = |request: &str| crate::ops::NoteEditInput {
            response_to: Some(Some(request.to_owned())),
            ..Default::default()
        };

        let (_dir, git) = git_provider();
        let id = Ulid::new();
        let (request, decision) = request_and_decision(&git, id);
        let linked = git
            .edit_note_with_metadata(
                &id.to_string(),
                &decision,
                Timestamp::new("2026-11-01T00:03:00Z"),
                link(&request),
            )
            .unwrap();
        assert_eq!(
            linked.notes[1].response_to.as_deref(),
            Some(request.as_str())
        );

        // A connection without the capability refuses before writing anything.
        let (_plain_dir, plain) = git_provider();
        let mut capabilities = ProviderCapabilities::git();
        capabilities.note_response_link = false;
        let plain = plain.with_test_capabilities(capabilities);
        let plain_id = Ulid::new();
        let (request, decision) = request_and_decision(&plain, plain_id);
        let error = plain
            .edit_note_with_metadata(
                &plain_id.to_string(),
                &decision,
                Timestamp::new("2026-11-01T00:03:00Z"),
                link(&request),
            )
            .unwrap_err();
        assert!(matches!(
            error,
            ProviderError::Unsupported {
                capability: "note_response_link",
                ..
            }
        ));
        assert_eq!(
            plain.get(&plain_id.to_string()).unwrap().notes[1].response_to,
            None
        );
    }

    #[test]
    fn note_confidence_is_preserved_or_rejected_explicitly() {
        let (_source_dir, source) = git_provider();
        let source_id = Ulid::new();
        let draft = || ProviderDraft {
            group: None,
            title: "scored".into(),
            category: "task".into(),
            priority: Priority::Default,
            status: Status::NotStarted,
            details: String::new(),
            tags: vec![],
            up_next: false,
            blocked_by: vec![],
            transfer: None,
            created_by: None,
            due_on: None,
            milestone: None,
        };
        source
            .create(ctx(source_id, "2026-08-26T03:00:00Z"), draft())
            .unwrap();
        assert!(source.supports_note_confidence());
        let scored = source
            .add_note_with_metadata(
                &source_id.to_string(),
                ctx(Ulid::new(), "2026-08-26T03:01:00Z"),
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: Some(Confidence::new(73).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "## Confidence\n73".into(),
            )
            .unwrap();
        assert_eq!(scored.notes.last().unwrap().confidence, Some(73));

        // A provider without the capability rejects the score before writing anything.
        let (_plain_dir, plain) = git_provider();
        let mut capabilities = ProviderCapabilities::git();
        capabilities.note_confidence = false;
        let plain = plain.with_test_capabilities(capabilities.clone());
        let plain_id = Ulid::new();
        plain
            .create(ctx(plain_id, "2026-08-26T03:00:00Z"), draft())
            .unwrap();
        let error = plain
            .add_note_with_metadata(
                &plain_id.to_string(),
                ctx(Ulid::new(), "2026-08-26T03:01:00Z"),
                NoteKind::Regular,
                NoteMetadataInput {
                    kind_explicit: false,
                    human_edited: false,
                    summary: None,
                    confidence: Some(Confidence::new(10).unwrap()),
                    actor: None,
                    ai_feedback: None,
                    response_to: None,
                },
                "scored".into(),
            )
            .unwrap_err();
        assert!(matches!(
            error,
            ProviderError::Unsupported {
                capability: "note_confidence",
                ..
            }
        ));
        assert!(plain.get(&plain_id.to_string()).unwrap().notes.is_empty());
        // ...while an unscored note still works there.
        plain
            .add_note_with_metadata(
                &plain_id.to_string(),
                ctx(Ulid::new(), "2026-08-26T03:02:00Z"),
                NoteKind::Regular,
                NoteMetadataInput::default(),
                "unscored".into(),
            )
            .unwrap();

        // HS2-CY4CWC: editing a score follows the same capability gate, and a capable
        // provider sets, keeps across a text edit, and clears it.
        let unscored_id = plain.get(&plain_id.to_string()).unwrap().notes[0]
            .id
            .clone();
        let edit_error = plain
            .edit_note_with_metadata(
                &plain_id.to_string(),
                &unscored_id,
                Timestamp::new("2026-08-26T03:03:00Z"),
                crate::ops::NoteEditInput {
                    kind: None,
                    text: None,
                    summary: None,
                    confidence: Some(Some(Confidence::new(10).unwrap())),
                    actor: None,
                    allow_feedback_prompt_edit: false,
                    response_to: None,
                },
            )
            .unwrap_err();
        assert!(matches!(
            edit_error,
            ProviderError::Unsupported {
                capability: "note_confidence",
                ..
            }
        ));
        let scored_note = scored.notes.last().unwrap().id.clone();
        let edit = |confidence, text: Option<&str>| {
            source
                .edit_note_with_metadata(
                    &source_id.to_string(),
                    &scored_note,
                    Timestamp::new("2026-08-26T03:04:00Z"),
                    crate::ops::NoteEditInput {
                        kind: None,
                        text: text.map(str::to_owned),
                        summary: None,
                        confidence,
                        actor: None,
                        allow_feedback_prompt_edit: false,
                        response_to: None,
                    },
                )
                .unwrap()
                .notes
                .last()
                .unwrap()
                .clone()
        };
        let corrected = edit(Some(Some(Confidence::new(55).unwrap())), None);
        assert_eq!(corrected.confidence, Some(55));
        assert_eq!(corrected.text, "## Confidence\n73");
        let reworded = edit(None, Some("## Confidence\n55"));
        assert_eq!(reworded.confidence, Some(55));
        assert_eq!(reworded.text, "## Confidence\n55");
        assert_eq!(edit(Some(None), None).confidence, None);
        assert_eq!(
            edit(Some(Some(Confidence::new(73).unwrap())), None).confidence,
            Some(73)
        );

        // Transfers carry the score to a capable destination and refuse an incapable one.
        let capable_dir = tempfile::tempdir().unwrap();
        let capable_store = FsStore::init(capable_dir.path(), &StoreMetadata::new("CAP")).unwrap();
        let incapable_dir = tempfile::tempdir().unwrap();
        let incapable_store =
            FsStore::init(incapable_dir.path(), &StoreMetadata::new("INC")).unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry
            .register(Arc::new(GitProvider::new("capable", capable_store)))
            .unwrap();
        registry
            .register(Arc::new(
                GitProvider::new("incapable", incapable_store.clone())
                    .with_test_capabilities(capabilities),
            ))
            .unwrap();
        let source_ref = TicketRef {
            connection_id: "local".into(),
            native_id: source_id.to_string(),
        };
        let error = copy_between(
            &registry,
            source_ref.clone(),
            "incapable",
            "confidence-refused",
            Timestamp::new("2026-08-26T03:03:00Z"),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            TransferError::UnsupportedField {
                field: "note confidence",
                ..
            }
        ));
        assert!(incapable_store.list_tickets().unwrap().is_empty());
        let copied = copy_between(
            &registry,
            source_ref,
            "capable",
            "confidence-copied",
            Timestamp::new("2026-08-26T03:04:00Z"),
        )
        .unwrap();
        assert_eq!(
            registry
                .get("capable")
                .unwrap()
                .get(&copied.destination.native_id)
                .unwrap()
                .notes
                .iter()
                .find_map(|note| note.confidence),
            Some(73)
        );
    }

    #[test]
    fn hs2_9fphwy_copy_keeps_the_original_creator() {
        use hotsheet_model::{AttachmentActorRole, NoteActor};
        let (_source_dir, source) = git_provider();
        let (_dest_dir, dest) = git_provider();
        let dest = GitProvider::new("destination", dest.store.clone());
        let creator = NoteActor {
            role: AttachmentActorRole::Ai,
            id: Some("claude-1".into()),
            on_behalf_of: None,
        };
        let source_id = Ulid::new();
        let created = source
            .create(
                ctx(source_id, "2026-08-26T03:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "agent filed".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: Some(creator.clone()),
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        assert_eq!(created.created_by, Some(creator.clone()));
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry.register(Arc::new(dest)).unwrap();
        let outcome = copy_between(
            &registry,
            TicketRef {
                connection_id: "local".into(),
                native_id: source_id.to_string(),
            },
            "destination",
            "creator-copy",
            Timestamp::new("2026-08-26T03:03:00Z"),
        )
        .unwrap();
        let copied = registry
            .get("destination")
            .unwrap()
            .get(&outcome.destination.native_id)
            .unwrap();
        assert_eq!(copied.created_by, Some(creator));
    }

    /// HS2-3AJS22: paste and drag copies de-duplicate the title, keep Up Next on the
    /// not-started copy, and drop dependencies instead of refusing; the defaults stay
    /// faithful.
    #[test]
    fn hs2_3ajs22_copy_options_retitle_keep_up_next_and_drop_dependencies() {
        let (_source_dir, source) = git_provider();
        let (_dest_dir, dest) = git_provider();
        let dest = GitProvider::new("destination", dest.store.clone());
        let draft = |title: &str, up_next: bool, blocked_by: Vec<String>| ProviderDraft {
            group: None,
            title: title.into(),
            category: "bug".into(),
            priority: Priority::Default,
            status: Status::Started,
            details: String::new(),
            tags: vec![],
            up_next,
            blocked_by,
            transfer: None,
            created_by: None,
            due_on: None,
            milestone: None,
        };
        let blocker = Ulid::new();
        source
            .create(
                ctx(blocker, "2026-12-04T00:00:00Z"),
                draft("blocker", false, vec![]),
            )
            .unwrap();
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-12-04T00:00:01Z"),
                draft("Login bug", true, vec![blocker.to_string()]),
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry.register(Arc::new(dest)).unwrap();
        let source_ref = || TicketRef {
            connection_id: "local".into(),
            native_id: source_id.to_string(),
        };
        let at = Timestamp::new("2026-12-04T00:01:00Z");
        assert!(matches!(
            copy_between(
                &registry,
                source_ref(),
                "destination",
                "faithful",
                at.clone()
            ),
            Err(TransferError::DependenciesNeedMapping)
        ));
        let outcome = copy_between_with(
            &registry,
            source_ref(),
            "destination",
            "paste-1",
            at,
            &CopyOptions {
                title: Some("  Login bug (copy)  ".into()),
                keep_up_next: true,
                drop_dependencies: true,
            },
        )
        .unwrap();
        assert_eq!(outcome.dropped_fields, ["blocked_by"]);
        assert_eq!(outcome.operation_id, "paste-1");
        let copied = registry
            .get("destination")
            .unwrap()
            .get(&outcome.destination.native_id)
            .unwrap();
        assert_eq!(copied.title, "Login bug (copy)");
        assert!(copied.up_next);
        assert_eq!(copied.status, Status::NotStarted);
        assert!(copied.blocked_by.is_empty());
        assert_eq!(copied.category, "bug");
    }

    #[test]
    fn copy_preserves_structured_rating_and_remaps_note_target() {
        use hotsheet_model::{AiFeedbackRating, AttachmentActorRole, NoteActor};
        let (_source_dir, source) = git_provider();
        let (_dest_dir, dest) = git_provider();
        let dest = GitProvider::new("destination", dest.store.clone());
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-08-26T03:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "rated".into(),
                    category: "task".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let source_note = Ulid::new();
        source
            .add_note(
                &source_id.to_string(),
                ctx(source_note, "2026-08-26T03:01:00Z"),
                NoteKind::Activity,
                "AI result".into(),
            )
            .unwrap();
        ops::rate_ai_content(
            &source.store,
            &source_id,
            Timestamp::new("2026-08-26T03:02:00Z"),
            &format!("note:{source_note}"),
            Some(AiFeedbackRating::Helpful),
            Some("clear".into()),
            Some(NoteActor {
                role: AttachmentActorRole::Human,
                id: Some("rater".into()),
                on_behalf_of: None,
            }),
        )
        .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry.register(Arc::new(dest)).unwrap();
        let outcome = copy_between(
            &registry,
            TicketRef {
                connection_id: "local".into(),
                native_id: source_id.to_string(),
            },
            "destination",
            "feedback-copy",
            Timestamp::new("2026-08-26T03:03:00Z"),
        )
        .unwrap();
        let copied = registry
            .get("destination")
            .unwrap()
            .get(&outcome.destination.native_id)
            .unwrap();
        assert_eq!(copied.notes.len(), 2);
        assert_eq!(
            copied.notes[1].ai_feedback.as_ref().unwrap().target,
            format!("note:{}", copied.notes[0].id)
        );
        assert_eq!(
            copied.notes[1].ai_feedback.as_ref().unwrap().rating,
            Some(AiFeedbackRating::Helpful)
        );
        assert_eq!(
            copied.notes[1].feedback_for.as_deref(),
            Some(copied.notes[0].id.as_str())
        );
        assert!(
            copied.notes[1]
                .text
                .starts_with(&format!("AI feedback for note:{}:", copied.notes[0].id))
        );
    }

    #[test]
    fn copy_remaps_feedback_reply_to_copied_request() {
        let (_source_dir, source) = git_provider();
        let (_dest_dir, dest) = git_provider();
        let dest = GitProvider::new("destination", dest.store.clone());
        let source_id = Ulid::new();
        source
            .create(
                ctx(source_id, "2026-08-26T03:00:00Z"),
                draft("linked feedback", vec![]),
            )
            .unwrap();
        let ask_id = Ulid::new();
        source
            .add_note(
                &source_id.to_string(),
                ctx(ask_id, "2026-08-26T03:01:00Z"),
                NoteKind::FeedbackNeeded,
                "Which route?".into(),
            )
            .unwrap();
        source
            .add_note_with_metadata(
                &source_id.to_string(),
                ctx(Ulid::new(), "2026-08-26T03:02:00Z"),
                NoteKind::Regular,
                NoteMetadataInput {
                    response_to: Some(ask_id.to_string()),
                    ..Default::default()
                },
                "Route A".into(),
            )
            .unwrap();
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry.register(Arc::new(dest)).unwrap();
        let copied = copy_between(
            &registry,
            TicketRef {
                connection_id: "local".into(),
                native_id: source_id.to_string(),
            },
            "destination",
            "linked-feedback-copy",
            Timestamp::new("2026-08-26T03:03:00Z"),
        )
        .unwrap();
        let ticket = registry
            .get("destination")
            .unwrap()
            .get(&copied.destination.native_id)
            .unwrap();
        assert_eq!(ticket.notes.len(), 2);
        assert_eq!(
            ticket.notes[1].response_to.as_deref(),
            Some(ticket.notes[0].id.as_str())
        );
        assert!(!ticket.feedback_needed);
    }

    #[test]
    fn feedback_ledger_reports_explicit_unsupported_capability() {
        use hotsheet_model::{AiFeedback, AiFeedbackRating, AttachmentActorRole, NoteActor};
        let (_dir, provider) = git_provider();
        let mut capabilities = provider.capabilities();
        capabilities.ai_feedback = false;
        let provider = provider.with_test_capabilities(capabilities);
        assert!(matches!(
            provider.ai_feedback_records(),
            Err(ProviderError::Unsupported {
                capability: "ai_feedback",
                ..
            })
        ));
        assert!(matches!(
            provider.rate_ai_content(
                "missing",
                Timestamp::new("2026-08-26T03:00:00Z"),
                AiFeedback {
                    target: "activity:run-1".into(),
                    rating: Some(AiFeedbackRating::Helpful),
                    explanation: None,
                },
                NoteActor {
                    role: AttachmentActorRole::Human,
                    id: Some("rater".into()),
                    on_behalf_of: None,
                },
                None,
            ),
            Err(ProviderError::Unsupported {
                capability: "ai_feedback",
                ..
            })
        ));
    }

    #[test]
    fn git_provider_reports_not_working_with_note_evidence_and_reopen_in_one_write() {
        let (_dir, provider) = git_provider();
        crate::git::command()
            .arg("-C")
            .arg(provider.store.root())
            .arg("init")
            .output()
            .unwrap();
        crate::git::command()
            .arg("-C")
            .arg(provider.store.root())
            .args(["config", "user.name", "Hot Sheet"])
            .output()
            .unwrap();
        let id = Ulid::new();
        provider
            .create(
                ctx(id, "2026-08-26T04:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "completed work".into(),
                    category: "bug".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        provider
            .update(
                &id.to_string(),
                Timestamp::new("2026-08-26T04:01:00Z"),
                ProviderPatch {
                    status: Some(Status::Completed),
                    ..ProviderPatch::default()
                },
            )
            .unwrap();
        let evidence_id = Ulid::new();
        let duplicate_evidence_id = Ulid::new();
        let result = provider
            .report_not_working(
                &id.to_string(),
                Timestamp::new("2026-08-26T04:02:00Z"),
                NotWorkingReport {
                    expected_token: Some("2026-08-26T04:01:00Z".into()),
                    note: Some((Ulid::new(), "regressed after restart".into())),
                    evidence: vec![
                        ProviderEvidence {
                            id: evidence_id,
                            filename: "../proof.txt".into(),
                            created_at: Timestamp::new("2026-08-26T04:02:00Z"),
                            bytes: b"proof".to_vec(),
                        },
                        ProviderEvidence {
                            id: duplicate_evidence_id,
                            filename: "proof.txt".into(),
                            created_at: Timestamp::new("2026-08-26T04:02:01Z"),
                            bytes: b"second proof".to_vec(),
                        },
                    ],
                },
            )
            .unwrap();
        assert_eq!(result.status, Status::NotStarted);
        assert!(result.up_next);
        let added = &result.notes[result.notes.len() - 2..];
        assert_eq!(added[0].kind, NoteKind::Activity);
        assert_eq!(
            added[0].text,
            "Hot Sheet reported as not working\nregressed after restart"
        );
        assert_eq!(added[0].summary.as_deref(), Some("Reported as not working"));
        assert_eq!(added[1].kind, NoteKind::Regular);
        assert_eq!(added[1].text, "Not working: regressed after restart");
        assert!(
            !result
                .notes
                .iter()
                .any(|note| note.text == "Status changed from Completed to Not Started")
        );
        assert_eq!(result.attachments[0].filename, "proof.txt");
        assert_eq!(result.attachments[1].filename, "proof (2).txt");
        assert_eq!(
            provider
                .attachment_bytes(&id.to_string(), &evidence_id.to_string())
                .unwrap(),
            b"proof"
        );
        assert_eq!(
            provider
                .attachment_bytes(&id.to_string(), &duplicate_evidence_id.to_string())
                .unwrap(),
            b"second proof"
        );
    }

    #[test]
    fn not_working_validation_failure_leaves_active_ticket_and_files_unchanged() {
        let (_dir, provider) = git_provider();
        let id = Ulid::new();
        provider
            .create(
                ctx(id, "2026-08-26T05:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "still in progress".into(),
                    category: "bug".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        let error = provider
            .report_not_working(
                &id.to_string(),
                Timestamp::new("2026-08-26T05:01:00Z"),
                NotWorkingReport {
                    expected_token: None,
                    note: Some((Ulid::new(), "not done".into())),
                    evidence: vec![],
                },
            )
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("only be reported for a completed, verified, or archived ticket")
        );
        let unchanged = provider.get(&id.to_string()).unwrap();
        assert_eq!(unchanged.status, Status::NotStarted);
        assert!(unchanged.notes.is_empty());
        assert!(unchanged.attachments.is_empty());
    }

    #[test]
    fn not_working_publish_failure_leaves_completed_ticket_and_prior_files_unchanged() {
        let (_dir, provider) = git_provider();
        let id = Ulid::new();
        provider
            .create(
                ctx(id, "2026-08-26T06:00:00Z"),
                ProviderDraft {
                    group: None,
                    title: "completed".into(),
                    category: "bug".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: String::new(),
                    tags: vec![],
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        provider
            .update(
                &id.to_string(),
                Timestamp::new("2026-08-26T06:01:00Z"),
                ProviderPatch {
                    status: Some(Status::Completed),
                    ..ProviderPatch::default()
                },
            )
            .unwrap();
        let evidence_id = Ulid::new();
        let conflict = provider
            .store
            .attachment_dir(&id)
            .join(evidence_id.to_string());
        std::fs::create_dir_all(&conflict).unwrap();
        std::fs::write(conflict.join("existing.txt"), b"keep").unwrap();
        let error = provider
            .report_not_working(
                &id.to_string(),
                Timestamp::new("2026-08-26T06:02:00Z"),
                NotWorkingReport {
                    expected_token: None,
                    note: Some((Ulid::new(), "regressed".into())),
                    evidence: vec![ProviderEvidence {
                        id: evidence_id,
                        filename: "proof.txt".into(),
                        created_at: Timestamp::new("2026-08-26T06:02:00Z"),
                        bytes: b"new".to_vec(),
                    }],
                },
            )
            .unwrap_err();
        assert!(error.to_string().contains("already exists"));
        let unchanged = provider.get(&id.to_string()).unwrap();
        assert_eq!(unchanged.status, Status::Completed);
        assert!(!unchanged.up_next);
        assert!(
            unchanged
                .notes
                .iter()
                .all(|note| !note.text.starts_with("Not working:"))
        );
        assert!(unchanged.attachments.is_empty());
        assert_eq!(
            std::fs::read(conflict.join("existing.txt")).unwrap(),
            b"keep"
        );
    }

    #[test]
    fn transfer_operation_id_cannot_collide_across_sources() {
        let (_source_dir, source) = git_provider();
        let destination_dir = tempfile::tempdir().unwrap();
        let destination_store =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let ids = [Ulid::new(), Ulid::new()];
        for (index, id) in ids.iter().enumerate() {
            source
                .create(
                    ctx(*id, &format!("2026-08-26T04:0{index}:00Z")),
                    ProviderDraft {
                        group: None,
                        title: format!("source {index}"),
                        category: "task".into(),
                        priority: Priority::Default,
                        status: Status::NotStarted,
                        details: String::new(),
                        tags: vec![],
                        up_next: false,
                        blocked_by: vec![],
                        transfer: None,
                        created_by: None,
                        due_on: None,
                        milestone: None,
                    },
                )
                .unwrap();
        }
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(source)).unwrap();
        registry
            .register(Arc::new(GitProvider::new(
                "destination",
                destination_store.clone(),
            )))
            .unwrap();
        let source_ref = |id: Ulid| TicketRef {
            connection_id: "local".into(),
            native_id: id.to_string(),
        };
        copy_between(
            &registry,
            source_ref(ids[0]),
            "destination",
            "shared-op",
            Timestamp::new("2026-08-26T04:03:00Z"),
        )
        .unwrap();
        let error = copy_between(
            &registry,
            source_ref(ids[1]),
            "destination",
            "shared-op",
            Timestamp::new("2026-08-26T04:04:00Z"),
        )
        .unwrap_err();
        assert!(matches!(
            error,
            TransferError::Provider(ProviderError::Conflict { .. })
        ));
        assert_eq!(destination_store.list_tickets().unwrap().len(), 1);
    }
}
