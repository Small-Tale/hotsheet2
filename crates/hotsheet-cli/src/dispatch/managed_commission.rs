//! Headless commissioning of the cooperative managed authority (HS2-K4NXF9).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use hotsheet_ticketing::actor::ActorRole;
use hotsheet_ticketing::managed_commission::{CommissionReport, CommissionTarget, check, enable};

use super::Ctx;

#[derive(Debug, Args)]
pub(crate) struct ManagedCommissionArgs {
    /// Code clone whose origin receives managed publication (defaults to the current directory).
    #[arg(long, default_value = ".")]
    project: PathBuf,
    /// Canonical ticket branch on the ticket store's origin.
    #[arg(long, default_value = "refs/heads/main", value_name = "REF")]
    ticket_branch: String,
    /// Probe the code remote through this URL, authenticated as an unmanaged writer.
    #[arg(long, value_name = "URL")]
    code_probe_url: Option<String>,
    /// Probe the ticket remote through this URL, authenticated as an unmanaged writer.
    #[arg(long, value_name = "URL")]
    ticket_probe_url: Option<String>,
    #[command(subcommand)]
    action: CommissionAction,
}

#[derive(Debug, Subcommand)]
enum CommissionAction {
    /// Report readiness and, with --probe, whether both receivers refuse unmanaged writers.
    /// Exits non-zero until every check passes.
    Check {
        /// Send the atomic protection probes. A probe never lands on a protecting or
        /// atomic receiver; without it protection is reported as unverified.
        #[arg(long)]
        probe: bool,
    },
    /// Probe both receivers, then enable managed mode only if every check passed.
    /// Requires --actor-role human. Rerunning after success changes nothing.
    Enable,
}

pub(super) fn run(args: ManagedCommissionArgs, ctx: &Ctx) -> Result<()> {
    let target = CommissionTarget {
        code_root: ctx.cwd.join(&args.project),
        store_root: ctx.path.clone(),
        ticket_branch: args.ticket_branch,
        code_probe_url: args.code_probe_url,
        ticket_probe_url: args.ticket_probe_url,
    };
    let report = match args.action {
        CommissionAction::Check { probe } => check(&target, probe)?,
        CommissionAction::Enable => {
            let actor = ctx
                .actor
                .as_ref()
                .context("managed commissioning requires --actor-role human")?;
            if actor.role != ActorRole::Human {
                bail!("managed commissioning requires --actor-role human");
            }
            enable(&target)?
        }
    };
    finish(&report)
}

fn finish(report: &CommissionReport) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(report)?);
    if !report.ready {
        let open = report.next_steps.len();
        bail!("managed commissioning is not ready: {open} step(s) remain (see next_steps)");
    }
    Ok(())
}
