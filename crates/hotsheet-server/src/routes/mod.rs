//! HTTP route handlers, one module per API area (HS2-DPPCNN). The router itself is
//! built in `crate::app`.

pub(crate) mod accounts;
pub(crate) mod activity;
pub(crate) mod auth;
pub(crate) mod checkout_tickets;
pub(crate) mod checkout_workers;
pub(crate) mod checkouts;
pub(crate) mod claims;
pub(crate) mod code_plugins;
mod command_provider_order;
pub(crate) mod command_schedules;
pub(crate) mod drive_provider_usage;
pub(crate) mod features;
pub(crate) mod feedback_journal;
pub(crate) mod feedback_session;
pub(crate) mod groups;
pub(crate) mod guidance;
pub(crate) mod launch_provider_order;
pub(crate) mod mcp_presence;
pub(crate) mod milestones;
pub(crate) mod notifiers;
pub(crate) mod orchestration;
mod scheduled_commands;
// HS2-AMJNER: the orchestration work this server runs between requests.
pub(crate) mod automation_built_ins;
pub(crate) mod automation_rules;
pub(crate) mod certificates;
pub(crate) mod orchestration_automation;
pub(crate) mod orchestration_permissions;
pub(crate) mod orchestration_sessions;
pub(crate) mod orchestration_settings_watch;
pub(crate) mod permissions;
pub(crate) mod project_tools;
pub(crate) mod providers;
pub(crate) mod remote_auth;
pub(crate) mod remote_change;
pub(crate) mod remotes;
pub(crate) mod resource_claim_backends;
pub(crate) mod resource_claims;
pub(crate) mod session_messages;
pub(crate) mod settings_registry;
pub(crate) mod setup_refresh_permissions;
pub(crate) mod standby;
pub(crate) mod store_scoped;
pub(crate) mod subagent_progress;
pub(crate) mod sync_kick;
pub(crate) mod terminals;
pub(crate) mod ticket_creation_settings;
pub(crate) mod ticket_terminals;
pub(crate) mod ticket_writes;
pub(crate) mod tickets;
pub(crate) mod time_zone_settings;
pub(crate) mod transfer;
pub(crate) mod worker_git_status;

pub(crate) mod jobs;
