//! `hotsheet-cli` command dispatch, split by command group (HS2-X4N5RH).
//!
//! `main` parses [`Cmd`], resolves the store, and hands the command to [`run`]. Every
//! variant is assigned to exactly one group by the exhaustive [`Cmd::group`] match, so a
//! new subcommand fails to compile until it is routed; each group module then matches
//! only its own variants.

mod cert_p12;
mod checkout_remove;
mod checkout_repository;
mod claim_process;
pub(crate) mod claims;
mod claude_status_line;
mod command_schedules;
pub(crate) mod coordination;
mod feedback_notify;
pub(crate) mod groups;
pub(crate) mod host_doctor;
mod job_ci_rest;
mod job_github;
mod job_gitlab;
mod job_kind;
mod job_report;
mod job_retry;
mod job_run;
mod job_ticket;
pub(crate) mod jobs;
mod key_native;
pub(crate) mod lost_claims;
pub(crate) mod managed_commission;
pub(crate) mod managed_completion;
pub(crate) mod milestones;
pub(crate) mod native_auth_profile;
pub(crate) mod notify;
pub(crate) mod orchestration;
mod orchestration_capacity;
mod orchestration_planning;
mod orchestration_projects;
mod orchestration_readiness;
mod orchestration_scheduler;
mod orchestration_sessions;
mod orchestration_templates;
mod orchestration_triggers;
mod orchestration_validation;
pub(crate) mod provider_billing;
pub(crate) mod provider_claim_run;
pub(crate) mod provider_claims;
pub(crate) mod provider_groups;
pub(crate) mod provider_outbox;
pub(crate) mod provider_usage;
pub(crate) mod providers;
pub(crate) mod remote_change;
pub(crate) mod remotes;
pub(crate) mod resource_backends;
pub(crate) mod resource_remote;
pub(crate) mod resources;
pub(crate) mod screensaver;
pub(crate) mod server;
pub(crate) mod setup;
pub(crate) mod store;
pub(crate) mod tailscale_serve;
pub(crate) mod terminal_brokers;
pub(crate) mod terminal_relay;
pub(crate) mod tickets;
pub(crate) mod usage_reroute;

use std::path::PathBuf;

use anyhow::Result;
use hotsheet_ticketing::actor::MutationActor;

use crate::Cmd;

/// Invocation-wide inputs shared by every command handler.
pub(crate) struct Ctx {
    /// The resolved store path (`-C`, `$HOTSHEET_STORE`, or a walked-up link).
    pub(crate) path: PathBuf,
    /// The process working directory.
    pub(crate) cwd: PathBuf,
    /// The acting role from `--actor-role` / `HOTSHEET_ACTOR_ROLE`, if any.
    pub(crate) actor: Option<MutationActor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Group {
    Remote,
    Orchestration,
    Store,
    Tickets,
    Providers,
    Claims,
    Server,
    Setup,
    Coordination,
    Notify,
    Resources,
    Jobs,
}

impl Cmd {
    pub(crate) fn group(&self) -> Group {
        use Cmd::*;
        match self {
            Remote(_) => Group::Remote,
            Orchestration(_) => Group::Orchestration,
            Coordination(_) => Group::Coordination,
            Notify { .. } => Group::Notify,
            Resource { .. } | RemoteChange { .. } => Group::Resources,
            Job { .. } => Group::Jobs,
            Init { .. }
            | Bootstrap { .. }
            | Link { .. }
            | ActivateFormat { .. }
            | Prefix { .. }
            | Compatibility { .. }
            | Import { .. }
            | Checkout { .. }
            | BackupRemote { .. }
            | Sync { .. }
            | Doctor { .. }
            | Reindex { .. }
            | Worklist
            | PurgeTrash { .. }
            | MergeDriver { .. }
            | ManagedCommission(_) => Group::Store,
            New(_)
            | ManagedComplete(_)
            | ManagedAdmission(_)
            | ManagedHandover(_)
            | LinkFollowUp { .. }
            | Ls { .. }
            | Show { .. }
            | Note { .. }
            | Batch { .. }
            | DeleteNote { .. }
            | Attach(_)
            | AttachmentRename { .. }
            | AttachmentDelete { .. }
            | AttachmentMetadata { .. }
            | Annotate { .. }
            | AttachmentActor { .. }
            | Edit { .. }
            | Close { .. }
            | Restore { .. }
            | Copy { .. }
            | Move { .. }
            | Assign { .. }
            | People { .. }
            | Read { .. }
            | Groups { .. }
            | TicketGroup { .. }
            | Milestones { .. }
            | Milestone { .. }
            | ConfidenceReport { .. }
            | PhaseReport { .. }
            | Digest { .. }
            | Metrics { .. }
            | Reprice { .. } => Group::Tickets,
            Providers { .. }
            | GithubSignIn { .. }
            | JiraSignIn(_)
            | GitlabSignIn(_)
            | GithubConnect(_)
            | GithubRecover(_)
            | GithubWebhookSetup { .. }
            | ProviderWebhookSetup { .. }
            | ProviderConnect(_)
            | ProviderAttachPlugin(_)
            | ProviderAttach { .. }
            | ProviderLs { .. }
            | ProviderGet { .. }
            | FeedbackSynthesis { .. }
            | ProviderDisable { .. }
            | ProviderEnable { .. }
            | ProviderRemove { .. }
            | ProviderNew { .. }
            | ProviderEdit { .. }
            | ProviderClose { .. }
            | ProviderAssign { .. }
            | ProviderAdvisoryClaim { .. }
            | ProviderRestore { .. }
            | ProviderReportNotWorking { .. }
            | ProviderGroups { .. }
            | ProviderOutbox { .. }
            | ProviderDeleteNote { .. }
            | ProviderCopy { .. }
            | ProviderMove { .. }
            | Key { .. }
            | Account { .. }
            | NativeAuthProfile { .. } => Group::Providers,
            ClaimNext { .. } | Claim { .. } | Release { .. } | Renew { .. } | ClaimRun { .. } => {
                Group::Claims
            }
            #[cfg(windows)]
            ClaimRunChild { .. } => Group::Claims,
            Commands { .. }
            | Terminal { .. }
            | Lifecycle { .. }
            | TicketFlow
            | ProviderUsage { .. }
            | ProviderBilling(_)
            | LiveState { .. }
            | Ci { .. }
            | LiveHistory { .. }
            | Activity { .. }
            | Notifications { .. }
            | Processes
            | Serve { .. }
            | Cert { .. } => Group::Server,
            Setup { .. }
            | Guidance { .. }
            | Plugin { .. }
            | AiTools { .. }
            | AiSettings { .. }
            | Settings { .. }
            | HostDisks { .. }
            | TerminalRelay { .. }
            | TerminalBrokers { .. }
            | Screensaver { .. }
            | PermissionHook { .. }
            | ClaudeStatusLine { .. }
            | PermissionDiscard { .. }
            | HookDiagnose { .. }
            | Launch { .. }
            | Trigger(_)
            | Work(_) => Group::Setup,
        }
    }

    /// Whether `-C` is resolved through `$HOTSHEET_STORE` / a `.hotsheet2/store` link
    /// (HS2-5CXKZ0). `init`/`link` and friends operate on the literal path instead.
    pub(crate) fn resolves_store_path(&self) -> bool {
        if matches!(
            self,
            Cmd::ProviderUsage {
                cmd: Some(provider_usage::ProviderUsageCmd::Share { .. })
            }
        ) {
            return false;
        }
        #[cfg(windows)]
        if matches!(self, Cmd::ClaimRunChild { .. }) {
            return false;
        }
        !matches!(
            self,
            Cmd::Init { .. }
                | Cmd::Remote(_)
                | Cmd::Orchestration(_)
                | Cmd::ManagedComplete(_)
                | Cmd::ManagedAdmission(_)
                | Cmd::ManagedHandover(_)
                | Cmd::Bootstrap { .. }
                | Cmd::Link { .. }
                | Cmd::Checkout { .. }
                | Cmd::Launch { .. }
                | Cmd::HookDiagnose { .. }
                | Cmd::PermissionHook { .. }
                | Cmd::ClaudeStatusLine { .. }
                | Cmd::PermissionDiscard { .. }
                | Cmd::Key { .. }
                | Cmd::ProviderBilling(_)
                | Cmd::Plugin { .. }
                | Cmd::AiTools { .. }
                | Cmd::Processes
                | Cmd::Job { .. }
                | Cmd::NativeAuthProfile { .. }
                | Cmd::Guidance { .. }
                | Cmd::Notify { .. }
                | Cmd::Resource { .. }
                | Cmd::RemoteChange { .. }
                | Cmd::TerminalRelay { .. }
                | Cmd::TerminalBrokers { .. }
                | Cmd::Screensaver { .. }
                | Cmd::Serve { list: true, .. }
        )
    }

    /// Whether a successful run refreshes the registered checkouts' worklists.
    pub(crate) fn refreshes_worklists(&self) -> bool {
        // HS2-3MKHVQ: machine feature writes do not change a checkout's worklist.
        if let Cmd::Settings {
            cmd: setup::SettingsCmd::Set { key, .. },
        } = self
            && hotsheet_ticketing::features::is_feature_key(key)
        {
            return false;
        }
        #[cfg(windows)]
        if matches!(self, Cmd::ClaimRunChild { .. }) {
            return false;
        }
        !matches!(
            self,
            Cmd::ClaimRun { .. }
                | Cmd::Remote(_)
                | Cmd::Orchestration(_)
                | Cmd::Init { .. }
                | Cmd::Compatibility { .. }
                | Cmd::Coordination(_)
                | Cmd::ManagedComplete(_)
                | Cmd::ManagedAdmission(_)
                | Cmd::ManagedHandover(_)
                | Cmd::Bootstrap { .. }
                | Cmd::Link { .. }
                | Cmd::Checkout { .. }
                | Cmd::BackupRemote { .. }
                | Cmd::Commands { .. }
                | Cmd::Terminal { .. }
                | Cmd::Lifecycle { .. }
                | Cmd::TicketFlow
                | Cmd::ProviderOutbox { .. }
                | Cmd::ProviderUsage { .. }
                | Cmd::ProviderBilling(_)
                | Cmd::LiveState { .. }
                | Cmd::Ci { .. }
                | Cmd::LiveHistory { .. }
                | Cmd::Activity { .. }
                | Cmd::Notifications { .. }
                | Cmd::Notify { .. }
                | Cmd::Resource { .. }
                | Cmd::RemoteChange { .. }
                | Cmd::Launch { .. }
                | Cmd::HookDiagnose { .. }
                | Cmd::PermissionHook { .. }
                | Cmd::ClaudeStatusLine { .. }
                | Cmd::PermissionDiscard { .. }
                | Cmd::Key { .. }
                | Cmd::Account {
                    cmd: providers::AccountCmd::List { .. },
                }
                | Cmd::NativeAuthProfile { .. }
                | Cmd::Plugin { .. }
                | Cmd::AiTools { .. }
                | Cmd::Processes
                | Cmd::Job { .. }
                | Cmd::Guidance { .. }
                | Cmd::Doctor {
                    target: Some(_),
                    ..
                }
                | Cmd::TerminalRelay { .. }
                | Cmd::TerminalBrokers { .. }
                | Cmd::Screensaver { .. }
                | Cmd::Setup { diagnose: true, .. }
                | Cmd::Serve { .. }
                | Cmd::Ls { .. }
                | Cmd::Show { .. }
                | Cmd::Providers { .. }
                | Cmd::ProviderLs { .. }
                | Cmd::ProviderGet { .. }
                | Cmd::Reindex { .. }
                | Cmd::Import {
                    diagnose_attachments: true,
                    ..
                }
        )
    }
}

/// Run one parsed command through its group's handler.
pub(crate) fn run(cmd: Cmd, ctx: &Ctx) -> Result<()> {
    match cmd.group() {
        Group::Remote => remotes::run(cmd, ctx),
        Group::Orchestration => orchestration::run(cmd, ctx),
        Group::Store => store::run(cmd, ctx),
        Group::Tickets => tickets::run(cmd, ctx),
        Group::Providers => providers::run(cmd, ctx),
        Group::Claims => claims::run(cmd, ctx),
        Group::Server => server::run(cmd, ctx),
        Group::Setup => setup::run(cmd, ctx),
        Group::Coordination => coordination::run(cmd, ctx),
        Group::Notify => notify::run(cmd, ctx),
        Group::Resources => match cmd {
            Cmd::RemoteChange { .. } => remote_change::run(cmd, ctx),
            _ => resources::run(cmd, ctx),
        },
        Group::Jobs => jobs::run(cmd, ctx),
    }
}

/// A group handler received a command [`Cmd::group`] routes elsewhere.
fn misrouted(group: &str) -> ! {
    unreachable!("command routed to the {group} dispatch group by mistake")
}

#[cfg(test)]
mod tests {
    use crate::Cmd;

    #[test]
    fn hs2_k1m1z7_compatibility_never_refreshes_worklists() {
        for json in [false, true] {
            assert!(!Cmd::Compatibility { json }.refreshes_worklists());
        }
        assert!(Cmd::Worklist.refreshes_worklists());
    }
}
