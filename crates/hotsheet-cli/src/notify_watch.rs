//! CLI compatibility adapter for the shared serverless ticket-transition observer.

use std::path::Path;

pub use hotsheet_notify::serverless::server_hosts;

/// Ticket-transition watch for a CLI write using the process's Hot Sheet home.
pub struct Watch(hotsheet_notify::serverless::Watch);

impl Watch {
    /// Capture the baseline when notifications own this store's transitions.
    pub fn before(store_path: &Path) -> Option<Self> {
        hotsheet_notify::serverless::Watch::before(&hotsheet_plugins::hotsheet_home(), store_path)
            .map(Self)
    }

    /// Observe the completed write and report any delivery failures.
    pub fn after(self) {
        self.0.after();
    }
}
