//! `hotsheet-cli plugin ... --project <dir>` (HS2-4V38T2): the headless path for the
//! code-bearing packages a project carries under `.hotsheet2/plugins/`. They come from a
//! clone, so every disclosure labels them project-provided, discovery refuses any that
//! shadow a built-in or machine-installed id, and nothing runs without this machine's
//! approval of the package's current digest (docs/38 §38.7.1).

use std::path::Path;

use anyhow::{Context, Result, bail};
use hotsheet_plugin_host::project::{self, ProjectDiscovery, ProjectTrustStore};
use hotsheet_plugin_host::{ProjectPlugin, TrustError};

fn home() -> std::path::PathBuf {
    hotsheet_plugins::hotsheet_home()
}

fn discover(dir: &Path) -> Result<(ProjectDiscovery, std::path::PathBuf)> {
    let found = project::discover(dir, &home());
    let root = found
        .project
        .clone()
        .with_context(|| format!("project {} does not exist", dir.display()))?;
    Ok((found, root))
}

fn find<'a>(found: &'a ProjectDiscovery, root: &Path, id: &str) -> Result<&'a ProjectPlugin> {
    if let Some(plugin) = found.find(id) {
        return Ok(plugin);
    }
    if let Some(reason) = found.skipped_reason(id) {
        bail!("project plugin '{id}' is refused: {reason}");
    }
    if let Some(skipped) = found
        .skipped
        .iter()
        .find(|s| s.path.ends_with(project::PROJECT_PLUGINS_DIR))
    {
        bail!("project plugins are refused: {}", skipped.reason);
    }
    bail!(
        "no project plugin '{id}' in {}",
        root.join(project::PROJECT_PLUGINS_DIR).display()
    )
}

fn warn_skipped(found: &ProjectDiscovery) {
    for skipped in &found.skipped {
        eprintln!(
            "warning: skipped project plugin {}: {}",
            skipped.path.display(),
            skipped.reason
        );
    }
}

fn short_state(state: &str) -> &'static str {
    match state {
        "trusted" => "trusted",
        "not trusted" => "untrusted",
        "changed since trusted" => "changed",
        _ => "unknown",
    }
}

/// `plugin list --project`: one row per loadable package with its trust state; refused
/// directories are named on stderr.
pub(crate) fn list(dir: &Path) -> Result<()> {
    let (found, root) = discover(dir)?;
    let store = ProjectTrustStore::new(&home());
    for plugin in &found.plugins {
        let state = project::trust_state(&store, &root, &plugin.manifest.id, &plugin.dir);
        println!(
            "{:<10} {:<16} {:<9} project {}",
            plugin.manifest.id,
            plugin.manifest.display_name,
            short_state(&state),
            plugin.dir.display()
        );
    }
    warn_skipped(&found);
    Ok(())
}

/// `plugin info <id> --project`: the project-labelled disclosure and trust state.
pub(crate) fn info(dir: &Path, id: &str) -> Result<()> {
    let (found, root) = discover(dir)?;
    let plugin = find(&found, &root, id)?;
    let store = ProjectTrustStore::new(&home());
    let state = project::trust_state(&store, &root, id, &plugin.dir);
    let (disclosure, _) = project::review(&root, plugin, Some(&state)).map_err(anyhow_trust)?;
    println!("{disclosure}");
    Ok(())
}

/// `plugin trust <id> --project`: consent to exactly the digest shown, recorded on this
/// machine for this checkout only.
pub(crate) fn trust(dir: &Path, id: &str, yes: bool) -> Result<()> {
    let (found, root) = discover(dir)?;
    let plugin = find(&found, &root, id)?;
    let store = ProjectTrustStore::new(&home());
    let state = project::trust_state(&store, &root, id, &plugin.dir);
    let (disclosure, reviewed) =
        project::review(&root, plugin, Some(&state)).map_err(anyhow_trust)?;
    println!("This project carries a plugin that runs as a program on this machine:");
    println!("{disclosure}");
    if !yes
        && !crate::confirm(
            "Trust this project-provided plugin, as it is now, for this checkout? [y/N] ",
        )?
    {
        println!("Aborted.");
        return Ok(());
    }
    let digest = store
        .approve_reviewed(&root, id, &plugin.dir, &reviewed)
        .map_err(|e| match e {
            TrustError::Changed {
                approved, current, ..
            } => hotsheet_plugin_host::code_plugin::changed_after_review(id, &approved, &current),
            other => anyhow_trust(other),
        })?;
    println!(
        "Trusted project plugin '{id}' at {digest} for {}",
        root.display()
    );
    Ok(())
}

/// `plugin untrust <id> --project`: drop this machine's approval for the checkout.
pub(crate) fn untrust(dir: &Path, id: &str) -> Result<()> {
    if !hotsheet_plugin_host::manifest::is_valid_plugin_id(id) {
        bail!("invalid plugin id {id:?}");
    }
    let (_, root) = discover(dir)?;
    let store = ProjectTrustStore::new(&home());
    if store.revoke(&root, id).map_err(anyhow_trust)? {
        println!(
            "Removed the approval of project plugin '{id}' for {}",
            root.display()
        );
    } else {
        println!(
            "Project plugin '{id}' was not trusted for {}",
            root.display()
        );
    }
    Ok(())
}

/// `plugin verify <id> --project`: the capability conformance over both transports,
/// through the project-bound registration, so an untrusted or changed package is refused
/// before it starts.
pub(crate) fn verify(dir: &Path, id: &str) -> Result<()> {
    let (found, root) = discover(dir)?;
    let plugin = find(&found, &root, id)?;
    let home = home();
    ProjectTrustStore::new(&home)
        .check(&root, id, &plugin.dir)
        .map_err(|e| anyhow::anyhow!("{}", project_trust_message(&root, e)))?;
    let result = hotsheet_plugin_host::code_plugin::verify_project_live(&home, &root, plugin);
    for note in &result.notes {
        println!("  {note}");
    }
    for issue in &result.issues {
        eprintln!("  ! {issue}");
    }
    if !result.issues.is_empty() {
        bail!(
            "project plugin '{id}' failed verification ({} issue(s))",
            result.issues.len()
        );
    }
    println!("Project plugin '{id}' passed verification.");
    Ok(())
}

/// The refusal, naming the project form of the trust command.
fn project_trust_message(root: &Path, error: TrustError) -> String {
    let command = |id: &str| {
        format!(
            "hotsheet-cli plugin trust {id} --project {}",
            crate::dispatch::store::shell_quote_path(root)
        )
    };
    match error {
        TrustError::NotApproved { id, .. } => format!(
            "project plugin {id} is not trusted on this machine; review it, then run `{}`",
            command(&id)
        ),
        TrustError::Changed { id, .. } => format!(
            "project plugin {id} changed since it was trusted; review it, then run `{}`",
            command(&id)
        ),
        TrustError::Unreadable(why) => format!("project plugin trust could not be checked: {why}"),
        // Project packages carry no signer checks yet (HS2-A3ZKQ9).
        other => other.to_string(),
    }
}

fn anyhow_trust(error: TrustError) -> anyhow::Error {
    anyhow::anyhow!("{error}")
}
