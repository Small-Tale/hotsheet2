//! The Codex App Server as the host's tool-neutral account readings (HS2-9ZZ01R),
//! registered by [`crate::install`] for the `codex` tool.

use std::path::Path;

use hotsheet_aitools::account_readings::{
    AccountConnection, AccountReadingSource, AccountReadings, AllowanceUpdates,
};
use hotsheet_ticketing::provider_usage::account_activity::AccountTokenActivity;

use super::CodexAppServer;

impl AccountConnection for CodexAppServer {
    fn subscribe_updates(&self) -> AllowanceUpdates {
        self.subscribe_allowance_updates()
    }

    fn read(&self) -> AccountReadings {
        self.read_account_readings()
    }

    fn refresh_token_activity(&self, scope_sequence: u64) -> Option<AccountTokenActivity> {
        self.refresh_account_token_activity(scope_sequence)
    }
}

fn boxed(app: CodexAppServer) -> Box<dyn AccountConnection> {
    Box::new(app)
}

pub(crate) struct CodexAccounts;

impl AccountReadingSource for CodexAccounts {
    fn tool(&self) -> &'static str {
        "codex"
    }

    fn connect_existing(&self, profile: &Path) -> Option<Box<dyn AccountConnection>> {
        CodexAppServer::connect_existing_allowance(profile).map(boxed)
    }

    fn connect_verified(&self, profile: &Path) -> Option<Box<dyn AccountConnection>> {
        CodexAppServer::connect_verified_allowance(profile).map(boxed)
    }

    fn probe(&self, program: &str, identity_policy: Option<&str>) -> Option<AccountReadings> {
        CodexAppServer::probe_account_readings(program, identity_policy)
    }

    fn probe_verified(
        &self,
        program: &str,
        identity_policy: Option<&str>,
        profile: &Path,
    ) -> Option<AccountReadings> {
        CodexAppServer::probe_verified_account_readings(program, identity_policy, profile)
    }
}
