//! HS2-3SJ8JX: `claim`, `renew` and `release` with `--connection`, plus `resource source
//! status`. These are process claims on provider tickets through the connection's bound
//! claim backend (`hotsheet_resource_claims::ticket_claims`). They need no running
//! server and never write to the provider.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow};
use hotsheet_resource_claims::ticket_claims::{TicketClaimError, TicketClaimStatus, TicketClaims};

pub(super) fn claims(project: Option<&Path>) -> TicketClaims {
    TicketClaims::open(&hotsheet_plugins::hotsheet_home(), project)
}

fn failure(error: TicketClaimError) -> anyhow::Error {
    anyhow!("{}: {error}", error.code())
}

fn minutes(lease_minutes: i64) -> Duration {
    Duration::from_secs(u64::try_from(lease_minutes).unwrap_or(1).max(1) * 60)
}

/// The suffix that says how far the claim can be trusted.
fn standing(status: &TicketClaimStatus) -> String {
    if status.provisional {
        "provisional".into()
    } else if status.automatic_handoff_safe {
        "exclusive".into()
    } else {
        "advisory".into()
    }
}

fn print_notices(status: &TicketClaimStatus) {
    if status.provisional {
        println!(
            "Provisional claim: the claim backend is unreachable, so this claim is advisory, not exclusive, and blocks automatic handoff. The next renew confirms it or reports the conflict."
        );
    }
}

/// Parameters shared by the three commands.
pub(crate) struct ProviderClaim<'a> {
    pub(crate) connection: &'a str,
    pub(crate) native_id: &'a str,
    pub(crate) worker: &'a str,
    pub(crate) project: Option<&'a PathBuf>,
}

pub(crate) fn claim(
    target: &ProviderClaim<'_>,
    label: Option<&str>,
    lease_minutes: i64,
) -> Result<()> {
    let status = claims(target.project.map(PathBuf::as_path))
        .claim(
            target.connection,
            target.native_id,
            target.worker,
            label,
            minutes(lease_minutes),
        )
        .map_err(failure)?;
    println!(
        "Claimed {}/{} for {} (lease {lease_minutes}m, {} via '{}')",
        status.connection_id,
        status.native_id,
        target.worker,
        standing(&status),
        status.configuration
    );
    print_notices(&status);
    Ok(())
}

pub(crate) fn renew(target: &ProviderClaim<'_>, lease_minutes: i64) -> Result<()> {
    let status = claims(target.project.map(PathBuf::as_path))
        .renew(
            target.connection,
            target.native_id,
            target.worker,
            minutes(lease_minutes),
        )
        .map_err(failure)?;
    println!(
        "Renewed {}/{} (lease {lease_minutes}m, {})",
        status.connection_id,
        status.native_id,
        standing(&status)
    );
    print_notices(&status);
    Ok(())
}

pub(crate) fn release(target: &ProviderClaim<'_>) -> Result<()> {
    let ended = claims(target.project.map(PathBuf::as_path))
        .release(target.connection, target.native_id, target.worker)
        .map_err(failure)?;
    if ended {
        println!("Released {}/{}", target.connection, target.native_id);
    } else {
        println!(
            "{} holds no live claim on {}/{} from this machine",
            target.worker, target.connection, target.native_id
        );
    }
    Ok(())
}

/// `resource source status`: the ticket's holder as JSON. The holder label is decrypted
/// when this machine has the configuration's key.
pub(crate) fn status(
    connection: &str,
    native_id: &str,
    worker: Option<&str>,
    project: Option<&Path>,
) -> Result<()> {
    let status = claims(project)
        .status(connection, native_id, worker)
        .map_err(failure)?;
    println!("{}", serde_json::to_string_pretty(&status)?);
    Ok(())
}

/// HS2-GSAA65: `claim-next --connection`. Selects from the provider's own Up Next (GitHub's
/// label, a Jira source's per-source label) and claims through the bound backend, skipping
/// tickets another holder has. The connection is read from the store's provider registry.
pub(crate) fn claim_next(
    store: &Path,
    connection: &str,
    worker: &str,
    project: Option<&PathBuf>,
    label: Option<&str>,
    lease_minutes: i64,
) -> Result<()> {
    let claims = claims(project.map(PathBuf::as_path));
    // An unbound connection is refused before any provider credential or request.
    if claims
        .bound(connection)
        .map_err(|error| failure(error.into()))?
        .is_none()
    {
        return Err(failure(TicketClaimError::Unsupported {
            connection: connection.to_owned(),
        }));
    }
    let provider = super::providers::configured_provider(store, connection)?;
    let claimed = claims
        .claim_next(provider.as_ref(), worker, label, minutes(lease_minutes))
        .map_err(|error| anyhow!("{}: {error}", error.code()))?;
    let Some(claimed) = claimed else {
        println!("No claimable Up Next tickets in {connection}.");
        return Ok(());
    };
    let status = &claimed.status;
    println!(
        "Claimed {}/{} for {worker} (lease {lease_minutes}m, {} via '{}')",
        status.connection_id,
        status.native_id,
        standing(status),
        status.configuration
    );
    println!("{}", claimed.ticket.title);
    if !claimed.held.is_empty() {
        println!(
            "Skipped (held by another holder): {}",
            claimed.held.join(", ")
        );
    }
    print_notices(status);
    Ok(())
}

/// HS2-SFQ7C0: `coordination finish drained` reads each covered external source once:
/// its open Up Next through the configured provider and its live process claims through
/// the bound backend. Only that explicit command calls it; snapshots and waits never do.
pub(crate) struct ExternalQueue<'a> {
    pub(crate) store: &'a Path,
    pub(crate) project: &'a Path,
}

impl hotsheet_cli::coordination::ExternalQueueProbe for ExternalQueue<'_> {
    fn read(
        &self,
        connection_id: &str,
    ) -> std::result::Result<hotsheet_cli::coordination::ExternalQueueState, String> {
        let live_claims = claims(Some(self.project))
            .live_targets(connection_id)
            .map_err(|error| failure(error).to_string())?;
        let provider = super::providers::configured_provider(self.store, connection_id)
            .map_err(|error| format!("{error:#}"))?;
        let up_next = provider
            .query(&hotsheet_resource_claims::ticket_claim_next::up_next_query())
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter(|ticket| ticket.up_next)
            .map(|ticket| ticket.native_id)
            .collect();
        Ok(hotsheet_cli::coordination::ExternalQueueState {
            up_next,
            live_claims,
        })
    }
}
