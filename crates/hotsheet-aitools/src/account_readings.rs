//! **Account readings** (HS2-9ZZ01R): the host's tool-neutral contract for a tool whose
//! own local service reports its signed-in account's subscription allowance and token
//! activity, once on request and then as rolling updates.
//!
//! Reading that service is tool-specific, so each tool's [`AccountReadingSource`] is
//! registered here by tool id by a first-party plugin crate (`hotsheet-ai-drive`'s
//! `install()`, the native in-process fallback). The host keeps the observation loop: it
//! connects or probes, subscribes, reads, merges each update, reconnects with a bounded
//! backoff and publishes only these sanitized measurements. A tool that nothing
//! registered reads nothing.
//!
//! This module never names a tool (HS2-WXBD02).

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, RwLock};

use hotsheet_sync::RwLockExt;
use hotsheet_ticketing::provider_usage::account_activity::AccountTokenActivity;
use hotsheet_ticketing::provider_usage::{SubscriptionAllowance, UsageAvailability};

use crate::provider_usage::CodexAllowanceUpdate as AllowanceUpdate;

/// One read of the account's subscription allowance.
#[derive(Debug, Clone, PartialEq)]
pub struct AllowanceReading {
    pub availability: UsageAvailability,
    pub allowance: SubscriptionAllowance,
    /// Whether this connection positively observed the subscription sign-in that carries an
    /// allowance on this scope.
    pub subscription_authenticated: bool,
    /// Ignore previously queued observations at or before this reader position.
    pub sequence: u64,
}

impl AllowanceReading {
    /// No allowance, with `availability`, as of `sequence`.
    pub fn empty(availability: UsageAvailability, sequence: u64) -> Self {
        Self {
            availability,
            allowance: SubscriptionAllowance::default(),
            subscription_authenticated: false,
            sequence,
        }
    }
}

/// The account's two independent measurements from one authentication generation.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountReadings {
    pub subscription: AllowanceReading,
    pub activity: AccountTokenActivity,
}

impl AccountReadings {
    /// Neither measurement is available as of `sequence`.
    pub fn unavailable(sequence: u64) -> Self {
        Self {
            subscription: AllowanceReading::empty(UsageAvailability::Unavailable, sequence),
            activity: AccountTokenActivity::empty(UsageAvailability::Unavailable),
        }
    }
}

/// One sanitized rolling update.
#[derive(Debug, Clone, PartialEq)]
pub struct AllowanceEvent {
    pub sequence: u64,
    pub kind: AllowanceEventKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AllowanceEventKind {
    Updated(AllowanceUpdate),
    /// Invalidate the current scope before reading again. The notification's auth
    /// metadata is deliberately discarded.
    AccountChanged,
}

/// A subscription to one connection's rolling updates.
pub struct AllowanceUpdates {
    pub events: Receiver<AllowanceEvent>,
    lost: Arc<AtomicBool>,
}

impl AllowanceUpdates {
    /// `events`, with `lost` set by the sender whenever it dropped an update.
    pub fn new(events: Receiver<AllowanceEvent>, lost: Arc<AtomicBool>) -> Self {
        Self { events, lost }
    }

    /// If the observer fell behind, discard queued partial updates until after the next
    /// authoritative read. The reader never waits for the consumer.
    pub fn take_loss(&self) -> bool {
        self.lost.swap(false, Ordering::AcqRel)
    }
}

/// One live connection to a tool's account service.
pub trait AccountConnection: Send {
    /// Subscribe before the initial read so an update arriving between its reply and the
    /// subscription cannot be lost. A closed connection disconnects the receiver.
    fn subscribe_updates(&self) -> AllowanceUpdates;

    /// Read both measurements now.
    fn read(&self) -> AccountReadings;

    /// Refresh the token activity after an update of `scope_sequence`; `None` keeps the
    /// existing observation.
    fn refresh_token_activity(&self, scope_sequence: u64) -> Option<AccountTokenActivity>;
}

/// One tool's account readings, served by a plugin crate.
pub trait AccountReadingSource: Send + Sync {
    /// The tool id (plugin id) whose account this reads.
    fn tool(&self) -> &'static str;

    /// Attach to the already running service for the profile at `profile`, never starting it.
    fn connect_existing(&self, profile: &Path) -> Option<Box<dyn AccountConnection>>;

    /// [`Self::connect_existing`] for an explicitly bound named profile, which must prove
    /// its home before the first account request (HS2-62M866).
    fn connect_verified(&self, profile: &Path) -> Option<Box<dyn AccountConnection>>;

    /// One bounded idle read of the default profile through `program`.
    fn probe(&self, program: &str, identity_policy: Option<&str>) -> Option<AccountReadings>;

    /// One bounded idle read of the named profile at `profile` through `program`.
    fn probe_verified(
        &self,
        program: &str,
        identity_policy: Option<&str>,
        profile: &Path,
    ) -> Option<AccountReadings>;
}

static SOURCES: RwLock<Vec<&'static dyn AccountReadingSource>> = RwLock::new(Vec::new());

/// Make `source` available in this process. Registering a tool again keeps the first.
pub fn register(source: &'static dyn AccountReadingSource) {
    let mut sources = SOURCES.write_or_recover();
    if !sources.iter().any(|known| known.tool() == source.tool()) {
        sources.push(source);
    }
}

/// The registered account readings of `tool`.
pub fn source(tool: &str) -> Option<&'static dyn AccountReadingSource> {
    SOURCES
        .read_or_recover()
        .iter()
        .copied()
        .find(|source| source.tool() == tool)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic source: only a profile named `running` has a service, and a probe reads
    /// the allowance unavailable with the program's name length as its sequence.
    struct Synthetic(&'static str);

    struct Connection;

    impl AccountConnection for Connection {
        fn subscribe_updates(&self) -> AllowanceUpdates {
            let (sender, events) = std::sync::mpsc::sync_channel(1);
            sender
                .send(AllowanceEvent {
                    sequence: 2,
                    kind: AllowanceEventKind::AccountChanged,
                })
                .unwrap();
            AllowanceUpdates::new(events, Arc::new(AtomicBool::new(true)))
        }
        fn read(&self) -> AccountReadings {
            AccountReadings::unavailable(1)
        }
        fn refresh_token_activity(&self, _scope_sequence: u64) -> Option<AccountTokenActivity> {
            None
        }
    }

    impl AccountReadingSource for Synthetic {
        fn tool(&self) -> &'static str {
            self.0
        }
        fn connect_existing(&self, profile: &Path) -> Option<Box<dyn AccountConnection>> {
            profile
                .ends_with("running")
                .then(|| Box::new(Connection) as Box<dyn AccountConnection>)
        }
        fn connect_verified(&self, profile: &Path) -> Option<Box<dyn AccountConnection>> {
            self.connect_existing(&profile.join("running"))
        }
        fn probe(&self, program: &str, _identity_policy: Option<&str>) -> Option<AccountReadings> {
            Some(AccountReadings::unavailable(
                u64::try_from(program.len()).unwrap(),
            ))
        }
        fn probe_verified(
            &self,
            program: &str,
            identity_policy: Option<&str>,
            _profile: &Path,
        ) -> Option<AccountReadings> {
            self.probe(program, identity_policy)
        }
    }

    #[test]
    fn hs2_9zz01r_account_readings_route_to_the_tool_registered_for_them() {
        assert!(source("first").is_none());
        register(&Synthetic("first"));
        register(&Synthetic("second"));
        let first = source("first").unwrap();
        assert_eq!(first.tool(), "first");
        assert!(first.connect_existing(Path::new("idle")).is_none());
        let connection = first.connect_verified(Path::new("named")).unwrap();
        let updates = connection.subscribe_updates();
        assert_eq!(
            updates.events.recv().unwrap().kind,
            AllowanceEventKind::AccountChanged
        );
        assert!(updates.take_loss());
        assert!(!updates.take_loss(), "taking the loss clears it");
        let read = connection.read();
        assert_eq!(read, AccountReadings::unavailable(1));
        assert!(!read.subscription.subscription_authenticated);
        assert!(read.subscription.allowance.is_empty());
        assert_eq!(first.probe("prog", None).unwrap().subscription.sequence, 4);
        assert_eq!(source("second").unwrap().tool(), "second");
        assert!(source("third").is_none());
    }
}
