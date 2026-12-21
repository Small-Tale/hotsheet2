//! HS2-GSAA65: `claim-run <native-id> --connection <id>` guards one owned process tree with
//! this worker's provider process claim through the connection's bound claim backend.
//!
//! The provider counterpart of the Git guard (HS2-MFYYJ9, `claims::cmd_claim_run`):
//!
//! - The worker must already hold the claim from this machine. Preflight renews it and
//!   requires a confirmed exclusive claim ([`TicketClaims::renew_exclusive`]), so a
//!   provisional claim taken while the backend was unreachable never guards a process.
//! - The deadline is this machine's monotonic clock from the start of each renew plus the
//!   lease, which ends no later than the backend's own expiry.
//! - Renewal runs on a helper thread before the deadline. A renewal that fails, loses the
//!   claim or comes back provisional stops the tree. A delivered renewal is accepted even
//!   if read late: the backend refuses to renew an expired claim on its own clock.
//! - After a successful exit a final renew confirms the authority still held.

use std::ffi::OsString;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use hotsheet_resource_claims::ticket_claim_next::GuardError;
use hotsheet_resource_claims::ticket_claims::{TicketClaimStatus, TicketClaims};

use super::claim_process::GuardedChild;
use super::provider_claims::ProviderClaim;

type Renewal = Receiver<Result<TicketClaimStatus, GuardError>>;

fn failure(error: GuardError) -> anyhow::Error {
    anyhow!("{}: {error}", error.code())
}

/// One owned claim the guard renews.
struct Guarded {
    claims: TicketClaims,
    connection: String,
    native_id: String,
    worker: String,
    lease: Duration,
}

impl Guarded {
    fn renew(&self) -> Result<TicketClaimStatus, GuardError> {
        self.claims
            .renew_exclusive(&self.connection, &self.native_id, &self.worker, self.lease)
    }

    fn spawn_renew(&self) -> (Instant, Renewal) {
        let (sender, receiver) = mpsc::channel();
        let guarded = Self {
            claims: self.claims.clone(),
            connection: self.connection.clone(),
            native_id: self.native_id.clone(),
            worker: self.worker.clone(),
            lease: self.lease,
        };
        let began = Instant::now();
        thread::spawn(move || {
            let _ = sender.send(guarded.renew()); // reason: a guard that already stopped no longer reads the result
        });
        (began, receiver)
    }
}

pub(crate) fn run(
    target: &ProviderClaim<'_>,
    lease_seconds: u64,
    command: &[OsString],
) -> Result<()> {
    let guarded = Guarded {
        claims: super::provider_claims::claims(target.project.map(std::path::PathBuf::as_path)),
        connection: target.connection.to_owned(),
        native_id: target.native_id.to_owned(),
        worker: target.worker.to_owned(),
        lease: Duration::from_secs(lease_seconds),
    };
    let margin = super::claims::renewal_margin(lease_seconds)?.unsigned_abs();
    // Preflight: no requested command has started yet.
    let began = Instant::now();
    guarded
        .renew()
        .map_err(failure)
        .context("claim guard preflight renewal failed")?;
    guarded.claims.require_focus_support(&guarded.connection)?;
    let mut deadline = began + guarded.lease;
    let mut child = GuardedChild::spawn(command)?;
    let mut pending: Option<(Instant, Renewal)> = None;
    loop {
        // A delivered renewal is read before the deadline applies.
        if let Some((began, receiver)) = pending.as_ref() {
            match receiver.try_recv() {
                Ok(Ok(_)) => {
                    deadline = *began + guarded.lease;
                    pending = None;
                }
                Ok(Err(error)) => {
                    stop(&mut child)?;
                    return Err(failure(error)).context("claim guard renewal failed; tree stopped");
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    stop(&mut child)?;
                    bail!("claim guard renewal worker ended without a result; tree stopped");
                }
            }
        }
        let now = Instant::now();
        if now >= deadline {
            stop(&mut child)?;
            bail!("claim lease deadline passed before renewal completed; tree stopped");
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                // A shell can exit while a grandchild still writes: stop the tree first.
                stop(&mut child)?;
                if !status.success() {
                    bail!("guarded command failed with {status}; claim authority is not inferred");
                }
                if let Some((began, receiver)) = pending.take() {
                    await_renewal(&receiver, deadline)
                        .context("scheduled renewal did not complete before lease deadline")?;
                    deadline = began + guarded.lease;
                }
                let (_, receiver) = guarded.spawn_renew();
                await_renewal(&receiver, deadline)
                    .context("claim guard final authority check failed")?;
                return Ok(());
            }
            Ok(None) => {}
            Err(error) => {
                stop(&mut child)?;
                return Err(error).context("could not observe guarded command");
            }
        }
        let renew_at = deadline.checked_sub(margin).unwrap_or(now);
        if now >= renew_at && pending.is_none() {
            pending = Some(guarded.spawn_renew());
        }
        let wake = if now < renew_at { renew_at } else { deadline };
        thread::sleep(
            wake.saturating_duration_since(now)
                .clamp(Duration::from_millis(1), Duration::from_millis(250)),
        );
    }
}

fn stop(child: &mut GuardedChild) -> Result<()> {
    child.stop().context("could not stop guarded process tree")
}

/// Wait for one renewal until `deadline`. A result already delivered is accepted even
/// when read after it.
fn await_renewal(receiver: &Renewal, deadline: Instant) -> Result<TicketClaimStatus> {
    let result = match receiver.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Disconnected) => {
            bail!("claim guard renewal worker ended without a result")
        }
        Err(TryRecvError::Empty) => {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("claim lease deadline passed while renewal waited");
            }
            receiver
                .recv_timeout(left)
                .context("claim lease deadline passed while renewal waited")?
        }
    };
    result.map_err(failure)
}
