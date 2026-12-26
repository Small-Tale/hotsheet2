//! Headless external sources for Job result notes (HS2-GM3FJJ, `docs/33-jobs.md` §33.17):
//! the CLI, the Job monitor and a serverless MCP report open the checkout's exact
//! connection the same way `hotsheet-cli provider-*` commands do.
//!
//! A first-party connection (GitHub Issues, Jira, GitLab) comes from the machine provider
//! catalog and must match the checkout link's id, provider and locator. Its credential is
//! resolved through the key registry; the approved packaged ticket-source plugin serves it
//! when one is trusted, otherwise the native client. An installed ticket source is opened
//! through [`InstalledTicketSources::read`], which checks the exact checkout link and the
//! package approval before and after the write. A disabled connection is refused before
//! any credential lookup or request.

use std::path::{Path, PathBuf};

use hotsheet_extsync::{
    ConnectionRead, InstalledTicketSources, connection_access_token, is_installed_source,
};
use hotsheet_jobs::ResultFailure;
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{KeyRegistry, OsKeychain, ProviderConfigRegistry, TicketProvider};

use crate::job_results::{ExternalSources, ProviderWrite, failure_of};

/// External sources opened from the machine catalog under `home`.
#[derive(Clone, Debug)]
pub struct HeadlessSources {
    home: PathBuf,
}

impl HeadlessSources {
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
        }
    }
}

impl ExternalSources for HeadlessSources {
    fn write(
        &self,
        checkout_id: &str,
        source: &TicketSource,
        write: &mut ProviderWrite<'_>,
    ) -> Result<(), ResultFailure> {
        let providers = ProviderConfigRegistry::for_machine(&self.home);
        let keys = KeyRegistry::new(&self.home, OsKeychain);
        if is_installed_source(&source.provider) {
            let checkouts = CheckoutRegistry::new(self.home.join("checkouts.json"));
            return InstalledTicketSources::new(
                &self.home,
                &providers,
                &checkouts,
                &keys,
                "hotsheet-cli",
                env!("CARGO_PKG_VERSION"),
            )
            .read(checkout_id, &source.connection_id, |provider| {
                write(provider)
            })
            .map_err(|error| failure_of(&error));
        }
        let connection = providers
            .load()
            .map_err(|_| ResultFailure::Unavailable)?
            .into_iter()
            .find(|connection| connection.id == source.connection_id)
            .ok_or(ResultFailure::Unlinked)?;
        if connection.provider != source.provider || connection.locator != source.locator {
            return Err(ResultFailure::Unlinked);
        }
        if connection.disabled {
            return Err(ResultFailure::Disabled);
        }
        let read = ConnectionRead::capture(&providers, &connection, &keys)
            .map_err(|_| ResultFailure::Unavailable)?;
        let token =
            connection_access_token(&read, time::OffsetDateTime::now_utc().unix_timestamp())
                .map_err(|_| ResultFailure::Unavailable)?;
        let provider: std::sync::Arc<dyn TicketProvider> =
            match hotsheet_plugin_host::code_plugin::trusted_packaged_ticket_source(
                &self.home,
                &connection.provider,
            ) {
                Some(host) => {
                    hotsheet_extsync::open_runtime_provider(host, read.connection(), token)
                        .map(|provider| provider as std::sync::Arc<dyn TicketProvider>)
                }
                None => hotsheet_extsync::live_provider(read.connection(), token),
            }
            .map_err(|error| failure_of(&error))?;
        read.check().map_err(|_| ResultFailure::Unavailable)?;
        write(provider.as_ref()).map_err(|error| failure_of(&error))
    }
}
