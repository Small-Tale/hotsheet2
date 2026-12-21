//! Provider `claim-next` and the `claim-run` guard through the bound claim backend
//! (HS2-GSAA65, `docs/36` §36.18).
//!
//! - **Eligibility comes from the provider.** `claim-next` reads the connection's own Up
//!   Next query: GitHub's native label, or a Jira source's per-source label (HS2-W95F5Z).
//!   A provider whose descriptor does not report `up_next` (GitLab today) is refused with
//!   an explicit `unsupported` error, never an empty queue.
//! - **Claims come from the bound backend.** Each candidate is claimed through
//!   [`TicketClaims::claim`], keyed by `(connection_id, native_id)`. A ticket another
//!   holder has is skipped, as is one this worker already holds from this machine. An
//!   unbound connection is refused before the provider is read.
//! - **`claim-run` needs exclusivity.** [`TicketClaims::renew_exclusive`] renews a claim
//!   and refuses any result that is not a confirmed exclusive claim, so a provisional
//!   (offline, advisory) claim never guards a process as if it were exclusive.

use std::time::Duration;

use hotsheet_model::{StartedPhase, Status};
use hotsheet_ticketing::{
    ApiTicket, ProviderDescriptor, ProviderError, TicketProvider, TicketQuery, ops,
};

use crate::ticket_claims::{TicketClaimError, TicketClaimStatus, TicketClaims};

/// Why a provider `claim-next` did not run.
#[derive(Debug, thiserror::Error)]
pub enum ClaimNextError {
    /// The provider has no Up Next selector, so there is nothing to select from.
    #[error(
        "claim-next is unsupported for connection '{connection}': the {provider} source has no Up Next selector; claim an exact ticket with `hotsheet-cli claim <native-id> --connection {connection}`"
    )]
    UpNextUnsupported {
        connection: String,
        provider: String,
    },
    /// Reading the provider's Up Next failed.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Claim(#[from] TicketClaimError),
}

impl ClaimNextError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::UpNextUnsupported { .. } => "unsupported",
            Self::Provider(_) => "provider",
            Self::Claim(error) => error.code(),
        }
    }
}

/// Why `claim-run` will not guard a process with a provider claim.
#[derive(Debug, thiserror::Error)]
pub enum GuardError {
    /// The claim exists but is not a confirmed exclusive claim.
    #[error(
        "{target}: the claim is {standing}, not exclusive; claim-run needs a confirmed exclusive claim (renew once the claim backend is reachable)"
    )]
    NotExclusive {
        target: String,
        standing: &'static str,
    },
    #[error(transparent)]
    Claim(#[from] TicketClaimError),
}

impl GuardError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotExclusive { .. } => "not_exclusive",
            Self::Claim(error) => error.code(),
        }
    }
}

/// One `claim-next` result.
#[derive(Debug, Clone)]
pub struct ClaimedNext {
    pub ticket: ApiTicket,
    pub status: TicketClaimStatus,
    /// Native ids skipped because another holder has them.
    pub held: Vec<String>,
}

/// Refuse a provider without an Up Next selector.
pub fn require_up_next(descriptor: &ProviderDescriptor) -> Result<(), ClaimNextError> {
    if descriptor.capabilities.up_next {
        Ok(())
    } else {
        Err(ClaimNextError::UpNextUnsupported {
            connection: descriptor.connection_id.clone(),
            provider: descriptor.provider.clone(),
        })
    }
}

/// The Up Next tickets `claim-next` may select, in selection order.
///
/// A ticket qualifies when it is Up Next, Not Started or Started, not waiting on final
/// CI (`final_testing`), and names no `blocked_by` dependency (a provider dependency's
/// state is not read here, so any one keeps the ticket out). The order is priority, then
/// the provider's own order.
pub fn up_next_candidates(tickets: Vec<ApiTicket>) -> Vec<ApiTicket> {
    let mut candidates: Vec<ApiTicket> = tickets
        .into_iter()
        .filter(|ticket| {
            ticket.up_next
                && matches!(ticket.status, Status::NotStarted | Status::Started)
                && ticket.started_phase != Some(StartedPhase::FinalTesting)
                && ticket.blocked_by.is_empty()
        })
        .collect();
    // A stable sort keeps the provider's order within a priority.
    candidates.sort_by_key(|ticket| ops::priority_rank(ticket.priority));
    candidates
}

/// The query `claim-next` sends: open Up Next tickets only.
pub fn up_next_query() -> TicketQuery {
    TicketQuery {
        up_next_only: true,
        open_only: true,
        ..TicketQuery::default()
    }
}

impl TicketClaims {
    /// Claim the first eligible Up Next ticket of `provider`'s connection for `worker`.
    /// `Ok(None)` when every candidate is held or there is none.
    pub fn claim_next(
        &self,
        provider: &dyn TicketProvider,
        worker: &str,
        label: Option<&str>,
        lease: Duration,
    ) -> Result<Option<ClaimedNext>, ClaimNextError> {
        let descriptor = provider.descriptor();
        // The binding is checked first: an unbound source never reaches the provider.
        if self
            .bound(&descriptor.connection_id)
            .map_err(TicketClaimError::from)?
            .is_none()
        {
            return Err(TicketClaimError::Unsupported {
                connection: descriptor.connection_id,
            }
            .into());
        }
        require_up_next(&descriptor)?;
        self.require_focus_support(&descriptor.connection_id)?;
        let candidates = up_next_candidates(provider.query(&up_next_query())?);
        Ok(self.claim_first(&descriptor.connection_id, candidates, worker, label, lease)?)
    }

    /// Claim the first of `candidates` (already in selection order) that no other holder
    /// has and `worker` does not already hold.
    pub fn claim_first(
        &self,
        connection_id: &str,
        candidates: Vec<ApiTicket>,
        worker: &str,
        label: Option<&str>,
        lease: Duration,
    ) -> Result<Option<ClaimedNext>, TicketClaimError> {
        let mut held = Vec::new();
        for ticket in candidates {
            if ticket.connection_id != connection_id {
                continue;
            }
            if self.holds(connection_id, &ticket.native_id, worker)? {
                continue;
            }
            match self.claim(connection_id, &ticket.native_id, worker, label, lease) {
                Ok(status) => {
                    return Ok(Some(ClaimedNext {
                        ticket,
                        status,
                        held,
                    }));
                }
                Err(TicketClaimError::Held { .. } | TicketClaimError::Conflict { .. }) => {
                    held.push(ticket.native_id);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// Renew `worker`'s claim and require it to be a confirmed exclusive claim: the step
    /// `claim-run` takes before it starts a process and each time it renews. A
    /// provisional, advisory or conflicted claim is refused with
    /// [`GuardError::NotExclusive`]; the claim itself is kept.
    pub fn renew_exclusive(
        &self,
        connection_id: &str,
        native_id: &str,
        worker: &str,
        lease: Duration,
    ) -> Result<TicketClaimStatus, GuardError> {
        let status = self.renew(connection_id, native_id, worker, lease)?;
        exclusive(&status)?;
        Ok(status)
    }
}

/// Accept only a live, mine, confirmed exclusive claim with no conflict.
pub fn exclusive(status: &TicketClaimStatus) -> Result<(), GuardError> {
    let standing = if status.conflict.is_some() {
        "conflicted"
    } else if status.provisional {
        "provisional"
    } else if !status.holder.as_ref().is_some_and(|holder| holder.mine) {
        "not this worker's"
    } else if !status.automatic_handoff_safe {
        "advisory"
    } else {
        return Ok(());
    };
    Err(GuardError::NotExclusive {
        target: format!("{}/{}", status.connection_id, status.native_id),
        standing,
    })
}

#[cfg(test)]
#[path = "ticket_claim_next_tests.rs"]
mod tests;
