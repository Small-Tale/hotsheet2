//! `hotsheet` — the Hot Sheet 2 command-line interface. A thin binary over
//! `hotsheet-ticketing`: it reads and writes ticket files directly on disk
//! (`docs/04-core-server-cli.md` §4.4) and imports HS1 exports (`docs/07`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

mod ai_defaults;
mod dispatch;
mod note_input;
mod root_help;

use ai_defaults::{
    ai_settings_target, effective_ai_defaults, effective_ai_defaults_in, stored_ai_defaults,
};
use dispatch::coordination::CoordinationArgs;
use dispatch::jobs::JobCmd;
use dispatch::managed_commission::ManagedCommissionArgs;
use dispatch::managed_completion::{
    ManagedAdmissionArgs, ManagedCompletionArgs, ManagedHandoverArgs,
};
use dispatch::notify::NotifyCmd;
use dispatch::orchestration::OrchestrationArgs;
use dispatch::providers::{
    AccountCmd, FeedbackSynthesisCmd, GithubConnectArgs, GithubRecoverArgs, GitlabSignInArgs,
    InstalledProviderAttachArgs, JiraSignInArgs, KeyCmd, ProviderConnectArgs,
};
use dispatch::remotes::RemoteArgs;
use dispatch::server::{CertCmd, CiCmd, CommandsCmd, LifecycleCmd, NotificationsCmd, TerminalCmd};
use dispatch::setup::{AiSettingsCmd, HostDisksCmd, PluginCmd, SettingsCmd, TriggerArgs, WorkArgs};
use dispatch::store::CheckoutCmd;
use dispatch::tickets::{AttachArgs, LsFilters, NewArgs, PeopleCmd, TicketEditArgs};

use anyhow::{Context, Result, bail};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use hotsheet_cli::default_index_path;
use hotsheet_cli::notify_watch;
use hotsheet_model::{
    CloseReason, Confidence, NoteKind, Priority, ReviewKind, Status, Ticket, Timestamp, Ulid,
};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::{FsStore, TicketQuery};
use note_input::read_note_input;
use time::OffsetDateTime;

mod feedback_synthesis;

#[derive(Parser)]
#[command(name = "hotsheet", version, about = "Hot Sheet 2 CLI")]
struct Cli {
    /// Explicit synthetic credential activation for compiled debug fixtures only.
    #[arg(long, global = true, hide = true)]
    test_fixture_credentials: bool,
    /// Store directory (defaults to the current directory).
    #[arg(short = 'C', long = "path", global = true, default_value = ".")]
    path: PathBuf,
    /// Who is acting: human | ai | system (HS2-RD4M29); falls back to
    /// `HOTSHEET_ACTOR_ROLE`. Unset means unspecified, never assumed AI. An `ai` actor must
    /// score a completion (`--note-confidence`).
    #[arg(long, global = true, value_name = "ROLE")]
    actor_role: Option<String>,
    /// Stable id of the acting worker, account, or tool (with --actor-role); falls back to
    /// `HOTSHEET_ACTOR_ID`.
    #[arg(long, global = true, value_name = "ID")]
    actor_id: Option<String>,
    #[command(subcommand)]
    command: Cmd,
}

impl Cli {
    /// The acting role, if one was given (flag or `HOTSHEET_ACTOR_ROLE`).
    fn actor(&self) -> Result<Option<hotsheet_ticketing::actor::MutationActor>> {
        let env = |name: &str| std::env::var(name).ok();
        let role = self
            .actor_role
            .clone()
            .or_else(|| env("HOTSHEET_ACTOR_ROLE"));
        let id = self.actor_id.clone().or_else(|| env("HOTSHEET_ACTOR_ID"));
        match role.as_deref().map(str::trim) {
            None | Some("") => {
                if id.as_deref().is_some_and(|id| !id.trim().is_empty()) {
                    bail!("--actor-id requires --actor-role (human, ai, or system)");
                }
                Ok(None)
            }
            Some(role) => hotsheet_ticketing::actor::MutationActor::parse(role, id)
                .map(Some)
                .map_err(anyhow::Error::msg),
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Register, review and discover explicitly paired remote Hot Sheet servers.
    #[command(display_order = root_help::HOST)]
    Remote(RemoteArgs),
    /// Declare and explicitly bind project targets without creating ticket sources.
    #[command(display_order = root_help::COORDINATION)]
    Orchestration(OrchestrationArgs),
    /// Coordinate independent local integrator/worker sessions with durable exact assignments.
    #[command(display_order = root_help::COORDINATION)]
    Coordination(CoordinationArgs),
    /// Finalize one verified managed Git completion, or recover its existing receipt.
    #[command(display_order = root_help::COORDINATION)]
    ManagedComplete(ManagedCompletionArgs),
    /// Admit, show or abandon a batch member's pending managed completion (HS2-H1CBM8).
    #[command(display_order = root_help::COORDINATION)]
    ManagedAdmission(ManagedAdmissionArgs),
    /// Transfer a paired managed Git owner through its exact Pending epoch.
    #[command(display_order = root_help::COORDINATION)]
    ManagedHandover(ManagedHandoverArgs),
    /// Verify protected receiving remotes, then enable the managed authority (HS2-K4NXF9).
    #[command(display_order = root_help::COORDINATION)]
    ManagedCommission(ManagedCommissionArgs),
    /// Initialize a git-backed store here, or create and link a standalone one.
    #[command(display_order = root_help::STORES)]
    Init {
        /// Display prefix for ticket slugs (e.g. HS → HS-7F3K9Q).
        #[arg(long, default_value = hotsheet_ticketing::DEFAULT_TICKET_PREFIX)]
        prefix: String,
        /// Create a separate git-backed ticket store and link the current project to it.
        #[arg(long)]
        standalone: bool,
        /// Standalone store destination (default: ${HOTSHEET_HOME}/stores/<project>).
        #[arg(long, value_name = "PATH", requires = "standalone")]
        at: Option<PathBuf>,
        /// Configure this URL/path as the standalone store's origin remote.
        #[arg(long, value_name = "URL", requires = "standalone")]
        remote: Option<String>,
    },
    /// Idempotently prepare a code project and standalone Hot Sheet store for headless AI work.
    #[command(display_order = root_help::STORES)]
    Bootstrap {
        /// Code project to prepare (defaults to the current directory).
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// Standalone ticket store (defaults to a sibling `<project>.hs2` directory).
        #[arg(long, value_name = "PATH")]
        store: Option<PathBuf>,
        /// Display prefix for newly created ticket slugs.
        #[arg(long, default_value = hotsheet_ticketing::DEFAULT_TICKET_PREFIX)]
        prefix: String,
        /// Configure this existing Git remote as `origin` without replacing another URL.
        #[arg(long, value_name = "URL")]
        remote: Option<String>,
        /// Set up this AI tool even when it is not detected (repeatable).
        #[arg(long = "tool")]
        tools: Vec<String>,
    },
    /// Link this directory (a code repo) to an owned or designated ticket store, so later
    /// `hotsheet-cli` calls here find it without `-C` (docs/02 §2.8, HS2-5CXKZ0). Writes a
    /// gitignored `.hotsheet2/store` pointing at the store's absolute path.
    #[command(display_order = root_help::STORES)]
    Link {
        /// Path to an existing owned or designated ticket store.
        store: PathBuf,
    },
    /// Explicitly activate the current pre-release store/ticket format.
    #[command(display_order = root_help::STORES)]
    ActivateFormat {
        /// Confirm that older pre-release HS2 processes have been stopped and the
        /// compatibility break has been announced.
        #[arg(long)]
        acknowledge_pre_release_breakage: bool,
    },
    /// Show this store's ticket prefix, or change the prefix new tickets use (HS2-8QJ6W3).
    /// Existing tickets keep their slugs. Repeating the current prefix changes nothing.
    #[command(display_order = root_help::STORES)]
    Prefix {
        /// New prefix: 2 to 16 letters or digits, starting with a letter (upcased).
        prefix: Option<String>,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Report the formats this CLI creates and can open (for headless compatibility checks).
    #[command(display_order = root_help::STORES)]
    Compatibility {
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Create a new ticket.
    #[command(display_order = root_help::TICKETS)]
    New(NewArgs),
    /// Idempotently repair a source ticket's link to an existing follow-up.
    #[command(display_order = root_help::TICKETS)]
    LinkFollowUp { source: String, target: String },
    /// List / query tickets with optional filters and sort.
    #[command(display_order = root_help::TICKETS)]
    Ls {
        #[command(flatten)]
        filters: LsFilters,
    },
    /// List ticket-provider connections and their capabilities.
    #[command(display_order = root_help::PROVIDERS)]
    Providers {
        /// List only sources linked to the registered checkout containing the current directory.
        #[arg(long)]
        linked: bool,
        /// Emit the full provider descriptor as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Sign in with the Hot Sheet GitHub App using GitHub's device code flow.
    #[command(display_order = root_help::PROVIDERS)]
    GithubSignIn {
        /// GitHub.com or the web origin of a configured GitHub Enterprise instance.
        #[arg(long, default_value = "https://github.com")]
        web_base: String,
    },
    /// Sign in to Jira Cloud with Atlassian OAuth 2.0 (3LO) instead of a pasted API token.
    /// Prints the authorization URL, reads the redirect URL (or code) from standard input and
    /// prints the credential reference for `provider-connect jira`.
    #[command(display_order = root_help::PROVIDERS)]
    JiraSignIn(JiraSignInArgs),
    /// Sign in to GitLab (gitlab.com or a self-managed instance) with OAuth instead of a pasted
    /// access token. Prints the authorization URL, reads the redirect URL (or code) from
    /// standard input and prints the credential reference for `provider-connect gitlab`.
    #[command(display_order = root_help::PROVIDERS)]
    GitlabSignIn(GitlabSignInArgs),
    /// Create or update a GitHub Issues connection in this ticket store, safely repeatable.
    #[command(display_order = root_help::PROVIDERS)]
    GithubConnect(GithubConnectArgs),
    /// Resume or conditionally compensate a saved GitHub source awaiting its checkout link.
    #[command(display_order = root_help::PROVIDERS)]
    GithubRecover(GithubRecoverArgs),
    /// Configure a GitHub webhook key and print exact external callback steps.
    #[command(display_order = root_help::PROVIDERS)]
    GithubWebhookSetup {
        connection: String,
        /// Existing machine key reference created with `key set`.
        #[arg(long)]
        secret_ref: String,
    },
    /// Configure a Jira or GitLab webhook key (GitHub sources use github-webhook-setup's
    /// workflow) and print exact external webhook steps. Safely repeatable.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderWebhookSetup {
        connection: String,
        /// Existing machine key reference created with `key set`.
        #[arg(long)]
        secret_ref: String,
    },
    /// Create or update a GitLab or Jira ticket source, safely repeatable: the same validated
    /// workflow as the client form, optionally reusing a signed-in `--account`.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderConnect(ProviderConnectArgs),
    /// Attach an explicitly approved machine-installed ticket source to a checkout.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderAttachPlugin(InstalledProviderAttachArgs),
    /// Attach files to a provider-native ticket through its connection (for GitHub, its
    /// configured assets repository). Fails explicitly when the provider cannot.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderAttach {
        connection: String,
        id: String,
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// List tickets from one configured provider connection.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderLs { connection: String },
    /// Get one provider-native ticket.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderGet {
        connection: String,
        id: String,
        /// The linked checkout to authorize a machine-installed ticket source.
        #[arg(long)]
        checkout: Option<String>,
    },
    /// Prepare a private AI feedback draft or mark one human-reviewed; never publishes guidance.
    #[command(display_order = root_help::AI_TOOLS)]
    FeedbackSynthesis {
        #[command(subcommand)]
        command: FeedbackSynthesisCmd,
    },
    /// Temporarily disable an external provider connection: Hot Sheet stops reading from and
    /// writing to it, and its tickets are hidden until it is enabled again.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderDisable { connection: String },
    /// Re-enable a disabled provider connection.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderEnable { connection: String },
    /// Remove an external provider connection from the registry and unlink it from every checkout.
    /// The account stays signed in. To sign out separately, use `hotsheet account sign-out <ACCOUNT>`.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderRemove {
        connection: String,
        /// Emit the removal report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Create a ticket directly in a configured provider.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderNew {
        connection: String,
        title: String,
        #[arg(long, default_value = "issue")]
        category: String,
        #[arg(long, default_value = "default")]
        priority: String,
        #[arg(long)]
        details: Option<String>,
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// `human` when an AI creates this ticket because a person asked for it
        /// (HS2-BZQ5V6); requires `--actor-role ai`.
        #[arg(long, value_name = "human")]
        on_behalf_of: Option<String>,
    },
    /// Update a provider-native ticket with optional optimistic concurrency.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderEdit {
        connection: String,
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        details: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        expected_token: Option<String>,
        #[arg(long)]
        note: Option<String>,
        /// Read the note body from a UTF-8 file, or from stdin with `-`.
        #[arg(long, value_name = "PATH", conflicts_with = "note")]
        note_file: Option<PathBuf>,
        /// Permit literal `\\n` text outside Markdown code spans/blocks.
        #[arg(long, requires = "note")]
        allow_literal_backslash_n: bool,
        /// Edit this provider-native note id instead of appending a note.
        #[arg(long)]
        edit_note: Option<String>,
        /// Explicit appended kind, or correction with --edit-note: regular | activity | feedback_needed | status.
        #[arg(long)]
        note_kind: Option<String>,
        /// Concise plain-text timeline headline for an activity/status note.
        #[arg(long, conflicts_with = "clear_note_summary")]
        note_summary: Option<String>,
        /// Clear the timeline headline of the note named by --edit-note.
        #[arg(long, requires = "edit_note", conflicts_with = "note_summary")]
        clear_note_summary: bool,
        /// Provider-native feedback request note id answered by the appended note, or by the
        /// note named by --edit-note when the connection supports note_response_link.
        #[arg(long, conflicts_with = "clear_response_to")]
        response_to: Option<String>,
        /// Remove the response link from the note named by --edit-note (HS2-J4G9GB).
        #[arg(long, requires = "edit_note")]
        clear_response_to: bool,
        /// AI completion confidence (integer 0-100) recorded on the appended note, or the
        /// corrected score of the note named by --edit-note (note text then optional).
        #[arg(long, value_name = "0-100", value_parser = parse_confidence_arg)]
        note_confidence: Option<Confidence>,
        /// Remove the completion confidence from the note named by --edit-note.
        #[arg(long, requires = "edit_note", conflicts_with = "note_confidence")]
        clear_note_confidence: bool,
        /// A commit holding this ticket's work, in the checkout tracking the provider's
        /// project; repeatable. An AI completion verifies these are on the remote
        /// (HS2-Z0VYZ5).
        #[arg(long = "commit", value_name = "SHA")]
        commits: Vec<String>,
        /// The ticket has no code commits: an AI completion skips the remote-commit check
        /// and records the opt-out as a provider note (HS2-Z0VYZ5).
        #[arg(long, conflicts_with = "commits")]
        no_commit: bool,
    },
    /// Close a provider-native ticket.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderClose {
        connection: String,
        id: String,
        #[arg(long)]
        reason: String,
        /// A commit holding this ticket's work; repeatable. An AI `completed` close
        /// verifies these are on the remote (HS2-Z0VYZ5).
        #[arg(long = "commit", value_name = "SHA")]
        commits: Vec<String>,
        /// The ticket has no code commits; record the opt-out (HS2-Z0VYZ5).
        #[arg(long, conflicts_with = "commits")]
        no_commit: bool,
    },
    /// Replace provider assignees and/or request reviews when supported.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderAssign {
        connection: String,
        id: String,
        #[arg(long = "to", conflicts_with = "clear")]
        to: Vec<String>,
        #[arg(long)]
        clear: bool,
        /// Assign to the provider account authenticated by this connection.
        #[arg(long, conflicts_with_all = ["to", "clear", "reviews", "remove_reviews"])]
        me: bool,
        #[arg(long = "review")]
        reviews: Vec<String>,
        /// Remove review requests by request id or person email (HS2-GWT24J).
        #[arg(long = "remove-review", value_name = "EMAIL|REQUEST-ID")]
        remove_reviews: Vec<String>,
    },
    /// Inspect or write a Jira advisory process claim for a linked checkout source.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderAdvisoryClaim {
        checkout: String,
        connection: String,
        id: String,
        #[arg(value_parser = ["status", "claim", "renew", "release"])]
        action: String,
        #[arg(long)]
        worker: Option<String>,
        /// Stable v2:<13-digit-issued-ms>:<16-80 lowercase/digit/hyphen nonce> ID.
        #[arg(long)]
        operation: Option<String>,
        #[arg(long)]
        expires_ms: Option<i64>,
        /// Record a local provisional claim for replay after connectivity returns.
        #[arg(long)]
        provisional: bool,
    },
    /// Restore a Trash ticket in a git-backed provider, GitHub Issues, GitLab, or Jira (GH-5).
    #[command(display_order = root_help::PROVIDERS)]
    ProviderRestore { connection: String, id: String },
    /// Atomically reopen a Not Working ticket with a note and/or evidence files.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderReportNotWorking {
        connection: String,
        id: String,
        #[arg(long, conflicts_with = "note_file")]
        note: Option<String>,
        #[arg(long, conflicts_with = "note")]
        note_file: Option<PathBuf>,
        #[arg(long = "evidence")]
        evidence: Vec<PathBuf>,
        #[arg(long)]
        expected_token: Option<String>,
        /// The linked checkout to authorize a machine-installed ticket source (HS2-9953F3).
        #[arg(long)]
        checkout: Option<String>,
    },
    /// List, ungroup, or merge one provider connection's ticket groups (HS2-9953F3). A
    /// connection has no group registry, so groups are named by id; one without the
    /// `groups` capability refuses.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderGroups {
        connection: String,
        /// The linked checkout to authorize a machine-installed ticket source.
        #[arg(long, global = true)]
        checkout: Option<String>,
        /// Print JSON instead of text.
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        cmd: Option<dispatch::provider_groups::ProviderGroupsCmd>,
    },
    /// List, retry, or discard queued Jira write-behind edits through the running host
    /// (HS2-FGM2K4). Retry and discard are idempotent.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderOutbox {
        /// Jira connection id.
        connection: String,
        /// Print the host's JSON instead of one line per operation.
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        cmd: dispatch::provider_outbox::ProviderOutboxCmd,
    },
    /// Print a ticket's file by slug or ULID.
    #[command(display_order = root_help::TICKETS)]
    Show { id: String },
    /// Inspect ticket notes for deterministic repair suggestions.
    #[command(display_order = root_help::TICKETS)]
    Note {
        #[command(subcommand)]
        command: NoteCmd,
    },
    /// Apply one update independently to several git-backed tickets.
    #[command(display_order = root_help::TICKETS)]
    Batch {
        /// Ticket slugs or ULIDs; failures are reported per ticket.
        #[arg(required = true)]
        ids: Vec<String>,
        #[command(flatten)]
        update: TicketEditArgs,
    },
    /// Delete one note from a git-backed ticket.
    #[command(display_order = root_help::TICKETS)]
    DeleteNote { id: String, note_id: String },
    /// Delete a provider-native note when that connection supports note deletion.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderDeleteNote {
        connection: String,
        id: String,
        note_id: String,
    },
    /// Attach one or more files as a single durable batch.
    #[command(display_order = root_help::TICKETS)]
    Attach(AttachArgs),
    /// Rename a git-backed attachment by stable ULID.
    #[command(display_order = root_help::TICKETS)]
    AttachmentRename {
        id: String,
        attachment: String,
        filename: String,
    },
    /// Delete a git-backed attachment and its payload by stable ULID.
    #[command(display_order = root_help::TICKETS)]
    AttachmentDelete { id: String, attachment: String },
    /// Replace batch, actor, and purpose metadata for one or more attachment ULIDs.
    #[command(display_order = root_help::TICKETS)]
    AttachmentMetadata {
        id: String,
        #[arg(long = "attachment", required = true)]
        attachments: Vec<String>,
        /// JSON metadata object (`{}` clears optional fields); `-` reads stdin.
        #[arg(long)]
        file: PathBuf,
    },
    /// Replace one attachment's media annotations from JSON (object or bare array).
    #[command(display_order = root_help::TICKETS)]
    Annotate {
        id: String,
        attachment: String,
        #[arg(long, conflicts_with = "clear", required_unless_present = "clear")]
        file: Option<PathBuf>,
        #[arg(long, conflicts_with = "file")]
        clear: bool,
        #[arg(long)]
        json: bool,
    },
    /// Correct the actor provenance of one or more existing attachments.
    #[command(display_order = root_help::TICKETS)]
    AttachmentActor {
        id: String,
        #[arg(required = true)]
        attachment_ids: Vec<String>,
        #[arg(long)]
        actor_role: String,
        #[arg(long)]
        actor_id: Option<String>,
        #[arg(long)]
        actor_name: Option<String>,
    },
    /// Edit a ticket's fields (by slug or ULID).
    #[command(display_order = root_help::TICKETS)]
    Edit {
        id: String,
        #[command(flatten)]
        update: TicketEditArgs,
    },
    /// Record why a ticket was closed (close outcome; orthogonal to status).
    #[command(display_order = root_help::TICKETS)]
    Close {
        id: String,
        /// completed | not_planned | duplicate | obsolete | works_as_designed.
        #[arg(long)]
        reason: String,
        /// The duplicate target (slug or ULID); required when reason=duplicate.
        #[arg(long)]
        duplicate_of: Option<String>,
        /// A commit holding this ticket's work; repeatable. An AI `completed` close
        /// verifies these are on the remote (HS2-R8ZH4K).
        #[arg(long = "commit", value_name = "SHA")]
        commits: Vec<String>,
        /// The ticket has no code commits; record the opt-out (HS2-R8ZH4K).
        #[arg(long, conflicts_with = "commits")]
        no_commit: bool,
    },
    /// Restore a ticket from Trash to the status it held before it was deleted.
    #[command(display_order = root_help::TICKETS)]
    Restore { id: String },
    /// Permanently remove Trash tickets deleted at least this many days ago (the server
    /// runs the same sweep automatically). Git history keeps every purged file.
    #[command(display_order = root_help::TICKETS)]
    PurgeTrash {
        /// Override the project's shared trash_cleanup_days setting for this run.
        #[arg(long)]
        older_than_days: Option<u32>,
        /// List how many (and which) Trash tickets would be purged, without removing any
        /// (headless parity with the Lifecycle retention purge preview, HS2-1APM9K).
        #[arg(long)]
        dry_run: bool,
    },
    /// Set up an AI tool to work with this project, headless (writes its instruction
    /// section, worklist skill, and MCP config). No server or client required.
    #[command(display_order = root_help::STORES)]
    Setup {
        /// The tool to set up (e.g. `claude`). Omit together with --detect.
        tool: Option<String>,
        /// Set up every AI tool detected on this machine.
        #[arg(long, conflicts_with = "refresh")]
        detect: bool,
        /// Migrate settings and refresh every detected or previously managed tool.
        #[arg(long, conflicts_with = "tool")]
        refresh: bool,
        /// With --refresh: honor the `ai_setup.refresh_on_open` setting as opening a
        /// project does. `ask` lists the pending changes and `off` writes nothing; run
        /// `setup --refresh` without this flag to apply them (HS2-K99RB5).
        #[arg(long, requires = "refresh")]
        on_open: bool,
        /// Explain setup and connection problems without changing any files.
        #[arg(long, conflicts_with_all = ["refresh", "detect", "tool"])]
        diagnose: bool,
        /// Limit --diagnose to one plugin id (for example, codex).
        #[arg(long = "tool", requires = "diagnose")]
        diagnose_tool: Option<String>,
        /// Select the project instruction writer; does not rewrite instruction content.
        #[arg(long, value_parser = ["builtin", "rulesync"], conflicts_with = "diagnose")]
        guidance_owner: Option<String>,
        /// Project directory to write the tool config into (defaults to the store path).
        #[arg(long)]
        project: Option<PathBuf>,
        /// Print the structured setup report, including user-action notices.
        #[arg(long)]
        json: bool,
    },
    /// Register pinned rule/skill sources and choose project guidance, headlessly.
    #[command(display_order = root_help::STORES)]
    Guidance {
        /// Code project root; independent of its ticket providers.
        #[arg(long)]
        project: PathBuf,
        #[command(subcommand)]
        cmd: GuidanceCmd,
    },
    /// Manage AI-tool plugins (list built-in + installed; install/remove external ones).
    #[command(display_order = root_help::STORES)]
    Plugin {
        #[command(subcommand)]
        cmd: PluginCmd,
    },
    /// List detected, drivable AI tools and their plugin-declared model choices.
    #[command(display_order = root_help::AI_TOOLS)]
    AiTools {
        #[arg(long)]
        json: bool,
        /// Report executable versions, declarations, and prior launch evidence.
        #[arg(long)]
        compatibility: bool,
        /// Report typed outcomes and elapsed time for a fresh model catalog probe.
        #[arg(long, requires = "json", conflicts_with = "compatibility")]
        catalog_diagnostics: bool,
    },
    /// Read or update the project's default AI tool/model/effort (HS2-SW5S13).
    #[command(display_order = root_help::AI_TOOLS)]
    AiSettings {
        #[command(subcommand)]
        cmd: AiSettingsCmd,
    },
    /// Read/write core-owned project settings (shared = committed, local = gitignored).
    #[command(display_order = root_help::STORES)]
    Settings {
        #[command(subcommand)]
        cmd: SettingsCmd,
    },
    /// Choose which disks host health monitors on this machine (HS2-KBVZV1): the headless twin of
    /// App Settings → General → Host health disks. A running server applies it on its next sample.
    #[command(display_order = root_help::HOST)]
    HostDisks {
        #[command(subcommand)]
        cmd: HostDisksCmd,
    },
    /// Install, inspect, or remove the macOS terminal launch relay (HS2-HYF56Y): a per-user
    /// LaunchAgent that starts terminal brokers in the desktop session, so terminals keep a
    /// working macOS bootstrap namespace even when the server's own launch context died.
    #[command(display_order = root_help::AI_TOOLS)]
    TerminalRelay {
        #[command(subcommand)]
        cmd: dispatch::terminal_relay::TerminalRelayCmd,
    },
    /// Maintain the per-user detached terminal broker directory (HS2-RHJ221): `prune` removes
    /// stale socket and lock files that no live broker owns. Brokers run the same prune on start.
    #[command(display_order = root_help::AI_TOOLS)]
    TerminalBrokers {
        #[command(subcommand)]
        cmd: dispatch::terminal_brokers::TerminalBrokersCmd,
    },
    /// Install, inspect, or remove the macOS screen saver (HS2-MZM988): a real screen saver that
    /// shows the standby screen, so macOS asks for the account password when it ends.
    #[command(display_order = root_help::HOST)]
    Screensaver {
        #[command(subcommand)]
        cmd: dispatch::screensaver::ScreensaverCmd,
    },
    /// Inspect and run saved commands in a registered checkout through the local server.
    #[command(display_order = root_help::AI_TOOLS)]
    Commands {
        #[command(subcommand)]
        cmd: CommandsCmd,
    },
    /// Send a message to a live terminal AI session through the local server.
    #[command(display_order = root_help::AI_TOOLS)]
    Terminal {
        #[command(subcommand)]
        cmd: TerminalCmd,
    },
    /// Inspect or request a safe restart of the store's running local server.
    #[command(display_order = root_help::HOST)]
    Lifecycle {
        #[command(subcommand)]
        cmd: LifecycleCmd,
    },
    /// Read the selected store's current ticket-flow summary from the local server.
    #[command(display_order = root_help::COORDINATION)]
    TicketFlow,
    /// Read the running host's provider allowance snapshots without making a provider request.
    #[command(display_order = root_help::REPORTS)]
    ProviderUsage {
        #[command(subcommand)]
        cmd: Option<dispatch::provider_usage::ProviderUsageCmd>,
    },
    /// Read OpenAI API billing with an explicitly selected, existing machine Admin credential.
    #[command(display_order = root_help::REPORTS)]
    ProviderBilling(dispatch::provider_billing::Args),
    /// Read the selected store's live state (state word, claims, waiting on you, rates,
    /// and 24-hour peaks) from the local server, as glance surfaces see it
    /// (HS2-JTTQMY). `--all` prints every store the server hosts.
    #[command(display_order = root_help::REPORTS)]
    LiveState {
        #[arg(long)]
        all: bool,
    },
    /// Report a CI run to the local server, which pushes it as `main` CI in the live state of
    /// the checkout's linked stores (HS2-M8HHEA). Meant for the tool already watching CI.
    /// `ci clear` forgets a stored run (HS2-7PSBHQ).
    #[command(display_order = root_help::REPORTS)]
    Ci {
        #[command(subcommand)]
        cmd: CiCmd,
    },
    /// Print the selected store's recorded live state transitions as segments, plus the
    /// tickets completed in the window (HS2-9AN4DN), read from the store itself: no server is
    /// needed. The window is the last `--hours` (default 12, at most 168).
    #[command(display_order = root_help::REPORTS)]
    LiveHistory {
        #[arg(long, default_value_t = 12, value_parser = clap::value_parser!(u32).range(1..=168))]
        hours: u32,
    },
    /// Read the local server's recent activity timeline.
    #[command(display_order = root_help::REPORTS)]
    Activity {
        #[arg(long)]
        ticket: Option<String>,
        #[arg(long)]
        session: Option<String>,
        #[arg(long, value_parser = ["low", "normal", "high"])]
        min_importance: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Inspect and acknowledge the local server's notification feed.
    #[command(display_order = root_help::HOST)]
    Notifications {
        #[command(subcommand)]
        cmd: NotificationsCmd,
    },
    /// Notifier plugins: deliver Hot Sheet events to speech, ntfy, email, or external
    /// channels (machine-wide; no server needed). See docs/32-notifier-plugins.md.
    #[command(display_order = root_help::HOST)]
    Notify {
        #[command(subcommand)]
        cmd: NotifyCmd,
    },
    /// Claim a named resource for a duration, renew it, and release it (machine-wide; no
    /// server needed). See docs/36-resource-claims.md.
    #[command(display_order = root_help::COORDINATION)]
    Resource {
        #[command(subcommand)]
        cmd: dispatch::resources::ResourceCmd,
    },
    /// Reusable connections to external event services that hint a Git remote advanced, and
    /// the sources bound to them (machine-wide; no server needed). See
    /// docs/37-remote-change-notifications.md.
    #[command(display_order = root_help::HOST)]
    RemoteChange {
        #[command(subcommand)]
        cmd: dispatch::remote_change::RemoteChangeCmd,
    },
    /// Jobs: transient machine-local records of long-running work such as a wait for CI
    /// (docs/33-jobs.md). Reads the local Job store and runs the watch monitor; no
    /// server or ticket store is needed.
    #[command(visible_alias = "jobs")]
    #[command(display_order = root_help::COORDINATION)]
    Job {
        #[command(subcommand)]
        cmd: JobCmd,
    },
    /// Manage encrypted machine-local provider keys backed by one OS credential-store master.
    #[command(display_order = root_help::PROVIDERS)]
    Key {
        #[command(subcommand)]
        cmd: KeyCmd,
    },
    /// Register and discover code checkouts independently of ticket stores.
    #[command(display_order = root_help::STORES)]
    Checkout {
        #[command(subcommand)]
        cmd: CheckoutCmd,
    },
    /// Machine-wide provider sign-ins (GitHub, GitLab, Jira) and the projects using each.
    /// Ticket sources themselves belong to projects; see `checkout` (HS2-SM9PM8).
    #[command(display_order = root_help::PROVIDERS)]
    Account {
        #[command(subcommand)]
        cmd: AccountCmd,
    },
    /// Manage machine-local aliases for existing native Codex and Claude profile directories.
    #[command(display_order = root_help::PROVIDERS)]
    NativeAuthProfile {
        #[command(subcommand)]
        cmd: dispatch::native_auth_profile::NativeAuthProfileCmd,
    },
    /// Import an HS1 `hotsheet-export.json` into the store (creates it if needed).
    #[command(display_order = root_help::STORES)]
    Import {
        file: PathBuf,
        /// Prefix used if the store must be created first.
        #[arg(long, default_value = hotsheet_ticketing::DEFAULT_TICKET_PREFIX)]
        prefix: String,
        /// Read-only JSON comparison of exported attachment identities and payloads.
        #[arg(long, conflicts_with_all = ["restore_attachment", "confirm_omission"])]
        diagnose_attachments: bool,
        /// Restore only this diagnostic selection (TICKET_ULID/ATTACHMENT_ULID); repeatable.
        #[arg(long, value_name = "SELECTION")]
        restore_attachment: Vec<String>,
        /// Confirm an intentionally deleted attachment should stay absent; repeatable.
        #[arg(long, value_name = "SELECTION")]
        confirm_omission: Vec<String>,
    },
    /// Copy a ticket into another store as a new ticket (new ULID; original untouched).
    #[command(display_order = root_help::TICKETS)]
    Copy {
        /// Ticket to copy (slug or ULID) from the `-C` store.
        id: String,
        /// Destination store directory.
        #[arg(long = "to")]
        to: PathBuf,
    },
    /// Idempotently copy a ticket between provider connections (git stores initially).
    #[command(display_order = root_help::PROVIDERS)]
    ProviderCopy {
        id: String,
        #[arg(long = "to")]
        to: PathBuf,
        /// Stable caller-generated id; retries with the same id resolve one destination.
        #[arg(long = "operation-id")]
        operation_id: String,
    },
    /// Move a ticket to another store, keeping its ULID (leaves a tombstone in the source).
    /// git never forgets — this does NOT purge it from the source's history/remote.
    #[command(display_order = root_help::TICKETS)]
    Move {
        /// Ticket to move (slug or ULID) from the `-C` store.
        id: String,
        /// Destination store directory.
        #[arg(long = "to")]
        to: PathBuf,
        /// Confirm the move despite the retention/exposure caveat (required).
        #[arg(long)]
        yes: bool,
    },
    /// Idempotently copy then close a ticket across provider connections.
    #[command(display_order = root_help::PROVIDERS)]
    ProviderMove {
        id: String,
        #[arg(long = "to")]
        to: PathBuf,
        #[arg(long = "operation-id")]
        operation_id: String,
        #[arg(long)]
        yes: bool,
    },
    /// Assign people to a ticket and/or request their involvement (docs/10 §10.2). Person
    /// identity is the git email; `hotsheet people` maps it to a name.
    #[command(display_order = root_help::TICKETS)]
    Assign {
        id: String,
        /// A person expected to do the work (git email), repeatable — replaces the set.
        #[arg(long = "to")]
        to: Vec<String>,
        /// Clear all assignees.
        #[arg(long)]
        clear: bool,
        /// Request a person's involvement as `email:kind` (kind = feedback|review|fyi|work),
        /// repeatable. Soft (attention only) — use --blocked-by for hard ordering.
        #[arg(long = "review")]
        review: Vec<String>,
        /// Remove review requests, by request id or by a person's email (every request for
        /// that person), repeatable (HS2-GWT24J). Applied before --review.
        #[arg(long = "remove-review", value_name = "EMAIL|REQUEST-ID")]
        remove_review: Vec<String>,
    },
    /// Manage the committed `people.json` roster (git email → friendly name).
    #[command(display_order = root_help::TICKETS)]
    People {
        #[command(subcommand)]
        cmd: PeopleCmd,
    },
    /// Mark a ticket read on this machine (per-user local state; never committed).
    #[command(display_order = root_help::TICKETS)]
    Read { id: String },
    /// List the ticket groups in use, with how many tickets each holds (HS2-PDSHNN). A
    /// group is listed while at least one ticket outside Trash names it; names come from
    /// the project's group registry (HS2-9KZSD4).
    #[command(display_order = root_help::TICKETS)]
    Groups {
        /// Print `{"registry":…,"groups":[{"id","name","count","named","legacy","duplicate"}]}`
        /// instead of the table.
        #[arg(long)]
        json: bool,
        /// Also list the project's registry groups with no members (HS2-GXKX1Q).
        #[arg(long)]
        all: bool,
    },
    /// Create, rename, ungroup, merge, delete, or migrate ticket groups (HS2-8CDFKR,
    /// HS2-9KZSD4, HS2-GXKX1Q).
    #[command(name = "group")]
    #[command(display_order = root_help::TICKETS)]
    TicketGroup {
        #[command(subcommand)]
        cmd: dispatch::groups::GroupCmd,
    },
    /// List the project's milestones (HS2-9PYNCN, docs/38): open and conflicted ones, with
    /// `--all` closed ones too. Milestones live in the code checkout's registry
    /// (`.hotsheet2/milestones/`), so run this inside a checkout linked to the store.
    #[command(display_order = root_help::TICKETS)]
    Milestones {
        /// Print `{"registry":…,"milestones":[{"id","title","description","due_on","state",
        /// "closed_reason","closed_at","duplicate","conflict"}],"registry_sync":…}`.
        #[arg(long)]
        json: bool,
        /// Also list closed milestones.
        #[arg(long)]
        all: bool,
    },
    /// Create, show, edit, close, or reopen a milestone in the project's registry
    /// (HS2-9PYNCN, docs/38 §38.6). Each change is committed in the checkout.
    #[command(display_order = root_help::TICKETS)]
    Milestone {
        #[command(subcommand)]
        cmd: dispatch::milestones::MilestoneCmd,
    },
    /// Back up a Git ticket store to a remote and verify a completed HS1 import.
    #[command(display_order = root_help::STORES)]
    BackupRemote { url: String },
    /// Sync the store with its git remote now: fetch, integrate incoming changes through
    /// the semantic merge driver (rebase), and push local commits. Normally automatic — this
    /// is the explicit "sync now" (docs/02 §2.12). Every cycle records the store's durable
    /// sync health (HS2-ADHFKZ), which `--status` prints without contacting the remote.
    #[command(group(clap::ArgGroup::new("sync_json_mode").args(["status", "repair_attachments", "repair"])))]
    #[command(display_order = root_help::STORES)]
    Sync {
        /// Try bounded merge repair without rewriting either history, then publish through
        /// ordinary sync. The graphical Repair Sync action uses this same workflow.
        #[arg(long, conflicts_with_all = ["status", "abort_stalled_rebase", "adopt", "recover_stale_locks", "restore_saved_writes", "repair_attachments", "recover_attachment_repair", "run_repair"])]
        repair: bool,
        /// Print the store's sync health (last attempt/success, unpublished commits,
        /// failure state, reason, next step) instead of syncing. Read-only and local.
        #[arg(long, conflicts_with = "abort_stalled_rebase")]
        status: bool,
        /// Print JSON for `--status`, `--repair`, or `--repair-attachments`.
        #[arg(long, requires = "sync_json_mode")]
        json: bool,
        /// Abort a rebase or merge left in progress in the store, after recording a backup
        /// ref at the current HEAD. Local commits on the branch are kept; nothing is pushed.
        #[arg(long, conflicts_with = "adopt")]
        abort_stalled_rebase: bool,
        /// Move the store's branch to COMMIT, a history rebased onto the upstream in a
        /// temporary worktree to resolve a `conflict` (HS2-QR1K8R). Refused unless COMMIT
        /// contains the upstream and every local commit and has no conflict markers. Keeps
        /// a backup ref; never pushes.
        #[arg(long, value_name = "COMMIT", conflicts_with = "status")]
        adopt: Option<String>,
        /// Move aside the provably stale Git locks sync needs (HS2-T0V269): each one over
        /// 10 minutes old while no process has the store's Git directory open. Prints what
        /// it moved and kept; never deletes a lock, fetches, or pushes. Sync runs the same
        /// check by itself before every pass.
        #[arg(long, conflicts_with_all = ["status", "abort_stalled_rebase", "adopt"])]
        recover_stale_locks: bool,
        /// Write back and commit the changes an interrupted `--abort-stalled-rebase` saved
        /// under REF (`refs/hotsheet/sync-backup/<stamp>-saved-writes`) but never restored
        /// (HS2-RDPT34). `--status` names the ref. Only stranded paths are written; running it
        /// again changes nothing. Never pushes.
        #[arg(
            long,
            value_name = "REF",
            conflicts_with_all = ["status", "abort_stalled_rebase", "adopt", "recover_stale_locks"]
        )]
        restore_saved_writes: Option<String>,
        /// Review an oversized-attachment repair using a new mirror backup path.
        /// Without confirmation, the original store and remote are unchanged.
        #[arg(long, value_name = "BACKUP", conflicts_with_all = ["status", "abort_stalled_rebase", "adopt", "recover_stale_locks", "restore_saved_writes", "recover_attachment_repair", "run_repair"])]
        repair_attachments: Option<PathBuf>,
        /// Apply the exact reviewed attachment repair. Git refs are published by normal sync.
        #[arg(long, value_name = "TOKEN", requires = "repair_attachments")]
        confirm_attachment_repair: Option<String>,
        /// Confirm that the remote and collaborators can use Git LFS.
        #[arg(long, requires = "confirm_attachment_repair")]
        confirm_lfs_ready: bool,
        /// Finish or safely unwind an interrupted local attachment repair without publishing.
        #[arg(long, conflicts_with_all = ["status", "abort_stalled_rebase", "adopt", "recover_stale_locks", "restore_saved_writes", "run_repair"])]
        recover_attachment_repair: bool,
        /// Internal (HS2-SPVT6W): run the repair session a headless `sync` started for
        /// STALL in this process and record how it ended. Started by `sync` itself.
        #[arg(
            long,
            value_name = "STALL",
            hide = true,
            requires_all = ["repair_prompt", "repair_project"],
            conflicts_with_all = [
                "status",
                "abort_stalled_rebase",
                "adopt",
                "recover_stale_locks",
                "restore_saved_writes"
            ]
        )]
        run_repair: Option<String>,
        /// With `--run-repair`: the repair prompt.
        #[arg(long = "prompt", hide = true, requires = "run_repair")]
        repair_prompt: Option<String>,
        /// With `--run-repair`: the checkout the session works in.
        #[arg(long = "project", hide = true, requires = "run_repair")]
        repair_project: Option<PathBuf>,
    },
    /// Check store health and print read-only first-run/setup/migration guidance.
    #[command(args_conflicts_with_subcommands = true)]
    #[command(display_order = root_help::STORES)]
    Doctor {
        #[command(subcommand)]
        target: Option<dispatch::host_doctor::DoctorTarget>,
        /// Code-project directory to inspect for installed-tool setup and HS1 data.
        #[arg(long, default_value = ".")]
        project: PathBuf,
        /// First rename attachment entries whose stored filename is not one safe path
        /// component (for example `shots\a.png`), and their payload files, so those
        /// tickets read again. Idempotent; a ticket whose new names would collide is
        /// refused without any write (HS2-Z8X4XP).
        #[arg(long)]
        repair_attachment_names: bool,
        /// File or return the Up Next repair ticket for an exact path shown by doctor.
        #[arg(long, value_name = "PATH", conflicts_with = "repair_attachment_names")]
        create_repair_ticket: Option<String>,
    },
    /// List bounded machine-local child-process provenance for orphan investigation.
    #[command(display_order = root_help::HOST)]
    Processes,
    /// Rebuild the on-disk index (SQLite/FTS) from a full store walk. The index is a
    /// disposable cache, so this is always safe — use it after an external edit or if the
    /// index looks stale. Writes to the same path the server reads (docs/03 §3.4), then
    /// prunes index files older schema generations left that no running process holds.
    #[command(display_order = root_help::STORES)]
    Reindex {
        /// Index database file (default: ${HOTSHEET_HOME}/index/<store-hash>.v<schema>.sqlite).
        #[arg(long)]
        index: Option<PathBuf>,
    },
    /// Compare reported completion confidence with later outcomes (reopened vs. verified)
    /// per rubric band, to calibrate the bands over time (HS2-RD4M29).
    #[command(display_order = root_help::REPORTS)]
    ConfidenceReport {
        /// Print the full report (bands and every completion event) as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Time per started_phase over completed tickets: per-ticket wall time and active
    /// (live-claim) time, with medians and percentiles per phase (HS2-JS7E61).
    #[command(display_order = root_help::REPORTS)]
    PhaseReport {
        /// Only tickets completed at or after this day (YYYY-MM-DD, UTC) or RFC 3339 instant.
        #[arg(long)]
        since: Option<String>,
        /// Only tickets completed before this day (YYYY-MM-DD, UTC) or RFC 3339 instant.
        #[arg(long)]
        until: Option<String>,
        /// Print the full report, including every ticket's per-phase times, as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The store's activity digest for a time window (HS2-D33WPH): tickets created,
    /// completed, verified, new bugs, decisions answered, plus what waits on you and overdue
    /// work now. Deterministic and read-only; the scheduled digest sends the same content.
    #[command(display_order = root_help::REPORTS)]
    Digest {
        /// Window start: a relative span (`24h`, `7d`), a day (YYYY-MM-DD, UTC) or an RFC 3339 instant.
        #[arg(long)]
        since: String,
        /// Window end (exclusive), in the same forms; defaults to now.
        #[arg(long)]
        until: Option<String>,
        /// Print the digest as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Show the usage/cost metrics rollup for this store (docs/14) — total cost + tokens,
    /// by model, and by day. DB-free: settled rollup files + a live scan of the raw tail.
    #[command(display_order = root_help::REPORTS)]
    Metrics {
        #[command(subcommand)]
        action: Option<dispatch::usage_reroute::MetricsCmd>,
        /// Capture new numeric usage from this exact Codex Work session and worker.
        #[arg(long)]
        refresh_codex: bool,
        /// Settle history through this day (YYYY-MM-DD) into the per-contributor rollup
        /// file, advancing `last_rolled_up_through`, before reporting (docs/14 §14.3).
        #[arg(long, value_name = "YYYY-MM-DD")]
        roll_up: Option<String>,
        /// Retention: delete raw JSONL files whose day is before this (only what's already
        /// rolled up is removed). Runs after `--roll-up`.
        #[arg(long, value_name = "YYYY-MM-DD")]
        prune_before: Option<String>,
        /// Sum across every contributor's shared rollup file (a team view), not just this
        /// contributor (docs/14 §14.4).
        #[arg(long)]
        team: bool,
    },
    /// Preview or apply verifiable Claude usage price corrections without changing raw events.
    #[command(display_order = root_help::REPORTS)]
    Reprice {
        /// Atomically apply the previewed corrections to the local ledger.
        #[arg(long)]
        apply: bool,
        /// Rebuild a damaged local ledger from retained raw evidence (requires --apply).
        #[arg(long, requires = "apply")]
        rebuild_ledger: bool,
        /// Print the preview and result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Review or explicitly discard old Git-source permission answers; fresh approval is required.
    #[command(display_order = root_help::AI_TOOLS)]
    PermissionDiscard {
        /// Registered checkout id, alias, or root path.
        #[arg(long)]
        project: String,
        /// Verified linked Git ticket-source connection id.
        #[arg(long)]
        source: String,
        /// Confirm deletion of this source's old answers.
        #[arg(long)]
        confirm: bool,
    },
    /// Native lifecycle **permission hook** (docs/05 §5.7): reads PermissionRequest JSON
    /// from Claude or Codex, finds the current project server (falling back to
    /// $HOTSHEET_SERVER/$HOTSHEET_SECRET), and writes the provider-native decision. With no
    /// server or on transport failure it emits nothing, preserving the tool's normal prompt.
    #[command(display_order = root_help::AI_TOOLS)]
    PermissionHook {
        /// Provider that installed this hook; identifies the asking agent in the popup.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Forward Claude Code's status line and optionally report session usage to its local terminal.
    #[command(display_order = root_help::AI_TOOLS)]
    ClaudeStatusLine {
        /// Existing status-line executable and arguments after `--`. Omit for a silent status line.
        #[arg(last = true)]
        command: Vec<std::ffi::OsString>,
    },
    /// Diagnose the terminal hook route separately from MCP, without changing connection state.
    #[command(display_order = root_help::AI_TOOLS)]
    HookDiagnose {
        #[arg(long)]
        json: bool,
    },
    /// Launch an interactive AI tool for a code project, opening every configured ticket
    /// source and routing permission requests through the machine-local project server.
    #[command(display_order = root_help::AI_TOOLS)]
    Launch {
        /// The hook-capable tool to launch (currently `claude` or `codex`). A named tool is
        /// used as given and never falls back. Omit it to launch the first available
        /// hook-capable tool in the saved AI order (`ai-settings`): the default, then its
        /// backups, skipping a tool at its usage limit or one that cannot be prepared. The
        /// tool that started is printed (HS2-XYX602).
        tool: Option<String>,
        /// Project directory in which to run the tool (defaults to the current directory).
        #[arg(long)]
        project: Option<PathBuf>,
        /// Optionally link this existing Git ticket store while opening the project.
        #[arg(long, value_name = "PATH")]
        ticket_store: Option<PathBuf>,
        /// Create and associate this standalone git ticket store when none is linked.
        #[arg(long, value_name = "PATH", conflicts_with = "ticket_store")]
        create_ticket_store: Option<PathBuf>,
        /// Additional arguments passed to the tool after `--`.
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Regenerate the checkout's `.hotsheet2/worklist.md` from its linked ticket sources.
    ///
    /// An unregistered checkout uses the selected store. AI tools can read the worklist
    /// without the API. The server also regenerates it when tickets change.
    #[command(display_order = root_help::COORDINATION)]
    Worklist,
    /// Run the installed Hot Sheet server for this store as a child and wait for it to exit.
    /// Detached and supervised starts are client-owned (HS2-4072GM).
    #[command(display_order = root_help::HOST)]
    Serve {
        /// Address to bind. Loopback defaults to HTTP; off-loopback defaults to mTLS.
        /// An explicit remote transport may override either default (HS2-W4JJJE).
        #[arg(long, default_value = "127.0.0.1:8787")]
        bind: String,
        /// Direct listener transport. HTTP is explicit; off-loopback without this flag
        /// retains the existing mTLS default (HS2-W4JJJE).
        #[arg(long, value_parser = ["http", "https", "mtls"], conflicts_with_all = ["stop", "list"])]
        remote_transport: Option<String>,
        /// Loopback address of the plain-HTTP listener a remote listener keeps for this
        /// machine's own CLI, hooks and sessions (default `127.0.0.1:0`, a free port;
        /// HS2-QPJQ7A). Pin it to keep one URL across restarts.
        #[arg(long, conflicts_with_all = ["stop", "list"])]
        local_bind: Option<String>,
        /// Shared secret for `X-Hotsheet-Secret` (generated + printed by the server if omitted).
        #[arg(long, conflicts_with = "list")]
        secret: Option<hotsheet_sync::secret::SecretString>,
        /// Stop the running server for this store, then exit.
        #[arg(long, conflicts_with = "list")]
        stop: bool,
        /// With --stop, also kill every terminal retained for this project.
        #[arg(long, requires = "stop", conflicts_with = "list")]
        kill_all_terminals: bool,
        /// With --stop, also stop a server owned by the pinned production host
        /// (`local-host-snapshot`), which an ordinary stop refuses (HS2-9AWEX5).
        #[arg(long, requires = "stop", conflicts_with = "list")]
        force: bool,
        /// List every registered machine server and its hosted stores. Registrations are
        /// deduplicated by server identity, health-checked, and never expose bearer secrets.
        #[arg(long, conflicts_with = "stop")]
        list: bool,
    },
    /// Manage this project's Tier-1 mTLS material — a per-project CA + per-device client
    /// certs — so the server can bind off-loopback securely (HS2-VT3JMF).
    #[command(display_order = root_help::HOST)]
    Cert {
        #[command(subcommand)]
        cmd: CertCmd,
    },
    /// Git-invoked semantic 3-way merge for ticket files (not run by hand — it's the
    /// `merge=hotsheet-ticket` driver `hotsheet init` registers). Args are git's
    /// %O (base) %A (ours/output) %B (theirs). Exit 0 = clean, 1 = body conflict.
    #[command(hide = true)]
    MergeDriver {
        /// HS2-WWH6Q3: merge the `people.json` roster (the `merge=hotsheet-roster`
        /// driver) instead of a ticket file.
        #[arg(long)]
        roster: bool,
        base: PathBuf,
        ours: PathBuf,
        theirs: PathBuf,
    },
    /// Claim the next available ticket for a worker (local lease).
    #[command(display_order = root_help::COORDINATION)]
    ClaimNext {
        /// Worker id recorded on the claim; falls back to `HOTSHEET_WORKER_ID` and is
        /// required (HS2-1D5NM4).
        #[arg(long)]
        worker: Option<String>,
        /// Human-readable worker label.
        #[arg(long)]
        label: Option<String>,
        /// Lease length in minutes, 1 to 1440 (default 30, HS2-1D5NM4).
        #[arg(long)]
        lease_minutes: Option<i64>,
        /// Estimated completion time for a non-trivial ticket: a duration from now (`45m`,
        /// `2h`, `1h30m`) or an RFC 3339 timestamp (HS2-DQQ0AX).
        #[arg(long)]
        eta: Option<String>,
        /// Only select tickets assigned to this person: an email, or `me` for the store's
        /// git user.email (HS2-NHEJ10, docs/10 §10.4).
        #[arg(long, conflicts_with = "unassigned")]
        assignee: Option<String>,
        /// Only select tickets with no assignee (HS2-NHEJ10).
        #[arg(long)]
        unassigned: bool,
        /// Claim across every local ticket store linked to this project (a checkout id,
        /// alias, or root path such as `.`), in source precedence: the default source
        /// first, then registry order (HS2-7GG5PY). Ignores `-C`.
        #[arg(long)]
        checkout: Option<String>,
        /// HS2-GSAA65: claim the next Up Next ticket of this provider connection instead
        /// (GitHub's label, or a Jira source's per-source label). The claim goes through
        /// the claim backend the connection is bound to (`resource source bind`); an unbound
        /// connection, or a source without an Up Next selector, is refused.
        #[arg(
            long,
            value_name = "CONNECTION",
            conflicts_with_all = ["checkout", "assignee", "unassigned", "eta"]
        )]
        connection: Option<String>,
        /// With `--connection`, also consult this project's claim-backend registry
        /// (`<DIR>/.hotsheet2/resource-claims.json`); its binding wins.
        #[arg(long, value_name = "DIR", requires = "connection")]
        claim_project: Option<PathBuf>,
    },
    /// Claim one exact open ticket by slug or ULID (local lease), even a blocked one:
    /// the output prints its blocked reason to re-evaluate (HS2-BAK4BC).
    #[command(display_order = root_help::COORDINATION)]
    Claim {
        id: String,
        /// Worker id recorded on the claim; falls back to `HOTSHEET_WORKER_ID` and is
        /// required (HS2-1D5NM4).
        #[arg(long)]
        worker: Option<String>,
        /// Human-readable worker label.
        #[arg(long)]
        label: Option<String>,
        /// Lease length in minutes, 1 to 1440 (default 30, HS2-1D5NM4).
        #[arg(long)]
        lease_minutes: Option<i64>,
        /// Compatibility flag; an exact claim starts a Not Started ticket unless --no-start.
        #[arg(long, conflicts_with = "no_start")]
        start: bool,
        /// Lease the ticket without starting it: a Not Started ticket keeps its status and
        /// phase until `edit --status started` or a `--started-phase` edit starts it
        /// (HS2-QZVKDV). Refused for a Backlog ticket.
        #[arg(long, conflicts_with = "connection")]
        no_start: bool,
        /// Estimated completion time for a non-trivial ticket: a duration from now (`45m`,
        /// `2h`, `1h30m`) or an RFC 3339 timestamp (HS2-DQQ0AX).
        #[arg(long, conflicts_with = "connection")]
        eta: Option<String>,
        /// HS2-3SJ8JX: claim a provider ticket instead. `ID` is then its native id (an issue
        /// number or key) and the claim goes through the claim backend this connection is
        /// bound to (`resource source bind`). An unbound connection is refused.
        #[arg(long, value_name = "CONNECTION")]
        connection: Option<String>,
        /// With `--connection`, also consult this project's claim-backend registry
        /// (`<DIR>/.hotsheet2/resource-claims.json`); its binding wins.
        #[arg(long, value_name = "DIR", requires = "connection")]
        claim_project: Option<PathBuf>,
    },
    /// Release a claim (only the holding worker, unless --force), or with `--all` every claim
    /// the worker holds.
    #[command(display_order = root_help::COORDINATION)]
    Release {
        #[arg(required_unless_present = "all")]
        id: Option<String>,
        /// The worker's own id; falls back to `HOTSHEET_WORKER_ID` and is required
        /// (HS2-1D5NM4).
        #[arg(long)]
        worker: Option<String>,
        #[arg(long, conflicts_with = "connection")]
        force: bool,
        /// Release every claim held by `--worker` (a launcher's end-of-session safety net).
        #[arg(long, conflicts_with_all = ["id", "force", "connection"])]
        all: bool,
        /// HS2-3SJ8JX: release a provider ticket's process claim instead. `ID` is then its
        /// native id; only this machine's own claim can be released.
        #[arg(long, value_name = "CONNECTION")]
        connection: Option<String>,
        /// With `--connection`, also consult this project's claim-backend registry
        /// (`<DIR>/.hotsheet2/resource-claims.json`); its binding wins.
        #[arg(long, value_name = "DIR", requires = "connection")]
        claim_project: Option<PathBuf>,
    },
    /// Renew a claim's lease (must be the holding worker).
    #[command(display_order = root_help::COORDINATION)]
    Renew {
        id: String,
        /// The worker's own id; falls back to `HOTSHEET_WORKER_ID` and is required
        /// (HS2-1D5NM4).
        #[arg(long)]
        worker: Option<String>,
        /// Lease length in minutes, 1 to 1440 (default 30, HS2-1D5NM4).
        #[arg(long)]
        lease_minutes: Option<i64>,
        /// A new estimated completion time, replacing the current one (HS2-DQQ0AX). Without it the
        /// estimate is kept, and renew warns once it has passed.
        #[arg(long, conflicts_with = "connection")]
        eta: Option<String>,
        /// HS2-3SJ8JX: renew a provider ticket's process claim instead. `ID` is then its
        /// native id. A provisional claim is reconciled with the backend here.
        #[arg(long, value_name = "CONNECTION")]
        connection: Option<String>,
        /// With `--connection`, also consult this project's claim-backend registry
        /// (`<DIR>/.hotsheet2/resource-claims.json`); its binding wins.
        #[arg(long, value_name = "DIR", requires = "connection")]
        claim_project: Option<PathBuf>,
    },
    /// Run a local command while renewing one exact live ticket claim (HS2-MFYYJ9).
    #[command(display_order = root_help::COORDINATION)]
    ClaimRun {
        id: String,
        #[arg(long)]
        worker: String,
        /// Lease duration for guarded renewals; seconds permit short synthetic tests.
        #[arg(long, default_value_t = 1800, value_parser = clap::value_parser!(u64).range(2..=3600))]
        lease_seconds: u64,
        /// HS2-GSAA65: guard the command with this worker's provider process claim on
        /// `ID` (a native id) through the connection's bound claim backend. The claim must
        /// be a confirmed exclusive claim: a provisional (offline) claim is refused.
        #[arg(long, value_name = "CONNECTION")]
        connection: Option<String>,
        /// With `--connection`, also consult this project's claim-backend registry
        /// (`<DIR>/.hotsheet2/resource-claims.json`); its binding wins.
        #[arg(long, value_name = "DIR", requires = "connection")]
        claim_project: Option<PathBuf>,
        /// Command and arguments after `--`.
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<std::ffi::OsString>,
    },
    /// Internal gated child used to join a Windows Job Object before work starts.
    #[cfg(windows)]
    #[command(hide = true)]
    ClaimRunChild {
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<std::ffi::OsString>,
    },
    /// Drive a real AI tool for this project (the headless "play"): launch/inject a turn
    /// and stream it. Applies HS2-103 launch safety. No server or client required.
    #[command(display_order = root_help::AI_TOOLS)]
    Trigger(TriggerArgs),
    /// Work the Up Next queue headlessly: drive the tool one turn at a time until Up Next
    /// is drained (or `--max` turns / a thrash stall). Applies HS2-103 launch safety.
    #[command(display_order = root_help::AI_TOOLS)]
    Work(WorkArgs),
}

#[derive(Subcommand)]
enum NoteCmd {
    /// Diagnose one note or every note on a ticket, or sweep every open ticket with
    /// `--all` (HS2-AYSFZ1). Read-only; repair each finding with its proposed operation.
    Doctor {
        /// Ticket slug or ULID; omit it with --all.
        id: Option<String>,
        #[arg(long)]
        note: Option<String>,
        /// Sweep every open ticket in the store and list those with findings.
        #[arg(long)]
        all: bool,
        /// With --all, keep only this finding id (for example unflagged_feedback_prompt).
        #[arg(long)]
        finding: Option<String>,
        /// With --all, sweep every ticket source linked to this checkout (id, alias, or
        /// root path such as `.`) instead of the -C store; other providers are listed as
        /// unsupported (HS2-ZD72B0).
        #[arg(long, requires = "all")]
        checkout: Option<String>,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand, Debug)]
enum GuidanceCmd {
    /// Read local project evidence and pinned guidance recommendations as JSON.
    Recommendations,
    /// Preview the exact bounded context and questions for an optional AI interview.
    RecommendInterviewPreview,
    /// Record consent to share the previewed context with an AI tool of your choice.
    RecommendInterviewOpen {
        #[arg(long)]
        fingerprint: String,
        #[arg(long)]
        consent: bool,
    },
    /// Record bounded advisory JSON returned by the chosen AI tool.
    RecommendInterviewSubmit {
        #[arg(long)]
        fingerprint: String,
        #[arg(long)]
        answer_file: PathBuf,
    },
    /// Accept or dismiss one exact recommendation; accepting selects but does not apply it.
    RecommendDecide {
        #[arg(long)]
        source: String,
        #[arg(long, value_parser = ["rule", "skill"])]
        kind: String,
        #[arg(long)]
        name: String,
        #[arg(long)]
        fingerprint: String,
        #[arg(long, value_parser = ["accept", "dismiss"])]
        decision: String,
    },
    /// List installed and available rules/skills from registered sources.
    List {
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        tag: Option<String>,
    },
    /// Check registered source refs without changing their pinned commits.
    CheckUpdates,
    /// Review selected rule and skill changes at a source's observed revision without writing.
    Review {
        #[arg(long)]
        source: String,
    },
    /// Check standalone Rulesync lock freshness with an installed Rulesync 38 executable.
    CheckRulesyncUpdates,
    /// Resolve a source tag or commit and cache its verified manifest for offline refresh.
    Register {
        #[arg(long, default_value = "ai-playbook")]
        id: String,
        #[arg(long, default_value = hotsheet_plugins::guidance_sources::DEFAULT_REPOSITORY)]
        repository: String,
        #[arg(long = "ref", default_value = "main")]
        requested_ref: String,
        /// Only register if the ref still resolves to this reviewed full commit.
        #[arg(long)]
        expected_commit: Option<String>,
    },
    /// Resolve several source rows and refs into an exact immutable pin set as JSON.
    ReviewBatch {
        #[arg(long)]
        sources_file: PathBuf,
    },
    /// Atomically register the exact pin set emitted by review-batch.
    RegisterBatch {
        #[arg(long)]
        review_file: PathBuf,
    },
    /// Replace this source's selected rules and skills; repeat each flag as needed.
    Select {
        #[arg(long)]
        source: String,
        #[arg(long = "rule")]
        rules: Vec<String>,
        #[arg(long = "skill")]
        skills: Vec<String>,
    },
    /// List the bundled Hot Sheet guidance sections, or turn them off and on (HS2-0CE1A1).
    /// Without flags it prints each section as JSON; with flags it records the choice, and
    /// `apply` writes it, as for rule selections.
    Sections {
        /// Turn this bundled section off; repeat as needed.
        #[arg(long = "disable")]
        disable: Vec<String>,
        /// Turn this bundled section back on; repeat as needed.
        #[arg(long = "enable")]
        enable: Vec<String>,
    },
    /// Cache an older rule from a reviewed immutable source commit without moving the pin.
    CacheRuleVersion {
        #[arg(long)]
        source: String,
        #[arg(long)]
        rule: String,
        #[arg(long = "ref")]
        requested_ref: String,
        #[arg(long)]
        expected_commit: String,
    },
    /// Choose a cached rule digest, or omit the digest to use the current pin.
    ChooseRuleVersion {
        #[arg(long)]
        source: String,
        #[arg(long)]
        rule: String,
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Apply selected guidance through the project's chosen writer.
    Apply,
    /// Review one customized managed guidance section against its new version, or save a
    /// resolution (HS2-762WT3). Without a resolution flag it prints the base, your version,
    /// the new version and a proposal with conflict markers as JSON.
    Merge {
        /// The section name, as in `<!-- hotsheet:begin section=<name> v=N -->`.
        #[arg(long)]
        section: String,
        /// The project-relative instruction file holding the section.
        #[arg(long, default_value = "AGENTS.md", value_parser = ["AGENTS.md", "CLAUDE.md"])]
        file: String,
        /// Save this hand-merged section; it keeps the begin and end markers and no
        /// conflict marker may remain.
        #[arg(long, group = "resolution")]
        result_file: Option<PathBuf>,
        /// Keep your version and mark it as the new version.
        #[arg(long, group = "resolution")]
        keep_mine: bool,
        /// Replace your version with the new version (reset to managed); specifics stay.
        #[arg(long, group = "resolution")]
        use_new: bool,
        /// Refuse the save when your version no longer has this `yours_sha256` from a review.
        #[arg(long, requires = "resolution")]
        expected_sha256: Option<String>,
    },
    /// Review managed guidance changes and optionally commit the approved files.
    Commit {
        /// Review without writing. This is the default.
        #[arg(long, conflicts_with = "apply")]
        check: bool,
        /// Write a dedicated guidance commit after the review passes.
        #[arg(long)]
        apply: bool,
    },
    /// Select the built-in or Rulesync instruction writer for this project.
    Owner {
        #[arg(value_parser = ["builtin", "rulesync"])]
        owner: String,
        /// Preview retaining both reviewed files and print the adoption approval as JSON.
        #[arg(long, conflicts_with = "adopt_reviewed")]
        preview: bool,
        /// Adopt the existing reviewed Rulesync rule with the approval from --preview.
        #[arg(long, value_name = "APPROVAL")]
        adopt_reviewed: Option<String>,
    },
}

fn main() -> Result<()> {
    // `| head` closing our stdout is a normal end of output, not a panic (HS2-4BT3VF).
    hotsheet_cli::broken_pipe::install_broken_pipe_exit();
    hotsheet_cli::init_logging();
    // HS2-VPZGJK: a Git store bound to an external or Upstash backend claims through it.
    hotsheet_resource_claims::store_claims::install();
    // HS2-45SNE9: drive Claude-channel and app-server tools in process when no approved
    // ai_drive package takes the turn (the FDNC72 native fallback), and read their model
    // catalogs.
    hotsheet_ai_drive::install();
    // HS2-PT5ZYX: list and deliver the first-party notifiers, in process when no approved
    // `notifiers` package takes the delivery (the docs/32 §32.6.1 native fallback).
    hotsheet_notifiers::install();
    // HS2-4B8S1X: run v1 claim backends in process when the packaged `claim-backends`
    // bridge does not take an operation (the HS2-EPAEFN native fallback).
    hotsheet_claim_backends::install();
    // HS2-9TV6A2: this executable implements `merge-driver`; stores it syncs, creates, or
    // links register it as their semantic ticket merge driver.
    if let Ok(program) = std::env::current_exe() {
        hotsheet_ticketing::merge_driver::set_program(program);
    }
    if std::env::args_os()
        .skip(1)
        .eq([std::ffi::OsString::from("--test-fixture-capabilities")])
    {
        println!(
            "{}",
            serde_json::json!({
                "isolated_native_credentials": hotsheet_ticketing::secrets::test_credentials_available(),
            })
        );
        return Ok(());
    }
    if hotsheet_cli::print_revision_status_if_requested() {
        return Ok(());
    }
    let mut cli = parse_cli()?;
    if cli.test_fixture_credentials {
        hotsheet_ticketing::secrets::enable_test_credentials()?;
    }
    #[cfg(windows)]
    let guarded_helper = matches!(&cli.command, Cmd::ClaimRunChild { .. });
    #[cfg(not(windows))]
    let guarded_helper = false;
    if !guarded_helper {
        hotsheet_aitools::probe::configure_process_journal(hotsheet_plugins::hotsheet_home());
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    // Resolve which store to operate on: an explicit -C, else $HOTSHEET_STORE, else a
    // `.hotsheet2/store` link walked up from cwd — so a standalone store is found without -C
    // (HS2-5CXKZ0). `init`/`link` operate on the literal path, not a resolved one.
    if cli.command.resolves_store_path() {
        cli.path = hotsheet_cli::resolve_store_path(cli.path, &cwd);
    }
    let refresh = cli.command.refreshes_worklists();
    let ctx = dispatch::Ctx {
        actor: cli.actor()?,
        path: cli.path,
        cwd,
    };
    // HS2-8VAXXA: with no live server for the store, the CLI routes its own transitions.
    let watch = writes_tickets(&cli.command)
        .then(|| notify_watch::Watch::before(&ctx.path))
        .flatten();
    // HS2-0M383C: a worker without a live terminal learns here that a sync gave its claim
    // to another machine, once, before its next ticket or claim command.
    dispatch::lost_claims::warn(&cli.command, &ctx.path, ctx.actor.as_ref());
    let result = dispatch::run(cli.command, &ctx);
    // HS2-D9ZGAE: ask the running host to sync every store this command committed to,
    // even when the command failed after a commit.
    hotsheet_cli::sync_kick::kick_recorded_writes(&hotsheet_plugins::hotsheet_home());
    if let (Ok(()), Some(watch)) = (&result, watch) {
        watch.after();
    }
    if result.is_ok() && refresh {
        refresh_checkout_worklists(&ctx.path, &ctx.cwd)?;
    }
    result
}

/// Only commands that write to the local ticket store need a notification watch.
fn writes_tickets(cmd: &Cmd) -> bool {
    use dispatch::Group;
    if matches!(
        cmd,
        Cmd::Doctor {
            create_repair_ticket: Some(_),
            ..
        }
    ) {
        return true;
    }
    matches!(cmd.group(), Group::Tickets | Group::Claims)
        && !matches!(
            cmd,
            Cmd::ManagedComplete(_)
                | Cmd::ManagedAdmission(_)
                | Cmd::ManagedHandover(_)
                | Cmd::Ls { .. }
                | Cmd::Show { .. }
                | Cmd::Note { .. }
                | Cmd::Read { .. }
                | Cmd::Groups { .. }
                | Cmd::Milestones { .. }
                | Cmd::Milestone { .. }
                | Cmd::People { .. }
                | Cmd::ConfidenceReport { .. }
                | Cmd::PhaseReport { .. }
                | Cmd::Digest { .. }
                | Cmd::Metrics { .. }
        )
}

fn parse_cli() -> Result<Cli> {
    // HS2-H0MF53: Clap's generated debug command builder alone reserves about
    // 1.66 MiB, exceeding the Windows entry stack. Keep parsing off that stack;
    // 8 MiB provides headroom over the measured 4 MiB successful startup budget.
    let parser = std::thread::Builder::new()
        .name("hotsheet-cli-parser".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            let mut command = Cli::command();
            let matches = command.try_get_matches_from_mut(std::env::args_os());
            let show_grouped = matches
                .as_ref()
                .err()
                .is_some_and(|error| root_help::is_root_help(&mut command, error));
            drop(command);
            let mut matches = if show_grouped {
                root_help::grouped(Cli::command()).get_matches()
            } else {
                matches.unwrap_or_else(|error| error.exit())
            };
            Cli::from_arg_matches_mut(&mut matches)
                .unwrap_or_else(|error| error.format(&mut Cli::command()).exit())
        })
        .context("start CLI parser thread")?;
    match parser.join() {
        Ok(cli) => Ok(cli),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

fn parse_review_kind(s: &str) -> Result<ReviewKind> {
    s.parse()
        .map_err(|_| anyhow::anyhow!("invalid review kind '{s}' (work|feedback|review|fyi)"))
}

/// Percent-encode a terminal id for one URL path segment.
fn urlencoding_component(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

/// Refresh every registered checkout backed by `store_path`. If the current checkout is
/// not registered yet, still maintain its local projection from the resolved store.
fn refresh_checkout_worklists(store_path: &Path, cwd: &Path) -> Result<()> {
    let store_path =
        hotsheet_sync::paths::canonicalize(store_path).unwrap_or_else(|_| store_path.to_path_buf());
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let mut refreshed_current = false;
    let mut had_matching_store_checkout = false;
    for checkout in registry.list()? {
        let matches = checkout.stores.iter().any(|candidate| {
            hotsheet_sync::paths::canonicalize(Path::new(candidate))
                .unwrap_or_else(|_| PathBuf::from(candidate))
                == store_path
        });
        if matches {
            had_matching_store_checkout = true;
            refreshed_current |= hotsheet_sync::paths::canonicalize(Path::new(&checkout.root))
                .ok()
                .as_ref()
                == hotsheet_sync::paths::canonicalize(cwd).ok().as_ref();
            // HS2-KAG7HJ: a linked store that cannot be opened right now leaves this
            // checkout's worklist as it was. Regenerating without its tickets would drop
            // them, and failing would turn the command that just succeeded into an error.
            let Ok(stores) = checkout
                .stores
                .iter()
                .map(FsStore::open)
                .collect::<Result<Vec<_>, _>>()
            else {
                eprintln!(
                    "warning: worklist for checkout {} not refreshed: a linked ticket store cannot be opened",
                    checkout.id
                );
                continue;
            };
            let mut by_id: BTreeMap<Ulid, Ticket> = BTreeMap::new();
            for store in &stores {
                for ticket in indexed_up_next_tickets(store)? {
                    match by_id.get(&ticket.id) {
                        Some(existing) if existing.status != Status::Moved => {}
                        _ => {
                            by_id.insert(ticket.id, ticket);
                        }
                    }
                }
            }
            hotsheet_ticketing::worklist::regenerate_checkout_from_tickets(
                &checkout,
                &by_id.into_values().collect::<Vec<_>>(),
            )?;
        }
    }
    // Only fall back to a cwd-derived worklist when this store backs no registered checkout. When it
    // does (the standard separate ticket-store + code-checkout setup), the registered checkout above
    // already got the worklist, and this fallback would otherwise write a second one into the ticket
    // store itself whenever a mutation runs with cwd resolving to the store (HS2-00Q744). A standalone
    // store-that-is-also-the-project (no registered checkout) still gets its local worklist here.
    if !refreshed_current && !had_matching_store_checkout && FsStore::open(&store_path).is_ok() {
        let checkout_root = local_checkout_root(&store_path, cwd);
        let store = FsStore::open(&store_path)?;
        let tickets = indexed_up_next_tickets(&store)?;
        // HS2-7WVW4B: an automatic refresh never recreates a store or project that is gone.
        hotsheet_ticketing::worklist::refresh_for_project_from_tickets(
            &tickets,
            &checkout_root.join(hotsheet_ticketing::worklist::CHECKOUT_WORKLIST),
            &checkout_root,
            [store.root()],
        )?;
    }
    Ok(())
}

fn indexed_up_next_tickets(store: &FsStore) -> Result<Vec<Ticket>> {
    let index = hotsheet_index::Index::open_reconciled(&default_index_path(store)?, store)?;
    index
        .query(&TicketQuery {
            up_next_only: true,
            open_only: true,
            ..Default::default()
        })?
        .into_iter()
        .map(|row| {
            let id = Ulid::from_string(&row.id)
                .with_context(|| format!("invalid indexed ticket id '{}'", row.id))?;
            Ok(store.read_ticket(&id)?)
        })
        .collect()
}

fn local_checkout_root(store_path: &Path, cwd: &Path) -> PathBuf {
    let linked = hotsheet_cli::resolve_store_path(PathBuf::from("."), cwd);
    let canonical = |path: &Path| {
        hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    };
    if cwd.join(hotsheet_cli::STORE_LINK).is_file() && canonical(&linked) == canonical(store_path) {
        cwd.to_path_buf()
    } else {
        store_path.to_path_buf()
    }
}

/// Clap value parser for `--note-confidence`: a plain integer from 0 to 100 (HS2-DWTJ43).
fn parse_confidence_arg(value: &str) -> Result<Confidence, String> {
    value
        .parse::<Confidence>()
        .map_err(|error| error.to_string())
}

/// `--note-confidence` / `--clear-note-confidence` as a change: `Some(Some(score))` sets,
/// `Some(None)` clears (edits only), `None` leaves the score alone (HS2-CY4CWC).
fn confidence_change(
    note_confidence: Option<Confidence>,
    clear_note_confidence: bool,
) -> Option<Option<Confidence>> {
    if clear_note_confidence {
        Some(None)
    } else {
        note_confidence.map(Some)
    }
}

fn validate_note_modifiers(
    note: &Option<String>,
    note_kind: Option<&String>,
    note_summary: Option<Option<&String>>,
    note_confidence: Option<Option<Confidence>>,
    edit_note: Option<&String>,
    response_link: bool,
) -> Result<()> {
    if edit_note.is_some() {
        hotsheet_ticketing::ops::validate_note_kind_edit(
            note_kind.map(|kind| parse_note_kind(kind)).transpose()?,
        )?;
    }
    if note.is_some() {
        return Ok(());
    }
    if (note_kind.is_some() && edit_note.is_none())
        || (note_summary.is_some() && edit_note.is_none())
    {
        bail!("--note-kind and --note-summary require --note or --note-file");
    }
    match (
        edit_note.is_some(),
        note_confidence.is_some() || note_kind.is_some() || note_summary.is_some() || response_link,
    ) {
        (true, false) => bail!(
            "--edit-note requires --note, --note-file, --note-confidence, \
             --clear-note-confidence, --note-kind, --response-to, or --clear-response-to"
        ),
        (false, true) => {
            bail!("--note-confidence requires --note or --note-file when appending a note")
        }
        _ => Ok(()),
    }
}

fn parse_status_str(s: &str) -> Result<Status> {
    s.parse().map_err(|_| {
        anyhow::anyhow!(
            "invalid status '{s}' \
             (not_started|started|completed|verified|backlog|archive|deleted|moved)"
        )
    })
}

fn parse_note_kind(s: &str) -> Result<NoteKind> {
    match s.parse() {
        // Feedback drafts only exist in the per-user overlay.
        Ok(NoteKind::FeedbackDraft) | Err(_) => bail!(
            "invalid note kind '{s}' \
             (regular|activity|feedback_needed|status)"
        ),
        Ok(kind) => Ok(kind),
    }
}

fn parse_close_reason(s: &str) -> Result<CloseReason> {
    s.parse().map_err(|_| {
        anyhow::anyhow!(
            "invalid close reason '{s}' (completed|not_planned|duplicate|obsolete|works_as_designed)"
        )
    })
}

fn discovered_ai_tools() -> Vec<hotsheet_plugins::AiToolDescriptor> {
    // HS2-BNDRYP: probes run in a private workspace, never this directory.
    hotsheet_aitools::discover_ai_tool_descriptors(
        &hotsheet_plugins::default_dirs(),
        &mut hotsheet_aitools::ModelCatalogCache::default(),
        false,
    )
}

/// HS2-XYX602: the saved provider order a command without a tool argument walks, limited to
/// the installed tools `usable` accepts, and the installed tools' display names.
fn default_launch_order(
    store: &Path,
    project: &hotsheet_ticketing::Settings,
    usable: impl Fn(&hotsheet_plugins::AiToolDescriptor) -> bool,
) -> Result<(
    hotsheet_plugins::launch_order::LaunchOrder,
    Vec<hotsheet_plugins::AiToolDescriptor>,
)> {
    let installed = discovered_ai_tools();
    let saved = effective_ai_defaults_in(store, Some(project), &installed)?;
    let usable_tools = installed
        .iter()
        .filter(|tool| usable(tool))
        .cloned()
        .collect::<Vec<_>>();
    let entries = hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(
        &hotsheet_plugins::hotsheet_home(),
    )
    .entries()
    .unwrap_or_default();
    let now_ms = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    Ok((
        hotsheet_plugins::launch_order::ordered_launch_providers(
            &saved,
            &usable_tools,
            &entries,
            now_ms,
        ),
        installed,
    ))
}

/// HS2-XYX602: print how a command without a tool argument chose its tool, on stderr so a
/// streamed turn's stdout stays the tool's own output.
fn report_default_launch(
    outcome: &hotsheet_plugins::launch_order::LaunchOutcome,
    started: &str,
    installed: &[hotsheet_plugins::AiToolDescriptor],
) {
    let name = |id: &str| {
        installed
            .iter()
            .find(|tool| tool.id == id)
            .map(|tool| tool.display_name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_string())
    };
    for line in hotsheet_cli::default_tool::report_lines(outcome, started, name, local_reset_time) {
        eprintln!("{line}");
    }
}

/// A limit's reset time in this machine's time zone: the clock time today, else the date too.
fn local_reset_time(until_ms: u64) -> String {
    let Ok(at) = i64::try_from(until_ms)
        .map_err(anyhow::Error::from)
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).map_err(anyhow::Error::from))
    else {
        return until_ms.to_string();
    };
    let zone = jiff::tz::TimeZone::system();
    let at = at.to_zoned(zone.clone());
    if at.date() == jiff::Timestamp::now().to_zoned(zone).date() {
        at.strftime("%-I:%M %p").to_string()
    } else {
        at.strftime("%b %-d %-I:%M %p").to_string()
    }
}

fn settings_for_cli(store: &Path, cwd: &Path) -> hotsheet_ticketing::Settings {
    let canonical = |path: &Path| {
        hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    };
    let canonical_store = canonical(store);
    let canonical_cwd = canonical(cwd);
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let mut matches = registry
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|checkout| canonical_cwd.starts_with(canonical(Path::new(&checkout.root))))
        .filter(|checkout| {
            checkout.sources.iter().any(|source| {
                source.is_native_store() && canonical(Path::new(&source.locator)) == canonical_store
            })
        })
        .collect::<Vec<_>>();
    matches
        .sort_by_key(|checkout| std::cmp::Reverse(Path::new(&checkout.root).components().count()));
    if let Some(checkout) = matches.into_iter().next() {
        checkout.settings()
    } else {
        let project = local_checkout_root(store, cwd);
        hotsheet_ticketing::Settings::with_legacy_stores(project, [store])
    }
}

/// Prompt and read a yes/no from stdin (default no; EOF / non-interactive → no).
fn confirm(prompt: &str) -> Result<bool> {
    use std::io::{BufRead, Write};
    print!("{prompt}");
    std::io::stdout().flush().ok();
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        return Ok(false); // EOF (piped/non-interactive)
    }
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// Whether `name` is an executable on `PATH`, with Windows `PATHEXT` lookup: the shared
/// setup detector (HS2-KTDE12).
fn binary_on_path(name: &str) -> bool {
    hotsheet_plugins::command_on_path(name)
}

// ---- helpers ---------------------------------------------------------------------

/// Resolve a ticket by ULID or slug, erroring if there's no match.
fn resolve(store: &FsStore, needle: &str) -> Result<Ticket> {
    if let Ok(id) = Ulid::from_string(needle) {
        return store
            .read_ticket(&id)
            .with_context(|| format!("no ticket matching '{needle}'"));
    }
    let index = hotsheet_index::Index::open_reconciled(&default_index_path(store)?, store)?;
    let id = index
        .resolve_id(needle)?
        .with_context(|| format!("no ticket matching '{needle}'"))?;
    Ok(store.read_ticket(&id)?)
}

fn parse_priority(s: &str) -> Result<Priority> {
    s.parse()
        .map_err(|_| anyhow::anyhow!("invalid priority '{s}' (highest|high|default|low|lowest)"))
}

fn now_ts() -> Timestamp {
    Timestamp::from_datetime(OffsetDateTime::now_utc())
}

#[cfg(test)]
mod server_wrapper_tests {
    use clap::CommandFactory;
    use hotsheet_ticketing::{NewTicket, StoreMetadata, ops};

    use super::*;

    /// HS2-V08DXW: every subcommand (recursively) has its own non-empty help, and the
    /// provider disable/remove pair keeps distinct, correctly attached text.
    #[test]
    fn every_subcommand_has_non_empty_help() {
        on_cli_test_stack(check_every_subcommand_help);
    }

    fn on_cli_test_stack(check: fn()) {
        // The full clap tree is large; build it on a roomy stack so debug builds do not overflow.
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(check)
            .unwrap()
            .join()
            .unwrap();
    }

    fn check_every_subcommand_help() {
        fn walk(cmd: &clap::Command, path: &str, missing: &mut Vec<String>) {
            for sub in cmd.get_subcommands() {
                let name = format!("{path} {}", sub.get_name());
                if sub.get_name() != "help"
                    && sub
                        .get_about()
                        .is_none_or(|a| a.to_string().trim().is_empty())
                {
                    missing.push(name.clone());
                }
                walk(sub, &name, missing);
            }
        }
        let cli = Cli::command();
        let mut missing = Vec::new();
        walk(&cli, "hotsheet-cli", &mut missing);
        assert!(missing.is_empty(), "subcommands without help: {missing:?}");
        let about = |n: &str| {
            cli.find_subcommand(n)
                .and_then(|c| c.get_long_about().or(c.get_about()))
                .map(|a| a.to_string())
                .unwrap_or_default()
        };
        assert!(about("provider-disable").contains("Temporarily disable"));
        assert!(!about("provider-disable").contains("Permanently remove"));
        // HS2-RZP8TB: removal unlinks the connection but leaves the account signed in.
        assert!(about("provider-remove").contains("Remove an external provider connection"));
        assert!(about("provider-remove").contains("The account stays signed in"));
    }

    #[test]
    fn hs2_2n7mpg_visible_subcommands_match_the_documented_index() {
        on_cli_test_stack(|| {
            let mut cli = Cli::command();
            cli.build();
            let mut visible: Vec<_> = cli
                .get_subcommands()
                .filter(|command| !command.is_hide_set())
                .map(clap::Command::get_name)
                .collect();
            visible.sort_unstable();
            let docs = include_str!("../../../docs/04-core-server-cli.md");
            let documented = documented_top_level_commands(docs);
            assert_eq!(
                documented, visible,
                "docs/04 §4.4.1 must list each visible primary subcommand exactly once"
            );
        });
    }

    #[test]
    fn hs2_8g46mj_root_help_groups_the_same_visible_commands() {
        on_cli_test_stack(|| {
            let stock = Cli::command().render_help().to_string();
            let grouped = root_help::grouped(Cli::command()).render_help().to_string();
            let (stock_commands, stock_options) = stock.split_once("\nOptions:\n").unwrap();
            let (grouped_commands, grouped_options) = grouped.split_once("\nOptions:\n").unwrap();
            let command_names = |text: &str| {
                let mut names: Vec<_> = text
                    .lines()
                    .filter_map(|line| {
                        let row = line.strip_prefix("  ")?;
                        if row.starts_with(' ') {
                            return None;
                        }
                        row.split_whitespace().next().map(str::to_owned)
                    })
                    .collect();
                names.sort_unstable();
                names
            };
            assert_eq!(
                command_names(stock_commands),
                command_names(grouped_commands)
            );
            assert_eq!(stock_options, grouped_options);
            assert!(grouped_commands.contains("\nProjects and ticket stores:\n"));
            assert!(grouped_commands.contains("\nTickets and planning:\n"));
            assert!(grouped_commands.contains("\nHelp and other commands:\n"));
            assert!(!grouped_commands.contains("\nCommands:\n"));
        });
    }

    fn documented_top_level_commands(docs: &str) -> Vec<&str> {
        let mut commands: Vec<_> = docs
            .lines()
            .skip_while(|line| *line != "### 4.4.1 Subcommand index")
            .skip(1)
            .take_while(|line| !line.starts_with('#'))
            .filter_map(|line| line.strip_prefix('|')?.split('|').nth(1))
            .flat_map(|column| column.split('`').skip(1).step_by(2))
            .collect();
        commands.sort_unstable();
        commands
    }

    #[test]
    fn hs2_vyptn0_sync_requires_an_explicit_attachment_repair_mode() {
        std::thread::Builder::new()
            .stack_size(64 * 1024 * 1024)
            .spawn(|| {
                let parse = |arguments: &[&str]| {
                    Cli::try_parse_from(std::iter::once("hotsheet-cli").chain(arguments.iter().copied()))
                };
                assert!(parse(&["sync", "--status", "--json"]).is_ok());
                let preview = parse(&["sync", "--repair-attachments", "backup.git", "--json"]).unwrap();
                assert!(matches!(preview.command, Cmd::Sync { repair_attachments: Some(_), confirm_attachment_repair: None, json: true, .. }));
                let apply = parse(&["sync", "--repair-attachments", "backup.git", "--confirm-attachment-repair", "reviewed", "--confirm-lfs-ready"]).unwrap();
                assert!(matches!(apply.command, Cmd::Sync { confirm_attachment_repair: Some(confirmation), confirm_lfs_ready: true, .. } if confirmation == "reviewed"));
                assert!(parse(&["sync", "--recover-attachment-repair"]).is_ok());
                assert!(parse(&["sync", "--json"]).is_err());
                assert!(parse(&["sync", "--confirm-attachment-repair", "reviewed"]).is_err());
                assert!(parse(&["sync", "--confirm-lfs-ready"]).is_err());
                assert!(parse(&["sync", "--status", "--repair-attachments", "backup.git"]).is_err());
                assert!(parse(&["sync", "--recover-attachment-repair", "--repair-attachments", "backup.git"]).is_err());
            })
            .unwrap()
            .join()
            .unwrap();
    }

    #[test]
    fn provider_copy_command_is_idempotent() {
        let source_dir = tempfile::tempdir().unwrap();
        let destination_dir = tempfile::tempdir().unwrap();
        let source = FsStore::init(source_dir.path(), &StoreMetadata::new("SRC")).unwrap();
        let destination =
            FsStore::init(destination_dir.path(), &StoreMetadata::new("DST")).unwrap();
        let ticket = ops::create(
            &source,
            Ulid::new(),
            "SRC",
            Timestamp::new("2026-08-26T02:00:00Z"),
            NewTicket {
                group: None,
                title: "copy from cli".into(),
                category: "task".into(),
                priority: Priority::Default,
                status: Status::NotStarted,
                details: String::new(),
                tags: vec![],
                up_next: false,
                blocked_by: vec![],
                due_on: None,
                milestone: None,
            },
        )
        .unwrap();
        for _ in 0..2 {
            crate::dispatch::providers::cmd_provider_transfer(
                source_dir.path(),
                &ticket.slug,
                destination_dir.path(),
                "cli-provider-op-1",
                false,
            )
            .unwrap();
        }
        assert_eq!(destination.list_tickets().unwrap().len(), 1);
    }
}
