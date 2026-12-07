//! `hotsheet-cli terminal-brokers`: headless maintenance of the per-user detached-broker
//! socket directory (HS2-RHJ221). A detached broker runs the same prune once at startup.

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;

#[derive(Subcommand)]
pub(crate) enum TerminalBrokersCmd {
    /// Remove broker and relay namespaces (socket plus lock files) that no process owns and
    /// that nothing touched for `--min-age-hours`. Live brokers and in-progress selections
    /// are never removed. Safe to repeat.
    Prune {
        /// Only prune namespaces whose files are at least this many hours old.
        #[arg(long, default_value_t = 24)]
        min_age_hours: u64,
        /// The namespace directory (default: the per-user `/tmp/hotsheet2-brokers-<uid>`).
        #[arg(long, hide = true)]
        directory: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
}

pub(crate) fn run(cmd: TerminalBrokersCmd) -> Result<()> {
    match cmd {
        TerminalBrokersCmd::Prune {
            min_age_hours,
            directory,
            json,
        } => prune(min_age_hours, directory, json),
    }
}

#[cfg(unix)]
fn prune(min_age_hours: u64, directory: Option<PathBuf>, json: bool) -> Result<()> {
    use hotsheet_terminals::broker_socket::{
        broker_directory, prune_stale_namespaces, prune_stale_namespaces_in,
    };
    let min_age = std::time::Duration::from_secs(min_age_hours.saturating_mul(3600));
    let report = match &directory {
        Some(directory) => prune_stale_namespaces_in(directory, min_age)?,
        None => prune_stale_namespaces(min_age)?,
    };
    let directory = directory.unwrap_or_else(broker_directory);
    if json {
        println!(
            "{}",
            serde_json::json!({
                "supported": true,
                "directory": directory,
                "min_age_hours": min_age_hours,
                "removed": report.removed,
                "live": report.live,
                "recent": report.recent,
                "kept": report.kept,
            })
        );
    } else {
        println!(
            "Pruned {} stale terminal broker namespace(s) in {}; kept {} live, {} recent, {} other.",
            report.removed,
            directory.display(),
            report.live,
            report.recent,
            report.kept
        );
    }
    Ok(())
}

#[cfg(not(unix))]
fn prune(_min_age_hours: u64, _directory: Option<PathBuf>, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::json!({ "supported": false }));
    } else {
        println!("Detached terminal brokers use Unix sockets; there is nothing to prune here.");
    }
    Ok(())
}
