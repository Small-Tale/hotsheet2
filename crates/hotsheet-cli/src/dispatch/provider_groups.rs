//! `hotsheet-cli provider-groups` (HS2-9953F3): list, ungroup, or merge one provider
//! connection's ticket groups headlessly, with the same workflow as the server's
//! `/providers/{connection}/groups` routes. A machine-installed ticket source is reached
//! through `--checkout`, which authorizes it as `provider-get --checkout` does.

use std::path::Path;

use anyhow::Result;
use clap::Subcommand;
use hotsheet_ticketing::TicketProvider;
use hotsheet_ticketing::groups::provider::{self as provider_groups};

use super::providers::{configured_provider, with_installed_sources};

#[derive(Subcommand, Debug, Clone)]
pub(crate) enum ProviderGroupsCmd {
    /// List the connection's groups with live member counts (the default).
    List,
    /// Remove every member of a group from it, as one provider mutation.
    Ungroup {
        /// The group id.
        group: String,
    },
    /// Move every member of one group into another, as one provider mutation.
    Merge {
        /// The group id whose members move.
        from: String,
        /// The group id they join.
        into: String,
    },
}

/// Run `operation` against one connection: an installed ticket source through its
/// checkout link and package approval, any other connection through its configuration.
pub(crate) fn with_connection<T>(
    path: &Path,
    connection: &str,
    checkout: Option<&str>,
    operation: impl FnOnce(&dyn TicketProvider) -> Result<T>,
) -> Result<T> {
    let Some(checkout) = checkout else {
        return operation(configured_provider(path, connection)?.as_ref());
    };
    let mut outcome = None;
    with_installed_sources(path, |sources| {
        Ok(sources.read(checkout, connection, |provider| {
            outcome = Some(operation(provider));
            Ok(())
        })?)
    })?;
    outcome.expect("an authorized installed-source operation ran")
}

pub(crate) fn run(
    path: &Path,
    connection: &str,
    checkout: Option<&str>,
    json: bool,
    cmd: Option<ProviderGroupsCmd>,
) -> Result<()> {
    match cmd.unwrap_or(ProviderGroupsCmd::List) {
        ProviderGroupsCmd::List => {
            let groups = with_connection(path, connection, checkout, |provider| {
                Ok(provider_groups::list(provider)?)
            })?;
            if json {
                let body = serde_json::json!({ "registry": false, "groups": groups });
                println!("{}", serde_json::to_string_pretty(&body)?);
            } else if groups.is_empty() {
                println!("(no groups)");
            } else {
                for group in &groups {
                    let legacy = if group.legacy { "  (legacy name)" } else { "" };
                    println!(
                        "{:>5}  {:<10}  {}{legacy}",
                        group.count, group.id, group.name
                    );
                }
            }
        }
        ProviderGroupsCmd::Ungroup { group } => {
            let write = with_connection(path, connection, checkout, |provider| {
                Ok(provider_groups::ungroup(provider, &group)?)
            })?;
            if json {
                let body = serde_json::json!({
                    "updated": write.updated,
                    "tickets": write.provider_tickets,
                });
                println!("{}", serde_json::to_string_pretty(&body)?);
            } else {
                println!("Ungrouped {} ticket(s).", write.updated);
            }
        }
        ProviderGroupsCmd::Merge { from, into } => {
            let (into, write) = with_connection(path, connection, checkout, |provider| {
                Ok(provider_groups::merge(provider, &from, &into)?)
            })?;
            if json {
                let body = serde_json::json!({
                    "id": into.summary.id,
                    "name": into.summary.name,
                    "updated": write.updated,
                    "tickets": write.provider_tickets,
                });
                println!("{}", serde_json::to_string_pretty(&body)?);
            } else {
                println!(
                    "Merged {} ticket(s) into '{}' ({}).",
                    write.updated, into.summary.name, into.summary.id
                );
            }
        }
    }
    Ok(())
}
