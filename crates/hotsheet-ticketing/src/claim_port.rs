//! Ticket claims of a Git store through any claim backend (HS2-VPZGJK, `docs/36` §36.19).
//!
//! A Git ticket store whose source is bound to an `external` or `upstash_redis`
//! configuration claims through the `ClaimBackend` trait, the same workflow provider
//! tickets use (`hotsheet_resource_claims::ticket_claims`, HS2-3SJ8JX). That trait lives in
//! `hotsheet-resource-claims`, which depends on this crate, so this module is the port it
//! plugs into: [`install`] is called once by each program that writes tickets (the CLI,
//! the server and the MCP shim). A store bound to one of these kinds in a program without
//! the port refuses every claim (fail closed), as before this ticket.
//!
//! Stores that are unbound, bound to `local`, or bound to `git_ref` never reach this
//! module: they keep [`crate::claim_gate`] exactly as it was.
//!
//! - The resource is `(source, ticket ULID)`, `source` being the store's shared
//!   `store:<instanceId>` (every clone agrees on it) or, without one, its connection id.
//! - The frontmatter stays the shared projection: provenance, reconcile after a pull and
//!   automatic release follow the unbound store's rules. The backend decides who may
//!   hold a ticket: a claim, claim-next and renew acquire there before the write, and a
//!   write that ends a claim releases it there.
//! - A live local claim without a backend claim (taken before the store was bound) is
//!   acquired at its next renew; one another holder has in the backend is refused.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hotsheet_model::{Ticket, Timestamp};

use crate::claim_backends::{BackendKind, Registries, git_store_sources};
use crate::{FsStore, StoreError};

/// One request to the port.
#[derive(Debug, Clone)]
pub struct PortRequest<'a> {
    /// The machine home the binding and the renewal tokens live under.
    pub home: &'a Path,
    /// The store root, which is also its project registry's root.
    pub project: &'a Path,
    /// The store's source keys in resolution order (`git_store_sources`). The first one
    /// names the resource.
    pub sources: &'a [String],
    /// The ticket's ULID.
    pub ticket: &'a str,
    pub worker: &'a str,
    pub label: Option<&'a str>,
    pub lease: Duration,
}

/// Why the backend did not grant or release a claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortRefusal {
    /// Another holder has the ticket. `holder` is readable (a label, or the unreadable
    /// marker); never a worker id or key.
    Held { holder: String },
    /// The backend could not be reached. Nothing was claimed.
    Unreachable(String),
    /// Any other failure (configuration, missing key, storage).
    Failed(String),
}

/// The backend side of a Git store's ticket claims.
pub trait TicketClaimPort: Send + Sync {
    /// Take the ticket for `worker`, or renew the claim `worker` already holds from this
    /// machine. A claim of this worker's that lapsed or was replaced is taken again when
    /// the ticket is free.
    fn acquire(&self, request: &PortRequest<'_>) -> Result<(), PortRefusal>;
    /// Release `worker`'s claim from this machine. Releasing nothing is `Ok(false)`.
    fn release(&self, request: &PortRequest<'_>) -> Result<bool, PortRefusal>;
}

static PORT: OnceLock<Arc<dyn TicketClaimPort>> = OnceLock::new();

thread_local! {
    static OVERRIDE: RefCell<Option<Arc<dyn TicketClaimPort>>> = const { RefCell::new(None) };
}

/// Install the program's port. The first call wins; later calls are ignored (and return
/// false), so every entry point may call it.
pub fn install(port: Arc<dyn TicketClaimPort>) -> bool {
    PORT.set(port).is_ok()
}

/// Run `f` with `port` serving this thread's claims instead of the installed one (tests).
#[doc(hidden)]
pub fn with_port<R>(port: Arc<dyn TicketClaimPort>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<dyn TicketClaimPort>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            OVERRIDE.with(|slot| *slot.borrow_mut() = previous);
        }
    }
    let _restore = Restore(OVERRIDE.with(|slot| slot.borrow_mut().replace(port)));
    f()
}

fn current() -> Option<Arc<dyn TicketClaimPort>> {
    OVERRIDE
        .with(|slot| slot.borrow().clone())
        .or_else(|| PORT.get().cloned())
}

/// Whether a configuration kind claims a Git store's tickets through the port.
pub fn served_by_port(kind: BackendKind) -> bool {
    matches!(kind, BackendKind::External | BackendKind::UpstashRedis)
}

/// A Git store bound to a configuration the port serves.
#[derive(Clone)]
pub struct PortGate {
    pub configuration: String,
    pub kind: BackendKind,
    port: Arc<dyn TicketClaimPort>,
    home: PathBuf,
    project: PathBuf,
    sources: Vec<String>,
}

impl std::fmt::Debug for PortGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortGate")
            .field("configuration", &self.configuration)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

fn config_error(error: impl std::fmt::Display) -> StoreError {
    StoreError::Io(std::io::Error::other(format!(
        "claim backend configuration: {error}"
    )))
}

/// The port gate of `store`, or `None` when it is not bound to a kind the port serves.
pub fn port_gate(store: &FsStore) -> Result<Option<PortGate>, StoreError> {
    port_gate_at(&crate::settings::hotsheet_home(), store)
}

/// [`port_gate`] with an explicit machine home.
pub fn port_gate_at(home: &Path, store: &FsStore) -> Result<Option<PortGate>, StoreError> {
    let registries = Registries::load(home, Some(store.root())).map_err(config_error)?;
    let sources = git_store_sources(store);
    let Some(resolved) = registries.source(&sources).map_err(config_error)? else {
        return Ok(None);
    };
    let configuration = resolved.configuration;
    if !served_by_port(configuration.kind) {
        return Ok(None);
    }
    let Some(port) = current() else {
        return Err(config_error(format!(
            "ticket claims through a {} backend ('{}') need a Hot Sheet program with resource claims; nothing was claimed",
            configuration.kind.as_str(),
            configuration.id
        )));
    };
    Ok(Some(PortGate {
        configuration: configuration.id,
        kind: configuration.kind,
        port,
        home: home.to_path_buf(),
        project: store.root().to_path_buf(),
        sources,
    }))
}

/// The lease a frontmatter expiry leaves from `now`, at least one second.
fn lease_from(now: &Timestamp, expires: Option<&Timestamp>) -> Duration {
    let millis = match (now.instant(), expires.and_then(Timestamp::instant)) {
        (Some(now), Some(expires)) => (expires - now).whole_milliseconds(),
        _ => 0,
    };
    Duration::from_millis(u64::try_from(millis).unwrap_or(0).max(1_000))
}

/// What a refused acquire means to `ops`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acquired {
    Granted,
    /// Another holder has the ticket in the backend.
    HeldBy(String),
}

impl PortGate {
    fn request<'a>(
        &'a self,
        ticket: &'a str,
        worker: &'a str,
        label: Option<&'a str>,
        lease: Duration,
    ) -> PortRequest<'a> {
        PortRequest {
            home: &self.home,
            project: &self.project,
            sources: &self.sources,
            ticket,
            worker,
            label,
            lease,
        }
    }

    /// Take (or renew) `ticket` in the backend for `worker` until `expires`. Its
    /// frontmatter is about to name that lease.
    pub fn acquire(
        &self,
        ticket: &Ticket,
        worker: &str,
        now: &Timestamp,
        expires: Option<&Timestamp>,
    ) -> Result<Acquired, StoreError> {
        let id = ticket.id.to_string();
        let lease = lease_from(now, expires);
        let request = self.request(&id, worker, ticket.worker_label.as_deref(), lease);
        match self.port.acquire(&request) {
            Ok(()) => Ok(Acquired::Granted),
            Err(PortRefusal::Held { holder }) => Ok(Acquired::HeldBy(holder)),
            Err(PortRefusal::Unreachable(message)) => {
                Err(StoreError::ClaimBackendUnreachable(format!(
                    "{}: claim backend '{}' is unreachable ({message}); nothing was claimed",
                    ticket.slug, self.configuration
                )))
            }
            Err(PortRefusal::Failed(message)) => Err(config_error(format!(
                "{}: {message} ('{}')",
                ticket.slug, self.configuration
            ))),
        }
    }

    /// Release `worker`'s backend claim on `ticket`. Best effort: a claim left behind
    /// lapses at its lease on the backend's clock.
    pub fn release(&self, ticket: &Ticket, worker: &str) -> Result<bool, PortRefusal> {
        let id = ticket.id.to_string();
        self.port
            .release(&self.request(&id, worker, None, Duration::ZERO))
    }
}

#[cfg(test)]
#[path = "claim_port_tests.rs"]
mod tests;
