//! HS2-3SJ8JX: `claim`, `renew` and `release` with `--connection`, plus `resource source
//! status`. These are process claims on provider tickets through the connection's bound
//! claim backend (`hotsheet_resource_claims::ticket_claims`). They need no running
//! server and never write to the provider.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow};
use hotsheet_resource_claims::ticket_claims::{TicketClaimError, TicketClaimStatus, TicketClaims};

fn claims(project: Option<&Path>) -> TicketClaims {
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
