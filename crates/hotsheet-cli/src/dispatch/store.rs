//! Store bootstrap, linking, format, import, and maintenance commands.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hotsheet_cli::run_import;
use hotsheet_model::{CloseReason, Ulid, parse_file, to_file_string};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::{FsStore, ProviderConfigRegistry, StoreMetadata, ops, saved_views};

use crate::{
    Cmd, binary_on_path, default_index_path, local_checkout_root, now_ts, settings_for_cli,
};

use super::{Ctx, misrouted};

pub(super) fn run(cmd: Cmd, ctx: &Ctx) -> Result<()> {
    let path = &ctx.path;
    match cmd {
        Cmd::Init {
            prefix,
            standalone,
            at,
            remote,
        } => cmd_init(path, &prefix, standalone, at.as_deref(), remote.as_deref()),
        Cmd::Bootstrap {
            project,
            store,
            prefix,
            remote,
            tools,
        } => cmd_bootstrap(
            &project,
            store.as_deref(),
            &prefix,
            remote.as_deref(),
            &tools,
        ),
        Cmd::Link { store } => cmd_link(&store),
        Cmd::ManagedCommission(args) => super::managed_commission::run(args, ctx),
        Cmd::ActivateFormat {
            acknowledge_pre_release_breakage,
        } => activate_format(path, acknowledge_pre_release_breakage),
        Cmd::Prefix { prefix, json } => ticket_prefix(path, prefix.as_deref(), json),
        Cmd::Compatibility { json } => compatibility(path, json),
        Cmd::Import {
            file,
            prefix,
            diagnose_attachments,
            restore_attachment,
            confirm_omission,
        } => {
            if diagnose_attachments {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&hotsheet_cli::import_recovery::diagnose(
                        path, &file
                    )?)?
                );
                Ok(())
            } else if !restore_attachment.is_empty() || !confirm_omission.is_empty() {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&hotsheet_cli::import_recovery::recover(
                        path,
                        &file,
                        &restore_attachment,
                        &confirm_omission
                    )?)?
                );
                Ok(())
            } else {
                cmd_import(path, &file, &prefix)
            }
        }
        Cmd::Checkout { cmd } => cmd_checkout(
            cmd,
            &hotsheet_cli::resolve_store_path(path.clone(), &ctx.cwd),
        ),
        Cmd::BackupRemote { url } => {
            let revision = hotsheet_cli::back_up_store(path, &url)?;
            println!("Backed up the ticket store to origin.");
            if let Some(revision) = revision {
                println!("Verified Hot Sheet 1 backup for import {revision}.");
            }
            Ok(())
        }
        Cmd::Sync {
            repair,
            status,
            json,
            abort_stalled_rebase,
            adopt,
            recover_stale_locks,
            restore_saved_writes,
            repair_attachments,
            confirm_attachment_repair,
            confirm_lfs_ready,
            recover_attachment_repair,
            run_repair,
            repair_prompt,
            repair_project,
        } => match (
            run_repair,
            repair_prompt,
            repair_project,
            repair_attachments,
        ) {
            _ if repair => cmd_sync_merge_repair(path, json),
            (Some(stall), Some(prompt), Some(project), None) => {
                cmd_sync_run_repair(path, &stall, &prompt, &project)
            }
            _ if recover_attachment_repair => {
                FsStore::open_without_maintenance(path)?;
                hotsheet_ticketing::sync_attachment_repair::recover_attachment_repair(path)?;
                println!(
                    "Recovered local attachment repair. Keep its mirror backup until publication is confirmed."
                );
                Ok(())
            }
            (_, _, _, Some(backup)) => cmd_sync_attachment_repair(
                path,
                &backup,
                confirm_attachment_repair.as_deref(),
                confirm_lfs_ready,
                json,
            ),
            _ if recover_stale_locks => cmd_sync_recover_stale_locks(path),
            _ if restore_saved_writes.is_some() => {
                cmd_sync_restore_saved_writes(path, restore_saved_writes.as_deref().unwrap_or(""))
            }
            _ => cmd_sync(path, status, json, abort_stalled_rebase, adopt.as_deref()),
        },
        Cmd::Doctor {
            target,
            project,
            repair_attachment_names,
            create_repair_ticket,
        } => {
            if let Some(super::host_doctor::DoctorTarget::Host) = target {
                return super::host_doctor::run(path);
            }
            if let Some(corrupt_path) = create_repair_ticket {
                return cmd_create_repair_ticket(ctx, &corrupt_path);
            }
            if repair_attachment_names {
                cmd_repair_attachment_names(path)?;
            }
            cmd_doctor(path, &project)
        }
        Cmd::Reindex { index } => cmd_reindex(path, index),
        Cmd::Worklist => cmd_worklist(path, &ctx.cwd),
        Cmd::PurgeTrash {
            older_than_days,
            dry_run,
        } => cmd_purge_trash(path, &ctx.cwd, older_than_days, dry_run),
        Cmd::MergeDriver {
            roster: true,
            base,
            ours,
            theirs,
        } => cmd_merge_roster(&base, &ours, &theirs),
        Cmd::MergeDriver {
            base, ours, theirs, ..
        } => cmd_merge_driver(&base, &ours, &theirs),
        _ => misrouted("store"),
    }
}

fn activate_format(path: &Path, acknowledged: bool) -> Result<()> {
    if !acknowledged {
        bail!(
            "format activation can break older pre-release HS2 processes; announce the change, stop them, then rerun with --acknowledge-pre-release-breakage"
        );
    }
    println!(
        "Activating a pre-release HS2 format boundary. Older HS2 processes may no longer open this store."
    );
    use std::io::Write as _;
    std::io::stdout().flush()?;
    FsStore::open(path)?.activate_current_format()?;
    println!(
        "Activated store format {}.",
        hotsheet_ticketing::STORE_SCHEMA_VERSION
    );
    Ok(())
}

/// Read or set the store's ticket prefix through the same store operation the server's
/// Settings route uses (HS2-8QJ6W3).
fn ticket_prefix(path: &Path, prefix: Option<&str>, json: bool) -> Result<()> {
    let store = FsStore::open(path)?;
    let before = store.metadata()?.ticket_prefix;
    let after = match prefix {
        Some(prefix) => store.set_ticket_prefix(prefix)?.ticket_prefix,
        None => before.clone(),
    };
    if json {
        println!(
            "{}",
            serde_json::json!({ "ticket_prefix": after, "changed": after != before })
        );
    } else if after == before {
        println!("Ticket prefix: {after}");
    } else {
        println!(
            "Ticket prefix changed from {before} to {after}. Existing tickets keep their slugs."
        );
    }
    Ok(())
}

fn compatibility(path: &Path, json: bool) -> Result<()> {
    let selected_store = path
        .join(hotsheet_ticketing::STORE_METADATA_FILE)
        .is_file()
        .then(|| std::fs::read(path.join(hotsheet_ticketing::STORE_METADATA_FILE)))
        .transpose()?
        .map(|bytes| serde_json::from_slice::<hotsheet_ticketing::StoreMetadata>(&bytes))
        .transpose()?
        .map(|metadata| metadata.schema_version);
    let value = serde_json::json!({
        "generation": "hs2",
        "application_version": env!("CARGO_PKG_VERSION"),
        "setup_assets_fingerprint": hotsheet_plugins::builtin_setup_assets_fingerprint(),
        "store_schema": {
            "min": 1,
            "max": hotsheet_ticketing::STORE_SCHEMA_VERSION,
            "creates": hotsheet_ticketing::STORE_SCHEMA_VERSION,
        },
        "selected_store_schema": selected_store,
    });
    if json {
        println!("{}", serde_json::to_string(&value)?);
    } else {
        println!(
            "Hot Sheet 2 CLI {} creates store schema {} and opens schemas 1–{}.",
            env!("CARGO_PKG_VERSION"),
            hotsheet_ticketing::STORE_SCHEMA_VERSION,
            hotsheet_ticketing::STORE_SCHEMA_VERSION
        );
        if let Some(schema) = selected_store {
            println!("Selected store uses schema {schema}.");
        }
    }
    Ok(())
}

pub(crate) fn cmd_bootstrap(
    project_input: &Path,
    store_input: Option<&Path>,
    prefix: &str,
    remote: Option<&str>,
    tools: &[String],
) -> Result<()> {
    let project = hotsheet_sync::paths::canonicalize(project_input)
        .with_context(|| format!("project path does not exist: {}", project_input.display()))?;
    let store_candidate = store_input.map_or_else(
        || PathBuf::from(format!("{}.hs2", project.display())),
        |path| {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(path)
            }
        },
    );
    let created = !store_candidate.exists();
    // HS2-V6JEBR: the store's Git owner, never the presence of `<store>/.git`, decides
    // whether bootstrap may `git init`. An existing store goes through the same repair, so
    // re-running bootstrap on any state is a no-op once it has succeeded.
    let owner = if created {
        hotsheet_cli::init_store(&store_candidate, &StoreMetadata::new(prefix))
            .with_context(|| {
                format!(
                    "initializing standalone store at {}",
                    store_candidate.display()
                )
            })?
            .1
    } else {
        FsStore::open(&store_candidate).with_context(|| {
            format!(
                "existing bootstrap destination is not a Hot Sheet store: {}",
                store_candidate.display()
            )
        })?;
        hotsheet_cli::ensure_store_repository(&store_candidate)?
    };
    let designated_in = match &owner {
        hotsheet_ticketing::store_git::StoreGitOwner::Designated { toplevel, .. } => {
            Some(toplevel.clone())
        }
        _ => None,
    };
    if let (Some(toplevel), Some(_)) = (&designated_in, remote) {
        bail!(
            "ticket store {} is a designated root of the Git repository {}, which owns its remotes; \
             configure the remote there (`git -C {} remote add origin <url>`) instead of passing --remote",
            store_candidate.display(),
            toplevel.display(),
            shell_quote_path(toplevel)
        );
    }
    hotsheet_cli::register_merge_driver(&store_candidate);
    let store = hotsheet_cli::link_store(&store_candidate, &project)?;

    // A newly initialized store contains its schema and merge attributes but no ticket
    // mutation has occurred yet, so the normal autocommit path has not run. Remote setup
    // immediately pushes HEAD; make that contract true before either the CLI or a client
    // offers the remote step. This also repairs an older bootstrap-created empty repo.
    // A designated root's commit is scoped to the store's own paths.
    let store_handle = FsStore::open(&store)?;
    if store_handle.head_commit().is_none() {
        store_handle
            .autocommit("Initialize Hot Sheet ticket repository")
            .context("creating the initial ticket-store commit")?;
        if store_handle.head_commit().is_none() {
            let Some(steps) = hotsheet_cli::designated_commit_steps(
                &owner,
                "Initialize Hot Sheet ticket repository",
            ) else {
                bail!("ticket repository setup did not create an initial Git commit");
            };
            println!("The enclosing repository has no commit yet. Record the ticket store with:");
            for step in steps {
                println!("  {step}");
            }
        }
    }

    let repository = hotsheet_ticketing::git::command()
        .args([
            "-C",
            project.to_str().unwrap_or("."),
            "config",
            "--get",
            "remote.origin.url",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let checkout = registry.open_git_store(&project, None, repository, &store)?;
    hotsheet_ticketing::worklist::regenerate_checkout(&checkout)?;

    let existing_remote = hotsheet_ticketing::git::command()
        .args([
            "-C",
            store.to_str().unwrap_or("."),
            "remote",
            "get-url",
            "origin",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(url) = remote {
        if url.is_empty() || url.starts_with('-') || url.contains(['\r', '\n']) {
            bail!("enter a valid existing Git remote URL");
        }
        match existing_remote.as_deref() {
            Some(current) if current != url => bail!(
                "origin is already configured as {current}; refusing to replace existing user configuration"
            ),
            Some(_) => {}
            None => {
                let status = hotsheet_ticketing::git::command()
                    .args([
                        "-C",
                        store.to_str().unwrap_or("."),
                        "remote",
                        "add",
                        "origin",
                        url,
                    ])
                    .status()
                    .context("running git remote add origin")?;
                if !status.success() {
                    bail!("git remote add origin exited with {status}");
                }
            }
        }
    }

    let mut setup_reports = Vec::new();
    if tools.is_empty() {
        match hotsheet_cli::run_setup(&store, &project, None, true) {
            Ok(reports) => setup_reports = reports,
            Err(error)
                if error
                    .downcast_ref::<hotsheet_plugins::SetupError>()
                    .is_some_and(|error| {
                        matches!(
                            error,
                            hotsheet_plugins::SetupError::NoneDetected
                                | hotsheet_plugins::SetupError::NoneEnabled
                        )
                    }) =>
            {
                if matches!(
                    error.downcast_ref::<hotsheet_plugins::SetupError>(),
                    Some(hotsheet_plugins::SetupError::NoneEnabled)
                ) {
                    println!(
                        "No detected AI tool is enabled by this project's `enabled_plugins` setting; project/store setup is complete."
                    );
                } else {
                    println!(
                        "No supported AI tools were detected; project/store setup is complete."
                    );
                }
                println!(
                    "Run `hotsheet-cli bootstrap --project {} --store {} --tool <tool>` after installing Claude, Codex, OpenCode, or another registered tool.",
                    shell_quote_path(&project),
                    shell_quote_path(&store)
                );
            }
            Err(error) => return Err(error),
        }
    } else {
        let mut seen = HashSet::new();
        for tool in tools.iter().filter(|tool| seen.insert((*tool).clone())) {
            setup_reports.extend(hotsheet_cli::run_setup(
                &store,
                &project,
                Some(tool),
                false,
            )?);
        }
    }
    for report in &setup_reports {
        println!("Set up {}:", report.tool);
        for path in &report.wrote {
            println!("  wrote {path}");
        }
        // HS2-PN848F: launch limitations and other user actions, as `setup` prints them.
        for notice in &report.notices {
            println!("  Notice: {}", notice.message());
        }
    }

    println!(
        "{} {} Hot Sheet store at {} and linked {} via {}.",
        if created { "Initialized" } else { "Reused" },
        if designated_in.is_some() {
            "designated"
        } else {
            "standalone"
        },
        store.display(),
        project.display(),
        hotsheet_cli::STORE_LINK
    );
    if let Some(toplevel) = &designated_in {
        println!(
            "Ticket-store remote: managed by the enclosing repository {}.",
            toplevel.display()
        );
        print_designated_store_policy();
    } else {
        if remote.is_some() || existing_remote.is_some() {
            println!("Ticket-store remote: origin is configured.");
            println!("To publish or retry, replace <url> with the configured origin URL.");
        } else {
            println!("Ticket-store remote: not configured.");
            println!(
                "To connect and publish, replace <url> with the URL of an existing Git remote."
            );
        }
        println!(
            "  hotsheet-cli -C {} backup-remote <url>",
            shell_quote_path(&store)
        );
    }
    Ok(())
}

pub(crate) fn cmd_init(
    path: &Path,
    prefix: &str,
    standalone: bool,
    at: Option<&Path>,
    remote: Option<&str>,
) -> Result<()> {
    if standalone {
        let project = std::env::current_dir()?;
        let name = project
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| !n.is_empty())
            .context("current project directory has no usable name; pass --at <path>")?;
        let destination = at
            .map(PathBuf::from)
            .unwrap_or_else(|| hotsheet_plugins::hotsheet_home().join("stores").join(name));
        if destination.exists() {
            bail!(
                "standalone store destination already exists: {}; choose a new --at path or link the existing store",
                destination.display()
            );
        }
        hotsheet_cli::init_store(&destination, &StoreMetadata::new(prefix))?;
        hotsheet_cli::register_merge_driver(&destination);
        if let Some(url) = remote {
            let status = hotsheet_ticketing::git::command()
                .current_dir(&destination)
                .args(["remote", "add", "origin", url])
                .status()
                .context("running git remote add origin")?;
            if !status.success() {
                bail!("git remote add origin exited with {status}");
            }
        }
        let linked = hotsheet_cli::link_store(&destination, &project)?;
        println!(
            "Initialized standalone Hot Sheet store at {} and linked {} via {}",
            linked.display(),
            project.display(),
            hotsheet_cli::STORE_LINK
        );
        print_onboarding_report(&destination, &project);
        return Ok(());
    }

    // HS2-V6JEBR: re-running init on a designated root keeps it designated rather than
    // nesting a new repository inside the enclosing one.
    let (_, owner) = hotsheet_cli::init_store(path, &StoreMetadata::new(prefix))?;
    hotsheet_cli::register_merge_driver(path);
    println!("Initialized Hot Sheet store at {}", path.display());
    if let hotsheet_ticketing::store_git::StoreGitOwner::Designated { toplevel, .. } = &owner {
        println!(
            "The store is a designated root of the Git repository {}; Hot Sheet commits only the store's own paths there.",
            toplevel.display()
        );
    }
    print_onboarding_report(path, path);
    Ok(())
}

/// Link the current directory to a standalone store (`hotsheet-cli link <store>`).
pub(crate) fn cmd_link(store: &Path) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let abs = hotsheet_cli::link_store(store, &cwd)?;
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let checkout = registry.open_git_store(&cwd, None, None, &abs)?;
    hotsheet_ticketing::worklist::regenerate_checkout(&checkout)?;
    println!(
        "Linked {} → {} (via {})",
        cwd.display(),
        abs.display(),
        hotsheet_cli::STORE_LINK
    );
    if let hotsheet_ticketing::store_git::StoreGitOwner::Designated { .. } =
        FsStore::git_owner_at(&abs)
    {
        print_designated_store_policy();
    }
    Ok(())
}

/// Render a store's sync health for `sync --status` (HS2-ADHFKZ).
pub(crate) fn render_sync_health(health: &hotsheet_ticketing::SyncHealth) -> String {
    use hotsheet_ticketing::repository_size::format_bytes;
    let mut out = format!("State: {}", health.state.as_str());
    if health.syncing {
        out.push_str(" (a sync is running now)");
    }
    out.push('\n');
    if let Some(upstream) = &health.upstream {
        out.push_str(&format!("Upstream: {upstream}\n"));
    }
    out.push_str(&format!(
        "Unpublished local commits: {}\nIncoming commits not yet integrated: {}\n",
        health.unpublished_commits, health.incoming_commits
    ));
    out.push_str(&format!(
        "Last attempt: {}\nLast success: {}\n",
        health.last_attempt_at.as_deref().unwrap_or("never"),
        health.last_success_at.as_deref().unwrap_or("never")
    ));
    if health.consecutive_failures > 0 {
        out.push_str(&format!(
            "Consecutive failures: {}\n",
            health.consecutive_failures
        ));
    }
    if let Some(reason) = &health.reason {
        out.push_str("Reason:\n");
        for line in reason.lines() {
            out.push_str(&format!("  {line}\n"));
        }
    }
    for object in &health.oversized {
        out.push_str(&format!(
            "Oversized unpublished file: {} ({}, limit {})\n",
            object.path,
            format_bytes(object.bytes),
            format_bytes(object.limit_bytes)
        ));
    }
    if let Some(help) = &health.ai_help {
        out.push_str(&format!(
            "AI asked: {} ({}{}{})\n",
            help.outcome.as_str(),
            help.mode.as_str(),
            help.tool
                .as_deref()
                .map(|tool| format!(", {tool}"))
                .unwrap_or_default(),
            help.ticket
                .as_deref()
                .map(|slug| format!(", ticket {slug}"))
                .unwrap_or_default()
        ));
    }
    out.push_str(&format!(
        "Merge driver: {}{}\n",
        health.merge_driver.as_str(),
        health
            .merge_driver_repaired_at
            .as_deref()
            .map(|at| format!(" (registered by sync at {at})"))
            .unwrap_or_default()
    ));
    if let Some(action) = &health.next_action {
        out.push_str(&format!("Next step: {action}\n"));
    }
    out
}

/// `hotsheet-cli sync --run-repair` (hidden, HS2-SPVT6W): the detached repair session a
/// headless `sync` starts; its output goes to the sync AI log.
fn cmd_sync_run_repair(path: &Path, stall: &str, prompt: &str, project: &Path) -> Result<()> {
    hotsheet_cli::sync_ai::run_repair(
        path,
        stall,
        prompt,
        project,
        &mut crate::dispatch::setup::stream_to_stdout,
    )
    .map_err(|error| anyhow::anyhow!("the sync repair session did not complete: {error}"))
}

fn cmd_sync_attachment_repair(
    path: &Path,
    backup: &Path,
    confirm: Option<&str>,
    lfs_ready: bool,
    json: bool,
) -> Result<()> {
    use hotsheet_ticketing::sync_attachment_repair::{
        apply_attachment_repair, preview_attachment_repair,
    };
    FsStore::open_without_maintenance(path)?;
    let backup = std::env::current_dir()?.join(backup);
    if let Some(confirm) = confirm {
        let result = apply_attachment_repair(path, &backup, confirm, lfs_ready)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&result)?);
        } else {
            println!(
                "Adopted reviewed local history at {}. Keep the mirror backup. Run `hotsheet-cli sync` to publish.",
                result.new_head
            );
        }
        return Ok(());
    }
    let review = preview_attachment_repair(path, &backup)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&review)?);
    } else {
        println!(
            "Local branch {} → {}. Published base {}.",
            review.inventory.range.local_head,
            review.candidate_head,
            review.inventory.range.upstream_head
        );
        println!(
            "Publication: {} {} via {}.",
            review.inventory.range.publication_remote,
            review.inventory.range.publication_ref,
            review.inventory.range.publication_destination
        );
        for blob in &review.converted {
            println!(
                "{} · {} bytes · SHA-256 {}",
                blob.path, blob.size, blob.sha256
            );
        }
        println!("Mirror backup: {}", backup.display());
        println!(
            "Confirm that your remote and collaborators can use Git LFS. Repeat with --confirm-lfs-ready and pass this exact value to --confirm-attachment-repair:"
        );
        println!("{}", review.confirmation);
    }
    Ok(())
}

/// `hotsheet-cli sync --recover-stale-locks` (HS2-T0V269): the sync pass's own stale-lock
/// recovery, run alone, printing every lock it moved and why each other one stayed.
pub(crate) fn cmd_sync_recover_stale_locks(path: &Path) -> Result<()> {
    FsStore::open_without_maintenance(path)?;
    let pass = hotsheet_ticketing::sync::recover_stale_locks(path)?;
    if pass.held.is_empty() {
        println!("No Git lock that sync needs is held in this store.");
        return Ok(());
    }
    for moved in &pass.recovery.moved {
        println!("Moved {} to {}", moved.from, moved.to);
    }
    for line in pass.recovery.kept_lines() {
        println!("{line}");
    }
    if pass.remaining.is_empty() {
        println!("Run `hotsheet-cli sync` to integrate and publish.");
        return Ok(());
    }
    bail!(
        "still held: {}. {}",
        pass.remaining.join(", "),
        hotsheet_ticketing::sync_locks::LOCK_RECOVERY_ACTION
    )
}

/// `sync --restore-saved-writes REF` (HS2-RDPT34).
fn cmd_sync_restore_saved_writes(path: &Path, backup_ref: &str) -> Result<()> {
    FsStore::open_without_maintenance(path)?;
    let restored = hotsheet_ticketing::sync::restore_saved_writes(path, backup_ref)?;
    let count = restored.restored;
    let plural = if count == 1 { "" } else { "s" };
    if count == 0 {
        println!(
            "Nothing to restore: every change saved under {backup_ref} is already on the branch, in the working tree, or superseded by a later commit."
        );
    } else if restored.committed {
        println!(
            "Restored {count} change{plural} saved under {backup_ref} and committed them on the branch."
        );
        println!("Run `hotsheet-cli sync` to publish.");
    } else {
        println!(
            "Restored {count} change{plural} saved under {backup_ref}; they match the branch, so nothing was committed."
        );
    }
    Ok(())
}

fn cmd_sync_merge_repair(path: &Path, json: bool) -> Result<()> {
    FsStore::open_without_maintenance(path)?;
    hotsheet_ticketing::sync::repair_sync(path);
    hotsheet_cli::sync_kick::request_host_sync(&hotsheet_plugins::hotsheet_home(), path);
    let health = hotsheet_ticketing::sync_health::health(path);
    if json {
        println!("{}", serde_json::to_string_pretty(&health)?);
    } else {
        print!("{}", render_sync_health(&health));
    }
    if health.state.is_failure() {
        anyhow::bail!("sync repair stopped; see the recorded sync health outcome");
    }
    Ok(())
}

pub(crate) fn cmd_sync(
    path: &Path,
    status: bool,
    json: bool,
    abort_stalled_rebase: bool,
    adopt: Option<&str>,
) -> Result<()> {
    use hotsheet_ticketing::SyncReport;
    use hotsheet_ticketing::repository_size::{self, SizeLevel};
    if status {
        // Read-only: works even while a history-recovery guard blocks normal opens.
        FsStore::open_without_maintenance(path)?;
        let health = hotsheet_ticketing::sync_health::health(path);
        if json {
            println!("{}", serde_json::to_string_pretty(&health)?);
        } else {
            print!("{}", render_sync_health(&health));
        }
        return Ok(());
    }
    if abort_stalled_rebase {
        FsStore::open_without_maintenance(path)?;
        let aborted = hotsheet_ticketing::sync::abort_stalled_integration(path)?;
        println!(
            "Aborted the stalled {}; the branch is back at {}. Backup of the previous HEAD: {}",
            match aborted.aborted {
                hotsheet_ticketing::sync_health::IntegrationInProgress::Rebase => "rebase",
                hotsheet_ticketing::sync_health::IntegrationInProgress::Merge => "merge",
            },
            aborted.head,
            aborted.backup_ref
        );
        // HS2-JGH11Q: writes made while it was unfinished survive the abort.
        if let Some(saved_ref) = &aborted.saved_writes_ref {
            let count = aborted.saved_writes;
            let plural = if count == 1 { "" } else { "s" };
            if aborted.saved_writes_committed {
                println!(
                    "Kept {count} change{plural} saved while it was unfinished and committed \
                     them on the branch. Backup of those changes: {saved_ref}"
                );
            } else {
                println!(
                    "Kept {count} change{plural} saved while it was unfinished; they are in the \
                     working tree. Backup of those changes: {saved_ref}"
                );
            }
        }
        println!("Run `hotsheet-cli sync` to integrate and publish.");
        return Ok(());
    }
    if let Some(commit) = adopt {
        FsStore::open_without_maintenance(path)?;
        let adopted = hotsheet_ticketing::sync::adopt_resolved_history(path, commit)?;
        println!(
            "Adopted {commit}; the branch is at {}. Backup of the previous HEAD: {}",
            adopted.head, adopted.backup_ref
        );
        println!("Run `hotsheet-cli sync` to publish.");
        return Ok(());
    }
    FsStore::open(path)?; // validate it's a store before touching git
    // The level before the sync, so a sync that carries the store over a GitHub limit says
    // so once (HS2-P1GYWH). One `git count-objects`, no attachment walk.
    let before = repository_size::git_object_size(path)
        .map_or(SizeLevel::Ok, |size| SizeLevel::for_bytes(size.total_bytes));
    let recovered_before = hotsheet_ticketing::sync_health::read_record(path)
        .and_then(|record| record.stale_lock_recovery);
    let report = hotsheet_ticketing::sync_once(path);
    // HS2-T0V269: say which stale Git locks this pass moved aside, whatever it did next.
    if let Some(recovery) = hotsheet_ticketing::sync_health::read_record(path)
        .and_then(|record| record.stale_lock_recovery)
        .filter(|recovery| Some(recovery) != recovered_before.as_ref())
    {
        eprintln!(
            "{}",
            hotsheet_ticketing::sync_stale_locks::moved_line(&recovery.moved)
        );
    }
    // HS2-QR1K8R: the same ask-the-AI workflow as the server's sync loop; a stall asks
    // once, and a publishing cycle closes the ask.
    if report != SyncReport::NoRemote {
        let program = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("hotsheet-cli"));
        match hotsheet_cli::sync_ai::ask_after_cli_sync(
            path,
            &hotsheet_plugins::hotsheet_home(),
            &program,
        ) {
            hotsheet_cli::sync_ai::CliAsk::LeftToServer
                if matches!(report, SyncReport::Conflict | SyncReport::RebaseInProgress) =>
            {
                eprintln!(
                    "A running Hot Sheet server hosts this store; it asks an AI to repair it."
                );
            }
            hotsheet_cli::sync_ai::CliAsk::Ran(hotsheet_ticketing::sync_ai::AskOutcome::Asked(
                record,
            )) => eprintln!(
                "{}",
                hotsheet_ticketing::sync_ai::next_action(&hotsheet_ticketing::sync_ai::AiHelp {
                    outcome: record.outcome,
                    mode: record.mode,
                    tool: record.tool,
                    ticket: record.ticket,
                    asked_at: record.asked_at,
                    finished_at: None,
                    reason: record.reason,
                })
            ),
            _ => {}
        }
    }
    // HS2-PQ7K4T: tell a running host this store's sync changed, so its open clients re-read
    // the store's health now (a refused push may have backed the host's own loop off). Best
    // effort: with no host, nothing changes.
    if report != SyncReport::NoRemote {
        let _ =
            hotsheet_cli::sync_kick::request_host_sync(&hotsheet_plugins::hotsheet_home(), path);
    }
    match report {
        SyncReport::NoRemote => println!("Local-only store — no remote to sync."),
        SyncReport::UpToDate => println!("Already up to date."),
        SyncReport::Synced { pulled, pushed } => {
            let mut parts = Vec::new();
            if pulled {
                parts.push("pulled remote changes");
            }
            if pushed {
                parts.push("pushed local commits");
            }
            println!("Synced — {}.", parts.join(" + "));
            if let Some(line) = repository_size::git_object_size(path).and_then(|after| {
                repository_size::crossing_message("this ticket store", before, after)
            }) {
                eprintln!("warning: {line}. Run `hotsheet checkout repo-size` for details.");
            }
        }
        SyncReport::Offline => {
            let health = hotsheet_ticketing::sync_health::health(path);
            println!(
                "Remote unreachable — kept working locally; the next sync will retry.{}",
                health
                    .reason
                    .map(|reason| format!(" ({reason})"))
                    .unwrap_or_default()
            );
        }
        // HS2-R2BC3N: the remote answered; another machine kept publishing first.
        SyncReport::PushRaced => println!(
            "Another machine published during every push attempt — local commits are saved \
             and the next sync integrates and pushes them."
        ),
        // HS2-WWH6Q3: the recorded reason names a non-ticket file (such as `people.json`).
        SyncReport::Conflict => {
            // Only the conflict's own line: later lines are AI-repair and deferred-write
            // notes the status reports.
            let reason = hotsheet_ticketing::sync_health::health(path)
                .reason
                .and_then(|reason| reason.lines().next().map(str::to_owned))
                .filter(|reason| !reason.starts_with("a ticket body"));
            match reason {
                Some(reason) => bail!(
                    "{reason} — resolve it manually, then commit (the working tree was left \
                     clean; nothing was lost)"
                ),
                None => bail!(
                    "a ticket had a body change on both sides that couldn't auto-merge — \
                     resolve it manually, then commit (the working tree was left clean; \
                     nothing was lost)"
                ),
            }
        }
        // HS2-ADHFKZ: failures that retrying cannot fix exit non-zero with the recorded
        // reason and next step, so a headless caller sees the same state as the app.
        // HS2-6ACT5Y: a Git lock names the lock files and the safe recovery, never a
        // ticket merge conflict.
        SyncReport::Rejected
        | SyncReport::Blocked
        | SyncReport::RebaseInProgress
        | SyncReport::HistoryRecoveryRequired => {
            let health = hotsheet_ticketing::sync_health::health(path);
            bail!(
                "sync did not publish; local tickets are saved but not on the remote\n{}",
                render_sync_health(&health).trim_end()
            )
        }
    }
    Ok(())
}

/// `doctor --create-repair-ticket` (HS2-K4HPAN): file the same work item as the checkout API.
fn cmd_create_repair_ticket(ctx: &Ctx, corrupt_path: &str) -> Result<()> {
    use hotsheet_ticketing::corrupt_repair::{
        NEWER_FORMAT_MESSAGE, RepairTicketOutcome, file_repair_ticket,
    };

    let store = FsStore::open_without_maintenance(std::path::absolute(&ctx.path)?)?;
    let requested = std::path::absolute(corrupt_path)?;
    let path = requested
        .to_str()
        .context("The reported corrupt-ticket path must be valid UTF-8.")?;
    let creator = super::providers::creator(ctx.actor.as_ref(), None)?;
    match file_repair_ticket(&store, path, now_ts(), creator, |_| {})? {
        RepairTicketOutcome::NotCorrupt => {
            bail!("The corrupt ticket is no longer present in this store.")
        }
        RepairTicketOutcome::UpgradeRequired => bail!("{NEWER_FORMAT_MESSAGE}"),
        RepairTicketOutcome::Existing(ticket) => {
            println!("Repair ticket already open: {}", ticket.slug)
        }
        RepairTicketOutcome::Created(ticket) => println!("Filed repair ticket {}", ticket.slug),
    }
    Ok(())
}

/// `doctor --repair-attachment-names` (HS2-Z8X4XP): rename refused attachment names
/// before the ordinary doctor report, which then lists anything still corrupt.
fn cmd_repair_attachment_names(path: &Path) -> Result<()> {
    use hotsheet_ticketing::RepairedPayload;
    let store = FsStore::open(path)?;
    let report = store.repair_unsafe_attachment_names(now_ts())?;
    if report.repaired.is_empty() && report.refused.is_empty() {
        println!("Attachment names: nothing to repair");
    }
    for ticket in &report.repaired {
        println!("Repaired attachment names in {}:", ticket.slug);
        for rename in &ticket.renames {
            let payload = match rename.payload {
                RepairedPayload::MovedFromNested | RepairedPayload::MovedFromLegacy => {
                    "payload moved"
                }
                RepairedPayload::AlreadyInPlace => "payload already in place",
                RepairedPayload::NotFound => "no payload file found",
            };
            println!(
                "  - attachment {}: '{}' -> '{}' ({payload})",
                rename.attachment_id, rename.from, rename.to
            );
        }
    }
    for refused in &report.refused {
        let slug = refused.slug.as_deref().unwrap_or("unknown");
        println!(
            "  ! not repaired {} (slug {slug}): {}",
            refused.path.display(),
            refused.reason
        );
    }
    Ok(())
}

pub(crate) fn cmd_doctor(path: &PathBuf, project: &Path) -> Result<()> {
    let store = FsStore::open(path)?;
    let meta = store.metadata()?;
    // Enumerate resiliently so a single unparseable file is reported as an issue rather
    // than aborting doctor on the first one — doctor is a diagnostic meant to surface
    // every problem, including corruption (HS2-9X9TZD / HS2-PRVPCQ).
    let listing = store.list_tickets_resilient()?;
    let tickets = listing.tickets;

    println!(
        "Store: {} (prefix {}, {} sharding)",
        path.display(),
        meta.ticket_prefix,
        meta.shard
    );
    println!("Tickets: {}", tickets.len());

    let mut issues = 0usize;

    if !listing.corrupt.is_empty() {
        println!("Corrupt: {}", listing.corrupt.len());
        for c in &listing.corrupt {
            let id =
                c.id.map(|i| i.to_string())
                    .unwrap_or_else(|| "unknown".into());
            let slug = c.slug.as_deref().unwrap_or("unknown");
            println!(
                "  ! corrupt ticket {} (id {id}, slug {slug}): {}",
                c.path.display(),
                c.error
            );
            issues += 1;
        }
    }

    let ids: HashSet<Ulid> = tickets.iter().map(|t| t.id).collect();

    let mut slug_counts = std::collections::HashMap::<&str, usize>::new();
    for t in &tickets {
        *slug_counts.entry(t.slug.as_str()).or_default() += 1;
    }
    for (slug, n) in &slug_counts {
        if *n > 1 {
            println!("  ! duplicate slug {slug} ({n} tickets)");
            issues += 1;
        }
    }

    for t in &tickets {
        for b in &t.blocked_by {
            if !ids.contains(b) {
                println!("  ! {} blocked_by unknown id {b}", t.slug);
                issues += 1;
            }
        }
        if let Some(d) = &t.duplicate_of
            && Ulid::from_string(d).is_ok_and(|id| !ids.contains(&id))
        {
            println!("  ! {} duplicate_of unknown id {d}", t.slug);
            issues += 1;
        }
        if t.close_reason == Some(CloseReason::Duplicate) && t.duplicate_of.is_none() {
            println!("  ! {} close_reason=duplicate but no duplicate_of", t.slug);
            issues += 1;
        }
        if !t.created_at.is_valid() {
            println!(
                "  ! {} created_at not valid RFC3339: {}",
                t.slug, t.created_at
            );
            issues += 1;
        }
    }

    // HS2-WNPX98: Git must carry store files byte for byte, or a Windows checkout with
    // `core.autocrlf` rewrites them as CRLF. Check the checkout's first repair even when
    // another worktree registered the shared pin. The merge driver runs this too, silently.
    match hotsheet_ticketing::line_endings::ensure_pinned(path) {
        hotsheet_ticketing::line_endings::LineEndingStatus::Repaired { repaired } => {
            println!(
                "  - pinned the store's line endings in this checkout; restored LF in {repaired} file(s)"
            );
        }
        hotsheet_ticketing::line_endings::LineEndingStatus::Pinned => {}
        hotsheet_ticketing::line_endings::LineEndingStatus::RepairPending => {
            println!("  ! the store's line endings are pinned; local LF repair could not finish");
            issues += 1;
        }
        hotsheet_ticketing::line_endings::LineEndingStatus::Missing => {
            println!(
                "  ! could not pin the store's line endings here — Git's own \
                 `core.autocrlf` decides them"
            );
            issues += 1;
        }
    }

    // The semantic merge driver must be registered, or git would text-merge ticket files
    // and could dump conflict markers over structured data (HS2-18, docs/02 §2.7).
    // HS2-9TV6A2: a missing local registration is repaired rather than only reported.
    if !hotsheet_cli::merge_driver_registered(path) {
        match hotsheet_cli::register_merge_driver(path) {
            hotsheet_ticketing::merge_driver::MergeDriverStatus::Missing => {
                println!(
                    "  ! semantic merge driver not registered and could not be registered \
                     here (no runnable `hotsheet-cli` found) — git may text-merge ticket files"
                );
                issues += 1;
            }
            _ => println!(
                "  - registered the semantic merge driver in this checkout (it was missing)"
            ),
        }
    }

    // Every ticket store is a Git repository or a tracked designated root within one
    // (docs/02 §2.1/§2.2). A store under an unrelated checkout must not borrow its
    // history (HS2-ABV2J3).
    if let Some(diagnostic) = store.git_owner().diagnostic(path) {
        println!("  ! {diagnostic}");
        issues += 1;
    }

    issues += print_repository_size(path, project);
    issues += print_missing_hooks(path, project);

    print_onboarding_report(path, project);
    if issues == 0 {
        println!("No issues found.");
        Ok(())
    } else {
        bail!("{issues} issue(s) found")
    }
}

/// HS2-X0ZSZ8: report each set-up tool whose installed hooks lack an event its plugin now
/// declares (for example Claude's subagent progress hooks), with the headless repair command.
/// Returns the number of issues.
fn print_missing_hooks(store: &Path, project: &Path) -> usize {
    let mut issues = 0;
    for plugin in hotsheet_plugins::all_plugins(&hotsheet_plugins::default_dirs()) {
        let Some(missing) = hotsheet_plugins::setup::missing_hook_events(project, &plugin)
            .filter(|missing| !missing.is_empty())
        else {
            continue;
        };
        println!(
            "  ! {} hooks miss {}; run: hotsheet-cli -C \"{}\" setup {} --project \"{}\"",
            plugin.manifest.product_name,
            missing.join(", "),
            store.display(),
            plugin.id(),
            project.display()
        );
        issues += 1;
    }
    issues
}

/// The repository size section of `doctor` (HS2-P1GYWH): the registered checkout for
/// `project` when there is one (its code repository and every linked store), otherwise this
/// store alone. A repository over GitHub's 10 GB hard limit is an issue (GitHub rejects its
/// pushes); one over the 5 GB soft limit is a warning that does not fail doctor.
fn print_repository_size(store: &Path, project: &Path) -> usize {
    use hotsheet_ticketing::repository_size::{self, SizeLevel};
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let lines: Vec<(SizeLevel, String)> = match registry.describe(&project.display().to_string()) {
        Ok(checkout) => {
            let report = repository_size::report(&checkout);
            println!(
                "Repository size: {} (checkout {}; `checkout repo-size` for details)",
                level_word(report.level),
                checkout.alias
            );
            repository_size::limit_messages(&report)
        }
        Err(_) => match repository_size::git_object_size(store) {
            Some(size) => {
                let level = SizeLevel::for_bytes(size.total_bytes);
                println!(
                    "Repository size: {} ({} of git objects in this store)",
                    level_word(level),
                    repository_size::format_bytes(size.total_bytes)
                );
                repository_size::limit_message("this ticket store", size.total_bytes, level)
                    .map(|line| vec![(level, line)])
                    .unwrap_or_default()
            }
            None => {
                println!("Repository size: not measured (the store is not in a git repository)");
                Vec::new()
            }
        },
    };
    let mut issues = 0;
    for (level, line) in lines {
        if level == SizeLevel::Critical {
            println!("  ! {line}");
            issues += 1;
        } else {
            println!("  warning: {line}");
        }
    }
    issues
}

fn level_word(level: hotsheet_ticketing::repository_size::SizeLevel) -> &'static str {
    match level {
        hotsheet_ticketing::repository_size::SizeLevel::Ok => "ok",
        hotsheet_ticketing::repository_size::SizeLevel::Warning => "WARNING",
        hotsheet_ticketing::repository_size::SizeLevel::Critical => "CRITICAL",
    }
}

/// Rebuild the disposable index from a full store walk (`hotsheet-cli reindex`).
pub(crate) fn cmd_reindex(path: &Path, index: Option<PathBuf>) -> Result<()> {
    let store = FsStore::open(path)?;
    let index_path = match index {
        Some(p) => p,
        None => default_index_path(&store)?,
    };
    // Same store_id derivation the server uses (the store root), so the rebuilt file is
    // the one the server reconciles against. HS2-WBSZKQ: a corrupt file is deleted and
    // rebuilt rather than failing the documented recovery command.
    let (_index, n) = hotsheet_index::Index::reindex(&index_path, &store)?;
    println!("reindexed {n} ticket(s) → {}", index_path.display());
    // Index maintenance also drops files older schema generations left behind, unless a
    // running process (an older build's server) still holds them (HS2-Y0PAEM).
    let report =
        hotsheet_index::prune_stale_index_files(&hotsheet_plugins::hotsheet_home().join("index"))?;
    if let Some(summary) = report.summary() {
        println!("{summary}");
    }
    Ok(())
}

/// Regenerate the checkout-local worklist from all sources registered for this checkout.
pub(crate) fn cmd_worklist(path: &Path, cwd: &Path) -> Result<()> {
    let store = FsStore::open(path)?;
    let checkout_root = local_checkout_root(path, cwd);
    let output = checkout_root.join(hotsheet_ticketing::worklist::CHECKOUT_WORKLIST);
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let registered = registry.list()?.into_iter().find(|checkout| {
        hotsheet_sync::paths::canonicalize(Path::new(&checkout.root))
            .ok()
            .as_ref()
            == hotsheet_sync::paths::canonicalize(&checkout_root)
                .ok()
                .as_ref()
    });
    let n = if let Some(checkout) = registered {
        hotsheet_ticketing::worklist::regenerate_checkout(&checkout)?
    } else {
        hotsheet_ticketing::worklist::regenerate_for_project(&store, &checkout_root, &output)?
    };
    println!("wrote {} ({n} Up Next ticket(s))", output.display());
    Ok(())
}

/// The `merge=hotsheet-ticket` git driver: read git's base/ours/theirs, merge semantically,
/// write the result back to `ours` (git's `%A`). Exit 0 = clean, 1 = a body conflict git
/// should surface. Parse failure falls back to git's text merge so data is never lost.
/// HS2-WWH6Q3: Git's `merge=hotsheet-roster` driver for `people.json`: a keyed three-way
/// merge ([`hotsheet_ticketing::merge_rosters`]) that never conflicts on readable rosters.
/// An unreadable side falls back to Git's text merge, whose conflict names `people.json`.
pub(crate) fn cmd_merge_roster(base: &Path, ours: &Path, theirs: &Path) -> Result<()> {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let (base_txt, ours_txt, theirs_txt) = (read(base), read(ours), read(theirs));
    if let Some(merged) = hotsheet_ticketing::merge_rosters(&base_txt, &ours_txt, &theirs_txt) {
        std::fs::write(ours, merged)?;
        std::process::exit(0);
    }
    let (merged, clean) = git_merge_file(&ours_txt, &base_txt, &theirs_txt)?;
    std::fs::write(ours, merged)?;
    std::process::exit(if clean { 0 } else { 1 });
}

pub(crate) fn cmd_merge_driver(base: &Path, ours: &Path, theirs: &Path) -> Result<()> {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let (base_txt, ours_txt, theirs_txt) = (read(base), read(ours), read(theirs));

    let outcome = match (
        parse_file(&base_txt),
        parse_file(&ours_txt),
        parse_file(&theirs_txt),
    ) {
        (Ok(b), Ok(o), Ok(t)) => hotsheet_ticketing::merge_tickets(&b, &o, &t),
        // HS2-QR1K8R: both sides added the same ticket (Git passes an empty base), for
        // example a ticket rewritten while a replay had its file out of the tree. Neither
        // side is the ancestor (HS2-50ZV9P): nothing was deleted, so notes, attachments and
        // every set union, the newer side's scalars win, and differing bodies conflict.
        (Err(_), Ok(o), Ok(t)) if base_txt.is_empty() && o.id == t.id => {
            hotsheet_ticketing::merge_added_tickets(&o, &t)
        }
        _ => {
            // Unparseable input → git's plain text 3-way merge (never silent data loss).
            let (merged, clean) = git_merge_file(&ours_txt, &base_txt, &theirs_txt)?;
            std::fs::write(ours, merged)?;
            std::process::exit(if clean { 0 } else { 1 });
        }
    };

    let mut ticket = outcome.ticket;
    let clean = match &outcome.body {
        hotsheet_ticketing::BodyMerge::Resolved(_) => true,
        hotsheet_ticketing::BodyMerge::Conflict {
            base: bb,
            ours: oo,
            theirs: tt,
        } => {
            // Only the prose paragraph conflicts; frontmatter + notes stay cleanly merged.
            let (body, clean) = git_merge_file(oo, bb, tt)?;
            ticket.details = body;
            clean
        }
    };
    std::fs::write(ours, to_file_string(&ticket))?;
    std::process::exit(if clean { 0 } else { 1 });
}

pub(crate) fn cmd_purge_trash(
    path: &PathBuf,
    cwd: &Path,
    older_than_days: Option<u32>,
    dry_run: bool,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let older_than_days = older_than_days
        .map(Ok)
        .unwrap_or_else(|| settings_for_cli(path, cwd).trash_cleanup_days())?;
    if dry_run {
        let due = ops::trash_due_for_purge(&store, &now_ts(), i64::from(older_than_days))?;
        println!(
            "Would purge {} Trash ticket(s) deleted {older_than_days}+ days ago",
            due.len()
        );
        for ticket in &due {
            println!("Would purge {} {}", ticket.slug, ticket.title);
        }
        return Ok(());
    }
    let purged = ops::purge_trash(&store, &now_ts(), i64::from(older_than_days))?;
    if purged.is_empty() {
        println!("Trash has no tickets deleted {older_than_days}+ days ago");
    }
    for ticket in &purged {
        println!("Purged {} {}", ticket.slug, ticket.title);
    }
    Ok(())
}

pub(crate) fn cmd_checkout(cmd: CheckoutCmd, store: &Path) -> Result<()> {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    let registry = CheckoutRegistry::new(hotsheet_plugins::hotsheet_home().join("checkouts.json"));
    match cmd {
        CheckoutCmd::Register {
            root,
            alias,
            stores,
            repository,
        } => {
            let repository = repository.or_else(|| {
                hotsheet_ticketing::git::command()
                    .args(["-C", root.to_str()?, "config", "--get", "remote.origin.url"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success())
                    .and_then(|o| String::from_utf8(o.stdout).ok())
                    .map(|v| v.trim().to_owned())
                    .filter(|v| !v.is_empty())
            });
            let entry = match registry.describe(root.to_string_lossy().as_ref()) {
                Ok(_) => registry.open_sources(
                    &root,
                    alias.as_deref(),
                    repository,
                    stores
                        .into_iter()
                        .map(hotsheet_ticketing::checkouts::TicketSource::git)
                        .collect(),
                    None,
                    hotsheet_ticketing::checkouts::OpenSourceMode::Discovered,
                )?,
                Err(hotsheet_ticketing::checkouts::CheckoutError::NotFound(_)) => {
                    registry.register(&root, alias.as_deref(), repository, stores)?
                }
                Err(error) => return Err(error.into()),
            };
            super::setup::retry_pending_consolidation(store, Path::new(&entry.root));
            println!("{}", serde_json::to_string_pretty(&entry)?);
        }
        CheckoutCmd::List => println!("{}", serde_json::to_string_pretty(&registry.list()?)?),
        CheckoutCmd::Resolve { reference } => {
            // HS2-86ES0B: a vanished root a `checkout relocate` moved resolves to the
            // checkout at its current root, as a restored client tab does.
            let checkout = match registry.describe(&reference) {
                Err(hotsheet_ticketing::checkouts::CheckoutError::NotFound(missing)) => {
                    registry.follow_relocation(Path::new(&reference))?.ok_or(
                        hotsheet_ticketing::checkouts::CheckoutError::NotFound(missing),
                    )?
                }
                other => other?,
            };
            println!("{}", serde_json::to_string_pretty(&checkout)?);
        }
        CheckoutCmd::Relocate {
            reference,
            root,
            alias,
        } => println!(
            "{}",
            serde_json::to_string_pretty(&registry.relocate(
                &reference,
                &root,
                alias.as_deref()
            )?)?
        ),
        CheckoutCmd::AddSource {
            reference,
            connection_id,
            provider,
            locator,
            default,
        } => {
            let source = if provider.is_native_store() {
                let source = hotsheet_ticketing::checkouts::TicketSource::git(&locator);
                if source.connection_id != connection_id {
                    bail!("git source id must be {}", source.connection_id);
                }
                source
            } else {
                hotsheet_ticketing::checkouts::TicketSource {
                    connection_id,
                    provider,
                    locator,
                }
            };
            let store_root = FsStore::open(store)
                .map(|opened| opened.root().to_path_buf())
                .unwrap_or_else(|_| store.to_path_buf());
            let checkout = registry.add_registered_source(
                &ProviderConfigRegistry::for_store(&store_root)?,
                &reference,
                source,
                default,
            )?;
            super::setup::retry_pending_consolidation(store, Path::new(&checkout.root));
            println!("{}", serde_json::to_string_pretty(&checkout)?);
        }
        CheckoutCmd::RemoveSource {
            reference,
            connection_id,
            json,
        } => {
            // The same workflow as Project Settings → Ticket sources → Remove (HS2-SM9PM8).
            let store_root = FsStore::open(store)
                .map(|opened| opened.root().to_path_buf())
                .unwrap_or_else(|_| store.to_path_buf());
            let report = hotsheet_ticketing::connection_removal::detach_source(
                &ProviderConfigRegistry::for_store(&store_root)?,
                &registry,
                &reference,
                &connection_id,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                if report.unlinked {
                    println!(
                        "Removed ticket source '{connection_id}' from checkout {}.",
                        report.checkout_id
                    );
                }
                if report.removed_connection {
                    println!(
                        "No other project uses '{connection_id}'; its connection was deleted (the account stays signed in)."
                    );
                } else if !report.still_used_by.is_empty() {
                    println!("Still used by: {}.", report.still_used_by.join(", "));
                }
            }
        }
        CheckoutCmd::Remove {
            reference,
            dry_run,
            json,
        } => super::checkout_remove::cmd_checkout_remove(
            &registry, store, &reference, dry_run, json,
        )?,
        CheckoutCmd::Prune { dry_run, json } => {
            super::checkout_remove::cmd_checkout_prune(&registry, store, dry_run, json)?
        }
        CheckoutCmd::RenameSource {
            reference,
            connection_id,
            new_connection_id,
        } => println!(
            "{}",
            serde_json::to_string_pretty(&registry.rename_source(
                &reference,
                &connection_id,
                &new_connection_id,
            )?)?
        ),
        CheckoutCmd::Views { reference } => {
            let settings = registry.resolve(&reference)?.settings();
            println!(
                "{}",
                serde_json::to_string_pretty(&saved_views::from_settings(&settings)?)?
            );
        }
        CheckoutCmd::SetView {
            reference,
            id,
            name,
            query,
        } => {
            let checkout = registry.resolve(&reference)?;
            let settings = checkout.settings();
            let mut views = saved_views::from_settings(&settings)?;
            let existing = views.iter().position(|v| v.id.eq_ignore_ascii_case(&id));
            let view = saved_views::SavedView {
                id: existing.map_or_else(|| id.trim().to_owned(), |i| views[i].id.clone()),
                name: name
                    .map(|n| n.trim().to_owned())
                    .or_else(|| existing.map(|i| views[i].name.clone()))
                    .unwrap_or_else(|| id.trim().to_owned()),
                query: query.trim().to_owned(),
            };
            if existing.is_some_and(|i| views[i] == view) {
                println!("Saved view {} is unchanged in {}", view.id, checkout.id);
                return Ok(());
            }
            match existing {
                Some(i) => views[i] = view.clone(),
                None => views.push(view.clone()),
            }
            saved_views::validate(&views)?;
            saved_views::replace(&settings, &views)?;
            println!("Saved view {} in {}", view.id, checkout.id);
        }
        CheckoutCmd::RemoveView { reference, id } => {
            let checkout = registry.resolve(&reference)?;
            let settings = checkout.settings();
            let mut views = saved_views::from_settings(&settings)?;
            let before = views.len();
            views.retain(|v| !v.id.eq_ignore_ascii_case(&id));
            if views.len() == before {
                println!("No saved view {id} in {}", checkout.id);
            } else {
                saved_views::replace(&settings, &views)?;
                println!("Removed saved view {id} from {}", checkout.id);
            }
        }
        CheckoutCmd::SourceColor {
            reference,
            connection_id,
        } => print_checkout_source_color(&registry.describe(&reference)?, &connection_id)?,
        CheckoutCmd::SetSourceColor {
            reference,
            connection_id,
            color,
        } => print_checkout_source_color(
            &registry.set_source_color(&reference, &connection_id, &color)?,
            &connection_id,
        )?,
        CheckoutCmd::ReviewSource {
            reference,
            connection_id,
            store,
            yes,
        } => review_checkout_source(&registry, &reference, &connection_id, store, yes)?,
        CheckoutCmd::SetDefault {
            reference,
            connection_id,
            clear,
        } => {
            let selected = if clear {
                None
            } else {
                connection_id.as_deref()
            };
            let store_root = FsStore::open(store)
                .map(|opened| opened.root().to_path_buf())
                .unwrap_or_else(|_| store.to_path_buf());
            let checkout = registry.set_registered_default_source(
                &ProviderConfigRegistry::for_store(&store_root)?,
                &reference,
                selected,
            )?;
            super::setup::retry_pending_consolidation(store, Path::new(&checkout.root));
            println!("{}", serde_json::to_string_pretty(&checkout)?);
        }
        CheckoutCmd::RepoSize { reference, json } => {
            let report =
                hotsheet_ticketing::repository_size::report(&registry.describe(&reference)?);
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!(
                    "{}",
                    hotsheet_ticketing::repository_size::render_text(&report)
                );
            }
        }
        CheckoutCmd::RepositoryInit {
            reference,
            remote,
            json,
        } => super::checkout_repository::cmd_checkout_repository_init(
            &registry,
            &reference,
            remote.as_deref(),
            json,
        )?,
        CheckoutCmd::Compact {
            reference,
            connection_id,
            min_age_days,
            oversized_bytes,
            json,
            execute,
            recover,
            backup,
            confirm,
        } => {
            let checkout = registry.describe(&reference)?;
            let source = checkout
                .source(&connection_id)
                .filter(|source| source.is_native_store())
                .ok_or_else(|| {
                    anyhow::anyhow!("{connection_id} is not a linked Git ticket source")
                })?;
            let root = PathBuf::from(&source.locator);
            if hotsheet_sync::paths::canonicalize(&root)?
                == hotsheet_sync::paths::canonicalize(Path::new(&checkout.root))?
            {
                bail!("cannot rewrite a ticket store that is also the code repository");
            }
            if recover {
                hotsheet_ticketing::repository_compaction::recover_store(&root)?;
                println!(
                    "The store is clean and matches origin; compaction recovery guard cleared. Keep the mirror backup until every collaborator confirms recovery."
                );
                return Ok(());
            }
            let store = FsStore::open_without_maintenance(&root)?;
            let now = time::OffsetDateTime::now_utc();
            let plan = hotsheet_ticketing::repository_compaction::plan_store(
                &store,
                now,
                min_age_days,
                oversized_bytes,
            )?;
            if execute {
                let backup =
                    backup.ok_or_else(|| anyhow::anyhow!("--execute requires --backup"))?;
                let confirm =
                    confirm.ok_or_else(|| anyhow::anyhow!("--execute requires --confirm"))?;
                let result = hotsheet_ticketing::repository_compaction::execute_store(
                    &store, now, &plan, &backup, &confirm,
                )?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&result)?);
                } else {
                    println!(
                        "Rewrote {} attachment payloads on {}.",
                        result.candidates_removed, connection_id
                    );
                    println!("Backup: {}", result.backup);
                    println!(
                        "Git objects: {} before, {} after.",
                        result.git_bytes_before, result.git_bytes_after
                    );
                    for line in &result.recovery {
                        println!("- {line}");
                    }
                }
            } else if json {
                println!("{}", serde_json::to_string_pretty(&plan)?);
            } else {
                println!("Source: {connection_id} ({})", source.locator);
                println!("Branch/head: {} {}", plan.branch, plan.head);
                println!(
                    "Candidates: {} ({} selected payload-history bytes)",
                    plan.candidates.len(),
                    plan.reclaimable_payload_bytes
                );
                for item in &plan.candidates {
                    if item.reason
                        == hotsheet_ticketing::repository_compaction::CandidateReason::Orphaned
                    {
                        println!(
                            "- Deleted history: {:?} ({} bytes across {} blobs; removed in {})",
                            item.path,
                            item.bytes,
                            item.historical_blobs.len(),
                            item.removed_in_commit.as_deref().unwrap_or("unknown")
                        );
                    } else {
                        println!(
                            "- {}: {:?} ({} bytes, {:?})",
                            item.ticket_slug, item.path, item.bytes, item.reason
                        );
                    }
                }
                println!(
                    "History rewrite changes commit IDs for collaborators. The original checkout remains stale after execution; every collaborator must re-clone or reset it after preserving local work."
                );
                println!(
                    "Use Git LFS for future large image and media attachments: install git-lfs, run `git lfs install`, and configure `git lfs track` in a dedicated ticket repository before adding new files."
                );
                println!(
                    "To execute after reviewing this plan, rerun with --execute --backup <new-path> --confirm 'rewrite {} {}'",
                    plan.branch, plan.fingerprint
                );
            }
        }
    }
    Ok(())
}

/// The headless twin of Ticket sources' "review its location" recovery: the same registry
/// workflows the server relink route calls, gated on an explicit --yes.
fn review_checkout_source(
    registry: &hotsheet_ticketing::checkouts::CheckoutRegistry,
    reference: &str,
    connection_id: &str,
    store: Option<PathBuf>,
    yes: bool,
) -> Result<()> {
    let checkout = registry.describe(reference)?;
    let Some(source) = checkout
        .source(connection_id)
        .filter(|s| s.is_native_store())
    else {
        bail!(
            "checkout {} has no linked Git source '{connection_id}'",
            checkout.id
        );
    };
    let recorded = checkout.store_instance_ids.get(connection_id).cloned();
    let destination = store.unwrap_or_else(|| PathBuf::from(&source.locator));
    // HS2-CTV942: the reviewed location in the registry's one spelling, so `RUNNER~1` or
    // a relative argument is shown and recorded as the long canonical path.
    let destination = hotsheet_sync::paths::canonicalize(&destination).unwrap_or(destination);
    let moved = hotsheet_sync::paths::canonicalize(&destination).ok()
        != hotsheet_sync::paths::canonicalize(Path::new(&source.locator)).ok();
    if recorded.is_some() && !moved {
        println!(
            "Source '{connection_id}' of checkout {} already has a recorded store identity; nothing to do.",
            checkout.id
        );
        return Ok(());
    }
    let destination_identity = FsStore::open_without_maintenance(&destination)
        .with_context(|| format!("{} is not a Hot Sheet ticket store", destination.display()))?
        .metadata()?
        .instance_id;
    println!("Checkout:          {} ({})", checkout.id, checkout.root);
    println!("Source:            {connection_id}");
    println!("Linked location:   {}", source.locator);
    println!("Reviewed location: {}", destination.display());
    println!(
        "Recorded identity: {}",
        recorded
            .as_deref()
            .unwrap_or("none (linked before identities were recorded)")
    );
    println!(
        "Store identity:    {}",
        destination_identity
            .as_deref()
            .unwrap_or("none yet (assigned on confirmation)")
    );
    if !yes {
        println!(
            "\nConfirm this is the project's ticket store, then rerun with --yes to record its identity."
        );
        return Ok(());
    }
    let updated = if recorded.is_some() {
        registry.relink_git_source(reference, connection_id, &destination)?
    } else {
        registry.recover_unverified_git_source(reference, connection_id, &destination)?
    };
    println!("{}", serde_json::to_string_pretty(&updated)?);
    Ok(())
}

pub(crate) fn cmd_import(path: &Path, file: &Path, prefix: &str) -> Result<()> {
    let summary = run_import(path, file, prefix)?;
    println!(
        "Imported {} ticket(s) ({} attachment file(s)), skipped {} already present.",
        summary.written, summary.attachments, summary.skipped
    );
    Ok(())
}

#[derive(Subcommand)]
pub(crate) enum CheckoutCmd {
    /// Register or update a checkout. Repeating --store records all ticket stores it uses.
    Register {
        root: PathBuf,
        #[arg(long)]
        alias: Option<String>,
        #[arg(long = "store")]
        stores: Vec<PathBuf>,
        #[arg(long)]
        repository: Option<String>,
    },
    /// List registered checkouts as JSON.
    List,
    /// Resolve an id, id prefix, alias, or path and print its JSON record. A vanished path that
    /// `checkout relocate` moved resolves to the checkout at its current root (HS2-86ES0B).
    Resolve { reference: String },
    /// Move a registered checkout while preserving its durable project id. The former root is
    /// remembered, so clients that reopen it follow the checkout to its new root (HS2-86ES0B).
    Relocate {
        reference: String,
        root: PathBuf,
        #[arg(long)]
        alias: Option<String>,
    },
    /// Associate a provider-neutral ticket source with a checkout.
    AddSource {
        reference: String,
        connection_id: String,
        provider: String,
        locator: String,
        #[arg(long)]
        default: bool,
    },
    /// Remove a ticket source from this project; removing the default clears it. Sources
    /// belong to projects: a connection no other checkout links is deleted from the -C
    /// store's providers.json too (its account stays signed in).
    RemoveSource {
        reference: String,
        connection_id: String,
        /// Print the removal report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove a checkout from this machine's registry; a no-op when it is not registered.
    ///
    /// Drops the entry and its source aliases (HS2-X4RZ73), and deletes an external
    /// connection from the -C store's providers.json only when no other checkout links it.
    /// The checkout directory, ticket stores, and account credentials are never touched. A
    /// running server refuses while a window has the project open.
    Remove {
        /// An exact checkout id, a root path (also after the directory was deleted), or an
        /// alias that names one checkout; never an id prefix.
        reference: String,
        /// Report what would be removed and kept without changing anything.
        #[arg(long)]
        dry_run: bool,
        /// Print the removal report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Unregister abandoned temporary checkouts (HS2-HM0Y6X): ones under the OS
    /// temporary directory whose folder is gone or holds only Hot Sheet's generated
    /// worklist, and whose sources are all Git. The server runs the same prune at start.
    /// Only that generated worklist is ever deleted.
    Prune {
        /// Report what would be removed without changing anything.
        #[arg(long)]
        dry_run: bool,
        /// Print the prune report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Rename a non-Git source while retaining its old id as a durable alias.
    RenameSource {
        reference: String,
        connection_id: String,
        new_connection_id: String,
    },
    /// List a checkout's saved views as JSON (HS2-JHHXJM).
    Views { reference: String },
    /// Create or update one saved view by id; repeating the same values changes nothing.
    SetView {
        reference: String,
        /// Letters, numbers, or hyphens; matched ignoring case.
        id: String,
        /// Display name, unique ignoring case. Defaults to the existing name or the id.
        #[arg(long)]
        name: Option<String>,
        /// The search query, in the search bar's language (`docs/32-notifier-plugins.md` §32.5).
        #[arg(long)]
        query: String,
    },
    /// Remove one saved view by id; removing a missing view is a no-op.
    RemoveView { reference: String, id: String },
    /// Inspect a linked source's project-local color as JSON.
    SourceColor {
        reference: String,
        connection_id: String,
    },
    /// Set a linked source's project-local color; use Gray (#6b7280) to restore the default.
    SetSourceColor {
        reference: String,
        connection_id: String,
        color: String,
    },
    /// Review a linked Git store that has no recorded identity, or relink a moved one, and
    /// record its identity only with --yes. Without --yes this only prints the review; a
    /// repeated --yes is a no-op once the identity is recorded (HS2-47AFBK).
    ReviewSource {
        reference: String,
        connection_id: String,
        /// The store's current location when it moved; defaults to the linked location.
        #[arg(long)]
        store: Option<PathBuf>,
        /// Confirm the reviewed store and record its identity.
        #[arg(long)]
        yes: bool,
    },
    /// Select the source used by unqualified creates, or clear it with --clear.
    SetDefault {
        reference: String,
        #[arg(required_unless_present = "clear")]
        connection_id: Option<String>,
        #[arg(long, conflicts_with = "connection_id")]
        clear: bool,
    },
    /// Report git object size (what a push to GitHub carries) for the code repository and
    /// each linked ticket store, plus each store's attachment payload. Entries at or over
    /// GitHub's 5 GB soft limit are flagged WARNING, and over its 10 GB hard limit CRITICAL.
    RepoSize {
        /// Checkout id, id prefix, alias, or path (default: the current directory).
        #[arg(default_value = ".")]
        reference: String,
        /// Print the report as JSON (the same shape as the server endpoint).
        #[arg(long)]
        json: bool,
    },
    /// Initialize a registered checkout that is not yet a Git repository, and optionally add
    /// its `origin`: the same workflow as Repository Status's Initialize and Add origin
    /// steps (HS2-BHF2K5). `git init` runs only at the checkout root and never stages,
    /// commits, or pushes. Repeating it changes nothing; the same `--remote` again is a
    /// no-op and a different existing `origin` is refused. A running server performs the
    /// steps and starts repository monitoring.
    RepositoryInit {
        /// Checkout id, id prefix, alias, or path (default: the current directory).
        #[arg(default_value = ".")]
        reference: String,
        /// Add this Git remote URL as `origin`; never replaces a different existing origin.
        #[arg(long, value_name = "URL")]
        remote: Option<String>,
        /// Print the result as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Preview duplicate and oversized old attachments in a dedicated Git ticket store.
    /// Execution makes a mirror backup, rewrites a disposable clone, and force-pushes the
    /// reviewed branch only after an exact confirmation and remote-head lease.
    Compact {
        /// Qualified linked Git ticket source to compact.
        connection_id: String,
        #[arg(default_value = ".")]
        reference: String,
        #[arg(long, default_value_t = 90)]
        min_age_days: u64,
        #[arg(long, default_value_t = 10_000_000)]
        oversized_bytes: u64,
        #[arg(long)]
        json: bool,
        #[arg(long)]
        execute: bool,
        /// Verify the checkout now matches origin, then clear its compaction write guard.
        #[arg(long, conflicts_with = "execute")]
        recover: bool,
        /// New path for a complete bare mirror backup.
        #[arg(long)]
        backup: Option<PathBuf>,
        /// Exact string printed by the preview (`rewrite <branch> <fingerprint>`).
        #[arg(long)]
        confirm: Option<String>,
    },
}

pub(crate) fn shell_quote_path(path: &Path) -> String {
    let value = path.to_string_lossy();
    format!("'{}'", value.replace('\'', "'\\''"))
}

// HS2-X76TFB: the repository owner publishes the entire branch; setup and repair only register
// the store's local semantic merge drivers. Keep the guidance consistent across entry points.
const DESIGNATED_PUBLICATION_GUIDANCE: &str = "Review the enclosing repository's entire outgoing history and publish through its normal branch workflow. Use a standalone ticket repository for independent backup.";
const DESIGNATED_MERGE_GUIDANCE: &str = "Store init, link and repair register repository-local merge.hotsheet-ticket.driver and merge.hotsheet-roster.driver keys. Linked worktrees share these settings, and an existing valid driver command is preserved.";

fn print_designated_store_policy() {
    println!("{DESIGNATED_PUBLICATION_GUIDANCE}");
    println!("{DESIGNATED_MERGE_GUIDANCE}");
}

/// Read-only first-run guidance. Detection never writes tool configuration and never
/// opens/migrates HS1's database; the printed commands are explicit trust gates.
pub(crate) fn print_onboarding_report(store: &Path, project: &Path) {
    let detected: Vec<_> = hotsheet_plugins::all_plugins(&hotsheet_plugins::default_dirs())
        .into_iter()
        .filter(|plugin| {
            plugin
                .manifest
                .detection
                .binaries
                .iter()
                .any(|binary| binary_on_path(binary))
        })
        .map(|plugin| {
            (
                plugin.manifest.product_name.clone(),
                plugin.id().to_string(),
            )
        })
        .collect();
    print!("{}", render_onboarding_report(store, project, &detected));
}

pub(crate) fn render_onboarding_report(
    store: &Path,
    project: &Path,
    detected: &[(String, String)],
) -> String {
    use std::fmt::Write as _;
    let mut out = String::from("\nOnboarding (read-only):\n");
    if let hotsheet_ticketing::store_git::StoreGitOwner::Designated { .. } =
        FsStore::git_owner_at(store)
    {
        writeln!(out, "  {DESIGNATED_PUBLICATION_GUIDANCE}").unwrap();
        writeln!(out, "  {DESIGNATED_MERGE_GUIDANCE}").unwrap();
    }
    if detected.is_empty() {
        writeln!(out, "  AI tools: none detected on PATH; no setup was run").unwrap();
    } else {
        writeln!(
            out,
            "  AI tools detected (setup is explicit and idempotent):"
        )
        .unwrap();
        for (product, id) in detected {
            writeln!(
                out,
                "    - {}: hotsheet-cli -C \"{}\" setup {} --project \"{}\"",
                product,
                store.display(),
                id,
                project.display()
            )
            .unwrap();
        }
        writeln!(out, "  No tool configuration was changed.").unwrap();
    }

    let hs1 = project.join(".hotsheet/db/PG_VERSION");
    if hs1.is_file() {
        writeln!(
            out,
            "  ! Hot Sheet 1 PGlite data detected at {}",
            hs1.display()
        )
        .unwrap();
        writeln!(out, "    Close the Hot Sheet 1 project before migrating.").unwrap();
        writeln!(
            out,
            "    Review and run explicitly: hotsheet-migrate \"{}\" -C \"{}\"",
            project.join(".hotsheet").display(),
            store.display()
        )
        .unwrap();
        writeln!(
            out,
            "    Migration was not started; the HS1 source remains untouched."
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "  Hot Sheet 1 data: not detected (looked for .hotsheet/db/PG_VERSION)"
        )
        .unwrap();
    }
    out
}

/// A plain text 3-way merge via `git merge-file` (returns the merged text — with conflict
/// markers when it can't resolve — and whether it was clean).
pub(crate) fn git_merge_file(ours: &str, base: &str, theirs: &str) -> Result<(String, bool)> {
    let dir = tempfile::tempdir()?;
    let write = |name: &str, s: &str| -> Result<PathBuf> {
        let p = dir.path().join(name);
        std::fs::write(&p, s)?;
        Ok(p)
    };
    let (op, bp, tp) = (
        write("ours", ours)?,
        write("base", base)?,
        write("theirs", theirs)?,
    );
    let out = hotsheet_ticketing::git::command()
        .args([
            "merge-file",
            "-p",
            "-L",
            "ours",
            "-L",
            "base",
            "-L",
            "theirs",
        ])
        .args([&op, &bp, &tp])
        .output()
        .context("running `git merge-file`")?;
    Ok((
        String::from_utf8_lossy(&out.stdout).into_owned(),
        out.status.success(),
    ))
}

pub(crate) fn print_checkout_source_color(
    checkout: &hotsheet_ticketing::checkouts::Checkout,
    connection_id: &str,
) -> Result<()> {
    if checkout.source(connection_id).is_none() {
        bail!(
            "ticket source '{connection_id}' is not linked to checkout {}",
            checkout.id
        );
    }
    let color = hotsheet_ticketing::checkouts::effective_source_color(
        checkout
            .source_colors
            .get(connection_id)
            .map(String::as_str),
    );
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "checkout_id": checkout.id,
            "connection_id": connection_id,
            "color": color,
        }))?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn onboarding_is_read_only_and_distinguishes_hs1_by_its_database_marker() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        let store = dir.path().join("store");
        std::fs::create_dir_all(project.join(".hotsheet/db")).unwrap();
        std::fs::write(project.join(".hotsheet/db/PG_VERSION"), "17").unwrap();
        let report =
            render_onboarding_report(&store, &project, &[("Claude Code".into(), "claude".into())]);

        assert!(report.contains("AI tools detected"));
        assert!(report.contains("setup claude --project"));
        assert!(report.contains("Hot Sheet 1 PGlite data detected"));
        assert!(report.contains("Close the Hot Sheet 1 project before migrating"));
        assert!(report.contains("hotsheet-migrate"));
        assert!(report.contains("Migration was not started"));
        assert_eq!(
            std::fs::read_to_string(project.join(".hotsheet/db/PG_VERSION")).unwrap(),
            "17"
        );
    }
}
