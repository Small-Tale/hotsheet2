//! `hotsheet-cli checkout repository-init` (HS2-BHF2K5): the headless twin of Repository
//! Status's Initialize and Add origin steps (docs/06 §6.10).
//!
//! Both paths run [`hotsheet_ticketing::repository_setup`]. When a live server is
//! registered under `HOTSHEET_HOME/instances`, the CLI posts the same
//! `/checkouts/{id}/repository/init` and `/repository/remote` routes the client uses, so
//! that server starts repository monitoring and tells open windows. With no live server
//! it runs the shared functions directly; a server starts monitoring when it next opens
//! the project.

use std::path::Path;

use anyhow::{Context, Result};
use hotsheet_cli::external_launch::ServerInstance;
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::repository_setup::{self, OriginOutcome};
use serde::Serialize;

use super::checkout_remove::live_servers;
use super::server::server_json_with_body;
use crate::urlencoding_component;

/// What `checkout repository-init` did, in the same shape for both paths.
#[derive(Debug, Serialize)]
pub(crate) struct RepositoryInitReport {
    pub checkout_id: String,
    pub root: String,
    /// `true` when this run ran `git init`; `false` when the checkout already was a repository.
    pub created: bool,
    /// The configured `origin` URL after this run, if any.
    pub origin: Option<String>,
    /// `true` when this run added `origin`; `false` when it was absent or already the same.
    pub origin_added: bool,
    /// The live server that performed the steps and now monitors the repository, if any.
    pub server: Option<String>,
}

pub(crate) fn cmd_checkout_repository_init(
    registry: &CheckoutRegistry,
    reference: &str,
    remote: Option<&str>,
    json: bool,
) -> Result<()> {
    let servers = live_servers(&hotsheet_plugins::hotsheet_home().join("instances"));
    let report = initialize(registry, reference, remote, servers.first())?;
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        print!("{}", render(&report));
    }
    Ok(())
}

fn initialize(
    registry: &CheckoutRegistry,
    reference: &str,
    remote: Option<&str>,
    server: Option<&ServerInstance>,
) -> Result<RepositoryInitReport> {
    let checkout = registry.resolve(reference)?;
    let root = Path::new(&checkout.root);
    // Reject an unsafe URL before any step, so a bad --remote never leaves a half-done run.
    let remote = remote
        .map(repository_setup::validate_remote)
        .transpose()?
        .map(str::to_owned);
    let existed = repository_setup::is_repository(root)?;
    let mut origin_added = false;
    match server {
        Some(server) => {
            let route = |step: &str| {
                format!(
                    "checkouts/{}/repository/{step}",
                    urlencoding_component(&checkout.id)
                )
            };
            let context = || {
                format!(
                    "the running Hot Sheet server at {} could not set up the repository",
                    server.url
                )
            };
            server_json_with_body(server, "POST", &route("init"), None).with_context(context)?;
            if let Some(remote) = &remote {
                let before = current_origin(root)?;
                server_json_with_body(
                    server,
                    "POST",
                    &route("remote"),
                    Some(&serde_json::json!({ "remote": remote })),
                )
                .with_context(context)?;
                origin_added =
                    before.is_none() && current_origin(root)?.as_deref() == Some(remote.as_str());
            }
        }
        None => {
            repository_setup::initialize(root)?;
            if let Some(remote) = &remote {
                origin_added =
                    repository_setup::configure_origin(root, remote)? == OriginOutcome::Added;
            }
        }
    }
    Ok(RepositoryInitReport {
        checkout_id: checkout.id.clone(),
        root: checkout.root.clone(),
        created: !existed && repository_setup::is_repository(root)?,
        origin: current_origin(root)?,
        origin_added,
        server: server.map(|server| server.url.clone()),
    })
}

/// `origin`'s URL, or `None` while the checkout is not (yet) a repository.
fn current_origin(root: &Path) -> Result<Option<String>> {
    Ok(if repository_setup::is_repository(root)? {
        repository_setup::origin_url(root)?
    } else {
        None
    })
}

pub(crate) fn render(report: &RepositoryInitReport) -> String {
    let quoted = super::store::shell_quote_path(Path::new(&report.root));
    let mut out = if report.created {
        format!(
            "Initialized a Git repository at {}. Existing files stay untracked; nothing was staged, committed, or pushed.\n",
            report.root
        )
    } else {
        format!(
            "{} is already a Git repository; nothing to initialize.\n",
            report.root
        )
    };
    match (&report.origin, report.origin_added) {
        (Some(origin), true) => out.push_str(&format!("Added origin {origin}.\n")),
        (Some(origin), false) => out.push_str(&format!("origin is {origin}.\n")),
        (None, _) => {}
    }
    match &report.server {
        Some(url) => out.push_str(&format!(
            "The Hot Sheet server at {url} now monitors the repository.\n"
        )),
        None => out.push_str(
            "No Hot Sheet server is running; repository monitoring starts when a server next opens this project.\n",
        ),
    }
    // Creating the hosted repository and publishing are provider-specific and need the
    // user's account, so print exact provider-neutral next steps instead.
    out.push_str("Next steps:\n");
    if report.origin.is_none() {
        out.push_str(&format!(
            "  1. Create an empty repository with your Git host (no README or license).\n  2. hotsheet-cli checkout repository-init {quoted} --remote <url>\n"
        ));
    }
    out.push_str(&format!(
        "  Commit the files you want to share: git -C {quoted} add <paths> && git -C {quoted} commit -m <message>\n  Publish: git -C {quoted} push -u origin HEAD\n"
    ));
    out
}
