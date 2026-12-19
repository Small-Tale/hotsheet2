//! Ticket claims of a Git ticket store through any claim backend (HS2-VPZGJK, `docs/36`
//! §36.19).
//!
//! `hotsheet_ticketing::claim_port` routes the claims of a store bound to an `external` or
//! `upstash_redis` configuration here, and this module serves them through the provider
//! workflow ([`TicketClaims`], §36.18). The connection is the store's first source key
//! (`store:<instanceId>`, shared by every clone) and the native id is the ticket's ULID.
//! The binding resolves through all of the store's source keys, exactly as the Git-ref gate
//! resolves it, so a store bound by its connection id is served too.
//!
//! Holder fields, machine-local renewal tokens and the unreadable-holder marker behave as
//! for provider tickets. Programs that write tickets call [`install`] once at startup.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hotsheet_ticketing::claim_port::{self, PortRefusal, PortRequest, TicketClaimPort};

use crate::error::ClaimError;
use crate::ticket_claims::{BoundSource, TicketClaimError, TicketClaims, bound_source_for};

type SourcesResolver =
    dyn Fn(&Path, &Path, &[String]) -> Result<Option<BoundSource>, ClaimError> + Send + Sync;

/// The `ClaimBackend` side of a Git store's ticket claims.
#[derive(Clone)]
pub struct StoreClaimPort {
    /// The home that keeps renewal tokens instead of the request's (tests and embedders).
    home: Option<PathBuf>,
    resolve: Arc<SourcesResolver>,
}

impl Default for StoreClaimPort {
    fn default() -> Self {
        Self {
            home: None,
            resolve: Arc::new(|home, project, sources| {
                bound_source_for(home, Some(project), sources)
            }),
        }
    }
}

impl std::fmt::Debug for StoreClaimPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoreClaimPort").finish_non_exhaustive()
    }
}

/// Install the port for this program. Idempotent.
pub fn install() {
    claim_port::install(Arc::new(StoreClaimPort::default()));
}

impl StoreClaimPort {
    /// A port keeping its renewal tokens under `home`, over an injected resolver (tests
    /// and embedders): `(home, store root, source keys)` to the bound backend.
    pub fn with_resolver(home: &Path, resolve: Arc<SourcesResolver>) -> Self {
        Self {
            home: Some(home.to_path_buf()),
            resolve,
        }
    }

    fn claims(&self, request: &PortRequest<'_>) -> TicketClaims {
        let resolve = Arc::clone(&self.resolve);
        let home = self
            .home
            .clone()
            .unwrap_or_else(|| request.home.to_path_buf());
        let project: PathBuf = request.project.to_path_buf();
        let sources = request.sources.to_vec();
        let tokens = home.clone();
        TicketClaims::with_resolver(
            &tokens,
            Arc::new(move |_: &str| resolve(&home, &project, &sources)),
        )
    }

    fn connection<'a>(request: &PortRequest<'a>) -> Result<&'a str, PortRefusal> {
        request
            .sources
            .first()
            .map(String::as_str)
            .ok_or_else(|| PortRefusal::Failed("the store has no source key".into()))
    }
}

fn refusal(error: TicketClaimError) -> PortRefusal {
    match error {
        TicketClaimError::Held { holder, .. } => PortRefusal::Held {
            holder: holder.holder,
        },
        TicketClaimError::Backend(ClaimError::BackendUnreachable(message)) => {
            PortRefusal::Unreachable(message)
        }
        other => PortRefusal::Failed(other.to_string()),
    }
}

impl TicketClaimPort for StoreClaimPort {
    fn acquire(&self, request: &PortRequest<'_>) -> Result<(), PortRefusal> {
        let connection = Self::connection(request)?;
        self.claims(request)
            .claim(
                connection,
                request.ticket,
                request.worker,
                request.label,
                request.lease,
            )
            .map(|_| ())
            .map_err(refusal)
    }

    fn release(&self, request: &PortRequest<'_>) -> Result<bool, PortRefusal> {
        let connection = Self::connection(request)?;
        self.claims(request)
            .release(connection, request.ticket, request.worker)
            .map_err(refusal)
    }
}

#[cfg(test)]
#[path = "store_claims_tests.rs"]
mod tests;
