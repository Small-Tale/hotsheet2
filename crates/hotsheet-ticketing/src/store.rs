//! A concrete filesystem-backed git store: read/write/list ticket files on disk
//! (`docs/02-ticket-storage.md` §2.3). This is the direct implementation the CLI
//! uses today; an injected `FileSystem` port (see [`crate::ports`]) may wrap it once the
//! server needs fakeable I/O (HS2-4). Git runs through [`crate::git::run`] (HS2-BZD7Q4).
//!
//! Layout:
//! ```text
//! <root>/
//!   hotsheet-store.json      # metadata (prefix, id strategy, sharding)
//!   tickets/<2-char random-suffix shard>/<ULID>.md
//! ```

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use hotsheet_model::{
    Attachment, Note, NoteKind, ParseError, SCHEMA_VERSION, Ticket, Timestamp, Ulid, parse_file,
    to_file_string,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};

use crate::file_lock::FileLock;
// HS2-BZD7Q4: `git -C root <args>` exit-status and stdout queries share the one runner.
use crate::git::{stdout_at as git_stdout, succeeds_at as git_ok};

/// The store metadata file at a store root.
pub const STORE_METADATA_FILE: &str = "hotsheet-store.json";
/// Current store version. Schema 3 replaces time-prefix sharding with random-suffix
/// sharding and retains the schema-2 stale-writer ticket guard.
pub const STORE_SCHEMA_VERSION: u32 = 3;
const GUARDED_STORE_SCHEMA_V2: &str = "hotsheet/v2-guarded-tickets";
const GUARDED_STORE_SCHEMA_V3: &str = "hotsheet/v3-random-suffix-shards";
const SHARD_ID_PREFIX_2: &str = "id-prefix-2";
pub(crate) const SHARD_ID_SUFFIX_2: &str = "id-suffix-2";
const FINDER_METADATA_FILE: &str = ".DS_Store";
pub(crate) const NOTE_MUTATION_LOCK_FILE: &str = ".hotsheet-note-mutation.lock";
/// The lasting sibling lock every provider-configuration writer takes beside the store's
/// `providers.json` ([`crate::ProviderConfigRegistry`], HS2-457FGS), and beside the machine
/// registry in the home (HS2-7QPJ05).
pub(crate) const PROVIDER_CONFIG_LOCK_FILE: &str = "providers.json.lock";
/// Staged siblings of an atomic replace ([`write_file_atomically`] and the provider
/// configuration publication): a dot-file ending in `.tmp` that exists only between the
/// write and the rename, or after a crash in that window (HS2-457FGS).
const STAGED_WRITE_PATTERN: &str = ".*.tmp";
/// The store-root provider configuration that older clients kept and synced. Provider
/// configuration is per machine now (HS2-1M8E9D, [`crate::PROVIDER_CONFIG_FILE`]); the
/// legacy working file stays on disk as a seed and a rollback snapshot, untracked.
pub(crate) const LEGACY_PROVIDER_CONFIG_FILE: &str = crate::provider::PROVIDER_CONFIG_FILE;
/// HS2-HSHT2G: machine-local runtime directories that a server or CLI fills inside the
/// store after it was created: the live-state record and peaks, raw usage events,
/// recent activity, and the per-user read overlay. Their writers once each appended
/// their own ignore line after the import commit, leaving `.gitignore` uncommitted.
pub const METRICS_LOCAL_IGNORE: &str = "metrics/local/";
/// See [`METRICS_LOCAL_IGNORE`].
pub const METRICS_RAW_IGNORE: &str = "metrics/raw/";
/// See [`METRICS_LOCAL_IGNORE`].
pub const ACTIVITY_RECENT_IGNORE: &str = "activity/recent/";
/// See [`METRICS_LOCAL_IGNORE`].
pub const READ_OVERLAY_IGNORE: &str = "local/";
/// Every pattern the managed store `.gitignore` carries: host metadata, lasting
/// machine-local locks, staged atomic writes, the legacy per-machine provider
/// configuration, and the machine-local runtime directories. None of them is ticket
/// data. A new store commits them all with its first commit, so later runtime writes
/// leave `.gitignore` unchanged (HS2-HSHT2G).
pub(crate) const MANAGED_IGNORES: [&str; 10] = [
    FINDER_METADATA_FILE,
    NOTE_MUTATION_LOCK_FILE,
    PROVIDER_CONFIG_LOCK_FILE,
    STAGED_WRITE_PATTERN,
    LEGACY_PROVIDER_CONFIG_FILE,
    RESOURCE_CLAIMS_LOCK_FILE,
    METRICS_LOCAL_IGNORE,
    METRICS_RAW_IGNORE,
    ACTIVITY_RECENT_IGNORE,
    READ_OVERLAY_IGNORE,
];
/// HS2-JBF90Q: the lasting lock of the store's resource-claims registry
/// (`.hotsheet2/resource-claims.json`, which is shared). A sync once committed it.
const RESOURCE_CLAIMS_LOCK_FILE: &str = crate::claim_backends::PROJECT_REGISTRY_LOCK_FILE;
/// Machine-local files at the store root that an older client may already have
/// committed: the lasting locks (HS2-457FGS) and the legacy provider configuration
/// (HS2-1M8E9D). Sync and repository-wide commits remove them from the index while
/// keeping the working file, so a lock holder's inode is never replaced and the legacy
/// configuration stays available as a seed.
pub(crate) const LOCAL_ONLY_ROOT_FILES: [&str; 4] = [
    NOTE_MUTATION_LOCK_FILE,
    PROVIDER_CONFIG_LOCK_FILE,
    LEGACY_PROVIDER_CONFIG_FILE,
    RESOURCE_CLAIMS_LOCK_FILE,
];

struct AttachmentWriteOptions {
    metadata: hotsheet_model::AttachmentMetadata,
    preserve_updated_at: bool,
}

fn ticket_write_schema(ticket: &Ticket) -> u32 {
    if ticket.schema >= hotsheet_model::ARROW_HEAD_SCHEMA_VERSION
        || ticket.attachments.iter().any(|attachment| {
            attachment.annotations.iter().any(|annotation| {
                matches!(
                    annotation.shape.as_ref(),
                    Some(hotsheet_model::AnnotationShape::Arrow { start_head, end_head, .. })
                        if *start_head != hotsheet_model::AnnotationArrowHead::None
                            || *end_head != hotsheet_model::AnnotationArrowHead::Closed
                )
            })
        })
    {
        hotsheet_model::ARROW_HEAD_SCHEMA_VERSION
    } else if ticket.schema >= hotsheet_model::CROP_SCHEMA_VERSION
        || ticket
            .attachments
            .iter()
            .any(|attachment| attachment.crop.is_some())
    {
        hotsheet_model::CROP_SCHEMA_VERSION
    } else if ticket.schema >= hotsheet_model::INTENT_SCHEMA_VERSION
        || ticket.attachments.iter().any(|attachment| {
            attachment
                .annotations
                .iter()
                .any(|annotation| !annotation.intents.is_empty())
        })
    {
        hotsheet_model::INTENT_SCHEMA_VERSION
    } else if ticket.schema >= hotsheet_model::SHAPE_SCHEMA_VERSION
        || ticket.attachments.iter().any(|attachment| {
            attachment
                .annotations
                .iter()
                .any(|annotation| annotation.shape.is_some())
        })
    {
        hotsheet_model::SHAPE_SCHEMA_VERSION
    } else {
        SCHEMA_VERSION
    }
}

/// One gallery markup session. Crop coordinates are pixels of the immutable original;
/// annotations remain normalized to that original.
pub struct AttachmentMarkup {
    pub annotations: Vec<hotsheet_model::MediaAnnotation>,
    pub crop: Option<hotsheet_model::ImageCrop>,
}

struct MarkupChange {
    annotations: Vec<hotsheet_model::MediaAnnotation>,
    crop_change: Option<Option<hotsheet_model::ImageCrop>>,
}

/// The ticket prefix every path gives a newly created store unless asked for another one: CLI `init`,
/// `bootstrap`, `import` and `launch --create-ticket-store`, `hotsheet-migrate`, and the GUI, which
/// relies on the CLI default (HS2-WCF6NY). It matches HS1's slugs.
pub const DEFAULT_TICKET_PREFIX: &str = "HS";

/// A Git ticket store whose compatible writers require canonical serial completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ManagedCompletionMode {
    CooperativeGit,
}

/// Store metadata (`hotsheet-store.json`, `docs/02` §2.3). camelCase on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreMetadata {
    #[serde(
        serialize_with = "serialize_store_schema",
        deserialize_with = "deserialize_store_schema"
    )]
    pub schema_version: u32,
    /// Display prefix for derived slugs (e.g. `HS`); the dash is added by the slug.
    pub ticket_prefix: String,
    pub id_strategy: String,
    pub shard: String,
    /// Stable identity of this store across directory moves. Legacy metadata omits it
    /// until a linked checkout migrates the store under its registry lock.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// Explicit store-owned policy. A missing value retains ordinary completion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_completion: Option<ManagedCompletionMode>,
}

fn serialize_store_schema<S: Serializer>(version: &u32, serializer: S) -> Result<S::Ok, S::Error> {
    match *version {
        2 => serializer.serialize_str(GUARDED_STORE_SCHEMA_V2),
        STORE_SCHEMA_VERSION => serializer.serialize_str(GUARDED_STORE_SCHEMA_V3),
        version => serializer.serialize_u32(version),
    }
}

fn deserialize_store_schema<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum DiskSchema {
        Number(u32),
        Guard(String),
    }

    match DiskSchema::deserialize(deserializer)? {
        DiskSchema::Number(version) => Ok(version),
        DiskSchema::Guard(guard) if guard == GUARDED_STORE_SCHEMA_V2 => Ok(2),
        DiskSchema::Guard(guard) if guard == GUARDED_STORE_SCHEMA_V3 => Ok(STORE_SCHEMA_VERSION),
        DiskSchema::Guard(guard) => Err(de::Error::custom(format!(
            "unsupported store schema marker '{guard}'"
        ))),
    }
}

fn validate_store_schema(version: &serde_json::Value) -> Result<(), StoreError> {
    let known = version
        .as_u64()
        .is_some_and(|version| (1..=u64::from(STORE_SCHEMA_VERSION)).contains(&version))
        || version.as_str() == Some(GUARDED_STORE_SCHEMA_V2)
        || version.as_str() == Some(GUARDED_STORE_SCHEMA_V3);
    if !known {
        return Err(StoreError::UpgradeRequired {
            format: "ticket store",
            found: version.to_string(),
            supported: GUARDED_STORE_SCHEMA_V3.to_string(),
        });
    }
    Ok(())
}

/// Validate and upcase a ticket display prefix (HS2-8QJ6W3): 2 to 16 ASCII letters or
/// digits starting with a letter, the shape the clients link as a slug
/// (`[A-Z][A-Z0-9]{1,15}-…`). Surrounding whitespace is ignored.
pub fn normalize_ticket_prefix(prefix: &str) -> Result<String, StoreError> {
    let upper = prefix.trim().to_ascii_uppercase();
    let valid = (2..=16).contains(&upper.len())
        && upper.starts_with(|c: char| c.is_ascii_uppercase())
        && upper
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
    if valid {
        Ok(upper)
    } else {
        Err(StoreError::InvalidTicketPrefix(prefix.trim().to_owned()))
    }
}

impl StoreMetadata {
    /// Default metadata for a new store with the given display prefix.
    pub fn new(ticket_prefix: impl Into<String>) -> Self {
        Self {
            schema_version: STORE_SCHEMA_VERSION,
            ticket_prefix: ticket_prefix.into(),
            id_strategy: "ulid".to_string(),
            shard: SHARD_ID_SUFFIX_2.to_string(),
            instance_id: Some(Ulid::new().to_string()),
            managed_completion: None,
        }
    }

    pub(crate) fn validate_for_initialization(&self) -> Result<(), StoreError> {
        validate_store_schema(&serde_json::Value::from(self.schema_version))?;
        self.validate_instance_id()
    }

    fn validate_instance_id(&self) -> Result<(), StoreError> {
        if let Some(id) = &self.instance_id
            && id.parse::<Ulid>().is_err()
        {
            return Err(StoreError::InvalidStoreIdentity(id.clone()));
        }
        Ok(())
    }
}

impl From<crate::store_git::AdmissionError> for StoreError {
    fn from(error: crate::store_git::AdmissionError) -> Self {
        Self::Admission(Box::new(error))
    }
}

/// An error reading or writing the store.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{0}")]
    InvalidAnnotations(&'static str),
    #[error("{0}")]
    InvalidFeedbackResponse(&'static str),
    #[error(
        "{MANAGED_COMPLETION_REQUIRED}: {slug} requires verified serial completion on its canonical Git store"
    )]
    ManagedCompletionRequired { slug: String },
    #[error(
        "{MANAGED_LIFECYCLE_UNSUPPORTED}: this lifecycle operation is unavailable for managed ticket {slug}"
    )]
    ManagedLifecycleUnsupported { slug: String },
    /// HS2-K6KG1T: a started phase was requested for a ticket that is not Started. Since
    /// HS2-QZVKDV a phase alone starts Not Started and Backlog work, so this is a closed
    /// ticket, or a phase beside a status other than Started.
    #[error(
        "{slug} is {status}, not Started, so it has no started phase. Set the status to started in the same edit, or claim it, which starts it."
    )]
    StartedPhaseRequiresStarted { slug: String, status: &'static str },
    /// HS2-NMZX5D: the actor's latest claim was lost, even if its notice was acknowledged.
    #[error("{slug}: cannot record work progress{detail}")]
    ClaimLostAfterSync { slug: String, detail: String },
    /// A requested ticket group name failed validation (HS2-PDSHNN).
    #[error(transparent)]
    InvalidGroupName(#[from] hotsheet_model::GroupNameError),
    /// A group was named by text where only an id is accepted: a store or connection
    /// with no project group registry (HS2-9KZSD4).
    #[error("group names need a project checkout with a group registry; '{0}' is not a group id")]
    GroupRegistryRequired(String),
    /// A requested ticket milestone or due date failed validation (HS2-A820C1).
    #[error(transparent)]
    MilestoneLink(#[from] hotsheet_model::MilestoneLinkError),
    #[error(transparent)]
    ImageCrop(#[from] crate::image_crop::ImageCropError),
    /// An attachment filename is not one safe path component, so it cannot be joined
    /// onto the ticket's attachment directory (HS2-SY15VS).
    #[error("attachment {attachment_id} has an unsafe filename: {reason}")]
    UnsafeAttachmentFilename {
        attachment_id: Ulid,
        reason: &'static str,
    },
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{operation} {path}: {source}")]
    IoAt {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("not a Hot Sheet store (no hotsheet-store.json at {0}); run `hotsheet init` first")]
    NotAStore(PathBuf),
    #[error("invalid hotsheet-store.json: {0}")]
    Metadata(#[from] serde_json::Error),
    #[error("invalid Hot Sheet store instance id '{0}'")]
    InvalidStoreIdentity(String),
    #[error("invalid ticket prefix '{0}': use 2 to 16 letters or digits, starting with a letter")]
    InvalidTicketPrefix(String),
    /// HS2-WJF0D8: the claim backend a store's tickets are bound to could not be reached
    /// and its configuration fails closed; nothing was claimed or renewed.
    #[error("claim_backend_unreachable: {0}")]
    ClaimBackendUnreachable(String),
    #[error(
        "This {format} was created by a newer version of Hot Sheet 2 and cannot be opened by this version. Update Hot Sheet 2 to open it (found {found}, supported through {supported})."
    )]
    UpgradeRequired {
        format: &'static str,
        found: String,
        supported: String,
    },
    #[error(
        "store format activation required: schema {found} must be explicitly migrated to {target} before writing; stop older Hot Sheet 2 processes, announce the compatibility break, then run `hotsheet-cli activate-format --acknowledge-pre-release-breakage`"
    )]
    FormatActivationRequired { found: u32, target: u32 },
    #[error(
        "ticket store is awaiting history-rewrite recovery; preserve local work, re-clone or reset to origin, then run `hotsheet-cli checkout compact <source> <project> --recover` before writing again"
    )]
    CompactionRecoveryRequired,
    #[error(
        "an unpublished attachment repair was interrupted; run `hotsheet-cli sync --recover-attachment-repair` before writing tickets"
    )]
    AttachmentRepairRecoveryRequired,
    #[error("parsing ticket {path}: {source}")]
    Parse { path: PathBuf, source: ParseError },
    #[error(
        "store schema {found} is newer than this writer supports ({supported}); update Hot Sheet before modifying it"
    )]
    UnsupportedStoreSchema { found: u32, supported: u32 },
    #[error("git {0}")]
    Git(String),
    /// The store's Git owner or role does not admit it here (HS2-726EXJ).
    #[error(transparent)]
    Admission(Box<crate::store_git::AdmissionError>),
    /// A human tried to rewrite an AI's FEEDBACK NEEDED prompt; a reply must be a new note.
    #[error(
        "note {0} is an AI FEEDBACK NEEDED request; reply with a new note instead of editing it"
    )]
    FeedbackNoteEdit(String),
    #[error("feedback_draft is local-only and cannot replace a persisted note kind")]
    InvalidNoteKindEdit,
}

/// Stable refusal for ordinary writes to a managed store's completion state.
pub const MANAGED_COMPLETION_REQUIRED: &str = "managed_completion_required";
const MANAGED_LIFECYCLE_UNSUPPORTED: &str = "managed_lifecycle_unsupported";

impl StoreError {
    /// Stable error code for a refusal from the managed ticket authority.
    pub fn managed_lifecycle_code(&self) -> Option<&'static str> {
        match self {
            Self::ManagedCompletionRequired { .. } => Some(MANAGED_COMPLETION_REQUIRED),
            Self::ManagedLifecycleUnsupported { .. } => Some(MANAGED_LIFECYCLE_UNSUPPORTED),
            _ => None,
        }
    }

    /// Match an underlying filesystem kind regardless of whether the error has
    /// path/operation context attached.
    pub fn is_io_kind(&self, kind: std::io::ErrorKind) -> bool {
        match self {
            Self::Io(source) | Self::IoAt { source, .. } => source.kind() == kind,
            _ => false,
        }
    }
}

/// A ticket file that could not be parsed during a resilient enumeration
/// ([`FsStore::list_tickets_resilient`]). Surfaced instead of aborting the whole
/// scan so a single bad file can never hide every healthy ticket (HS2-PRVPCQ).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorruptTicket {
    /// The on-disk path of the unparseable file.
    pub path: PathBuf,
    /// The ticket id recovered from the filename stem (or, failing that, the
    /// frontmatter `id:` line), if it is still a valid ULID.
    pub id: Option<Ulid>,
    /// The slug recovered from a readable frontmatter `slug:` line, if any.
    pub slug: Option<String>,
    /// A human-readable description of why the file could not be read/parsed.
    pub error: String,
    /// Stable recovery class. An upgrade boundary is not damaged content.
    pub error_code: &'static str,
}

/// The result of a resilient store enumeration ([`FsStore::list_tickets_resilient`]):
/// every healthy ticket plus a separate report of the files that failed to parse.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreListing {
    /// The healthy tickets, sorted by id (≈ creation order).
    pub tickets: Vec<Ticket>,
    /// The files that could not be parsed, sorted by path. Empty for a clean store.
    pub corrupt: Vec<CorruptTicket>,
}

/// Evidence payload prepared for an all-or-nothing ticket mutation.
#[derive(Debug, Clone)]
pub struct AtomicAttachment {
    pub id: Ulid,
    pub filename: String,
    pub created_at: Timestamp,
    pub bytes: Vec<u8>,
}

impl AtomicAttachment {
    pub fn sanitized_filename(&self) -> String {
        attachment_filename(&self.filename)
    }
}

/// Reduce a caller-supplied name to the one safe path component the ticket file
/// stores: the text after the last `/` or `\`, or `attachment` when nothing safe
/// remains, so a writer can never persist a name the parser refuses (HS2-SY15VS).
fn attachment_filename(filename: &str) -> String {
    let base = filename.rsplit(['/', '\\']).next().unwrap_or_default();
    hotsheet_model::safe_attachment_component(base)
        .unwrap_or("attachment")
        .to_string()
}

fn unique_attachment_filename<'a>(
    filename: &str,
    existing: impl IntoIterator<Item = &'a str>,
) -> String {
    let filename = attachment_filename(filename);
    let used = existing
        .into_iter()
        .map(|name| name.to_lowercase())
        .collect::<std::collections::HashSet<_>>();
    if !used.contains(&filename.to_lowercase()) {
        return filename;
    }
    let path = Path::new(&filename);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("attachment");
    let extension = path.extension().and_then(|value| value.to_str());
    for sequence in 2_u64.. {
        let candidate = match extension {
            Some(extension) => format!("{stem} ({sequence}).{extension}"),
            None => format!("{stem} ({sequence})"),
        };
        if !used.contains(&candidate.to_lowercase()) {
            return candidate;
        }
    }
    unreachable!()
}

/// A filesystem-backed store rooted at a directory.
#[derive(Debug, Clone)]
pub struct FsStore {
    root: PathBuf,
    push_after_commit: bool,
    defer_autocommit: bool,
    background_autocommit: bool,
    #[cfg(test)]
    background_push_observer: Option<BackgroundPushObserver>,
}

#[cfg(test)]
#[derive(Debug, Clone)]
struct BackgroundPushObserver {
    spawned: std::sync::Arc<std::sync::Barrier>,
    finished: std::sync::Arc<std::sync::Barrier>,
}

impl FsStore {
    /// Initialize a new store at `root` (creates `tickets/` and writes metadata).
    /// Idempotent on the directory; updates settings but preserves its durable identity.
    pub fn init(root: impl Into<PathBuf>, meta: &StoreMetadata) -> Result<Self, StoreError> {
        let root = root.into();
        let path = root.join(STORE_METADATA_FILE);
        let mut meta = meta.clone();
        // HS2-0JBGAT: init is not permission to downgrade an unknown persisted format.
        // Validate both inputs before even creating the ticket directory.
        meta.validate_for_initialization()?;
        if path.is_file() {
            let existing = Self::open_without_maintenance(&root)?.metadata()?;
            if existing.instance_id.is_some() {
                meta.instance_id = existing.instance_id;
            }
            if existing.managed_completion.is_some() {
                meta.managed_completion = existing.managed_completion;
            }
        }
        meta.instance_id
            .get_or_insert_with(|| Ulid::new().to_string());
        meta.validate_instance_id()?;
        let json = serde_json::to_string_pretty(&meta)?;
        fs::create_dir_all(root.join("tickets"))?;
        write_file_atomically(&path, format!("{json}\n").as_bytes())?;
        let store = Self {
            root,
            push_after_commit: true,
            defer_autocommit: false,
            background_autocommit: false,
            #[cfg(test)]
            background_push_observer: None,
        };
        store.ensure_managed_gitignore()?;
        Ok(store)
    }

    /// Open a supported store, validating metadata before maintaining managed Git files.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let store = Self::open_without_maintenance(root)?;
        // HS2-3XH76F: even an ordinary read must not maintain a newer or malformed store.
        store.metadata()?;
        if let Err(error) = store.ensure_managed_gitignore() {
            tracing::warn!(error = %error, "could not maintain store .gitignore");
        }
        Ok(store)
    }

    /// Open for diagnostics without validating metadata, maintaining Git files or writing state.
    /// Call [`Self::metadata`] when the operation requires a supported store format.
    /// Mutation methods remain available; callers of this constructor own their use.
    pub fn open_without_maintenance(root: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let root = root.into();
        if !root.join(STORE_METADATA_FILE).is_file() {
            return Err(StoreError::NotAStore(root));
        }
        Ok(Self {
            root,
            push_after_commit: true,
            defer_autocommit: false,
            background_autocommit: false,
            #[cfg(test)]
            background_push_observer: None,
        })
    }

    /// Let an owning service publish commits itself (for example, the server's
    /// coalescing fetch/rebase/push loop) instead of launching a per-write push.
    #[must_use]
    pub fn with_deferred_push(mut self) -> Self {
        self.push_after_commit = false;
        self
    }

    /// Write through the normal mutation APIs without committing each ticket. The caller
    /// must commit the touched paths after the batch, including when a later item fails.
    #[must_use]
    pub fn with_deferred_autocommit(mut self) -> Self {
        self.defer_autocommit = true;
        self
    }

    /// Commit each mutation on a process-wide background committer instead of the
    /// calling thread (HS2-0DH8ZS). A long-running server uses this so an API request
    /// returns once the ticket file is written; the path-scoped git commit follows
    /// moments later, coalesced with any other queued commits. Call
    /// [`flush_background_commits`] before exiting or when a caller must observe the
    /// commit.
    #[must_use]
    pub fn with_background_autocommit(mut self) -> Self {
        self.background_autocommit = true;
        self
    }

    #[cfg(all(test, unix))]
    fn with_background_push_observer(mut self, observer: BackgroundPushObserver) -> Self {
        self.background_push_observer = Some(observer);
        self
    }

    /// The store root directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Keep host-generated Finder metadata, lasting machine-local locks, and staged
    /// atomic writes out of every store directory ([`MANAGED_IGNORES`]). The plain
    /// filename patterns apply recursively, including inside legacy and current
    /// attachment layouts.
    pub(crate) fn ensure_managed_gitignore(&self) -> Result<(), StoreError> {
        if let Some((path, content)) = self.plan_managed_gitignore() {
            fs::write(path, content)?;
        }
        Ok(())
    }

    /// Read the proposed managed-ignore update without maintaining the store.
    /// Callers previewing a normal open must check the store metadata first.
    pub fn plan_managed_gitignore(&self) -> Option<(PathBuf, String)> {
        let path = self.root.join(".gitignore");
        let existing = fs::read_to_string(&path).unwrap_or_default();
        let mut content = existing.clone();
        for managed in MANAGED_IGNORES {
            if content.lines().any(|line| line.trim() == managed) {
                continue;
            }
            if !content.is_empty() && !content.ends_with('\n') {
                content.push('\n');
            }
            content.push_str(managed);
            content.push('\n');
        }
        (content != existing).then_some((path, content))
    }

    /// Bring the managed `.gitignore` up to date and commit that one file when it differs
    /// from `HEAD`, without pushing. Hot Sheet owns this file: a backup step runs this
    /// first so a store that an older build left with an uncommitted ignore line is not
    /// refused for a change of Hot Sheet's own making (HS2-HSHT2G). Returns whether a
    /// commit was made.
    pub fn commit_ignore_rules(&self) -> Result<bool, StoreError> {
        self.ensure_managed_gitignore()?;
        let ignore = self.root.join(".gitignore");
        // HS2-FRDG6E: backup preparation may be the first commit after CLI init.
        // Keep unrelated working-tree and index changes for the readiness check.
        let initial_paths = [
            ignore.clone(),
            self.root.join(".gitattributes"),
            self.root.join(STORE_METADATA_FILE),
        ];
        self.clone().with_deferred_push().autocommit_impl(
            "Update Hot Sheet store ignore rules",
            Some(std::slice::from_ref(&ignore)),
            Some(&initial_paths),
            false,
        )
    }

    /// Keep a ticket read–revise–write sequence together across processes.
    /// The file remains at the store root for git-backed and standalone stores alike;
    /// it is ignored by Git and never removed, so waiters cannot lock different inodes.
    ///
    /// The lock is re-entrant on the thread that holds it (HS2-A8TTD7): a nested
    /// transaction on the same store joins the outer one instead of waiting on itself, so
    /// a multi-ticket operation can hold the store across several single-ticket ops.
    pub fn with_ticket_transaction<T, E: From<StoreError>>(
        &self,
        operation: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let key = crate::store_transactions::lock_key(&self.root);
        if crate::store_transactions::held_by_this_thread(&key) {
            let scope = pending_commits::Scope::enter();
            let result = operation();
            // A nested level never owns jobs; the outermost transaction runs them.
            for job in scope.finish() {
                job.run();
            }
            return result;
        }
        self.ensure_compaction_recovered().map_err(E::from)?;
        self.ensure_managed_gitignore().map_err(E::from)?;
        let lock = lock_note_mutation(&self.root).map_err(E::from)?;
        let held = crate::store_transactions::Held::enter(key);
        self.ensure_compaction_recovered().map_err(E::from)?;
        // Commits produced inside the transaction run after the store-wide lock is
        // released (HS2-0DH8ZS): a git commit can take hundreds of milliseconds on a large
        // store (seconds under index contention), and holding the mutation lock across it
        // convoys every other writer process behind this one.
        let scope = pending_commits::Scope::enter();
        let result = operation();
        drop(held);
        drop(lock);
        for job in scope.finish() {
            job.run();
        }
        result
    }

    /// Hold two stores in a stable order for copy and move operations. A store
    /// paired with itself takes one lock, avoiding a self-deadlock.
    pub fn with_store_pair_transaction<T, E: From<StoreError>>(
        &self,
        other: &FsStore,
        operation: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        let first =
            hotsheet_sync::paths::canonicalize(&self.root).unwrap_or_else(|_| self.root.clone());
        let second =
            hotsheet_sync::paths::canonicalize(&other.root).unwrap_or_else(|_| other.root.clone());
        match first.cmp(&second) {
            std::cmp::Ordering::Less => {
                self.with_ticket_transaction(|| other.with_ticket_transaction(operation))
            }
            std::cmp::Ordering::Greater => {
                other.with_ticket_transaction(|| self.with_ticket_transaction(operation))
            }
            std::cmp::Ordering::Equal => self.with_ticket_transaction(operation),
        }
    }

    /// Read the store metadata.
    pub fn metadata(&self) -> Result<StoreMetadata, StoreError> {
        let path = self.root.join(STORE_METADATA_FILE);
        let text = fs::read_to_string(&path).map_err(|source| StoreError::IoAt {
            operation: "reading store metadata",
            path,
            source,
        })?;
        let value: serde_json::Value = serde_json::from_str(&text)?;
        if let Some(version) = value.get("schemaVersion") {
            validate_store_schema(version)?;
        }
        let metadata: StoreMetadata = serde_json::from_value(value)?;
        metadata.validate_instance_id()?;
        Ok(metadata)
    }

    /// Assign an identity to a legacy store once, under the store's writer lock. The
    /// metadata is committed with the store so a later Git clone or move retains it.
    pub fn ensure_instance_id(&self) -> Result<String, StoreError> {
        self.with_ticket_transaction(|| {
            let mut metadata = self.metadata()?;
            let path = self.root.join(STORE_METADATA_FILE);
            if let Some(id) = metadata.instance_id {
                // Also retries publication if an earlier write reached disk but its
                // Git commit failed before the checkout link could be recorded.
                self.autocommit_paths("Initialize Hot Sheet store identity", &[path])?;
                return Ok(id);
            }
            let id = Ulid::new().to_string();
            metadata.instance_id = Some(id.clone());
            let json = serde_json::to_string_pretty(&metadata)?;
            write_file_atomically(&path, format!("{json}\n").as_bytes())?;
            self.autocommit_paths("Initialize Hot Sheet store identity", &[path])?;
            Ok(id)
        })
    }

    /// Change the display prefix that slugs of tickets created from now on use
    /// (HS2-8QJ6W3). Existing tickets keep the slug recorded when they were created, so
    /// references to them stay valid. The prefix is upcased and validated, every other
    /// metadata field (including the store identity) is preserved, and the change is
    /// committed with the store. Setting the current prefix again writes nothing.
    pub fn set_ticket_prefix(&self, prefix: &str) -> Result<StoreMetadata, StoreError> {
        let prefix = normalize_ticket_prefix(prefix)?;
        self.with_ticket_transaction(|| {
            let mut metadata = self.metadata()?;
            if metadata.ticket_prefix == prefix {
                return Ok(metadata);
            }
            let path = self.root.join(STORE_METADATA_FILE);
            metadata.ticket_prefix = prefix.clone();
            let json = serde_json::to_string_pretty(&metadata)?;
            write_file_atomically(&path, format!("{json}\n").as_bytes())?;
            self.autocommit_paths(&format!("Set ticket prefix to {prefix}"), &[path])?;
            Ok(metadata)
        })
    }

    /// Declare the store's managed completion policy (HS2-K4NXF9). Only the commissioning
    /// path calls this, after it verified the receiving remotes. Repeating the current
    /// policy changes nothing.
    pub fn set_managed_completion(
        &self,
        mode: ManagedCompletionMode,
    ) -> Result<StoreMetadata, StoreError> {
        self.with_ticket_transaction(|| {
            let mut metadata = self.metadata()?;
            if metadata.managed_completion == Some(mode) {
                return Ok(metadata);
            }
            let path = self.root.join(STORE_METADATA_FILE);
            metadata.managed_completion = Some(mode);
            let json = serde_json::to_string_pretty(&metadata)?;
            write_file_atomically(&path, format!("{json}\n").as_bytes())?;
            self.autocommit_paths("Commission managed completion", &[path])?;
            Ok(metadata)
        })
    }

    /// The on-disk path for a ticket id. Current stores use the final two random ULID
    /// characters; an existing legacy prefix path remains readable until activation.
    pub fn ticket_path(&self, id: &Ulid) -> PathBuf {
        let suffix = self.ticket_path_for_shard(id, SHARD_ID_SUFFIX_2);
        if suffix.exists() {
            return suffix;
        }
        let prefix = self.ticket_path_for_shard(id, SHARD_ID_PREFIX_2);
        if prefix.exists() {
            return prefix;
        }
        if self
            .metadata()
            .is_ok_and(|metadata| metadata.shard == SHARD_ID_PREFIX_2)
        {
            prefix
        } else {
            suffix
        }
    }

    fn ticket_path_for_shard(&self, id: &Ulid, shard: &str) -> PathBuf {
        let id = id.to_string();
        let shard_name = match shard {
            SHARD_ID_PREFIX_2 => &id[..2],
            SHARD_ID_SUFFIX_2 => &id[id.len() - 2..],
            _ => &id[id.len() - 2..],
        };
        self.root
            .join("tickets")
            .join(shard_name)
            .join(format!("{id}.md"))
    }

    /// Write a ticket file (creating its shard directory), returning the path.
    ///
    /// Legacy prefix-sharded stores remain readable, but require explicit format
    /// activation before a current writer can mutate them. This prevents a stale
    /// process and a current process from creating two paths for the same ticket.
    pub fn write_ticket(&self, ticket: &Ticket) -> Result<PathBuf, StoreError> {
        self.ensure_current_writer_format()?;
        self.write_ticket_unchecked(ticket)
    }

    fn write_ticket_unchecked(&self, ticket: &Ticket) -> Result<PathBuf, StoreError> {
        let path = self.ticket_path(&ticket.id);
        self.write_ticket_unchecked_at(ticket, path)
    }

    fn write_ticket_unchecked_at(
        &self,
        ticket: &Ticket,
        path: PathBuf,
    ) -> Result<PathBuf, StoreError> {
        let mut normalized = ticket.clone();
        normalized.schema = ticket_write_schema(&normalized);
        if !normalized.status.is_active() {
            normalized.up_next = false;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|source| StoreError::IoAt {
                operation: "creating ticket directory",
                path: parent.to_path_buf(),
                source,
            })?;
        }
        write_file_atomically(&path, to_file_string(&normalized).as_bytes()).map_err(|source| {
            StoreError::IoAt {
                operation: "writing ticket",
                path: path.clone(),
                source,
            }
        })?;
        self.announce_ticket_write(&path);
        Ok(path)
    }

    /// HS2-WMTD66: once a ticket file is durable, wake this store's long-lived local waiters
    /// directly as well (coordination `next` and the worker view), so a waiter whose proven
    /// file-event stream has since fallen behind still reads the claim, release or edit.
    /// The channel is keyed by the store's `tickets` directory, which every coordination pool
    /// selecting this store binds. Best-effort: it never fails or blocks the write.
    fn announce_ticket_write(&self, path: &Path) {
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            hotsheet_sync::wake::WakeChannel::for_path(&self.root.join("tickets")).notify(name);
        }
    }

    fn ensure_current_writer_format(&self) -> Result<(), StoreError> {
        self.ensure_compaction_recovered()?;
        let metadata = self.metadata()?;
        if metadata.schema_version > STORE_SCHEMA_VERSION {
            return Err(StoreError::UnsupportedStoreSchema {
                found: metadata.schema_version,
                supported: STORE_SCHEMA_VERSION,
            });
        }
        if metadata.schema_version == STORE_SCHEMA_VERSION && metadata.shard == SHARD_ID_SUFFIX_2 {
            return Ok(());
        }
        // Keep an already-running schema-2 store writable until its owner chooses the
        // explicit activation boundary. Both old and current processes then continue
        // using the same prefix path; merely rebuilding a client cannot split a ticket
        // across prefix and suffix shards.
        if metadata.schema_version == 2 && metadata.shard == SHARD_ID_PREFIX_2 {
            return Ok(());
        }

        Err(StoreError::FormatActivationRequired {
            found: metadata.schema_version,
            target: STORE_SCHEMA_VERSION,
        })
    }

    fn ensure_compaction_recovered(&self) -> Result<(), StoreError> {
        if crate::sync_attachment_repair::repair_pending(&self.root) {
            return Err(StoreError::AttachmentRepairRecoveryRequired);
        }
        if crate::repository_compaction::recovery_required(&self.root) {
            return Err(StoreError::CompactionRecoveryRequired);
        }
        Ok(())
    }

    /// Explicitly activate the current pre-release format after the caller has
    /// announced the compatibility boundary and stopped older writers.
    ///
    /// HS2-F8WJG2: the whole migration runs under the store's ticket lock, the one every
    /// read–revise–write takes, so a current writer waits and then edits the migrated copy
    /// instead of an old path the migration is about to delete.
    pub fn activate_current_format(&self) -> Result<(), StoreError> {
        self.with_ticket_transaction(|| self.activate_current_format_locked())
    }

    fn activate_current_format_locked(&self) -> Result<(), StoreError> {
        self.ensure_compaction_recovered()?;
        let mut metadata = self.metadata()?;
        if metadata.schema_version > STORE_SCHEMA_VERSION {
            return Err(StoreError::UnsupportedStoreSchema {
                found: metadata.schema_version,
                supported: STORE_SCHEMA_VERSION,
            });
        }
        if metadata.schema_version == STORE_SCHEMA_VERSION && metadata.shard == SHARD_ID_SUFFIX_2 {
            return Ok(());
        }

        // Write each healthy ticket to its random-suffix destination before removing
        // its old prefix path. Corrupt files remain exactly where they were so the
        // recovery UI can still diagnose them. The metadata marker is written last,
        // making an interrupted migration safely repeatable.
        for source in self.ticket_file_paths()? {
            let Ok(ticket) = self.read_ticket_at(&source) else {
                continue;
            };
            #[cfg(test)]
            activation_test_hooks::after_read();
            let destination = self.ticket_path_for_shard(&ticket.id, SHARD_ID_SUFFIX_2);
            if source != destination && destination.exists() {
                // HS2-F8WJG2: an interrupted run left both copies. Readers and writers
                // prefer the suffix copy (`ticket_path`), so every edit since then is
                // there: keep it and drop only the stale legacy copy. An unreadable suffix
                // copy keeps both files untouched for recovery.
                if self.read_ticket_at(&destination).is_err() {
                    continue;
                }
            } else {
                self.write_ticket_unchecked_at(&ticket, destination.clone())?;
            }
            if source != destination {
                fs::remove_file(&source).map_err(|source_error| StoreError::IoAt {
                    operation: "removing migrated ticket path",
                    path: source.clone(),
                    source: source_error,
                })?;
                if let Some(parent) = source.parent() {
                    let _ = fs::remove_dir(parent); // best-effort cleanup
                }
            }
        }
        metadata.schema_version = STORE_SCHEMA_VERSION;
        metadata.shard = SHARD_ID_SUFFIX_2.to_string();
        let json = serde_json::to_string_pretty(&metadata)?;
        // HS2-F8WJG2: replace the metadata atomically, so a crash leaves the old or the new
        // file, never a truncated one that makes the store unopenable.
        let path = self.root.join(STORE_METADATA_FILE);
        write_file_atomically(&path, format!("{json}\n").as_bytes()).map_err(|source| {
            StoreError::IoAt {
                operation: "writing store metadata",
                path,
                source,
            }
        })
    }

    /// Write a ticket, then **auto-commit** the change to the store's git repo and
    /// best-effort push it (HS2-VJD1W4) — so a mutation never leaves the store dirty and
    /// unshared, which matters for the headless `work` loop and multi-worker sync. The
    /// commit is best-effort: the write is what must succeed, so a git failure warns but
    /// doesn't fail the op. The mutating `ops` all go through here; `write_ticket` stays
    /// bare for bulk writers (import) that do their own single commit.
    pub fn write_ticket_committing(&self, ticket: &Ticket) -> Result<PathBuf, StoreError> {
        self.write_ticket_with_paths_committing(ticket, &[])
    }

    /// Replace several tickets as one mutation with one commit (HS2-8CDFKR). Each pair is
    /// `(before, after)`: when a write fails, the tickets already written are restored
    /// from `before`, so a group rename never lands on only part of its members.
    pub fn write_ticket_changes_committing(
        &self,
        changes: &[(Ticket, Ticket)],
        message: &str,
    ) -> Result<(), StoreError> {
        let mut paths = Vec::with_capacity(changes.len() + 1);
        for (written, (_, after)) in changes.iter().enumerate() {
            match self.write_ticket(after) {
                Ok(path) => paths.push(path),
                Err(error) => {
                    for (before, _) in &changes[..written] {
                        // Best effort: the original failure is what the caller must see.
                        let _ = self.write_ticket(before);
                    }
                    return Err(error);
                }
            }
        }
        if self.defer_autocommit || paths.is_empty() {
            return Ok(());
        }
        paths.push(self.root.join(".gitignore"));
        let job = CommitJob {
            store: self.clone(),
            message: message.to_owned(),
            paths,
        };
        if let Some(job) = pending_commits::defer(job) {
            job.run();
        }
        Ok(())
    }

    pub(crate) fn write_ticket_with_paths_committing(
        &self,
        ticket: &Ticket,
        extra_paths: &[PathBuf],
    ) -> Result<PathBuf, StoreError> {
        let path = self.write_ticket(ticket)?;
        // HS2-WJF0D8: a write that ended a claim releases its claim-backend marker.
        crate::claim_gate::after_write(self, ticket);
        if self.defer_autocommit {
            return Ok(path);
        }
        let status = serde_json::to_value(ticket.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "update".into());
        let msg = format!("{}: {status} — {}", ticket.slug, ticket.title);
        let mut paths = Vec::with_capacity(extra_paths.len() + 2);
        paths.push(path.clone());
        paths.push(self.root.join(".gitignore"));
        paths.extend_from_slice(extra_paths);
        let job = CommitJob {
            store: self.clone(),
            message: msg,
            paths,
        };
        // Inside a ticket transaction the commit waits until the store lock is released.
        if let Some(job) = pending_commits::defer(job) {
            job.run();
        }
        Ok(path)
    }

    /// Stage everything, commit with `message`, and launch a best-effort push. No-op when no
    /// repository owns the store or `HOTSHEET_NO_AUTOCOMMIT` is set. A designated root
    /// stages and commits only its own directory and never pushes (HS2-V6JEBR). Returns whether a
    /// commit was actually made. Falls back to a bot identity when the repo has none
    /// configured, so a fresh/CI checkout still commits.
    pub fn autocommit(&self, message: &str) -> Result<bool, StoreError> {
        self.autocommit_impl(message, None, None, false)
    }

    /// Commit only the paths touched by one bounded mutation. Unrelated working-tree
    /// changes remain unstaged and do not force Git to inspect every ticket file.
    pub fn autocommit_paths(&self, message: &str, paths: &[PathBuf]) -> Result<bool, StoreError> {
        self.autocommit_impl(message, Some(paths), None, false)
    }

    /// Save any selected Trash content that has yet to reach history (HS2-8RN05P).
    /// The deletion commit owns publication. An unfinished integration blocks this
    /// step because deferred commits cannot recover a file after it is removed.
    pub(crate) fn preserve_trash_history(&self, paths: &[PathBuf]) -> Result<(), StoreError> {
        let mut initial_paths = paths.to_vec();
        initial_paths.extend([
            self.root.join(".gitignore"),
            self.root.join(".gitattributes"),
            self.root.join(STORE_METADATA_FILE),
        ]);
        self.clone().with_deferred_push().autocommit_impl(
            "Preserve pending files before emptying Trash",
            Some(paths),
            Some(&initial_paths),
            true,
        )?;
        Ok(())
    }

    /// Queue one path-scoped Git commit without waiting for Git on the caller's thread.
    /// The process-wide committer may combine it with other queued jobs for this store;
    /// call [`flush_background_commits`] when the commit must be observable, including
    /// before server shutdown. As with ordinary mutation commits, Git errors are
    /// best-effort and do not undo ticket files already written.
    pub fn queue_autocommit_paths(&self, message: &str, paths: &[PathBuf]) {
        CommitJob {
            store: self.clone().with_background_autocommit(),
            message: message.to_owned(),
            paths: paths.to_vec(),
        }
        .run();
    }

    fn autocommit_impl(
        &self,
        message: &str,
        paths: Option<&[PathBuf]>,
        initial_paths: Option<&[PathBuf]>,
        require_history: bool,
    ) -> Result<bool, StoreError> {
        if std::env::var_os("HOTSHEET_NO_AUTOCOMMIT").is_some() {
            return Ok(false);
        }
        // HS2-V6JEBR: the owning repository decides, not the presence of `<root>/.git`.
        // A designated root commits only its own paths into the enclosing repository; a
        // store no repository owns has nothing to commit into.
        let designated = match self.git_owner() {
            crate::store_git::StoreGitOwner::Owned { .. } => false,
            crate::store_git::StoreGitOwner::Designated { .. } => true,
            crate::store_git::StoreGitOwner::Unavailable { reason }
                if self.root.join(".git").exists() =>
            {
                return Err(StoreError::Git(reason));
            }
            _ => return Ok(false),
        };
        retry_autocommit(
            || {
                // Git locks each subcommand, not the stage/check/commit sequence. A
                // second Hot Sheet writer can otherwise replace the shared index
                // after `git add`, making `diff --cached` report a false no-op.
                let _lock = self.lock_autocommit()?;
                self.autocommit_attempt(message, paths, initial_paths, designated, require_history)
            },
            std::thread::sleep,
            20,
        )
    }

    /// Serialize one complete local Git transaction across processes and aliases of
    /// this store. The OS releases the lock if a writer exits unexpectedly. The file
    /// lives in Git's private directory and is never staged as ticket content.
    fn lock_autocommit(&self) -> Result<FileLock, StoreError> {
        lock_git_transaction(&self.root)
    }

    fn autocommit_attempt(
        &self,
        message: &str,
        paths: Option<&[PathBuf]>,
        initial_paths: Option<&[PathBuf]>,
        designated: bool,
        require_history: bool,
    ) -> Result<bool, StoreError> {
        // Queued jobs may have waited behind a history rewrite (HS2-RFJ1GN).
        self.ensure_compaction_recovered()?;
        // HS2-QR1K8R: never commit onto the detached `HEAD` of an unfinished rebase, or
        // into a merge. The file is saved; the next sync cycle continues the replay
        // when nothing conflicts and commits it on the branch.
        if crate::sync_health::integration_in_progress(&self.root).is_some() {
            if require_history {
                return Err(StoreError::Git(
                    "cannot preserve Trash history while a merge or rebase is unfinished".into(),
                ));
            }
            tracing::warn!(
                "hotsheet autocommit deferred: a rebase or merge is unfinished in \
                 the store; the change is saved and is committed once it finishes"
            );
            return Ok(false);
        }
        self.ensure_managed_gitignore()?;
        // An unborn repository needs a baseline tree with the store metadata and
        // attributes. A caller can name those paths explicitly for its first commit.
        let born = self.head_commit().is_some();
        let paths = if born { paths } else { initial_paths };
        let mut bounded_paths = if designated && paths.is_none() {
            // HS2-V6JEBR: a designated root never stages or commits outside its own
            // directory, even for the enclosing repository's first commit; other paths
            // the user staged stay staged and uncommitted (`commit --only`).
            Some(vec![PathBuf::from(".")])
        } else {
            paths.map(<[PathBuf]>::to_vec)
        };
        if born && bounded_paths.is_some() && !designated && !require_history {
            let mut tracked_query = vec![
                "ls-files",
                "--",
                FINDER_METADATA_FILE,
                ":(glob)**/.DS_Store",
            ];
            tracked_query.extend(LOCAL_ONLY_ROOT_FILES);
            let has_tracked_local_files = git_stdout(&self.root, &tracked_query)
                .unwrap_or_default()
                .lines()
                .next()
                .is_some();
            if has_tracked_local_files {
                // This one-time legacy repair needs a repository-wide commit so Git
                // records the cached deletion while leaving the ignored local file.
                bounded_paths = None;
            }
        }
        if let Some(paths) = bounded_paths.as_mut() {
            *paths = committable_paths(&self.root, paths);
            if paths.is_empty() {
                return Ok(false);
            }
        }
        if let Some(paths) = &bounded_paths {
            git_paths(&self.root, &["add", "-A", "--"], paths)?;
        } else {
            // Older clients may already have committed Finder's metadata or a lasting
            // lock (HS2-457FGS). Remove only those exact generated paths from the index
            // while leaving local files intact.
            let mut untrack = vec![
                "rm",
                "-q",
                "-f",
                "--cached",
                "--ignore-unmatch",
                "--",
                FINDER_METADATA_FILE,
                ":(glob)**/.DS_Store",
            ];
            untrack.extend(LOCAL_ONLY_ROOT_FILES);
            git(&self.root, &untrack)?;
            git(&self.root, &["add", "-A"])?;
        }
        if require_history && let Some(paths) = bounded_paths.as_mut() {
            // Staging an empty attachment directory succeeds, but Git cannot
            // name it in a path-scoped commit. Keep deletions still in HEAD.
            let args = if born {
                &["ls-files", "-z", "--with-tree=HEAD", "--"][..]
            } else {
                &["ls-files", "-z", "--"][..]
            };
            let known = git_list_paths(&self.root, args, paths)?;
            paths.retain(|path| has_git_entry(&self.root, path, &known));
            if paths.is_empty() {
                return Ok(false);
            }
        }
        // Nothing staged → nothing to commit (idempotent re-writes, no-op edits).
        let nothing_staged = match bounded_paths.as_deref() {
            Some(paths) => git_ok_paths(&self.root, &["diff", "--cached", "--quiet", "--"], paths),
            None => git_ok(&self.root, &["diff", "--cached", "--quiet"]),
        };
        if nothing_staged {
            return Ok(false);
        }
        let has_ident = git_stdout(&self.root, &["config", "user.email"])
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        let ident: &[&str] = if has_ident {
            &[]
        } else {
            &[
                "-c",
                "user.name=Hot Sheet",
                "-c",
                "user.email=hotsheet@localhost",
            ]
        };
        let mut commit = ident.to_vec();
        commit.extend_from_slice(&["commit", "-q", "-m", message]);
        if let Some(paths) = bounded_paths.as_deref() {
            commit.extend_from_slice(&["--only", "--"]);
            git_paths(&self.root, &commit, paths)?;
        } else {
            git(&self.root, &commit)?;
        }
        // Remote publication must not hold a local mutation open for network latency.
        // Server-owned stores defer to their coalescing sync loop; headless callers launch
        // a child and a lightweight reaper. The child survives a short-lived CLI process.
        // A designated root's remotes and branch belong to the enclosing repository,
        // whose own workflow publishes it (HS2-V6JEBR).
        if self.push_after_commit
            && !designated
            && git_stdout(&self.root, &["remote"]).is_some_and(|s| !s.trim().is_empty())
        {
            // HS2-D9ZGAE: a plain push cannot integrate a remote that moved on, so the
            // process also asks a running host to sync this store (see
            // [`take_headless_published_stores`]).
            record_headless_published_store(&self.root);
            if crate::sync_managed::requires_guarded_sync(&self.root) {
                return Ok(true);
            }
            if let Ok(mut child) = crate::git::command()
                .arg("-C")
                .arg(&self.root)
                .args(["push", "--quiet"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                #[cfg(test)]
                let observer = self.background_push_observer.clone();
                #[cfg(test)]
                if let Some(observer) = &observer {
                    observer.spawned.wait();
                }
                std::thread::spawn(move || {
                    let _ = child.wait(); // reap only; the exit status is not needed
                    #[cfg(test)]
                    if let Some(observer) = observer {
                        observer.finished.wait();
                    }
                });
            }
        }
        Ok(true)
    }

    /// HS2-9WRDGP: wait until no local Git transaction (an autocommit, or a sync cycle's
    /// commit or replay) is running in this store's repository. A replay rewrites each
    /// changed ticket file by removing it and writing it again, so a read in between misses
    /// a ticket that exists; once the transaction ends, a read sees its result. Woken by the
    /// lock's release, never by time. Must not be called while holding that lock. False
    /// when the store is not a Git work tree or the lock could not be taken.
    pub fn settle_git_transaction(&self) -> bool {
        lock_git_transaction(&self.root).is_ok()
    }

    /// Read one ticket by id.
    pub fn read_ticket(&self, id: &Ulid) -> Result<Ticket, StoreError> {
        self.read_ticket_at(&self.ticket_path(id))
    }

    /// Read and parse a ticket file at an explicit path.
    pub fn read_ticket_at(&self, path: &Path) -> Result<Ticket, StoreError> {
        let text = fs::read_to_string(path).map_err(|source| StoreError::IoAt {
            operation: "reading ticket",
            path: path.to_path_buf(),
            source,
        })?;
        self.parse_ticket_text(path, &text)
    }

    /// Parse already-read ticket file text exactly as [`FsStore::read_ticket_at`] would.
    pub(crate) fn parse_ticket_text(&self, path: &Path, text: &str) -> Result<Ticket, StoreError> {
        let mut ticket = parse_file(text).map_err(|source| StoreError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
        ticket
            .attachments
            .retain(|attachment| attachment.filename != FINDER_METADATA_FILE);
        self.add_legacy_attachment_metadata(&mut ticket)?;
        Ok(ticket)
    }

    /// Find the ticket carrying `slug` (ASCII case-insensitive) by walking every ticket
    /// file: the index-free fallback behind [`crate::ops::resolve`] (HS2-ZXFNE6).
    ///
    /// Each file's frontmatter `slug:` line is read first and only a possible match is
    /// fully parsed, so a lookup costs one read per file rather than one parse. A file
    /// whose slug line is missing or not a plain token is parsed, so the pre-filter can
    /// never hide a match. When several files carry the slug the lowest ULID wins, the
    /// order a sorted [`FsStore::list_tickets`] scan used. An unparseable file only fails
    /// the lookup when its recoverable slug is the one requested; any other corrupt file
    /// cannot hold the slug and is skipped (HS2-PRVPCQ).
    pub fn find_ticket_by_slug(&self, slug: &str) -> Result<Option<Ticket>, StoreError> {
        let mut found: Option<Ticket> = None;
        for path in self.ticket_file_paths()? {
            let text = match fs::read_to_string(&path) {
                Ok(text) => text,
                // Deleted between listing and reading: it holds nothing now.
                Err(source) if source.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => {
                    return Err(StoreError::IoAt {
                        operation: "reading ticket",
                        path,
                        source,
                    });
                }
            };
            let declared = frontmatter_value(&text, "slug");
            if declared
                .as_deref()
                .is_some_and(|value| is_plain_slug(value) && !value.eq_ignore_ascii_case(slug))
            {
                continue;
            }
            let ticket = match self.parse_ticket_text(&path, &text) {
                Ok(ticket) => ticket,
                Err(error) => {
                    if declared.is_some_and(|value| value.eq_ignore_ascii_case(slug)) {
                        return Err(error);
                    }
                    continue;
                }
            };
            if ticket.slug.eq_ignore_ascii_case(slug)
                && found.as_ref().is_none_or(|best| ticket.id < best.id)
            {
                found = Some(ticket);
            }
        }
        Ok(found)
    }

    /// The started tickets whose holder may be one of `workers`, for per-hook claim
    /// attribution (HS2-MWZWGZ). Each file's frontmatter `status:` and `claimed_by:` lines
    /// are read first, and only a possible match is fully parsed, so a lookup costs one
    /// read per file rather than one YAML parse (HS2-ZXFNE6's slug walk does the same). A
    /// missing or non-plain value is parsed, so the pre-filter never hides a claim. The
    /// returned tickets still need the caller's exact status, holder, and lease checks.
    /// `None` means a possible match failed to read or parse: it could hide a claim, so the
    /// answer is ambiguous. A corrupt file whose own frontmatter rules it out is skipped.
    pub fn started_tickets_claimed_by(
        &self,
        workers: &[&str],
    ) -> Result<Option<Vec<Ticket>>, StoreError> {
        let mut out = Vec::new();
        for path in self.ticket_file_paths()? {
            // Most files are decided by their leading block; read the whole file only for
            // a possible match.
            let text = match read_head_lines(&path, CLAIM_SCAN_HEAD_BYTES) {
                Ok(head) if frontmatter_rules_out_claim(&head, workers) => continue,
                Ok(_) => fs::read_to_string(&path),
                Err(error) => Err(error),
            };
            let text = match text {
                Ok(text) => text,
                // Deleted between listing and reading: it holds nothing now.
                Err(source) if source.kind() == std::io::ErrorKind::NotFound => continue,
                Err(_) => return Ok(None),
            };
            if frontmatter_rules_out_claim(&text, workers) {
                continue;
            }
            match self.parse_ticket_text(&path, &text) {
                Ok(ticket) => out.push(ticket),
                Err(_) => return Ok(None),
            }
        }
        out.sort_by_key(|t| t.id);
        Ok(Some(out))
    }

    /// Every ticket whose frontmatter `may_match` cannot rule out, read resiliently
    /// (HS2-H80D6P). `may_match` receives a file's complete YAML frontmatter, split exactly
    /// as the parser splits it; a file it rejects is never parsed, so a scan costs one read
    /// per file rather than one YAML parse. A file whose frontmatter cannot be isolated
    /// (no fence, a carriage return, text that is not UTF-8) is always parsed. A possible
    /// match that fails to read or parse is reported in `corrupt` instead of aborting the
    /// scan; a corrupt file the predicate rules out is skipped unseen.
    pub fn list_tickets_prefiltered(
        &self,
        may_match: impl Fn(&str) -> bool,
    ) -> Result<StoreListing, StoreError> {
        let rules_out = |text: &str| frontmatter_block(text).is_some_and(|fm| !may_match(fm));
        let mut tickets = Vec::new();
        let mut corrupt = Vec::new();
        for path in self.ticket_file_paths()? {
            // The leading block usually holds the whole frontmatter; read the rest only
            // when it does not, or for a possible match.
            let text = match read_head_lines(&path, CLAIM_SCAN_HEAD_BYTES) {
                Ok(head) if rules_out(&head) => continue,
                Ok(_) => fs::read_to_string(&path),
                Err(error) => Err(error),
            };
            let text = match text {
                Ok(text) => text,
                // Deleted between listing and reading: it holds nothing now.
                Err(source) if source.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => {
                    let error = StoreError::IoAt {
                        operation: "reading ticket",
                        path: path.clone(),
                        source,
                    };
                    corrupt.push(CorruptTicket::from_error(path, &error));
                    continue;
                }
            };
            if rules_out(&text) {
                continue;
            }
            match self.parse_ticket_text(&path, &text) {
                Ok(ticket) => tickets.push(ticket),
                Err(error) => corrupt.push(CorruptTicket::from_error(path, &error)),
            }
        }
        tickets.sort_by_key(|t| t.id);
        corrupt.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(StoreListing { tickets, corrupt })
    }

    /// The attachments directory for a ticket: `attachments/<ULID>/`.
    pub fn attachment_dir(&self, id: &Ulid) -> PathBuf {
        self.root.join("attachments").join(id.to_string())
    }

    /// The on-disk payload path for one attachment: the nested
    /// `attachments/<ticket>/<attachment>/<filename>` file when it exists, otherwise
    /// the legacy `attachments/<ticket>/<filename>` path. The filename comes from
    /// synced ticket frontmatter, so it is asserted to be one safe path component
    /// before any join; every attachment read, remove, rename and host action
    /// resolves its path here (HS2-SY15VS).
    pub fn attachment_payload_path(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
        filename: &str,
    ) -> Result<PathBuf, StoreError> {
        let filename = hotsheet_model::safe_attachment_component(filename).map_err(|reason| {
            StoreError::UnsafeAttachmentFilename {
                attachment_id: *attachment_id,
                reason,
            }
        })?;
        let dir = self.attachment_dir(ticket_id);
        let nested = dir.join(attachment_id.to_string()).join(filename);
        Ok(if nested.is_file() {
            nested
        } else {
            dir.join(filename)
        })
    }

    /// Deterministic identity for a pre-metadata attachment.
    pub fn legacy_attachment_id(ticket_id: &Ulid, filename: &str) -> Ulid {
        let mut hash = Sha256::new();
        hash.update(ticket_id.to_string().as_bytes());
        hash.update([0]);
        hash.update(filename.as_bytes());
        let bytes: [u8; 16] = hash.finalize()[..16].try_into().expect("sha prefix");
        Ulid::from(u128::from_be_bytes(bytes))
    }

    /// Add an attachment payload and its durable metadata.
    pub fn write_attachment(
        &self,
        ticket_id: &Ulid,
        attachment_id: Ulid,
        created_at: Timestamp,
        filename: &str,
        bytes: &[u8],
    ) -> Result<(Ticket, PathBuf), StoreError> {
        self.write_attachment_with_metadata(
            ticket_id,
            attachment_id,
            created_at,
            filename,
            bytes,
            hotsheet_model::AttachmentMetadata::default(),
        )
    }

    pub fn write_attachment_with_metadata(
        &self,
        ticket_id: &Ulid,
        attachment_id: Ulid,
        created_at: Timestamp,
        filename: &str,
        bytes: &[u8],
        metadata: hotsheet_model::AttachmentMetadata,
    ) -> Result<(Ticket, PathBuf), StoreError> {
        self.write_attachment_with_metadata_inner(
            ticket_id,
            attachment_id,
            created_at,
            filename,
            bytes,
            AttachmentWriteOptions {
                metadata,
                preserve_updated_at: false,
            },
        )
    }

    /// Import an attachment without changing the ticket's prior update time.
    /// The prior time is read under the same lock as the attachment write.
    pub fn write_import_attachment_with_metadata(
        &self,
        ticket_id: &Ulid,
        attachment_id: Ulid,
        created_at: Timestamp,
        filename: &str,
        bytes: &[u8],
        metadata: hotsheet_model::AttachmentMetadata,
    ) -> Result<(Ticket, PathBuf), StoreError> {
        self.write_attachment_with_metadata_inner(
            ticket_id,
            attachment_id,
            created_at,
            filename,
            bytes,
            AttachmentWriteOptions {
                metadata,
                preserve_updated_at: true,
            },
        )
    }

    fn write_attachment_with_metadata_inner(
        &self,
        ticket_id: &Ulid,
        attachment_id: Ulid,
        created_at: Timestamp,
        filename: &str,
        bytes: &[u8],
        options: AttachmentWriteOptions,
    ) -> Result<(Ticket, PathBuf), StoreError> {
        let AttachmentWriteOptions {
            metadata,
            preserve_updated_at,
        } = options;
        self.with_ticket_transaction(|| {
            let mut ticket = self.read_ticket(ticket_id)?;
            let previous_updated_at = ticket.updated_at.clone();
            let name = unique_attachment_filename(
                filename,
                ticket
                    .attachments
                    .iter()
                    .filter(|item| item.id != attachment_id)
                    .map(|item| item.filename.as_str()),
            );
            if let Some(existing) = ticket
                .attachments
                .iter()
                .find(|item| item.id == attachment_id)
                && (existing.filename != name
                    || existing.created_at != created_at
                    || existing.batch_id != metadata.batch_id
                    || existing.batch_label != metadata.batch_label
                    || existing.actor != metadata.actor
                    || existing.purpose != metadata.purpose)
            {
                return Err(StoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("attachment id {attachment_id} has different metadata"),
                )));
            }
            let dir = self
                .attachment_dir(ticket_id)
                .join(attachment_id.to_string());
            fs::create_dir_all(&dir)?;
            let path = dir.join(&name);
            fs::write(&path, bytes)?;
            if !ticket
                .attachments
                .iter()
                .any(|item| item.id == attachment_id)
            {
                ticket.attachments.push(Attachment {
                    id: attachment_id,
                    filename: name,
                    created_at: created_at.clone(),
                    batch_id: metadata.batch_id,
                    batch_label: metadata.batch_label,
                    actor: metadata.actor,
                    purpose: metadata.purpose,
                    annotations: Vec::new(),
                    crop: None,
                });
                ticket.attachments.sort_by(|a, b| {
                    a.created_at
                        .chronological_cmp(&b.created_at)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then(a.id.cmp(&b.id))
                });
            }
            ticket.updated_at = if preserve_updated_at {
                previous_updated_at
            } else {
                created_at
            };
            self.write_ticket_with_paths_committing(&ticket, &[self.attachment_dir(ticket_id)])?;
            Ok((ticket, path))
        })
    }

    /// Apply one durable grouping/provenance value set to a selected attachment subset.
    /// Supplying a fresh `batch_id` splits the selection; reusing one merges it.
    pub fn set_attachment_metadata(
        &self,
        ticket_id: &Ulid,
        attachment_ids: &[Ulid],
        metadata: hotsheet_model::AttachmentMetadata,
        now: Timestamp,
    ) -> Result<Ticket, StoreError> {
        self.with_ticket_transaction(|| {
            let mut ticket = self.read_ticket(ticket_id)?;
            let mut changed = false;
            for id in attachment_ids {
                let attachment = ticket
                    .attachments
                    .iter_mut()
                    .find(|attachment| &attachment.id == id)
                    .ok_or_else(|| {
                        StoreError::Io(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            format!("attachment {id}"),
                        ))
                    })?;
                if attachment.batch_id != metadata.batch_id
                    || attachment.batch_label != metadata.batch_label
                    || attachment.actor != metadata.actor
                    || attachment.purpose != metadata.purpose
                {
                    attachment.batch_id.clone_from(&metadata.batch_id);
                    attachment.batch_label.clone_from(&metadata.batch_label);
                    attachment.actor.clone_from(&metadata.actor);
                    attachment.purpose = metadata.purpose;
                    changed = true;
                }
            }
            if !changed {
                return Ok(ticket);
            }
            ticket.updated_at = now;
            self.write_ticket_committing(&ticket)?;
            Ok(ticket)
        })
    }

    /// Publish evidence payloads and their ticket metadata as one observable mutation.
    /// Payload directories are staged first and the ticket file is renamed last, so
    /// readers either see the old ticket or the complete report. Failures before that
    /// final rename remove every staged/published payload and preserve the old ticket.
    pub fn write_ticket_with_attachments_atomic(
        &self,
        ticket: &Ticket,
        attachments: &[AtomicAttachment],
    ) -> Result<Ticket, StoreError> {
        self.ensure_current_writer_format()?;
        let ticket_path = self.ticket_path(&ticket.id);
        let ticket_parent = ticket_path
            .parent()
            .ok_or_else(|| StoreError::Io(std::io::Error::other("ticket path has no parent")))?;
        fs::create_dir_all(ticket_parent)?;
        let attachment_root = self.attachment_dir(&ticket.id);
        fs::create_dir_all(&attachment_root)?;

        for item in attachments {
            let final_dir = attachment_root.join(item.id.to_string());
            if final_dir.exists() {
                return Err(StoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("attachment {} already exists", item.id),
                )));
            }
        }

        let nonce = format!(
            "{}-{}",
            std::process::id(),
            ticket.updated_at.as_str().replace([':', '/', '+'], "-")
        );
        let stage_root = attachment_root.join(format!(".not-working-{nonce}"));
        let staged_ticket = ticket_parent.join(format!(".{}.not-working-{nonce}.tmp", ticket.id));
        if stage_root.exists() || staged_ticket.exists() {
            return Err(StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "a Not Working transaction with this timestamp is already staged",
            )));
        }
        fs::create_dir(&stage_root)?;
        let mut published = Vec::new();
        let incoming_ids = attachments
            .iter()
            .map(|item| item.id)
            .collect::<std::collections::HashSet<_>>();
        let mut normalized = ticket.clone();
        let mut used_names = normalized
            .attachments
            .iter()
            .filter(|item| !incoming_ids.contains(&item.id))
            .map(|item| item.filename.clone())
            .collect::<Vec<_>>();
        let normalized_names = attachments
            .iter()
            .map(|item| {
                let name = unique_attachment_filename(
                    &item.filename,
                    used_names.iter().map(String::as_str),
                );
                used_names.push(name.clone());
                if let Some(metadata) = normalized
                    .attachments
                    .iter_mut()
                    .find(|attachment| attachment.id == item.id)
                {
                    metadata.filename.clone_from(&name);
                }
                name
            })
            .collect::<Vec<_>>();
        let result = (|| {
            for (item, name) in attachments.iter().zip(&normalized_names) {
                let dir = stage_root.join(item.id.to_string());
                fs::create_dir(&dir)?;
                fs::write(dir.join(name), &item.bytes)?;
            }
            normalized.schema = ticket_write_schema(&normalized);
            fs::write(&staged_ticket, to_file_string(&normalized))?;
            for item in attachments {
                let final_dir = attachment_root.join(item.id.to_string());
                fs::rename(stage_root.join(item.id.to_string()), &final_dir)?;
                published.push(final_dir);
            }
            hotsheet_sync::files::replace(&staged_ticket, &ticket_path)?;
            self.announce_ticket_write(&ticket_path);
            Ok::<(), std::io::Error>(())
        })();
        let _ = fs::remove_dir_all(&stage_root); // best-effort cleanup
        let _ = fs::remove_file(&staged_ticket); // best-effort cleanup
        if let Err(error) = result {
            for path in published {
                let _ = fs::remove_dir_all(path); // best-effort cleanup
            }
            return Err(StoreError::Io(error));
        }
        let status = serde_json::to_value(ticket.status)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "update".into());
        published.push(ticket_path);
        published.push(self.root.join(".gitignore"));
        if let Err(error) = self.autocommit_paths(
            &format!("{}: {status} — {}", ticket.slug, ticket.title),
            &published,
        ) {
            tracing::warn!(error = %error, "hotsheet autocommit failed");
        }
        Ok(normalized)
    }

    pub fn rename_attachment(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
        now: Timestamp,
        filename: &str,
    ) -> Result<Ticket, StoreError> {
        self.with_ticket_transaction(|| {
            let mut ticket = self.read_ticket(ticket_id)?;
            let attachment_index = ticket
                .attachments
                .iter()
                .position(|item| &item.id == attachment_id)
                .ok_or_else(|| {
                    StoreError::Io(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("attachment {attachment_id}"),
                    ))
                })?;
            let name = unique_attachment_filename(
                filename,
                ticket
                    .attachments
                    .iter()
                    .filter(|item| &item.id != attachment_id)
                    .map(|item| item.filename.as_str()),
            );
            if ticket.attachments[attachment_index].filename == name {
                return Ok(ticket);
            }
            let attachment = ticket
                .attachments
                .get_mut(attachment_index)
                .expect("attachment index came from this collection");
            if attachment.crop.is_some() {
                let extension = |name: &str| match name
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "jpg" | "jpeg" => "jpeg",
                    "png" => "png",
                    "webp" => "webp",
                    "gif" => "gif",
                    "avif" => "avif",
                    "svg" => "svg",
                    "bmp" => "bmp",
                    "ico" => "ico",
                    _ => "unsupported",
                };
                if extension(&attachment.filename) != extension(&name) {
                    return Err(StoreError::ImageCrop(
                        crate::image_crop::ImageCropError::UnsupportedFormat,
                    ));
                }
            }
            let source =
                self.attachment_payload_path(ticket_id, attachment_id, &attachment.filename)?;
            let dir = self
                .attachment_dir(ticket_id)
                .join(attachment_id.to_string());
            fs::create_dir_all(&dir)?;
            fs::rename(source, dir.join(&name))?;
            attachment.filename = name;
            ticket.updated_at = now;
            self.write_ticket_with_paths_committing(&ticket, &[self.attachment_dir(ticket_id)])?;
            Ok(ticket)
        })
    }

    /// Read an attachment payload using its durable ticket-scoped identity.
    pub fn read_attachment(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
    ) -> Result<(Attachment, Vec<u8>), StoreError> {
        let ticket = self.read_ticket(ticket_id)?;
        let attachment = ticket
            .attachments
            .iter()
            .find(|item| &item.id == attachment_id)
            .cloned()
            .ok_or_else(|| {
                StoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("attachment {attachment_id}"),
                ))
            })?;
        let path = self.attachment_payload_path(ticket_id, attachment_id, &attachment.filename)?;
        let bytes = fs::read(path)?;
        Ok((attachment, bytes))
    }

    /// Remove attachment metadata and its payload, committing the ticket update.
    pub fn remove_attachment(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
        now: Timestamp,
    ) -> Result<Ticket, StoreError> {
        self.with_ticket_transaction(|| {
            let mut ticket = self.read_ticket(ticket_id)?;
            let index = ticket
                .attachments
                .iter()
                .position(|item| &item.id == attachment_id)
                .ok_or_else(|| {
                    StoreError::Io(std::io::Error::new(
                        std::io::ErrorKind::NotFound,
                        format!("attachment {attachment_id}"),
                    ))
                })?;
            let attachment = ticket.attachments.remove(index);
            let legacy =
                self.attachment_payload_path(ticket_id, attachment_id, &attachment.filename)?;
            let nested = self
                .attachment_dir(ticket_id)
                .join(attachment_id.to_string());
            if nested.exists() {
                fs::remove_dir_all(nested)?;
            } else if legacy.exists() {
                fs::remove_file(legacy)?;
            }
            ticket.updated_at = now;
            self.write_ticket_with_paths_committing(&ticket, &[self.attachment_dir(ticket_id)])?;
            Ok(ticket)
        })
    }

    /// Replace an attachment's annotations and append one activity note in the same commit.
    /// No-op batches neither rewrite the ticket nor add a note.
    pub fn set_attachment_annotations_with_activity(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
        annotations: Vec<hotsheet_model::MediaAnnotation>,
        actor: Option<hotsheet_model::NoteActor>,
        note_id: Ulid,
        now: Timestamp,
    ) -> Result<Ticket, StoreError> {
        self.set_attachment_markup_with_activity_inner(
            ticket_id,
            attachment_id,
            MarkupChange {
                annotations,
                crop_change: None,
            },
            actor,
            note_id,
            now,
        )
    }

    /// Persist one crop and annotation session in a single ticket commit and activity note.
    /// The original image bytes and original-space annotation coordinates are never rewritten.
    pub fn set_attachment_markup_with_activity(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
        markup: AttachmentMarkup,
        actor: Option<hotsheet_model::NoteActor>,
        note_id: Ulid,
        now: Timestamp,
    ) -> Result<Ticket, StoreError> {
        self.set_attachment_markup_with_activity_inner(
            ticket_id,
            attachment_id,
            MarkupChange {
                annotations: markup.annotations,
                crop_change: Some(markup.crop),
            },
            actor,
            note_id,
            now,
        )
    }

    fn set_attachment_markup_with_activity_inner(
        &self,
        ticket_id: &Ulid,
        attachment_id: &Ulid,
        markup: MarkupChange,
        actor: Option<hotsheet_model::NoteActor>,
        note_id: Ulid,
        now: Timestamp,
    ) -> Result<Ticket, StoreError> {
        self.with_ticket_transaction(|| {
        let MarkupChange {
            annotations,
            crop_change,
        } = markup;
        hotsheet_model::validate_media_annotations(&annotations)
            .map_err(StoreError::InvalidAnnotations)?;
        let mut ticket = self.read_ticket(ticket_id)?;
        let next_crop = if let Some(requested) = crop_change {
            if let Some(requested) = requested {
                let (metadata, bytes) = self.read_attachment(ticket_id, attachment_id)?;
                let dimensions = crate::image_crop::original_dimensions(&metadata.filename, &bytes)?;
                let normalized = crate::image_crop::normalize_crop(requested, dimensions)?;
                if let Some(crop) = normalized {
                    crate::image_crop::validate_rendition(&metadata.filename, &bytes, crop)?;
                }
                normalized
            } else {
                None
            }
        } else {
            ticket
                .attachments
                .iter()
                .find(|item| &item.id == attachment_id)
                .and_then(|item| item.crop)
        };
        let attachment = ticket
            .attachments
            .iter_mut()
            .find(|item| &item.id == attachment_id)
            .ok_or_else(|| {
                StoreError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("attachment {attachment_id}"),
                ))
            })?;
        let annotation_activity = crate::annotation_activity::annotation_change_activity(
            &attachment.filename,
            &attachment.annotations,
            &annotations,
        );
        let crop_changed = attachment.crop != next_crop;
        if annotation_activity.is_none() && !crop_changed {
            return Ok(ticket);
        }
        let (summary, text) = if crop_changed {
            let crop_text = if let Some(crop) = next_crop {
                format!(
                    "Cropped [attachment:{}](attachment:{}) to {} × {} px at ({}, {}) of the original.",
                    attachment.filename,
                    attachment.filename,
                    crop.width,
                    crop.height,
                    crop.x,
                    crop.y
                )
            } else {
                format!(
                    "Restored the original [attachment:{}](attachment:{}).",
                    attachment.filename, attachment.filename
                )
            };
            let text = if let Some((_, annotation_text)) = annotation_activity {
                format!("{crop_text}\n\n{annotation_text}")
            } else {
                crop_text
            };
            (format!("Updated crop for {}", attachment.filename), text)
        } else {
            annotation_activity.expect("annotation activity exists when crop did not change")
        };
        attachment.annotations = annotations;
        attachment.crop = next_crop;
        ticket.notes.push(Note {
            id: note_id,
            kind: NoteKind::Activity,
            created_at: now.clone(),
            edited_at: now.clone(),
            summary: Some(summary),
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor,
            text,
        });
        ticket.updated_at = now;
        ticket.schema = ticket_write_schema(&ticket);
        self.write_ticket_committing(&ticket)?;
        Ok(ticket)
        })
    }

    fn add_legacy_attachment_metadata(&self, ticket: &mut Ticket) -> Result<(), StoreError> {
        let dir = self.attachment_dir(&ticket.id);
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            if !entry.file_type()?.is_file() {
                continue;
            }
            let filename = entry.file_name().to_string_lossy().to_string();
            // A name the ticket parser would refuse (e.g. a backslash) is never
            // adopted as metadata, so a rewrite cannot make the ticket unreadable.
            if filename == FINDER_METADATA_FILE
                || hotsheet_model::safe_attachment_component(&filename).is_err()
            {
                continue;
            }
            let id = Self::legacy_attachment_id(&ticket.id, &filename);
            if !ticket.attachments.iter().any(|item| item.id == id) {
                ticket.attachments.push(Attachment {
                    id,
                    filename,
                    created_at: ticket.created_at.clone(),
                    batch_id: None,
                    batch_label: None,
                    actor: None,
                    purpose: None,
                    annotations: Vec::new(),
                    crop: None,
                });
            }
        }
        ticket.attachments.sort_by_key(|item| item.id);
        Ok(())
    }

    /// Every `tickets/<shard>/<ULID>.md` file path in the store, unsorted. A
    /// directory-level I/O error (e.g. an unreadable shard) is fatal; per-file
    /// parse errors are the concern of the caller, not this walk.
    pub(crate) fn ticket_file_paths(&self) -> Result<Vec<PathBuf>, StoreError> {
        let mut paths = Vec::new();
        let tickets_dir = self.root.join("tickets");
        if !tickets_dir.is_dir() {
            return Ok(paths);
        }
        let shards = fs::read_dir(&tickets_dir).map_err(|source| StoreError::IoAt {
            operation: "listing ticket directory",
            path: tickets_dir.clone(),
            source,
        })?;
        for shard in shards {
            let shard = shard.map_err(|source| StoreError::IoAt {
                operation: "reading ticket directory entry",
                path: tickets_dir.clone(),
                source,
            })?;
            let shard_path = shard.path();
            if !shard
                .file_type()
                .map_err(|source| StoreError::IoAt {
                    operation: "reading ticket shard metadata",
                    path: shard_path.clone(),
                    source,
                })?
                .is_dir()
            {
                continue;
            }
            let entries = fs::read_dir(&shard_path).map_err(|source| StoreError::IoAt {
                operation: "listing ticket shard",
                path: shard_path.clone(),
                source,
            })?;
            for entry in entries {
                let path = entry
                    .map_err(|source| StoreError::IoAt {
                        operation: "reading ticket shard entry",
                        path: shard_path.clone(),
                        source,
                    })?
                    .path();
                if path.extension().and_then(|e| e.to_str()) == Some("md") {
                    paths.push(path);
                }
            }
        }
        Ok(paths)
    }

    /// Read every ticket in the store, sorted by id (≈ creation order). **Strict:**
    /// the first unparseable file aborts the whole enumeration with its
    /// [`StoreError::Parse`]. Callers that must survive a corrupt file (project open,
    /// the server ticket list) use [`FsStore::list_tickets_resilient`] instead.
    pub fn list_tickets(&self) -> Result<Vec<Ticket>, StoreError> {
        let mut out = Vec::new();
        for path in self.ticket_file_paths()? {
            out.push(self.read_ticket_at(&path)?);
        }
        out.sort_by_key(|t| t.id);
        Ok(out)
    }

    /// Enumerate the store **resiliently**: return every healthy ticket AND a separate
    /// report of the files that failed to parse, rather than letting one bad file abort
    /// the whole scan (HS2-PRVPCQ). A single unparseable `.md` — for example a ticket
    /// whose notes block is missing its `<!-- hotsheet:notes:end -->` marker — must never
    /// prevent the rest of a project from loading. Directory-level I/O errors (an
    /// unreadable `tickets/` tree) are still fatal; a per-file read or parse failure is
    /// captured as a [`CorruptTicket`] with its recoverable id/slug and error message.
    pub fn list_tickets_resilient(&self) -> Result<StoreListing, StoreError> {
        let mut tickets = Vec::new();
        let mut corrupt = Vec::new();
        for path in self.ticket_file_paths()? {
            match self.read_ticket_at(&path) {
                Ok(ticket) => tickets.push(ticket),
                Err(error) => corrupt.push(CorruptTicket::from_error(path, &error)),
            }
        }
        tickets.sort_by_key(|t| t.id);
        corrupt.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(StoreListing { tickets, corrupt })
    }

    // ---- git-diff fast path (docs/03 §3.4, HS2-90) --------------------------------

    /// The owning repository's `HEAD` commit id, or `None` if the store has no owning
    /// repository (see [`FsStore::git_owner`]) or no commits yet. An unrelated enclosing
    /// checkout's `HEAD` is never returned (HS2-ABV2J3).
    pub fn head_commit(&self) -> Option<String> {
        self.git_owner().head().map(str::to_owned)
    }

    /// Whether the working tree + index are clean (no uncommitted changes). The fast path
    /// only fires on a *pure* HEAD move; any local edits fall back to the full hash-walk.
    pub fn is_working_tree_clean(&self) -> bool {
        git_stdout(&self.root, &["status", "--porcelain"])
            .map(|s| s.trim().is_empty())
            .unwrap_or(false)
    }

    /// The ticket ULIDs whose files changed between two commits (`git diff --name-only
    /// old new -- tickets/`), parsed from the `tickets/NN/<ULID>.md` paths. Renames are
    /// broken into a delete + add (`--no-renames`) so both endpoints reconcile. A path
    /// that no longer parses as a ULID is skipped.
    pub fn changed_ticket_ids_between(
        &self,
        old: &str,
        new: &str,
    ) -> Result<Vec<Ulid>, StoreError> {
        let out = git_stdout(
            &self.root,
            &[
                "diff",
                "--name-only",
                "--no-renames",
                old,
                new,
                "--",
                "tickets",
            ],
        )
        .ok_or_else(|| StoreError::Git(format!("`git diff {old} {new}` failed")))?;

        let mut ids = Vec::new();
        for line in out.lines() {
            if let Some(id) = Path::new(line.trim())
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| Ulid::from_string(s).ok())
            {
                ids.push(id);
            }
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    /// Ticket ULIDs changed in the index or working tree relative to `HEAD`.
    ///
    /// `--no-renames` makes both sides of a rename appear independently, which lets
    /// the index reconcile the old deletion and the new file without parsing Git's
    /// rename display syntax. Untracked ticket files are included so direct editor or
    /// script writes become visible without a full store walk. Ignored ticket files are
    /// included too: an ignore rule must not hide a write from the index (HS2-ABV2J3).
    pub fn changed_ticket_ids_in_worktree(&self) -> Result<Vec<Ulid>, StoreError> {
        let out = git_stdout(
            &self.root,
            &[
                "status",
                "--porcelain=v1",
                "-z",
                "--untracked-files=all",
                "--ignored=traditional",
                "--no-renames",
                "--",
                "tickets",
            ],
        )
        .ok_or_else(|| StoreError::Git("`git status --porcelain tickets` failed".into()))?;

        let mut ids = Vec::new();
        for entry in out.split('\0') {
            // Porcelain v1 prefixes each path with two status columns and a space; `-z`
            // leaves the path unquoted.
            let path = entry.get(3..).unwrap_or_default();
            if let Some(id) = Path::new(path)
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| Ulid::from_string(s).ok())
            {
                ids.push(id);
            }
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }
}

// ---- resilient-enumeration helpers -------------------------------------------------

impl CorruptTicket {
    /// The report for a ticket file whose read or parse failed with `error`: the
    /// recoverable identity plus a stable error class and user-facing message.
    pub(crate) fn from_error(path: PathBuf, error: &StoreError) -> Self {
        let (id, slug) = recover_ticket_identity(&path);
        let (error_code, message) = match error {
            StoreError::Parse { source, .. } => (source.code(), source.user_message()),
            _ => ("invalid_ticket", error.to_string()),
        };
        Self {
            path,
            id,
            slug,
            error: message,
            error_code,
        }
    }
}

/// Best-effort recovery of a failed file's identity for a [`CorruptTicket`]. The id
/// comes from the filename stem (the canonical ULID); if the stem isn't a ULID we fall
/// back to a frontmatter `id:` line. The slug comes from a frontmatter `slug:` line.
/// Everything here degrades to `None` rather than erroring — the file is already known
/// bad, so this only enriches the report.
pub fn recover_ticket_identity(path: &Path) -> (Option<Ulid>, Option<String>) {
    let stem_id = path
        .file_stem()
        .and_then(|s| s.to_str())
        .and_then(|s| Ulid::from_string(s).ok());
    let text = fs::read_to_string(path).ok();
    let slug = text.as_deref().and_then(|t| frontmatter_value(t, "slug"));
    let id = stem_id.or_else(|| {
        text.as_deref()
            .and_then(|t| frontmatter_value(t, "id"))
            .and_then(|v| Ulid::from_string(&v).ok())
    });
    (id, slug)
}

/// Whether a frontmatter value is a bare slug token the YAML parser reads back verbatim,
/// so comparing it textually is exact. Anything else (escapes, comments, spaces) is left
/// to the real parser.
pub(crate) fn is_plain_slug(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// How much of each ticket file [`FsStore::started_tickets_claimed_by`] reads before
/// deciding whether to read the rest: ticket frontmatter lists `status` and `claimed_by`
/// well within it (HS2-MWZWGZ).
pub(crate) const CLAIM_SCAN_HEAD_BYTES: usize = 4096;

/// Up to `limit` leading bytes of `path`, cut back to the last complete line so a value is
/// never read truncated. Text that is not UTF-8 there reads as empty, which proves nothing.
pub(crate) fn read_head_lines(path: &Path, limit: usize) -> std::io::Result<String> {
    use std::io::Read;
    let mut bytes = Vec::with_capacity(limit);
    fs::File::open(path)?
        .take(limit as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() == limit {
        let end = bytes
            .iter()
            .rposition(|byte| *byte == b'\n')
            .map_or(0, |at| at + 1);
        bytes.truncate(end);
    }
    Ok(String::from_utf8(bytes).unwrap_or_default())
}

/// The YAML frontmatter of a ticket file's text, split exactly as
/// `hotsheet_model::parse_file` splits it, or `None` when it cannot be isolated with
/// certainty: no opening fence, no closing fence in `text` (a bounded head may stop before
/// it), or a carriage return the parser would normalize (HS2-H80D6P).
pub(crate) fn frontmatter_block(text: &str) -> Option<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.contains('\r') {
        return None;
    }
    let rest = text.strip_prefix("---\n")?;
    match rest.split_once("\n---\n") {
        Some((frontmatter, _)) => Some(frontmatter),
        None => rest.strip_suffix("\n---"),
    }
}

/// Whether a ticket file's frontmatter alone proves it is not a started ticket held by one
/// of `workers` (HS2-MWZWGZ): a plain `status:` other than `started`, or a plain
/// `claimed_by:` naming someone else. Anything unreadable or non-plain proves nothing.
fn frontmatter_rules_out_claim(text: &str, workers: &[&str]) -> bool {
    let plain = |key: &str| frontmatter_value(text, key).filter(|value| is_plain_slug(value));
    if plain("status").is_some_and(|status| status != "started") {
        return true;
    }
    plain("claimed_by").is_some_and(|holder| !workers.contains(&holder.as_str()))
}

/// Pull a top-level scalar `key: value` from a file's leading `---` frontmatter block,
/// tolerating a malformed body below it. Returns the trimmed, unquoted value, or `None`
/// when there is no readable frontmatter or the key is absent/empty. Only exact,
/// unindented top-level keys match (a nested/indented key is ignored).
pub(crate) fn frontmatter_value(text: &str, key: &str) -> Option<String> {
    // Scans only the leading block, without copying the file: the slug-resolution walk
    // calls this once per ticket file (HS2-ZXFNE6).
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let rest = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    for line in rest.lines() {
        if line.starts_with("---") {
            break;
        }
        let Some(after) = line.strip_prefix(key).and_then(|a| a.strip_prefix(':')) else {
            continue;
        };
        let value = after.trim().trim_matches(['"', '\'']).trim();
        if !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

/// Replace `path` with `bytes` so a concurrent reader sees either the old or the new
/// complete file, never an empty or partial one (HS2-P2178F). `fs::write` truncates
/// first, so another process (a CLI `ls`, the server's watcher/reconcile) could parse
/// a ticket mid-write and report it corrupt. The staged sibling is a dot-file with a
/// non-`.md` extension, so enumeration never mistakes a leftover for a ticket.
pub(crate) fn write_file_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("atomic write target has no file name"))?
        .to_string_lossy();
    let staged = path.with_file_name(format!(
        ".{name}.{}.{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let result = fs::write(&staged, bytes).and_then(|()| {
        #[cfg(test)]
        activation_test_hooks::before_replace(path)?;
        hotsheet_sync::files::replace(&staged, path)
    });
    if result.is_err() {
        let _ = fs::remove_file(&staged); // best-effort cleanup
    }
    result
}

// ---- git helpers (shell-based; the store IS a git repo, docs/02 §2.3) --------------

/// Replay the complete local transaction after lock contention. Another writer may
/// have committed during the wait, so re-stage and re-check rather than retrying a
/// stale commit alone. Never remove Git's lock or retry unrelated failures.
/// One path-scoped autocommit produced by a ticket mutation.
struct CommitJob {
    store: FsStore,
    message: String,
    paths: Vec<PathBuf>,
}

impl CommitJob {
    /// Commit now, or hand the job to the background committer when the store opted in.
    fn run(self) {
        if self.store.background_autocommit {
            background_committer().submit(self);
        } else {
            self.commit();
        }
    }

    /// The commit is best-effort: the ticket write already succeeded.
    fn commit(self) {
        if let Err(e) = self.store.autocommit_paths(&self.message, &self.paths) {
            tracing::warn!(error = %e, "hotsheet autocommit failed");
        }
    }
}

/// Test-only fault points for format activation (HS2-F8WJG2), armed per thread.
#[cfg(test)]
mod activation_test_hooks {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    thread_local! {
        /// Runs once, right after activation reads a ticket and before it writes it.
        pub(super) static AFTER_READ: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::new(None);
        /// Fails the next atomic write to this path after staging, before the replace: what
        /// a crash at that moment leaves behind.
        pub(super) static CRASH_BEFORE_REPLACE: RefCell<Option<PathBuf>> =
            const { RefCell::new(None) };
    }

    pub(super) fn after_read() {
        if let Some(hook) = AFTER_READ.with(|hook| hook.borrow_mut().take()) {
            hook();
        }
    }

    pub(super) fn before_replace(path: &Path) -> std::io::Result<()> {
        let armed = CRASH_BEFORE_REPLACE.with(|target| {
            let mut target = target.borrow_mut();
            if target.as_deref() == Some(path) {
                target.take();
                true
            } else {
                false
            }
        });
        if armed {
            return Err(std::io::Error::other("injected crash before replace"));
        }
        Ok(())
    }
}

/// Commits produced inside [`FsStore::with_ticket_transaction`] on this thread, run once
/// the outermost transaction releases its store lock.
mod pending_commits {
    use super::CommitJob;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static DEPTH: Cell<usize> = const { Cell::new(0) };
        static JOBS: RefCell<Vec<CommitJob>> = const { RefCell::new(Vec::new()) };
    }

    /// One transaction level. Dropping it without [`Scope::finish`] (a panic) discards
    /// the outermost level's queued jobs; their files stay on disk for the next commit.
    pub(super) struct Scope {
        outermost: bool,
        finished: bool,
    }

    impl Scope {
        pub(super) fn enter() -> Self {
            let outermost = DEPTH.with(|depth| {
                depth.set(depth.get() + 1);
                depth.get() == 1
            });
            Self {
                outermost,
                finished: false,
            }
        }

        /// Leave the level; the outermost level returns every deferred job.
        pub(super) fn finish(mut self) -> Vec<CommitJob> {
            self.finished = true;
            self.leave()
        }

        fn leave(&self) -> Vec<CommitJob> {
            DEPTH.with(|depth| depth.set(depth.get() - 1));
            if self.outermost {
                JOBS.with(|jobs| std::mem::take(&mut *jobs.borrow_mut()))
            } else {
                Vec::new()
            }
        }
    }

    impl Drop for Scope {
        fn drop(&mut self) {
            if !self.finished {
                drop(self.leave());
            }
        }
    }

    /// Queue `job` when inside a transaction; otherwise give it back to run now.
    pub(super) fn defer(job: CommitJob) -> Option<CommitJob> {
        if DEPTH.with(Cell::get) == 0 {
            Some(job)
        } else {
            JOBS.with(|jobs| jobs.borrow_mut().push(job));
            None
        }
    }
}

/// Process-wide background committer for stores built with
/// [`FsStore::with_background_autocommit`]. Jobs queued while a commit runs are
/// coalesced into one commit per store.
struct BackgroundCommitter {
    state: std::sync::Mutex<CommitterState>,
    changed: std::sync::Condvar,
}

#[derive(Default)]
struct CommitterState {
    queue: Vec<CommitJob>,
    busy: bool,
}

fn background_committer() -> &'static BackgroundCommitter {
    static COMMITTER: std::sync::OnceLock<&'static BackgroundCommitter> =
        std::sync::OnceLock::new();
    COMMITTER.get_or_init(|| {
        let committer: &'static BackgroundCommitter = Box::leak(Box::new(BackgroundCommitter {
            state: std::sync::Mutex::new(CommitterState::default()),
            changed: std::sync::Condvar::new(),
        }));
        std::thread::Builder::new()
            .name("hotsheet-autocommit".into())
            .spawn(move || committer.work())
            .expect("spawn the background autocommit thread");
        committer
    })
}

impl BackgroundCommitter {
    fn lock(&self) -> std::sync::MutexGuard<'_, CommitterState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn submit(&self, job: CommitJob) {
        self.lock().queue.push(job);
        self.changed.notify_all();
    }

    fn work(&self) {
        loop {
            let jobs = {
                let mut state = self.lock();
                while state.queue.is_empty() {
                    state = self
                        .changed
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
                state.busy = true;
                std::mem::take(&mut state.queue)
            };
            for job in coalesce_commit_jobs(jobs) {
                job.commit();
            }
            self.lock().busy = false;
            self.changed.notify_all();
        }
    }

    fn flush(&self) {
        let mut state = self.lock();
        while state.busy || !state.queue.is_empty() {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

/// Merge queued jobs into one commit per store root, in first-seen order, with the
/// union of their paths. A single job keeps its own message.
fn coalesce_commit_jobs(jobs: Vec<CommitJob>) -> Vec<CommitJob> {
    let mut merged: Vec<(CommitJob, usize)> = Vec::new();
    for job in jobs {
        if let Some((existing, count)) = merged
            .iter_mut()
            .find(|(existing, _)| existing.store.root == job.store.root)
        {
            *count += 1;
            for path in job.paths {
                if !existing.paths.contains(&path) {
                    existing.paths.push(path);
                }
            }
        } else {
            merged.push((job, 1));
        }
    }
    merged
        .into_iter()
        .map(|(mut job, count)| {
            if count > 1 {
                job.message = format!("{} (+{} more)", job.message, count - 1);
            }
            job
        })
        .collect()
}

/// Stores this process committed to with a headless best-effort push (HS2-D9ZGAE).
static HEADLESS_PUBLISHED_STORES: std::sync::Mutex<Vec<PathBuf>> =
    std::sync::Mutex::new(Vec::new());

fn record_headless_published_store(root: &Path) {
    let mut stores = HEADLESS_PUBLISHED_STORES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !stores.iter().any(|store| store == root) {
        stores.push(root.to_path_buf());
    }
}

/// Take, in first-commit order and without duplicates, the root of every store this
/// process committed to and published with a headless best-effort `git push` since the
/// last call (HS2-D9ZGAE). That push cannot fetch or rebase, so a headless caller (the
/// CLI) asks the running host to run a full sync of each store. Server-owned stores
/// defer to their sync loop and are never recorded.
pub fn take_headless_published_stores() -> Vec<PathBuf> {
    std::mem::take(
        &mut *HEADLESS_PUBLISHED_STORES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
}

/// Block until every background commit queued so far has run (HS2-0DH8ZS). A no-op when
/// no store in this process uses [`FsStore::with_background_autocommit`].
pub fn flush_background_commits() {
    background_committer().flush();
}

/// Acquire the regular ticket-mutation lock without preparing or changing managed metadata.
pub(crate) fn lock_note_mutation(root: &Path) -> Result<FileLock, StoreError> {
    let path = root.join(NOTE_MUTATION_LOCK_FILE);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|source| StoreError::IoAt {
            operation: "opening note mutation lock",
            path: path.clone(),
            source,
        })?;
    FileLock::acquire(file).map_err(|source| StoreError::IoAt {
        operation: "locking note mutation transaction",
        path,
        source,
    })
}

/// Take the store-wide Git transaction lock (`<git-dir>/hotsheet-autocommit.lock`). Every
/// local Git sequence that stages, commits, or moves `HEAD` (autocommits and the sync
/// loop's commit/rebase, HS2-V454FB) holds it, so they never race on `index.lock` or
/// replace each other's index. Blocks until the lock is free; the OS releases it when the
/// holder exits.
pub(crate) fn lock_git_transaction(root: &Path) -> Result<FileLock, StoreError> {
    lock_git_coordination(root, "hotsheet-autocommit.lock")
}

/// Exclude history rewrite/recovery from a whole sync cycle without holding the
/// local Git transaction lock across normal sync network I/O (HS2-RFJ1GN).
pub(crate) fn lock_history_sync(root: &Path) -> Result<FileLock, StoreError> {
    lock_git_coordination(root, "hotsheet-history-sync.lock")
}

/// Serialize asks for AI help on one store across processes (HS2-QR1K8R), so one stall
/// never starts two sessions.
pub(crate) fn lock_sync_ai(root: &Path) -> Result<FileLock, StoreError> {
    lock_git_coordination(root, "hotsheet-sync-ai.lock")
}

fn lock_git_coordination(root: &Path, filename: &str) -> Result<FileLock, StoreError> {
    // HS2-NKD80S: the Git directory is asked once per root.
    let git_dir = crate::git::absolute_git_dir(root)?.ok_or_else(|| {
        StoreError::Git("`git rev-parse --absolute-git-dir` failed: not a Git work tree".into())
    })?;
    let git_dir =
        hotsheet_sync::paths::canonicalize(&git_dir).map_err(|source| StoreError::IoAt {
            operation: "resolving Git directory",
            path: git_dir,
            source,
        })?;
    let path = git_dir.join(filename);
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|source| StoreError::IoAt {
            operation: "opening Git coordination lock",
            path: path.clone(),
            source,
        })?;
    FileLock::acquire(file).map_err(|source| StoreError::IoAt {
        operation: "locking Git coordination transaction",
        path,
        source,
    })
}

fn retry_autocommit(
    mut attempt: impl FnMut() -> Result<bool, StoreError>,
    mut wait: impl FnMut(Duration),
    mut retries: usize,
) -> Result<bool, StoreError> {
    let mut delay = Duration::from_millis(25);
    loop {
        let result = attempt();
        let contention = matches!(&result, Err(StoreError::Git(message)) if
            (message.contains(".lock") && message.contains("File exists"))
                || (message.contains("cannot lock ref") && message.contains("but expected")));
        if !contention || retries == 0 {
            return result;
        }
        retries -= 1;
        wait(delay);
        delay = (delay * 2).min(Duration::from_millis(250));
    }
}

/// Run `git -C root <args>`, erroring on a non-zero exit.
fn git(root: &Path, args: &[&str]) -> Result<(), StoreError> {
    git_paths(root, args, &[])
}

/// The paths a bounded commit can name: those on disk, plus missing ones Git still
/// tracks (a deletion to record). A file that was never committed and is already gone,
/// such as a ticket created and then purged before its queued commit ran, has nothing to
/// record, and naming it would make `git add`/`commit` reject the whole commit
/// (HS2-726EXJ fixture migration exposed this on real repositories).
fn committable_paths(root: &Path, paths: &[PathBuf]) -> Vec<PathBuf> {
    let missing: Vec<PathBuf> = paths
        .iter()
        .filter(|path| fs::symlink_metadata(root.join(path)).is_err())
        .cloned()
        .collect();
    if missing.is_empty() {
        return paths.to_vec();
    }
    let Ok(tracked) = git_list_paths(root, &["ls-files", "-z", "--"], &missing) else {
        // Let Git report the real problem rather than guessing.
        return paths.to_vec();
    };
    paths
        .iter()
        .filter(|path| {
            fs::symlink_metadata(root.join(path)).is_ok() || has_git_entry(root, path, &tracked)
        })
        .cloned()
        .collect()
}

fn has_git_entry(root: &Path, path: &Path, entries: &[PathBuf]) -> bool {
    let absolute = root.join(path);
    entries.iter().any(|entry| entry.starts_with(&absolute))
}

fn git_list_paths(
    root: &Path,
    args: &[&str],
    paths: &[PathBuf],
) -> Result<Vec<PathBuf>, StoreError> {
    let output = git_path_output(root, args, paths)?;
    Ok(output
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| root.join(String::from_utf8_lossy(entry).as_ref()))
        .collect())
}

fn git_paths(root: &Path, args: &[&str], paths: &[PathBuf]) -> Result<(), StoreError> {
    git_path_output(root, args, paths).map(|_| ())
}

fn git_path_output(root: &Path, args: &[&str], paths: &[PathBuf]) -> Result<Vec<u8>, StoreError> {
    let relative = paths
        .iter()
        .map(|path| path.strip_prefix(root).unwrap_or(path))
        .collect::<Vec<_>>();
    let mut command = crate::git::command();
    command
        .env("LC_ALL", "C")
        .arg("-C")
        .arg(root)
        .args(args)
        .args(&relative);
    match crate::git::run(&mut command) {
        Ok(output) => Ok(output.stdout),
        Err(crate::git::GitError::Spawn { source, .. }) => Err(StoreError::Io(source)),
        Err(error) => Err(StoreError::Git(format!(
            "`git {}` failed for {} path(s): {}",
            args.join(" "),
            paths.len(),
            error.stderr().trim()
        ))),
    }
}

fn git_ok_paths(root: &Path, args: &[&str], paths: &[PathBuf]) -> bool {
    let relative = paths
        .iter()
        .map(|path| path.strip_prefix(root).unwrap_or(path))
        .collect::<Vec<_>>();
    crate::git::run(
        crate::git::command()
            .arg("-C")
            .arg(root)
            .args(args)
            .args(relative),
    )
    .is_ok()
}

#[path = "store_attachment_name_repair.rs"]
mod attachment_name_repair;
pub use attachment_name_repair::{
    AttachmentNameRepairReport, AttachmentNameRepairSummary, AttachmentRename,
    AttachmentRenameSummary, CorruptAttachmentNameRepair, RefusedAttachmentSummary,
    RefusedAttachmentTicket, RepairedAttachmentSummary, RepairedAttachmentTicket, RepairedPayload,
    UNSAFE_ATTACHMENT_FILENAME_CODE,
};

#[cfg(test)]
#[path = "store_attachment_containment_tests.rs"]
mod attachment_containment_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{ImageCrop, MediaAnnotation, derive_slug};

    #[cfg(unix)]
    struct HostSaturation {
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
        workers: Vec<std::thread::JoinHandle<()>>,
    }

    #[cfg(unix)]
    impl HostSaturation {
        fn start(io_path: PathBuf) -> Self {
            use std::io::{Seek, SeekFrom, Write};
            use std::sync::atomic::Ordering;

            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let cpu_workers = std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(2);
            let mut workers = (0..cpu_workers)
                .map(|_| {
                    let stop = stop.clone();
                    std::thread::spawn(move || {
                        while !stop.load(Ordering::Relaxed) {
                            std::hint::spin_loop();
                        }
                    })
                })
                .collect::<Vec<_>>();
            let io_stop = stop.clone();
            workers.push(std::thread::spawn(move || {
                let mut file = fs::OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .write(true)
                    .open(io_path)
                    .unwrap();
                let block = [0x5a; 64 * 1024];
                while !io_stop.load(Ordering::Relaxed) {
                    file.write_all(&block).unwrap();
                    file.sync_data().unwrap();
                    file.seek(SeekFrom::Start(0)).unwrap();
                }
            }));
            Self { stop, workers }
        }
    }

    #[cfg(unix)]
    impl Drop for HostSaturation {
        fn drop(&mut self) {
            use std::sync::atomic::Ordering;

            self.stop.store(true, Ordering::Relaxed);
            for worker in self.workers.drain(..) {
                worker.join().unwrap();
            }
        }
    }

    #[cfg(unix)]
    fn fifo(path: &Path) {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let path = CString::new(path.as_os_str().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
    }

    fn ulid(s: &str) -> Ulid {
        Ulid::from_string(s).unwrap()
    }

    fn temp_store() -> (tempfile::TempDir, FsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        (dir, store)
    }

    fn sample(id: Ulid) -> Ticket {
        Ticket::new(
            id,
            derive_slug(&id, "HS"),
            "A ticket",
            "bug",
            "2026-08-19T00:00:00Z",
            "2026-08-19T00:00:00Z",
        )
    }

    #[test]
    fn note_transaction_serializes_ratings_across_processes() {
        use hotsheet_model::{AiFeedback, AiFeedbackRating, AttachmentActorRole, NoteActor};
        use std::process::Command;

        const TEST_NAME: &str =
            "store::tests::note_transaction_serializes_ratings_across_processes";
        if let Ok(root) = std::env::var("HOTSHEET_NOTE_TEST_CHILD_ROOT") {
            let store = FsStore::open(root).unwrap();
            let id =
                Ulid::from_string(&std::env::var("HOTSHEET_NOTE_TEST_TICKET").unwrap()).unwrap();
            let actor = std::env::var("HOTSHEET_NOTE_TEST_ACTOR").unwrap();
            fs::write(std::env::var("HOTSHEET_NOTE_TEST_READY").unwrap(), "ready").unwrap();
            crate::ops::rate_ai_content(
                &store,
                &id,
                Timestamp::new("2026-08-19T00:02:00Z"),
                "conversation:shared",
                Some(AiFeedbackRating::Helpful),
                None,
                Some(NoteActor {
                    role: AttachmentActorRole::Human,
                    id: Some(actor),
                    on_behalf_of: None,
                }),
            )
            .unwrap();
            return;
        }

        let (dir, store) = temp_store();
        let id = Ulid::new();
        store.write_ticket(&sample(id)).unwrap();
        let spawn = |actor: &str, ready: &Path| {
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST_NAME, "--nocapture"])
                .env("HOTSHEET_NOTE_TEST_CHILD_ROOT", dir.path())
                .env("HOTSHEET_NOTE_TEST_TICKET", id.to_string())
                .env("HOTSHEET_NOTE_TEST_ACTOR", actor)
                .env("HOTSHEET_NOTE_TEST_READY", ready)
                .spawn()
                .unwrap()
        };
        let ready = dir.path().join("child-ready");
        let mut child = store
            .with_ticket_transaction(|| {
                let mut stale = store.read_ticket(&id)?;
                let mut child = spawn("second", &ready);
                for _ in 0..200 {
                    if ready.exists() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(ready.exists(), "child did not reach the rating call");
                std::thread::sleep(Duration::from_millis(150));
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "child bypassed the transaction lock"
                );
                stale.notes.push(Note {
                    id: Ulid::new(),
                    kind: NoteKind::Regular,
                    created_at: Timestamp::new("2026-08-19T00:01:00Z"),
                    edited_at: Timestamp::new("2026-08-19T00:01:00Z"),
                    summary: None,
                    confidence: None,
                    feedback_for: None,
                    kind_explicit: false,
                    feedback_request: false,
                    response_to: None,
                    ai_feedback: Some(AiFeedback {
                        target: "conversation:shared".into(),
                        rating: Some(AiFeedbackRating::NotHelpful),
                        explanation: None,
                    }),
                    human_edited: false,
                    actor: Some(NoteActor {
                        role: AttachmentActorRole::Human,
                        id: Some("first".into()),
                        on_behalf_of: None,
                    }),
                    text: "First rating".into(),
                });
                store.write_ticket_committing(&stale)?;
                Ok::<_, StoreError>(child)
            })
            .unwrap();
        assert!(child.wait().unwrap().success());
        let ticket = store.read_ticket(&id).unwrap();
        assert_eq!(
            ticket.notes.len(),
            2,
            "independent raters must both survive"
        );

        // Repeated concurrent writes by one rater revise the same source note.
        let ready_a = dir.path().join("same-ready-a");
        let ready_b = dir.path().join("same-ready-b");
        let mut a = spawn("same", &ready_a);
        let mut b = spawn("same", &ready_b);
        assert!(a.wait().unwrap().success());
        assert!(b.wait().unwrap().success());
        let ticket = store.read_ticket(&id).unwrap();
        assert_eq!(ticket.notes.len(), 3);
        assert_eq!(
            ticket
                .notes
                .iter()
                .filter(
                    |note| note.actor.as_ref().and_then(|actor| actor.id.as_deref())
                        == Some("same")
                )
                .count(),
            1,
        );
    }

    #[test]
    fn claim_waits_for_note_transaction_across_processes() {
        use std::process::Command;

        const TEST_NAME: &str = "store::tests::claim_waits_for_note_transaction_across_processes";
        if let Ok(root) = std::env::var("HOTSHEET_CLAIM_TEST_CHILD_ROOT") {
            let store = FsStore::open(root).unwrap();
            let id =
                Ulid::from_string(&std::env::var("HOTSHEET_CLAIM_TEST_TICKET").unwrap()).unwrap();
            fs::write(std::env::var("HOTSHEET_CLAIM_TEST_READY").unwrap(), "ready").unwrap();
            crate::ops::claim(
                &store,
                &id,
                &Timestamp::new("2026-08-19T00:02:00Z"),
                Timestamp::new("2026-08-19T00:32:00Z"),
                "worker",
                None,
            )
            .unwrap();
            return;
        }

        let (dir, store) = temp_store();
        let id = Ulid::new();
        store.write_ticket(&sample(id)).unwrap();
        let ready = dir.path().join("claim-ready");
        let mut child = store
            .with_ticket_transaction(|| {
                let mut stale = store.read_ticket(&id)?;
                let mut child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", TEST_NAME, "--nocapture"])
                    .env("HOTSHEET_CLAIM_TEST_CHILD_ROOT", dir.path())
                    .env("HOTSHEET_CLAIM_TEST_TICKET", id.to_string())
                    .env("HOTSHEET_CLAIM_TEST_READY", &ready)
                    .spawn()
                    .unwrap();
                for _ in 0..200 {
                    if ready.exists() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(ready.exists(), "child did not reach the claim call");
                std::thread::sleep(Duration::from_millis(150));
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "claim bypassed the lock"
                );
                stale.notes.push(Note {
                    id: Ulid::new(),
                    kind: NoteKind::Regular,
                    created_at: Timestamp::new("2026-08-19T00:01:00Z"),
                    edited_at: Timestamp::new("2026-08-19T00:01:00Z"),
                    summary: None,
                    confidence: None,
                    feedback_for: None,
                    kind_explicit: false,
                    feedback_request: false,
                    response_to: None,
                    ai_feedback: None,
                    human_edited: false,
                    actor: None,
                    text: "Independent note".into(),
                });
                store.write_ticket_committing(&stale)?;
                Ok::<_, StoreError>(child)
            })
            .unwrap();
        assert!(child.wait().unwrap().success());
        let ticket = store.read_ticket(&id).unwrap();
        assert_eq!(ticket.claimed_by.as_deref(), Some("worker"));
        assert_eq!(
            ticket
                .notes
                .iter()
                .filter(|note| note.text == "Independent note")
                .count(),
            1
        );
    }

    #[test]
    fn crop_changes_keep_original_bytes_and_annotations_through_edit_and_restore() {
        use std::io::Cursor;

        let (_dir, store) = temp_store();
        let ticket_id = Ulid::new();
        let attachment_id = Ulid::new();
        store.write_ticket(&sample(ticket_id)).unwrap();
        let image = image::RgbImage::from_fn(20, 16, |x, y| image::Rgb([x as u8, y as u8, 42]));
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(image)
            .write_to(&mut output, image::ImageFormat::Png)
            .unwrap();
        let original = output.into_inner();
        store
            .write_attachment(
                &ticket_id,
                attachment_id,
                Timestamp::new("2026-08-19T00:01:00Z"),
                "evidence.png",
                &original,
            )
            .unwrap();
        let annotation = MediaAnnotation {
            id: "mark-1".into(),
            x: 2_000,
            y: 3_000,
            width: 4_000,
            height: 2_000,
            start_ms: None,
            end_ms: None,
            text: "Edge".into(),
            shape: None,
            intents: Vec::new(),
        };
        let first = ImageCrop {
            x: 2,
            y: 2,
            width: 12,
            height: 10,
        };
        let second = ImageCrop {
            x: 5,
            y: 3,
            width: 10,
            height: 8,
        };
        let apply = |crop, annotations, minute| {
            store
                .set_attachment_markup_with_activity(
                    &ticket_id,
                    &attachment_id,
                    AttachmentMarkup { annotations, crop },
                    None,
                    Ulid::new(),
                    Timestamp::new(format!("2026-08-19T00:{minute:02}:00Z")),
                )
                .unwrap()
        };
        let first_ticket = apply(Some(first), vec![annotation.clone()], 2);
        assert_eq!(first_ticket.attachments[0].crop, Some(first));
        assert_eq!(first_ticket.notes.len(), 1);
        let repeated = apply(Some(first), vec![annotation.clone()], 3);
        assert_eq!(repeated.notes.len(), 1);
        let mut edited = annotation.clone();
        edited.text = "Updated edge".into();
        let edited_ticket = store
            .set_attachment_annotations_with_activity(
                &ticket_id,
                &attachment_id,
                vec![edited.clone()],
                None,
                Ulid::new(),
                Timestamp::new("2026-08-19T00:04:00Z"),
            )
            .unwrap();
        assert_eq!(edited_ticket.attachments[0].crop, Some(first));
        let next = apply(Some(second), vec![edited.clone()], 5);
        assert_eq!(next.attachments[0].crop, Some(second));
        assert_eq!(next.attachments[0].annotations, vec![edited.clone()]);
        let invalid = store.set_attachment_markup_with_activity(
            &ticket_id,
            &attachment_id,
            AttachmentMarkup {
                annotations: vec![edited.clone()],
                crop: Some(ImageCrop {
                    x: 15,
                    y: 0,
                    width: 8,
                    height: 8,
                }),
            },
            None,
            Ulid::new(),
            Timestamp::new("2026-08-19T00:06:00Z"),
        );
        assert!(matches!(invalid, Err(StoreError::ImageCrop(_))));
        assert_eq!(
            store.read_ticket(&ticket_id).unwrap().attachments[0].crop,
            Some(second)
        );
        let restored = apply(None, vec![edited.clone()], 7);
        assert_eq!(restored.attachments[0].crop, None);
        assert_eq!(restored.attachments[0].annotations, vec![edited]);
        assert_eq!(restored.notes.len(), 4);
        assert_eq!(
            store.read_attachment(&ticket_id, &attachment_id).unwrap().1,
            original
        );
    }

    /// HS2-P2178F: a ticket rewrite is atomic for concurrent readers. `fs::write`
    /// truncates first, so a reader racing a rewrite parsed an empty file
    /// (`MissingFrontmatter`); that aborted the CLI lock-retry E2E mid-poll. The reader
    /// here alternates with rewrites of very different sizes and must always parse.
    #[test]
    fn concurrent_readers_never_observe_a_partial_ticket_rewrite() {
        let (_dir, store) = temp_store();
        let id = Ulid::new();
        let path = store.write_ticket(&sample(id)).unwrap();
        let done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut reads = 0usize;
                while !done.load(std::sync::atomic::Ordering::Acquire) {
                    let ticket = store.read_ticket(&id).unwrap();
                    assert!(
                        ticket.title.starts_with("A ticket") || ticket.title.starts_with("Long")
                    );
                    reads += 1;
                }
                reads
            });
            for round in 0..300 {
                let mut ticket = sample(id);
                if round % 2 == 0 {
                    ticket.title = format!("Long {}", "x".repeat(64 * 1024));
                }
                store.write_ticket(&ticket).unwrap();
            }
            done.store(true, std::sync::atomic::Ordering::Release);
            assert!(reader.join().unwrap() > 0);
        });
        // Staged siblings never linger and are never enumerated as tickets.
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .filter(|name| name.to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        fs::write(
            path.with_file_name(format!(
                ".{}.1.2.tmp",
                path.file_name().unwrap().to_string_lossy()
            )),
            "---\npartial",
        )
        .unwrap();
        assert_eq!(store.list_tickets().unwrap().len(), 1);
    }

    #[test]
    fn init_open_and_metadata_round_trip() {
        let (dir, store) = temp_store();
        let metadata = store.metadata().unwrap();
        assert_eq!(metadata.ticket_prefix, "HS");
        assert!(
            metadata
                .instance_id
                .as_deref()
                .is_some_and(|id| id.parse::<Ulid>().is_ok())
        );
        let raw = fs::read_to_string(dir.path().join(STORE_METADATA_FILE)).unwrap();
        assert!(raw.contains(r#""schemaVersion": "hotsheet/v3-random-suffix-shards""#));
        assert!(raw.contains(r#""shard": "id-suffix-2""#));
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct LegacyMetadata {
            #[expect(
                dead_code,
                reason = "HS2-SR4JD2: the field only proves the legacy shape parses"
            )]
            schema_version: u32,
        }
        assert!(serde_json::from_str::<LegacyMetadata>(&raw).is_err());
        // A second open of the same dir succeeds.
        assert!(FsStore::open(dir.path()).is_ok());
    }

    #[test]
    fn store_identity_survives_reinitialization_and_legacy_migration() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let first = store.metadata().unwrap().instance_id.unwrap();
        FsStore::init(dir.path(), &StoreMetadata::new("OTHER")).unwrap();
        assert_eq!(
            store.metadata().unwrap().instance_id.as_deref(),
            Some(first.as_str())
        );

        let mut legacy = store.metadata().unwrap();
        legacy.instance_id = None;
        fs::write(
            dir.path().join(STORE_METADATA_FILE),
            format!("{}\n", serde_json::to_string_pretty(&legacy).unwrap()),
        )
        .unwrap();
        let migrated = store.ensure_instance_id().unwrap();
        assert_ne!(migrated, first);
        assert_eq!(store.ensure_instance_id().unwrap(), migrated);
        assert_eq!(
            store.metadata().unwrap().instance_id.as_deref(),
            Some(migrated.as_str())
        );
    }

    #[test]
    fn malformed_store_identity_is_rejected_before_reinitialization_or_relink() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let mut metadata = store.metadata().unwrap();
        metadata.instance_id = Some("not-an-ulid".into());
        fs::write(
            dir.path().join(STORE_METADATA_FILE),
            serde_json::to_vec_pretty(&metadata).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            store.metadata(),
            Err(StoreError::InvalidStoreIdentity(_))
        ));
        assert!(matches!(
            FsStore::init(dir.path(), &StoreMetadata::new("HS")),
            Err(StoreError::InvalidStoreIdentity(_))
        ));
    }

    /// A ticket written and then removed before its queued path-scoped commit runs leaves
    /// a path Git never knew. The commit records what remains rather than failing on it;
    /// a tracked file's deletion is still recorded.
    #[test]
    fn hs2_726exj_a_bounded_commit_skips_paths_that_never_reached_git() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let kept = dir.path().join("tickets/kept.md");
        let vanished = dir.path().join("tickets/vanished.md");
        fs::write(&kept, "kept\n").unwrap();
        assert!(
            store
                .autocommit_paths("one", &[kept.clone(), vanished.clone()])
                .unwrap()
        );
        assert!(
            !store
                .autocommit_paths("none", std::slice::from_ref(&vanished))
                .unwrap()
        );
        fs::remove_file(&kept).unwrap();
        assert!(store.autocommit_paths("delete", &[kept, vanished]).unwrap());
        assert_eq!(
            git_stdout(dir.path(), &["status", "--porcelain"]).unwrap_or_default(),
            ""
        );
    }

    #[test]
    fn hs2_8qj6w3_ticket_prefix_accepts_only_linkable_prefixes() {
        for (input, expected) in [("hs2", "HS2"), (" Acme ", "ACME"), ("AB", "AB")] {
            assert_eq!(normalize_ticket_prefix(input).unwrap(), expected);
        }
        assert_eq!(
            normalize_ticket_prefix("A234567890123456").unwrap(),
            "A234567890123456"
        );
        for invalid in ["", "A", "2HS", "HS-2", "HS 2", "HÖT", "A2345678901234567"] {
            assert!(
                matches!(
                    normalize_ticket_prefix(invalid),
                    Err(StoreError::InvalidTicketPrefix(_))
                ),
                "{invalid:?} must be refused"
            );
        }
    }

    #[test]
    fn hs2_8qj6w3_set_ticket_prefix_commits_metadata_and_keeps_existing_slugs() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let before = store.metadata().unwrap();
        let old = crate::ops::create(
            &store,
            ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
            &before.ticket_prefix,
            Timestamp::new("2026-11-06T00:00:00Z"),
            crate::ops::NewTicket {
                title: "Before".into(),
                ..crate::ops::NewTicket::default()
            },
        )
        .unwrap();

        let changed = store.set_ticket_prefix("hot").unwrap();
        assert_eq!(changed.ticket_prefix, "HOT");
        // Only the prefix changes; the store identity and layout stay as they were.
        assert_eq!(
            StoreMetadata {
                ticket_prefix: before.ticket_prefix.clone(),
                ..changed.clone()
            },
            before
        );
        assert_eq!(store.metadata().unwrap(), changed);
        assert_eq!(git_stdout(dir.path(), &["status", "--short"]).unwrap(), "");
        assert_eq!(
            git_stdout(dir.path(), &["log", "-1", "--pretty=%s"])
                .unwrap()
                .trim(),
            "Set ticket prefix to HOT"
        );
        let commits = git_stdout(dir.path(), &["rev-list", "--count", "HEAD"]).unwrap();

        // Repeating the same prefix is a no-op, and a refused prefix writes nothing.
        assert_eq!(store.set_ticket_prefix("HOT").unwrap(), changed);
        assert!(matches!(
            store.set_ticket_prefix("H-OT"),
            Err(StoreError::InvalidTicketPrefix(_))
        ));
        assert_eq!(
            git_stdout(dir.path(), &["rev-list", "--count", "HEAD"]).unwrap(),
            commits
        );
        assert_eq!(store.metadata().unwrap(), changed);

        // The existing ticket keeps its recorded slug; a new one uses the new prefix.
        let reread = store.read_ticket(&old.id).unwrap();
        assert_eq!(reread.slug, old.slug);
        assert!(
            reread
                .slug
                .starts_with(&format!("{}-", before.ticket_prefix))
        );
        let new = crate::ops::create(
            &store,
            ulid("01ARZ3NDEKTSV4RRFFQ69G5FAW"),
            &store.metadata().unwrap().ticket_prefix,
            Timestamp::new("2026-11-06T00:00:01Z"),
            crate::ops::NewTicket {
                title: "After".into(),
                ..crate::ops::NewTicket::default()
            },
        )
        .unwrap();
        assert!(new.slug.starts_with("HOT-"));

        // Changing back works the same way.
        assert_eq!(
            store.set_ticket_prefix(&before.ticket_prefix).unwrap(),
            before
        );
    }

    #[test]
    fn legacy_identity_migration_commits_metadata_and_retries_an_uncommitted_id() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let path = dir.path().join(STORE_METADATA_FILE);
        let mut legacy = store.metadata().unwrap();
        legacy.instance_id = None;
        fs::write(&path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
        assert!(
            store
                .autocommit_paths("legacy store", std::slice::from_ref(&path))
                .unwrap()
        );

        let id = store.ensure_instance_id().unwrap();
        assert_eq!(
            store.metadata().unwrap().instance_id.as_deref(),
            Some(id.as_str())
        );
        assert_eq!(git_stdout(dir.path(), &["status", "--short"]).unwrap(), "");
        assert_eq!(
            git_stdout(dir.path(), &["log", "-1", "--pretty=%s"])
                .unwrap()
                .trim(),
            "Initialize Hot Sheet store identity"
        );

        fs::write(&path, format!("{}\n", fs::read_to_string(&path).unwrap())).unwrap();
        assert_eq!(store.ensure_instance_id().unwrap(), id);
        assert_eq!(git_stdout(dir.path(), &["status", "--short"]).unwrap(), "");
    }

    #[test]
    fn schema_two_prefix_store_remains_read_write_compatible_until_explicit_activation() {
        let (_dir, store) = temp_store();
        let raw = r#"{
  "schemaVersion": 2,
  "ticketPrefix": "HS",
  "idStrategy": "ulid",
  "shard": "id-prefix-2"
}
"#;
        fs::write(store.root().join(STORE_METADATA_FILE), raw).unwrap();
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let legacy_path = store.ticket_path_for_shard(&ticket.id, SHARD_ID_PREFIX_2);
        fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
        fs::write(&legacy_path, to_file_string(&ticket)).unwrap();

        assert_eq!(store.read_ticket(&ticket.id).unwrap(), ticket);
        store.write_ticket(&ticket).unwrap();
        let preserved = fs::read_to_string(store.root().join(STORE_METADATA_FILE)).unwrap();
        assert_eq!(preserved, raw);
        assert!(legacy_path.is_file());
        assert!(
            !store
                .ticket_path_for_shard(&ticket.id, SHARD_ID_SUFFIX_2)
                .exists()
        );

        store.activate_current_format().unwrap();
        let migrated = store.ticket_path_for_shard(&ticket.id, SHARD_ID_SUFFIX_2);
        assert!(migrated.is_file());
        assert!(!legacy_path.exists());
        assert_eq!(store.read_ticket(&ticket.id).unwrap(), ticket);
    }

    /// A schema-2 prefix-sharded store holding `ticket` at its legacy path.
    fn prefix_two_store_with(ticket: &Ticket) -> (tempfile::TempDir, FsStore, PathBuf) {
        let (dir, store) = temp_store();
        let raw = "{\n  \"schemaVersion\": 2,\n  \"ticketPrefix\": \"HS\",\n  \"idStrategy\": \"ulid\",\n  \"shard\": \"id-prefix-2\"\n}\n";
        fs::write(store.root().join(STORE_METADATA_FILE), raw).unwrap();
        let legacy = store.ticket_path_for_shard(&ticket.id, SHARD_ID_PREFIX_2);
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, to_file_string(ticket)).unwrap();
        (dir, store, legacy)
    }

    #[test]
    fn hs2_f8wjg2_a_write_during_activation_waits_and_is_kept() {
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let (_dir, store, legacy) = prefix_two_store_with(&ticket);
        let (handle_tx, handle_rx) = std::sync::mpsc::channel();
        let writer_store = store.clone();
        let id = ticket.id;
        activation_test_hooks::AFTER_READ.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let (done_tx, done_rx) = std::sync::mpsc::channel();
                let writer = std::thread::spawn(move || {
                    writer_store
                        .with_ticket_transaction(|| {
                            let mut current = writer_store.read_ticket(&id)?;
                            current.title = "Edited during activation".into();
                            writer_store.write_ticket(&current).map(|_| ())
                        })
                        .unwrap();
                    let _ = done_tx.send(());
                });
                // Activation has read the ticket and not yet written it. Without the store
                // lock the writer finishes inside this window and its edit is then lost.
                let _ = done_rx.recv_timeout(Duration::from_millis(500));
                handle_tx.send(writer).unwrap();
            }));
        });

        store.activate_current_format().unwrap();
        handle_rx.recv().unwrap().join().unwrap();

        assert!(!legacy.exists());
        assert_eq!(
            store.ticket_path(&id),
            store.ticket_path_for_shard(&id, SHARD_ID_SUFFIX_2)
        );
        assert_eq!(
            store.read_ticket(&id).unwrap().title,
            "Edited during activation"
        );
    }

    #[test]
    fn hs2_f8wjg2_a_rerun_after_interruption_keeps_the_edit_in_the_new_copy() {
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let (_dir, store, legacy) = prefix_two_store_with(&ticket);
        // An interrupted run wrote the suffix copy and stopped before removing the legacy
        // one; an edit then lands in the suffix copy, which `ticket_path` prefers.
        let suffix = store.ticket_path_for_shard(&ticket.id, SHARD_ID_SUFFIX_2);
        store
            .write_ticket_unchecked_at(&ticket, suffix.clone())
            .unwrap();
        let mut edited = ticket.clone();
        edited.title = "Edited after interruption".into();
        assert_eq!(store.write_ticket(&edited).unwrap(), suffix);

        store.activate_current_format().unwrap();

        assert!(!legacy.exists());
        assert_eq!(store.metadata().unwrap().shard, SHARD_ID_SUFFIX_2);
        assert_eq!(
            store.read_ticket(&ticket.id).unwrap().title,
            "Edited after interruption"
        );
    }

    #[test]
    fn hs2_f8wjg2_a_crash_while_writing_metadata_leaves_an_openable_store() {
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let (_dir, store, _legacy) = prefix_two_store_with(&ticket);
        let metadata_path = store.root().join(STORE_METADATA_FILE);
        let before = fs::read_to_string(&metadata_path).unwrap();
        activation_test_hooks::CRASH_BEFORE_REPLACE
            .with(|target| *target.borrow_mut() = Some(metadata_path.clone()));

        assert!(store.activate_current_format().is_err());

        assert_eq!(fs::read_to_string(&metadata_path).unwrap(), before);
        let reopened = FsStore::open(store.root()).unwrap();
        assert_eq!(reopened.metadata().unwrap().schema_version, 2);
        assert_eq!(reopened.read_ticket(&ticket.id).unwrap(), ticket);
        reopened.activate_current_format().unwrap();
        assert_eq!(
            reopened.metadata().unwrap().schema_version,
            STORE_SCHEMA_VERSION
        );
        assert_eq!(reopened.read_ticket(&ticket.id).unwrap(), ticket);
    }

    #[test]
    fn write_then_read_round_trips_through_the_file() {
        let (_dir, store) = temp_store();
        let t = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let path = store.write_ticket(&t).unwrap();
        assert!(path.ends_with("tickets/AV/01ARZ3NDEKTSV4RRFFQ69G5FAV.md"));
        assert_eq!(store.read_ticket(&t.id).unwrap(), t);
    }

    #[test]
    fn explicit_activation_migrates_legacy_tickets_and_preserves_note_history() {
        let (_dir, store) = temp_store();
        let mut metadata = store.metadata().unwrap();
        metadata.schema_version = 1;
        metadata.shard = SHARD_ID_PREFIX_2.to_string();
        fs::write(
            store.root().join(STORE_METADATA_FILE),
            format!("{}\n", serde_json::to_string_pretty(&metadata).unwrap()),
        )
        .unwrap();

        let ids = [
            ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
            ulid("7ZARZ3NDEKTSV4RRFFQ69G5FAV"),
        ];
        for (index, id) in ids.iter().enumerate() {
            let legacy = format!(
                "---\nid: {id}\nslug: HS-LEGACY{index}\ntitle: Legacy {index}\ncategory: bug\n\
                 created_at: 2026-08-19T00:00:00Z\nupdated_at: 2026-08-19T00:00:00Z\nschema: 1\n---\n\n\
                 legacy body {index}\n\n## Notes\n\n<!-- note: 01ARZ3NDEKTSV4RRFFQ69G5FB{index} -->\n\
                 2026-08-19T01:00:00Z — original note {index}\n"
            );
            plant_raw(&store, id, &legacy);
        }
        let corrupt_id = ulid("3ZARZ3NDEKTSV4RRFFQ69G5FAA");
        let corrupt_path = plant_raw(
            &store,
            &corrupt_id,
            &missing_notes_end(&corrupt_id, "HS-BROKEN"),
        );

        let mut changed = store.read_ticket(&ids[0]).unwrap();
        changed.title = "Current writer mutation".into();
        assert!(matches!(
            store.write_ticket(&changed),
            Err(StoreError::FormatActivationRequired { .. })
        ));
        store.activate_current_format().unwrap();
        store.activate_current_format().unwrap();
        store.write_ticket(&changed).unwrap();

        assert_eq!(
            store.metadata().unwrap().schema_version,
            STORE_SCHEMA_VERSION
        );
        assert_eq!(store.metadata().unwrap().shard, SHARD_ID_SUFFIX_2);
        assert!(corrupt_path.is_file());
        assert_eq!(store.list_tickets_resilient().unwrap().corrupt.len(), 1);
        for (index, id) in ids.iter().enumerate() {
            let migrated = store.ticket_path_for_shard(id, SHARD_ID_SUFFIX_2);
            let legacy = store.ticket_path_for_shard(id, SHARD_ID_PREFIX_2);
            assert!(migrated.is_file());
            assert!(!legacy.exists());
            let raw = fs::read_to_string(migrated).unwrap();
            assert!(raw.contains("schema: hotsheet/v2-bounded-notes"));
            let reparsed = store.read_ticket(id).unwrap();
            assert_eq!(reparsed.notes.len(), 1);
            assert_eq!(reparsed.notes[0].text, format!("original note {index}"));
        }
    }

    #[test]
    fn hs2_3xh76f_open_and_diagnostics_preserve_unsupported_metadata() {
        for bytes in unsupported_store_metadata() {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(STORE_METADATA_FILE), &bytes).unwrap();
            fs::write(dir.path().join(".gitignore"), "# synthetic prior rules\n").unwrap();
            fs::write(
                dir.path().join("future-state.bin"),
                b"synthetic future state",
            )
            .unwrap();
            let before = constructor_files(dir.path());
            assert!(FsStore::open(dir.path()).is_err());
            assert_eq!(constructor_files(dir.path()), before);
            let diagnostic = FsStore::open_without_maintenance(dir.path()).unwrap();
            assert!(diagnostic.metadata().is_err());
            assert_eq!(constructor_files(dir.path()), before);
        }
    }

    #[test]
    fn hs2_3xh76f_supported_open_maintains_ignores_without_migrating_metadata() {
        for version in [
            serde_json::json!(1),
            serde_json::json!(2),
            serde_json::json!(3),
            serde_json::json!(GUARDED_STORE_SCHEMA_V2),
            serde_json::json!(GUARDED_STORE_SCHEMA_V3),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut metadata = serde_json::to_value(StoreMetadata::new("HS")).unwrap();
            metadata["schemaVersion"] = version;
            metadata.as_object_mut().unwrap().remove("instanceId");
            let bytes = serde_json::to_vec(&metadata).unwrap();
            fs::write(dir.path().join(STORE_METADATA_FILE), &bytes).unwrap();
            fs::write(dir.path().join(".gitignore"), "# synthetic prior rules\n").unwrap();
            FsStore::open(dir.path()).unwrap();
            assert_eq!(
                fs::read(dir.path().join(STORE_METADATA_FILE)).unwrap(),
                bytes
            );
            let ignore = fs::read_to_string(dir.path().join(".gitignore")).unwrap();
            assert!(ignore.starts_with("# synthetic prior rules\n"));
            for pattern in MANAGED_IGNORES {
                assert!(ignore.lines().any(|line| line == pattern));
            }
        }
    }

    #[test]
    fn hs2_0jbgat_init_preserves_unknown_existing_formats_and_future_fields() {
        for bytes in unsupported_store_metadata() {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join(STORE_METADATA_FILE), &bytes).unwrap();
            fs::write(dir.path().join(".gitignore"), "# synthetic prior rules\n").unwrap();
            let before = constructor_files(dir.path());
            assert!(FsStore::init(dir.path(), &StoreMetadata::new("HS")).is_err());
            assert_eq!(constructor_files(dir.path()), before);
            assert!(!dir.path().join("tickets").exists());
        }
    }

    #[test]
    fn hs2_0jbgat_init_refuses_unsupported_requested_versions_before_creating_paths() {
        let dir = tempfile::tempdir().unwrap();
        for version in [0, STORE_SCHEMA_VERSION + 1] {
            let root = dir.path().join(format!("schema-{version}"));
            let mut metadata = StoreMetadata::new("HS");
            metadata.schema_version = version;
            assert!(matches!(
                FsStore::init(&root, &metadata),
                Err(StoreError::UpgradeRequired { .. })
            ));
            assert!(!root.exists());
            assert!(matches!(
                FsStore::init_git(&root, &metadata),
                Err(StoreError::UpgradeRequired { .. })
            ));
            assert!(!root.exists());
        }
        let root = dir.path().join("supported");
        let mut requested = StoreMetadata::new("HS");
        requested.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
        let first = FsStore::init(&root, &requested)
            .unwrap()
            .metadata()
            .unwrap();
        let second = FsStore::init(&root, &StoreMetadata::new("HS"))
            .unwrap()
            .metadata()
            .unwrap();
        assert_eq!(first, second);
    }

    fn unsupported_store_metadata() -> Vec<Vec<u8>> {
        let mut future = serde_json::to_value(StoreMetadata::new("HS")).unwrap();
        future["schemaVersion"] = serde_json::json!(STORE_SCHEMA_VERSION + 1);
        future["syntheticFutureField"] = serde_json::json!({"preserve": [1, 2, 3]});
        let mut named = future.clone();
        named["schemaVersion"] = serde_json::json!("hotsheet/v999-synthetic-future");
        vec![
            serde_json::to_vec(&future).unwrap(),
            serde_json::to_vec(&named).unwrap(),
            b"{invalid".to_vec(),
            br#"{"schemaVersion":3}"#.to_vec(),
        ]
    }

    fn constructor_files(root: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
        fn visit(
            root: &Path,
            directory: &Path,
            files: &mut std::collections::BTreeMap<PathBuf, Option<Vec<u8>>>,
        ) {
            for entry in fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(root).unwrap().to_path_buf();
                if path.is_dir() {
                    files.insert(relative, None);
                    visit(root, &path, files);
                } else {
                    files.insert(relative, Some(fs::read(&path).unwrap()));
                }
            }
        }
        let mut files = std::collections::BTreeMap::new();
        visit(root, root, &mut files);
        files
    }

    #[test]
    fn newer_store_schema_is_rejected_before_writing() {
        let (_dir, store) = temp_store();
        let mut metadata = store.metadata().unwrap();
        metadata.schema_version = STORE_SCHEMA_VERSION + 1;
        fs::write(
            store.root().join(STORE_METADATA_FILE),
            format!("{}\n", serde_json::to_string_pretty(&metadata).unwrap()),
        )
        .unwrap();

        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let error = store.write_ticket(&ticket).unwrap_err();
        assert!(matches!(
            error,
            StoreError::UpgradeRequired {
                format: "ticket store",
                ..
            }
        ));
        assert!(!store.ticket_path(&ticket.id).exists());
    }

    #[test]
    fn newer_named_store_schema_is_an_upgrade_boundary_not_corruption() {
        let (_dir, store) = temp_store();
        fs::write(
            store.root().join(STORE_METADATA_FILE),
            r#"{"schemaVersion":"hotsheet/v99-future","ticketPrefix":"HS","idStrategy":"ulid","shard":"id-prefix-2"}"#,
        ).unwrap();
        let error = store.metadata().unwrap_err().to_string();
        assert!(error.contains("newer version of Hot Sheet 2"));
        assert!(error.contains("Update Hot Sheet 2"));
    }

    #[test]
    fn write_normalizes_up_next_off_inactive_statuses() {
        let (_dir, store) = temp_store();
        let mut ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        ticket.status = hotsheet_model::Status::Archive;
        ticket.up_next = true;
        store.write_ticket(&ticket).unwrap();
        assert!(!store.read_ticket(&ticket.id).unwrap().up_next);
    }

    #[test]
    fn list_returns_all_tickets_sorted_and_ignores_non_md() {
        let (_dir, store) = temp_store();
        let a = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let b = sample(ulid("7ZARZ3NDEKTSV4RRFFQ69G5FAV"));
        store.write_ticket(&b).unwrap();
        store.write_ticket(&a).unwrap();
        // A stray non-ticket file must be ignored.
        fs::write(
            store
                .ticket_path(&a.id)
                .parent()
                .unwrap()
                .join("README.txt"),
            "ignore me",
        )
        .unwrap();

        let listed = store.list_tickets().unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, a.id, "sorted by id (k-sortable)");
        assert_eq!(listed[1].id, b.id);
    }

    /// A malformed ticket file in the exact field-failure shape: a bounded body followed
    /// by a `notes:begin` marker that is never closed by `notes:end` (parses to a hard
    /// `ParseError::TrailingContent`).
    fn missing_notes_end(id: &Ulid, slug: &str) -> String {
        format!(
            "---\nid: {id}\nslug: {slug}\ntitle: broken\ncategory: bug\n\
             created_at: 2026-08-19T00:00:00Z\nupdated_at: 2026-08-19T00:00:00Z\nschema: 1\n---\n\n\
             <!-- hotsheet:body:begin -->\nbody\n<!-- hotsheet:body:end -->\n\n\
             <!-- hotsheet:notes:begin -->\n## Notes\n\nunterminated note\n"
        )
    }

    /// Write raw bytes straight to a ticket's on-disk path (bypassing the serializer), so
    /// tests can plant a corrupt file the writer would never produce.
    fn plant_raw(store: &FsStore, id: &Ulid, content: &str) -> PathBuf {
        let path = store.ticket_path(id);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn list_tickets_resilient_returns_healthy_and_reports_the_corrupt_file() {
        let (_dir, store) = temp_store();
        let a = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let b = sample(ulid("7ZARZ3NDEKTSV4RRFFQ69G5FAV"));
        store.write_ticket(&a).unwrap();
        store.write_ticket(&b).unwrap();

        // The exact field-failure shape, written straight to disk.
        let bad_id = ulid("3ZARZ3NDEKTSV4RRFFQ69G5FAV");
        let bad_path = plant_raw(&store, &bad_id, &missing_notes_end(&bad_id, "HS-BROKEN"));

        // Strict enumeration still hard-fails on the bad file (documents why the resilient
        // variant exists) — this is the bug that hid the whole store.
        assert!(matches!(
            store.list_tickets(),
            Err(StoreError::Parse { .. })
        ));

        // Resilient enumeration returns every healthy ticket AND reports exactly the one
        // corrupt file, with its path, recovered id/slug, and a non-empty error.
        let listing = store.list_tickets_resilient().unwrap();
        assert_eq!(
            listing.tickets.iter().map(|t| t.id).collect::<Vec<_>>(),
            vec![a.id, b.id],
            "all healthy tickets, sorted by id"
        );
        assert_eq!(listing.corrupt.len(), 1);
        let corrupt = &listing.corrupt[0];
        assert_eq!(corrupt.path, bad_path);
        assert_eq!(corrupt.id, Some(bad_id), "id recovered from the filename");
        assert_eq!(
            corrupt.slug.as_deref(),
            Some("HS-BROKEN"),
            "slug from frontmatter"
        );
        assert!(
            !corrupt.error.is_empty(),
            "a human-readable error is reported"
        );
    }

    #[test]
    fn list_tickets_resilient_survives_multiple_and_varied_bad_files() {
        // Adversarial: several corrupt files of different failure modes, a stray non-.md
        // file next to a corrupt one, an empty file, and truncated frontmatter. Healthy
        // tickets still enumerate; every bad .md is reported exactly once; the non-.md
        // file is ignored, not reported.
        let (_dir, store) = temp_store();
        store
            .write_ticket(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();
        store
            .write_ticket(&sample(ulid("7ZARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();

        let missing_end_id = ulid("2ZARZ3NDEKTSV4RRFFQ69G5FAV");
        let missing_end = plant_raw(
            &store,
            &missing_end_id,
            &missing_notes_end(&missing_end_id, "HS-ONE"),
        );
        let empty_id = ulid("3ZARZ3NDEKTSV4RRFFQ69G5FAV");
        let empty = plant_raw(&store, &empty_id, "");
        let truncated_id = ulid("4ZARZ3NDEKTSV4RRFFQ69G5FAV");
        let truncated = plant_raw(
            &store,
            &truncated_id,
            &format!("---\nid: {truncated_id}\ntitle: t\nno closing fence\n"),
        );
        // A stray non-ticket file beside a corrupt one must be ignored, not reported.
        fs::write(empty.parent().unwrap().join("notes.txt"), "just some notes").unwrap();

        let listing = store.list_tickets_resilient().unwrap();
        assert_eq!(listing.tickets.len(), 2, "both healthy tickets enumerate");

        let paths: Vec<PathBuf> = listing.corrupt.iter().map(|c| c.path.clone()).collect();
        assert_eq!(
            paths,
            {
                let mut want = vec![missing_end, empty, truncated];
                want.sort();
                want
            },
            "each bad .md reported exactly once, sorted by path; non-.md ignored"
        );
        for corrupt in &listing.corrupt {
            assert!(!corrupt.error.is_empty(), "{corrupt:?} has an error");
            assert!(
                corrupt.id.is_some(),
                "{corrupt:?} recovers its id from the filename"
            );
        }
    }

    /// HS2-MWZWGZ: the claim pre-filter reads a bounded head of each file and never judges
    /// a value the cut truncated, so a `status: started` line straddling the boundary is
    /// not misread as `status: sta`.
    #[test]
    fn hs2_mwzwgz_claim_head_never_reads_a_truncated_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.md");
        let pad = "x".repeat(CLAIM_SCAN_HEAD_BYTES - "---\nnote: \n".len() - 4);
        let text = format!("---\nnote: {pad}\nstatus: started\nclaimed_by: w\n---\n");
        assert!(text.find("status").unwrap() < CLAIM_SCAN_HEAD_BYTES);
        assert!(text.find("started").unwrap() + 7 > CLAIM_SCAN_HEAD_BYTES);
        fs::write(&path, &text).unwrap();
        let head = read_head_lines(&path, CLAIM_SCAN_HEAD_BYTES).unwrap();
        assert!(head.ends_with('\n') && !head.contains("status"), "{head:?}");
        assert!(!frontmatter_rules_out_claim(&head, &["w"]));
        assert!(!frontmatter_rules_out_claim(&text, &["w"]));
        assert!(frontmatter_rules_out_claim(&text, &["other"]));
        // A short file is read whole.
        fs::write(&path, "---\nstatus: completed\n---\n").unwrap();
        let head = read_head_lines(&path, CLAIM_SCAN_HEAD_BYTES).unwrap();
        assert!(frontmatter_rules_out_claim(&head, &["w"]));
    }

    #[test]
    fn list_tickets_resilient_is_clean_for_a_healthy_store() {
        let (_dir, store) = temp_store();
        store
            .write_ticket(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();
        let listing = store.list_tickets_resilient().unwrap();
        assert_eq!(listing.tickets.len(), 1);
        assert!(listing.corrupt.is_empty(), "no corrupt files reported");
    }

    #[test]
    fn write_attachment_stores_under_the_ticket_and_strips_paths() {
        let (_dir, store) = temp_store();
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        store
            .write_ticket(&Ticket::new(id, "HS-TEST", "test", "task", "t0", "t0"))
            .unwrap();
        let attachment_id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        // A traversal-y filename is reduced to its basename.
        let (ticket, path) = store
            .write_attachment(
                &id,
                attachment_id,
                Timestamp::new("2026-08-26T00:00:00Z"),
                "../../evil/shot.png",
                b"PNGDATA",
            )
            .unwrap();
        assert!(path.ends_with(
            "attachments/01ARZ3NDEKTSV4RRFFQ69G5FAV/01ARZ3NDEKTSV4RRFFQ69G5FB0/shot.png"
        ));
        assert_eq!(fs::read(&path).unwrap(), b"PNGDATA");
        assert_eq!(ticket.attachments[0].id, attachment_id);
        assert_eq!(ticket.attachments[0].filename, "shot.png");
        assert_eq!(
            ticket.attachments[0].created_at.as_str(),
            "2026-08-26T00:00:00Z"
        );
        let renamed = store
            .rename_attachment(
                &id,
                &attachment_id,
                Timestamp::new("2026-08-26T01:00:00Z"),
                "renamed.png",
            )
            .unwrap();
        assert_eq!(renamed.attachments[0].id, attachment_id);
        assert_eq!(renamed.attachments[0].filename, "renamed.png");
        assert_eq!(
            renamed.attachments[0].created_at,
            ticket.attachments[0].created_at
        );
        assert!(path.with_file_name("renamed.png").is_file());
        let (metadata, bytes) = store.read_attachment(&id, &attachment_id).unwrap();
        assert_eq!(metadata.filename, "renamed.png");
        assert_eq!(bytes, b"PNGDATA");
        let removed = store
            .remove_attachment(&id, &attachment_id, Timestamp::new("2026-08-26T02:00:00Z"))
            .unwrap();
        assert!(removed.attachments.is_empty());
        assert!(
            !store
                .attachment_dir(&id)
                .join(attachment_id.to_string())
                .exists()
        );
    }

    #[test]
    fn attachment_mutations_commit_payload_paths_and_leave_the_store_clean() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        store
            .write_ticket_committing(&Ticket::new(id, "HS-TEST", "test", "task", "t0", "t0"))
            .unwrap();
        let attachment_id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        store
            .write_attachment(
                &id,
                attachment_id,
                Timestamp::new("2026-08-26T00:00:00Z"),
                "proof.png",
                b"PNGDATA",
            )
            .unwrap();
        let original = format!("attachments/{id}/{attachment_id}/proof.png");
        assert!(
            git_stdout(dir.path(), &["ls-files"])
                .unwrap()
                .lines()
                .any(|path| path == original)
        );
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );

        store
            .rename_attachment(
                &id,
                &attachment_id,
                Timestamp::new("2026-08-26T01:00:00Z"),
                "renamed.png",
            )
            .unwrap();
        let tracked = git_stdout(dir.path(), &["ls-files"]).unwrap();
        assert!(!tracked.lines().any(|path| path == original));
        assert!(tracked.lines().any(|path| path.ends_with("/renamed.png")));
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );

        store
            .remove_attachment(&id, &attachment_id, Timestamp::new("2026-08-26T02:00:00Z"))
            .unwrap();
        assert!(
            !git_stdout(dir.path(), &["ls-files"])
                .unwrap()
                .lines()
                .any(|path| path.contains(&attachment_id.to_string()))
        );
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn attachment_filenames_are_unique_within_a_ticket() {
        let (_dir, store) = temp_store();
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        store
            .write_ticket(&Ticket::new(id, "HS-TEST", "test", "task", "t0", "t0"))
            .unwrap();
        let first = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        let second = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
        let third = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2");

        let (_, first_path) = store
            .write_attachment(
                &id,
                first,
                Timestamp::new("2026-08-26T00:00:00Z"),
                "proof.png",
                b"first",
            )
            .unwrap();
        let (_, second_path) = store
            .write_attachment(
                &id,
                second,
                Timestamp::new("2026-08-26T00:01:00Z"),
                "proof.png",
                b"second",
            )
            .unwrap();
        let (retried, retried_path) = store
            .write_attachment(
                &id,
                second,
                Timestamp::new("2026-08-26T00:01:00Z"),
                "proof.png",
                b"second",
            )
            .unwrap();
        assert_eq!(retried.attachments[1].filename, "proof (2).png");
        assert_eq!(retried_path, second_path);
        let (ticket, third_path) = store
            .write_attachment(
                &id,
                third,
                Timestamp::new("2026-08-26T00:02:00Z"),
                "PROOF.png",
                b"third",
            )
            .unwrap();

        assert_eq!(first_path.file_name().unwrap(), "proof.png");
        assert_eq!(second_path.file_name().unwrap(), "proof (2).png");
        assert_eq!(third_path.file_name().unwrap(), "PROOF (3).png");
        assert_eq!(
            ticket
                .attachments
                .iter()
                .map(|attachment| attachment.filename.as_str())
                .collect::<Vec<_>>(),
            ["proof.png", "proof (2).png", "PROOF (3).png"]
        );
        assert_eq!(fs::read(second_path).unwrap(), b"second");

        let renamed = store
            .rename_attachment(
                &id,
                &third,
                Timestamp::new("2026-08-26T00:03:00Z"),
                "proof.png",
            )
            .unwrap();
        assert_eq!(renamed.attachments[2].filename, "proof (3).png");
    }

    #[test]
    fn attachment_batch_metadata_persists_and_can_merge_or_split() {
        let (_dir, store) = temp_store();
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV");
        store
            .write_ticket(&Ticket::new(id, "HS-TEST", "test", "task", "t0", "t0"))
            .unwrap();
        let first = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        let second = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
        let metadata = hotsheet_model::AttachmentMetadata {
            batch_id: Some("gesture-1".into()),
            batch_label: Some("Initial report".into()),
            actor: Some(hotsheet_model::AttachmentActor {
                identity: Some("person@example.com".into()),
                display_name: Some("Person".into()),
                role: hotsheet_model::AttachmentActorRole::Human,
            }),
            purpose: Some(hotsheet_model::AttachmentPurpose::ProblemEvidence),
        };
        for (attachment, filename) in [(first, "one.png"), (second, "two.png")] {
            store
                .write_attachment_with_metadata(
                    &id,
                    attachment,
                    Timestamp::new("2026-08-26T00:00:00Z"),
                    filename,
                    b"image",
                    metadata.clone(),
                )
                .unwrap();
        }
        let reread = store.read_ticket(&id).unwrap();
        assert!(
            reread
                .attachments
                .iter()
                .all(|attachment| attachment.batch_id.as_deref() == Some("gesture-1"))
        );

        let split = hotsheet_model::AttachmentMetadata {
            batch_id: Some("gesture-2".into()),
            batch_label: None,
            purpose: Some(hotsheet_model::AttachmentPurpose::CorrectnessEvidence),
            ..metadata
        };
        let changed = store
            .set_attachment_metadata(
                &id,
                &[second],
                split,
                Timestamp::new("2026-08-26T00:01:00Z"),
            )
            .unwrap();
        assert_eq!(
            changed.attachments[0].batch_id.as_deref(),
            Some("gesture-1")
        );
        assert_eq!(
            changed.attachments[1].batch_id.as_deref(),
            Some("gesture-2")
        );
        assert_eq!(
            changed.attachments[1].purpose,
            Some(hotsheet_model::AttachmentPurpose::CorrectnessEvidence)
        );
    }

    #[test]
    fn legacy_attachment_gets_deterministic_metadata_without_using_mtime() {
        let (_dir, store) = temp_store();
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        store.write_ticket(&ticket).unwrap();
        let dir = store.attachment_dir(&ticket.id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("legacy.txt"), b"old").unwrap();

        let first = store.read_ticket(&ticket.id).unwrap();
        let second = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(first.attachments, second.attachments);
        assert_eq!(first.attachments[0].filename, "legacy.txt");
        assert_eq!(first.attachments[0].created_at, ticket.created_at);
        assert_eq!(
            first.attachments[0].id,
            FsStore::legacy_attachment_id(&ticket.id, "legacy.txt")
        );
    }

    #[test]
    fn finder_metadata_is_ignored_as_attachment_and_removed_from_git_tracking() {
        let (dir, store) = temp_store();
        let mut ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        ticket.attachments.push(Attachment {
            id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            filename: FINDER_METADATA_FILE.into(),
            created_at: ticket.created_at.clone(),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: Vec::new(),
            crop: None,
        });
        store.write_ticket(&ticket).unwrap();
        let attachment_dir = store.attachment_dir(&ticket.id);
        fs::create_dir_all(&attachment_dir).unwrap();
        fs::write(attachment_dir.join("legacy.txt"), b"evidence").unwrap();
        fs::write(attachment_dir.join(FINDER_METADATA_FILE), b"finder").unwrap();

        let loaded = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(
            loaded
                .attachments
                .iter()
                .map(|attachment| attachment.filename.as_str())
                .collect::<Vec<_>>(),
            vec!["legacy.txt"]
        );
        fs::write(dir.path().join(".gitignore"), "worklist.md\n").unwrap();
        let store = FsStore::open(dir.path()).unwrap();
        let ignore = fs::read_to_string(dir.path().join(".gitignore")).unwrap();
        assert!(ignore.lines().any(|line| line == "worklist.md"));
        assert!(ignore.lines().any(|line| line == FINDER_METADATA_FILE));
        assert!(ignore.lines().any(|line| line == NOTE_MUTATION_LOCK_FILE));
        store
            .with_ticket_transaction(|| Ok::<(), StoreError>(()))
            .unwrap();

        git(dir.path(), &["init", "-q"]).unwrap();
        git(dir.path(), &["add", "-A"]).unwrap();
        git(
            dir.path(),
            &[
                "add",
                "-f",
                attachment_dir.join(FINDER_METADATA_FILE).to_str().unwrap(),
            ],
        )
        .unwrap();
        git(
            dir.path(),
            &[
                "-c",
                "user.name=Hot Sheet Test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-q",
                "-m",
                "legacy metadata",
            ],
        )
        .unwrap();

        store.write_ticket_committing(&loaded).unwrap();
        let tracked = git_stdout(dir.path(), &["ls-files"]).unwrap();
        assert!(
            !tracked
                .lines()
                .any(|path| path.ends_with(FINDER_METADATA_FILE))
        );
        assert!(!tracked.lines().any(|path| path == NOTE_MUTATION_LOCK_FILE));
        assert!(attachment_dir.join(FINDER_METADATA_FILE).is_file());
    }

    /// HS2-457FGS: the managed ignore list names every lasting root lock and the staged
    /// sibling of an atomic write, once each, and keeps ticket data and attachments.
    #[test]
    fn hs2_457fgs_managed_gitignore_lists_local_locks_and_staged_writes_once() {
        let (dir, _store) = temp_store();
        fs::write(dir.path().join(".gitignore"), "worklist.md").unwrap();
        for _ in 0..2 {
            FsStore::open(dir.path()).unwrap();
        }
        let ignore = fs::read_to_string(dir.path().join(".gitignore")).unwrap();
        assert!(ignore.lines().any(|line| line == "worklist.md"));
        for managed in MANAGED_IGNORES {
            assert_eq!(
                ignore.lines().filter(|line| *line == managed).count(),
                1,
                "{managed} in {ignore:?}"
            );
        }
        for local in LOCAL_ONLY_ROOT_FILES {
            assert!(MANAGED_IGNORES.contains(&local), "{local}");
        }
        // The provider registry's own lock is the file the list names.
        let registry = crate::ProviderConfigRegistry::new(dir.path().join("providers.json"));
        registry.save(&[]).unwrap();
        assert!(dir.path().join(PROVIDER_CONFIG_LOCK_FILE).is_file());

        git(dir.path(), &["init", "-q"]).unwrap();
        let ignored = |path: &str| git_ok(dir.path(), &["check-ignore", "-q", "--no-index", path]);
        for path in [
            PROVIDER_CONFIG_LOCK_FILE,
            NOTE_MUTATION_LOCK_FILE,
            // HS2-1M8E9D: provider configuration is per machine.
            LEGACY_PROVIDER_CONFIG_FILE,
            ".providers-a1B2c3.tmp",
            ".hotsheet-store.json.41.0.tmp",
            "tickets/.01ARZ3NDEKTSV4RRFFQ69G5FAV.md.41.1.tmp",
        ] {
            assert!(ignored(path), "{path} should be ignored");
        }
        for path in [
            "hotsheet-store.json",
            "tickets/01ARZ3NDEKTSV4RRFFQ69G5FAV.md",
            "attachments/report.tmp",
            "attachments/build.lock",
        ] {
            assert!(!ignored(path), "{path} should stay shareable");
        }
    }

    /// HS2-457FGS: a path-scoped store commit repairs a provider lock an older client
    /// committed, keeping the working file and every other tracked file.
    #[test]
    fn hs2_457fgs_a_store_commit_untracks_a_committed_provider_lock() {
        let (dir, store) = temp_store();
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        store.write_ticket(&ticket).unwrap();
        fs::write(dir.path().join(PROVIDER_CONFIG_LOCK_FILE), b"").unwrap();
        fs::write(dir.path().join("providers.json"), b"{\"connections\":[]}\n").unwrap();
        git(dir.path(), &["init", "-q"]).unwrap();
        git(dir.path(), &["add", "-A"]).unwrap();
        git(dir.path(), &["add", "-f", PROVIDER_CONFIG_LOCK_FILE]).unwrap();
        let ident = [
            "-c",
            "user.name=Hot Sheet Test",
            "-c",
            "user.email=test@localhost",
        ];
        let mut commit = ident.to_vec();
        commit.extend(["commit", "-q", "-m", "older client"]);
        git(dir.path(), &commit).unwrap();

        let mut edited = ticket.clone();
        edited.title = "Edited".into();
        store.write_ticket_committing(&edited).unwrap();
        let tracked = git_stdout(dir.path(), &["ls-files"]).unwrap();
        assert!(
            !tracked
                .lines()
                .any(|path| path == PROVIDER_CONFIG_LOCK_FILE)
        );
        // HS2-1M8E9D: the legacy provider configuration leaves the index too, and its
        // working file stays as this machine's seed.
        assert!(
            !tracked
                .lines()
                .any(|path| path == LEGACY_PROVIDER_CONFIG_FILE)
        );
        assert!(tracked.lines().any(|path| path.ends_with(".md")));
        assert!(dir.path().join(PROVIDER_CONFIG_LOCK_FILE).is_file());
        assert!(dir.path().join(LEGACY_PROVIDER_CONFIG_FILE).is_file());
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .trim()
                .is_empty()
        );
        // Repeating finds nothing left to repair.
        assert!(!store.autocommit("again").unwrap());
    }

    /// HS2-JBF90Q: the lock a resource-claims registry writer takes beside the store's
    /// shared `.hotsheet2/resource-claims.json` is ignored, and a store commit removes
    /// one a sync already committed from the index, keeping the working file, once.
    #[test]
    fn hs2_jbf90q_the_resource_claims_lock_stays_out_of_store_history() {
        let (dir, store) = temp_store();
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        store.write_ticket(&ticket).unwrap();
        // The registry writer creates the lock (a write that changes nothing still locks).
        crate::claim_backends::Scope::Project {
            root: dir.path().to_path_buf(),
        }
        .update(|_| Ok(()))
        .unwrap();
        assert!(dir.path().join(RESOURCE_CLAIMS_LOCK_FILE).is_file());
        assert!(MANAGED_IGNORES.contains(&RESOURCE_CLAIMS_LOCK_FILE));
        assert!(LOCAL_ONLY_ROOT_FILES.contains(&RESOURCE_CLAIMS_LOCK_FILE));
        git(dir.path(), &["init", "-q"]).unwrap();
        let ignored = |path: &str| git_ok(dir.path(), &["check-ignore", "-q", "--no-index", path]);
        assert!(ignored(RESOURCE_CLAIMS_LOCK_FILE));
        // The shared registry itself is not ignored.
        assert!(!ignored(crate::claim_backends::PROJECT_REGISTRY_FILE));

        // As the trial's sync did: the lock is in the history.
        git(dir.path(), &["add", "-A"]).unwrap();
        git(dir.path(), &["add", "-f", RESOURCE_CLAIMS_LOCK_FILE]).unwrap();
        git(
            dir.path(),
            &[
                "-c",
                "user.name=Hot Sheet Test",
                "-c",
                "user.email=test@localhost",
                "commit",
                "-q",
                "-m",
                "older sync",
            ],
        )
        .unwrap();
        let tracked = || git_stdout(dir.path(), &["ls-files"]).unwrap();
        assert!(
            tracked()
                .lines()
                .any(|path| path == RESOURCE_CLAIMS_LOCK_FILE)
        );

        let mut edited = ticket.clone();
        edited.title = "Edited".into();
        store.write_ticket_committing(&edited).unwrap();
        assert!(
            !tracked()
                .lines()
                .any(|path| path == RESOURCE_CLAIMS_LOCK_FILE)
        );
        assert!(dir.path().join(RESOURCE_CLAIMS_LOCK_FILE).is_file());
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .trim()
                .is_empty()
        );
        // Repeating finds nothing left to repair, and the writer locking again stages
        // nothing.
        assert!(!store.autocommit("again").unwrap());
        crate::claim_backends::Scope::Project {
            root: dir.path().to_path_buf(),
        }
        .update(|_| Ok(()))
        .unwrap();
        assert!(!store.autocommit("again").unwrap());
    }

    #[test]
    fn open_on_a_bare_directory_reports_not_a_store() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            FsStore::open(dir.path()),
            Err(StoreError::NotAStore(_))
        ));
    }

    #[test]
    fn autocommit_is_a_noop_without_a_git_repo() {
        let (_dir, store) = temp_store();
        // A store that isn't a git repo (the common test/temp case) never fails and
        // never commits — so ops in a bare dir just work.
        assert!(!store.autocommit("nope").unwrap());
        assert!(
            store
                .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
                .is_ok()
        );
    }

    #[test]
    fn deferred_autocommit_writes_tickets_then_commits_touched_paths_once() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let original_head = git_stdout(dir.path(), &["rev-parse", "HEAD"]).unwrap();
        let deferred = store.clone().with_deferred_autocommit();
        let first = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        let second = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAW"));
        deferred.write_ticket_committing(&first).unwrap();
        deferred.write_ticket_committing(&second).unwrap();
        assert_eq!(
            git_stdout(dir.path(), &["rev-parse", "HEAD"]).unwrap(),
            original_head
        );
        assert!(
            store
                .autocommit_paths(
                    "batch",
                    &[store.ticket_path(&first.id), store.ticket_path(&second.id)],
                )
                .unwrap()
        );
        assert_eq!(
            git_stdout(
                dir.path(),
                &[
                    "rev-list",
                    "--count",
                    &format!("{}..HEAD", original_head.trim())
                ]
            )
            .unwrap()
            .trim(),
            "1"
        );
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
    }

    fn head(dir: &Path) -> String {
        git_stdout(dir, &["rev-parse", "HEAD"]).unwrap()
    }

    fn commits_since(dir: &Path, base: &str) -> usize {
        git_stdout(
            dir,
            &["rev-list", "--count", &format!("{}..HEAD", base.trim())],
        )
        .unwrap()
        .trim()
        .parse()
        .unwrap()
    }

    /// HS2-0DH8ZS: a commit produced inside a ticket transaction runs only after the
    /// store-wide mutation lock is released, so other writers never wait on git.
    #[test]
    fn transaction_commits_after_releasing_the_store_lock() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let base = head(dir.path());
        let (other_dir, other) = temp_store();
        git(other_dir.path(), &["init", "-q"]).unwrap();
        assert!(other.autocommit("initial store").unwrap());
        let other_base = head(other_dir.path());
        let ticket = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        store
            .with_store_pair_transaction(&other, || {
                store.write_ticket_committing(&ticket)?;
                other.write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAW")))?;
                // Still inside both locks: neither commit has run yet; the nested level
                // defers to the outermost one.
                assert_eq!(head(dir.path()), base);
                assert_eq!(head(other_dir.path()), other_base);
                Ok::<_, StoreError>(())
            })
            .unwrap();
        assert_eq!(commits_since(dir.path(), &base), 1);
        assert_eq!(commits_since(other_dir.path(), &other_base), 1);
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
    }

    /// A failed or panicking transaction still commits what it wrote (or leaves it for
    /// the next commit) and never leaves this thread stuck deferring commits.
    #[test]
    fn transaction_failure_and_panic_do_not_strand_deferred_commits() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let base = head(dir.path());
        let failed = store.with_ticket_transaction(|| {
            store.write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))?;
            Err::<(), _>(StoreError::Git("later step failed".into()))
        });
        assert!(failed.is_err());
        assert_eq!(commits_since(dir.path(), &base), 1);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            store.with_ticket_transaction(|| -> Result<(), StoreError> {
                panic!("operation panicked")
            })
        }));
        assert!(panicked.is_err());
        // Outside any transaction the next write commits immediately again.
        store
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAW")))
            .unwrap();
        assert_eq!(commits_since(dir.path(), &base), 2);
    }

    /// HS2-0DH8ZS: a background-autocommit store returns before git runs; a flush lands
    /// every queued write and leaves a clean tree.
    #[test]
    fn background_autocommit_commits_after_flush() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let base = head(dir.path());
        let background = store.clone().with_background_autocommit();
        for id in [
            "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "01ARZ3NDEKTSV4RRFFQ69G5FAW",
            "01ARZ3NDEKTSV4RRFFQ69G5FAX",
        ] {
            background
                .with_ticket_transaction(|| background.write_ticket_committing(&sample(ulid(id))))
                .unwrap();
        }
        flush_background_commits();
        let commits = commits_since(dir.path(), &base);
        assert!((1..=3).contains(&commits), "{commits}");
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn queued_commits_coalesce_per_store_with_their_path_union() {
        let (_a_dir, a) = temp_store();
        let (_b_dir, b) = temp_store();
        let job = |store: &FsStore, message: &str, path: &str| CommitJob {
            store: store.clone(),
            message: message.into(),
            paths: vec![store.root().join(path)],
        };
        let merged = coalesce_commit_jobs(vec![
            job(&a, "A-1", "one.md"),
            job(&b, "B-1", "one.md"),
            job(&a, "A-2", "two.md"),
            job(&a, "A-3", "one.md"),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].message, "A-1 (+2 more)");
        assert_eq!(
            merged[0].paths,
            vec![a.root().join("one.md"), a.root().join("two.md")]
        );
        assert_eq!(merged[1].message, "B-1");
        assert_eq!(merged[1].paths, vec![b.root().join("one.md")]);
    }

    #[cfg(unix)]
    #[test]
    fn autocommit_lock_serializes_aliases_and_releases_for_the_next_writer() {
        use std::sync::mpsc::{RecvTimeoutError, sync_channel};

        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        assert!(store.autocommit("initial store").unwrap());
        let aliases = tempfile::tempdir().unwrap();
        let alias = aliases.path().join("same-store");
        std::os::unix::fs::symlink(dir.path(), &alias).unwrap();
        let other = FsStore::open(&alias).unwrap();
        fs::write(dir.path().join("extra.txt"), "one more path\n").unwrap();

        let held = store.lock_autocommit().unwrap();
        let (started_sender, started_receiver) = sync_channel(1);
        let (sender, receiver) = sync_channel(1);
        let worker = std::thread::spawn(move || {
            started_sender.send(()).unwrap();
            sender
                .send(other.autocommit_paths("extra path", &[alias.join("extra.txt")]))
                .unwrap();
        });
        started_receiver
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        assert!(matches!(
            receiver.recv_timeout(Duration::from_millis(100)),
            Err(RecvTimeoutError::Timeout)
        ));
        assert!(dir.path().join(".git/hotsheet-autocommit.lock").is_file());
        drop(held);
        assert!(
            receiver
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .unwrap()
        );
        worker.join().unwrap();
        assert!(git_ok(dir.path(), &["diff", "--quiet"]));
        assert!(git_ok(dir.path(), &["diff", "--cached", "--quiet"]));
        assert!(
            git_stdout(dir.path(), &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn autocommit_replays_lock_collisions_until_success_or_another_writers_noop() {
        let failures = [
            "Unable to create 'index.lock': File exists",
            "cannot lock ref 'HEAD': is at a but expected b",
            "Unable to create 'index.lock': File exists",
        ];
        let mut calls = 0;
        let mut waits = Vec::new();
        let committed = retry_autocommit(
            || {
                calls += 1;
                failures
                    .get(calls - 1)
                    .map_or(Ok(false), |message| Err(StoreError::Git((*message).into())))
            },
            |delay| waits.push(delay.as_millis()),
            20,
        )
        .unwrap();
        assert!(!committed);
        assert_eq!(calls, 4);
        assert_eq!(waits, [25, 50, 100]);
        assert!(retry_autocommit(|| Ok(true), |_| panic!("no wait needed"), 20).unwrap());
    }

    #[test]
    fn autocommit_bounds_lock_retries_and_does_not_retry_other_errors() {
        let mut calls = 0;
        let mut waited = Duration::ZERO;
        let error = retry_autocommit(
            || {
                calls += 1;
                Err(StoreError::Git("index.lock: File exists".into()))
            },
            |delay| waited += delay,
            20,
        )
        .unwrap_err();
        assert!(error.to_string().contains("index.lock"));
        assert_eq!(calls, 21);
        assert_eq!(waited, Duration::from_millis(4375));
        for message in ["pre-commit hook rejected", "index.lock: Permission denied"] {
            let result = retry_autocommit(
                || Err(StoreError::Git(message.into())),
                |_| panic!("non-contention errors must not be retried"),
                20,
            );
            assert!(result.unwrap_err().to_string().contains(message));
        }
        let result = retry_autocommit(
            || Err(StoreError::Io(std::io::Error::other("spawn failure"))),
            |_| panic!("process launch errors must not be retried"),
            20,
        );
        assert!(matches!(result, Err(StoreError::Io(_))));
    }

    #[test]
    fn committing_write_commits_once_and_leaves_a_clean_tree() {
        let (dir, store) = temp_store();
        // Make it a git repo, as `hotsheet init` does. No user config → autocommit's
        // bot-identity fallback still lets commits land (mirrors a fresh CI checkout).
        git(dir.path(), &["init", "-q"]).unwrap();

        let t = sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"));
        store.write_ticket_committing(&t).unwrap();

        // Working tree is clean (nothing left uncommitted) after the mutation.
        assert!(
            git_ok(dir.path(), &["diff", "--quiet"])
                && git_ok(dir.path(), &["diff", "--cached", "--quiet"]),
            "the store should be clean after a committing write"
        );
        let count = git_stdout(dir.path(), &["rev-list", "--count", "HEAD"]).unwrap();
        assert_eq!(count.trim(), "1", "one commit for the mutation");
        let tracked = git_stdout(dir.path(), &["ls-files"]).unwrap();
        assert!(tracked.lines().any(|path| path == STORE_METADATA_FILE));
        assert!(tracked.lines().any(|path| path == ".gitignore"));

        // Re-writing identical content stages nothing → no empty commit.
        store.write_ticket_committing(&t).unwrap();
        let count = git_stdout(dir.path(), &["rev-list", "--count", "HEAD"]).unwrap();
        assert_eq!(
            count.trim(),
            "1",
            "an unchanged re-write must not add a commit"
        );
    }

    /// HS2-HSHT2G: the first commit of a new store already ignores every machine-local
    /// runtime directory, so the writers that fill them afterwards (a server's live
    /// state, usage events, recent activity, the read overlay) leave the tree clean.
    #[test]
    fn hs2_hsht2g_runtime_writers_leave_a_new_store_clean() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        store
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();
        crate::metrics::ensure_gitignored(&store, METRICS_LOCAL_IGNORE).unwrap();
        crate::metrics::ensure_gitignored(&store, METRICS_RAW_IGNORE).unwrap();
        crate::overlay::LocalOverlay::new(dir.path())
            .mark_read(
                &ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
                &Timestamp::from("2026-11-25T00:00:00Z"),
            )
            .unwrap();
        fs::create_dir_all(dir.path().join("metrics/local")).unwrap();
        fs::write(dir.path().join("metrics/local/live-state.json"), "{}").unwrap();
        fs::create_dir_all(dir.path().join("activity/recent")).unwrap();
        fs::write(dir.path().join("activity/recent/today.jsonl"), "{}\n").unwrap();
        let status = git_stdout(
            dir.path(),
            &["status", "--porcelain=v1", "--untracked-files=all"],
        )
        .unwrap();
        assert_eq!(status, "", "runtime writes must not dirty the store");
    }

    /// HS2-HSHT2G: a store that an older build left with an uncommitted ignore line
    /// commits Hot Sheet's own `.gitignore` alone, once, and leaves other edits.
    #[test]
    fn hs2_hsht2g_commit_ignore_rules_commits_only_the_store_gitignore() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        store
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();
        let ignore = dir.path().join(".gitignore");
        let legacy: String = fs::read_to_string(&ignore)
            .unwrap()
            .lines()
            .filter(|line| *line != METRICS_LOCAL_IGNORE)
            .map(|line| format!("{line}\n"))
            .collect();
        fs::write(&ignore, &legacy).unwrap();
        git(dir.path(), &["commit", "-qam", "older build"]).unwrap();
        fs::write(&ignore, format!("{legacy}{METRICS_LOCAL_IGNORE}\n")).unwrap();
        fs::write(dir.path().join("user-notes.txt"), "unrelated").unwrap();
        let before = git_stdout(dir.path(), &["rev-list", "--count", "HEAD"]).unwrap();

        assert!(store.commit_ignore_rules().unwrap());
        assert!(
            !store.commit_ignore_rules().unwrap(),
            "a second run is a no-op"
        );
        let after = git_stdout(dir.path(), &["rev-list", "--count", "HEAD"]).unwrap();
        assert_eq!(
            after.trim().parse::<u32>().unwrap(),
            before.trim().parse::<u32>().unwrap() + 1
        );
        let status = git_stdout(
            dir.path(),
            &["status", "--porcelain=v1", "--untracked-files=all"],
        )
        .unwrap();
        assert_eq!(status.trim(), "?? user-notes.txt");
    }

    #[test]
    fn committing_write_leaves_unrelated_staged_files_out_of_the_commit() {
        let (dir, store) = temp_store();
        git(dir.path(), &["init", "-q"]).unwrap();
        store
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();

        fs::write(dir.path().join("unrelated.txt"), "user work").unwrap();
        git(dir.path(), &["add", "unrelated.txt"]).unwrap();
        store
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0")))
            .unwrap();

        let staged = git_stdout(dir.path(), &["diff", "--cached", "--name-only"]).unwrap();
        assert_eq!(staged.trim(), "unrelated.txt");
        let committed =
            git_stdout(dir.path(), &["show", "--pretty=", "--name-only", "HEAD"]).unwrap();
        assert!(!committed.lines().any(|path| path == "unrelated.txt"));
    }

    /// HS2-D9ZGAE: a headless commit that starts a best-effort push records its store so
    /// the CLI can ask the running host for a full sync; a deferred (server-owned) store
    /// is never recorded, and taking the set empties it.
    #[test]
    fn hs2_d9zgae_headless_published_stores_record_only_headless_pushes() {
        let with_remote = |store: FsStore, remote: &Path| {
            let dir = store.root().to_path_buf();
            git(&dir, &["config", "user.name", "Hot Sheet Test"]).unwrap();
            git(&dir, &["config", "user.email", "test@localhost"]).unwrap();
            git(&dir, &["remote", "add", "origin", remote.to_str().unwrap()]).unwrap();
            store
        };
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "--bare", "-q"]).unwrap();
        let headless_dir = tempfile::tempdir().unwrap();
        let headless = with_remote(
            FsStore::init_git(headless_dir.path(), &StoreMetadata::new("HS")).unwrap(),
            remote.path(),
        );
        let deferred_dir = tempfile::tempdir().unwrap();
        let deferred = with_remote(
            FsStore::init_git(deferred_dir.path(), &StoreMetadata::new("HS")).unwrap(),
            remote.path(),
        )
        .with_deferred_push();

        headless
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();
        headless
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAW")))
            .unwrap();
        deferred
            .write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")))
            .unwrap();

        // Other tests in this process may record their own stores concurrently.
        let taken = take_headless_published_stores();
        assert_eq!(
            taken.iter().filter(|root| *root == headless.root()).count(),
            1,
            "two commits record the store once: {taken:?}"
        );
        assert!(!taken.iter().any(|root| root == deferred.root()));
        assert!(
            !take_headless_published_stores()
                .iter()
                .any(|root| root == headless.root())
        );
    }

    #[cfg(unix)]
    #[test]
    fn committing_write_does_not_wait_for_a_slow_remote_push() {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::{Arc, Barrier, mpsc};
        use std::time::Duration;

        let (dir, store) = temp_store();
        let remote = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]).unwrap();
        git(dir.path(), &["config", "user.name", "Hot Sheet Test"]).unwrap();
        git(dir.path(), &["config", "user.email", "test@localhost"]).unwrap();
        git(dir.path(), &["add", "-A"]).unwrap();
        git(dir.path(), &["commit", "-q", "-m", "initial"]).unwrap();
        git(remote.path(), &["init", "--bare", "-q"]).unwrap();
        git(
            dir.path(),
            &["remote", "add", "origin", remote.path().to_str().unwrap()],
        )
        .unwrap();
        git(dir.path(), &["push", "-q", "-u", "origin", "HEAD"]).unwrap();

        let push_started = remote.path().join("push-started");
        let allow_push = remote.path().join("allow-push");
        fifo(&push_started);
        let hook = remote.path().join("hooks/pre-receive");
        fs::write(
            &hook,
            r#"#!/bin/sh
marker_dir="$(dirname "$0")/.."
printf 'started\n' > "$marker_dir/push-started"
attempt=0
while [ ! -f "$marker_dir/allow-push" ]; do
    attempt=$((attempt + 1))
    [ "$attempt" -lt 3000 ] || exit 1
    sleep 0.01
done
"#,
        )
        .unwrap();
        let mut permissions = fs::metadata(&hook).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&hook, permissions).unwrap();

        let spawned = Arc::new(Barrier::new(2));
        let finished = Arc::new(Barrier::new(2));
        let store = store.with_background_push_observer(BackgroundPushObserver {
            spawned: spawned.clone(),
            finished: finished.clone(),
        });
        let _saturation = HostSaturation::start(dir.path().join("saturation-io"));
        let (write_result_tx, write_result_rx) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let result = store.write_ticket_committing(&sample(ulid("01ARZ3NDEKTSV4RRFFQ69G5FAV")));
            write_result_tx.send(result).unwrap();
        });

        spawned.wait();
        let mut hook_signal = String::new();
        fs::File::open(&push_started)
            .unwrap()
            .read_to_string(&mut hook_signal)
            .unwrap();
        let write_result = write_result_rx.recv_timeout(Duration::from_secs(5));
        // Always unblock the git child, including on an assertion failure below.
        fs::write(&allow_push, b"").unwrap();
        assert_eq!(hook_signal, "started\n");
        write_result
            .expect("a local mutation waited for the blocked remote publication")
            .unwrap();

        finished.wait();
        let local_head = git_stdout(dir.path(), &["rev-parse", "HEAD"]).unwrap();
        let branch = git_stdout(dir.path(), &["symbolic-ref", "--short", "HEAD"]).unwrap();
        let remote_ref = format!("refs/heads/{}", branch.trim());
        let remote_head = git_stdout(remote.path(), &["rev-parse", &remote_ref]).unwrap();
        assert_eq!(remote_head.trim(), local_head.trim());
    }
}
