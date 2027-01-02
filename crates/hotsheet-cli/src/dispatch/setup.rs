//! AI tool setup, settings, plugins, permission hooks, launch, and driven turns.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};

use hotsheet_model::Ulid;
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::{FsStore, SortKey, StoreMetadata, TicketQuery, ops};

use crate::{
    Cmd, GuidanceCmd, ai_settings_target, binary_on_path, confirm, default_launch_order,
    discovered_ai_tools, effective_ai_defaults, now_ts, report_default_launch, settings_for_cli,
    stored_ai_defaults, urlencoding_component,
};

use super::{Ctx, misrouted};

#[path = "guidance_commit.rs"]
mod guidance_commit;
#[path = "guidance_commit_safety.rs"]
mod guidance_commit_safety;
#[path = "plugin_signing.rs"]
mod plugin_signing;
#[path = "project_plugins.rs"]
mod project_plugins;

#[path = "ai_tool_compatibility.rs"]
mod compatibility;
#[path = "setup_diagnose.rs"]
mod diagnose;

fn queue_consolidation(store: &Path, project: &Path, announce: bool) -> Result<()> {
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let project =
        hotsheet_sync::paths::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let checkout = registry.list()?.into_iter().find(|checkout| {
        hotsheet_sync::paths::canonicalize(Path::new(&checkout.root))
            .unwrap_or_else(|_| PathBuf::from(&checkout.root))
            == project
    });
    let selected = checkout.as_ref().and_then(|checkout| {
        checkout
            .default_source
            .as_deref()
            .and_then(|id| checkout.source(id))
            .or_else(|| (checkout.sources.len() == 1).then(|| &checkout.sources[0]))
    });
    let outcome = if let (Some(checkout), Some(source)) = (&checkout, selected) {
        if source.is_native_store() {
            let source_store = checkout.verified_git_source(&source.connection_id)?;
            Some(hotsheet_plugins::rulesync_consolidation::ensure_ticket(
                &source_store,
                &project,
            )?)
        } else if store != Path::new(".") {
            let provider = super::providers::configured_provider(store, &source.connection_id)?;
            Some(
                hotsheet_plugins::rulesync_consolidation::ensure_provider_ticket(
                    provider.as_ref(),
                    &project,
                )?,
            )
        } else {
            None
        }
    } else if store != Path::new(".") {
        let source_store = FsStore::open(store)?;
        Some(hotsheet_plugins::rulesync_consolidation::ensure_ticket(
            &source_store,
            &project,
        )?)
    } else {
        None
    };
    if let Some(outcome) = outcome {
        hotsheet_plugins::rulesync_consolidation::mark_reviewed(
            &project,
            &hotsheet_plugins::hotsheet_home(),
        )?;
        // A completed review's own regeneration needs no new task (HS2-2QG2DR).
        if let (true, hotsheet_plugins::rulesync_consolidation::ReviewOutcome::Queued(slug)) =
            (announce, outcome)
        {
            println!("Rulesync guidance consolidation: {slug}");
        }
    } else {
        eprintln!(
            "Rulesync guidance changed, but no writable ticket source is available for a consolidation follow-up; link a source before the next guidance update"
        );
    }
    Ok(())
}

pub(super) fn retry_pending_consolidation(store: &Path, project: &Path) {
    let result = (|| -> Result<()> {
        if hotsheet_plugins::setup::guidance_owner_in(project)? == "rulesync"
            && hotsheet_plugins::rulesync_consolidation::needs_review(
                project,
                &hotsheet_plugins::hotsheet_home(),
            )?
        {
            queue_consolidation(store, project, true)?;
        }
        Ok(())
    })();
    if result.is_err() {
        eprintln!(
            "Pending Rulesync guidance review could not be queued; retry with guidance check-rulesync-updates"
        );
    }
}

fn cmd_guidance(store: &Path, project: &Path, cmd: GuidanceCmd) -> Result<()> {
    use hotsheet_plugins::guidance_sources as sources;
    match cmd {
        GuidanceCmd::Recommendations => {
            let report = hotsheet_plugins::guidance_recommendations::scan(project)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        GuidanceCmd::RecommendInterviewPreview => {
            let review = hotsheet_plugins::guidance_interview::review(project)?;
            println!("{}", serde_json::to_string_pretty(&review)?);
        }
        GuidanceCmd::RecommendInterviewOpen {
            fingerprint,
            consent,
        } => {
            let review =
                hotsheet_plugins::guidance_interview::open(project, &fingerprint, consent)?;
            println!("{}", serde_json::to_string_pretty(&review)?);
        }
        GuidanceCmd::RecommendInterviewSubmit {
            fingerprint,
            answer_file,
        } => {
            let mut bytes = Vec::new();
            std::fs::File::open(answer_file)?
                .take(32 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > 32 * 1024 {
                bail!("interview answer exceeds 32 KiB");
            }
            let answer = serde_json::from_slice(&bytes)?;
            let review =
                hotsheet_plugins::guidance_interview::submit(project, &fingerprint, answer)?;
            println!("{}", serde_json::to_string_pretty(&review)?);
        }
        GuidanceCmd::RecommendDecide {
            source,
            kind,
            name,
            fingerprint,
            decision,
        } => {
            let action = if decision == "accept" {
                "accepted"
            } else {
                "dismissed"
            };
            let report = hotsheet_plugins::guidance_recommendations::decide(
                project,
                &source,
                &kind,
                &name,
                &fingerprint,
                action,
            )?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        GuidanceCmd::List { query, owner, tag } => {
            let config = sources::load(project)?;
            let writer = hotsheet_plugins::setup::guidance_owner_in(project)?;
            let query = query.as_deref().unwrap_or("").to_lowercase();
            let items = config.sources.iter().map(|source| serde_json::json!({
                "id": source.id,
                "group_id": source.group_id,
                "repository": source.repository,
                "requested_ref": source.requested_ref,
                "commit": source.commit,
                "rules": source.rules.iter().filter(|rule| {
                    (query.is_empty() || rule.name.to_lowercase().contains(&query) || rule.description.to_lowercase().contains(&query))
                        && owner.as_deref().is_none_or(|wanted| rule.owner.as_deref() == Some(wanted))
                        && tag.as_deref().is_none_or(|wanted| rule.tags.iter().any(|value| value == wanted))
                }).map(|rule| {
                    let chosen = sources::chosen_rule(source, rule);
                    serde_json::json!({
                    "name": rule.name, "version": rule.version, "description": rule.description,
                    "owner": rule.owner, "tags": rule.tags,
                    "selected": source.selected_rules.contains(&rule.name),
                    "installed_version": sources::installed_version(project, &rule.name),
                    "chosen_version": chosen.version, "chosen_sha256": chosen.sha256,
                    "chosen_commit": chosen.commit,
                    "compatible": sources::require_compatible(&chosen).is_ok(),
                    "minimum_hotsheet_version": chosen.minimum_hotsheet_version,
                    "historical_versions": rule.historical_versions.iter().map(|old| serde_json::json!({
                        "version": old.version, "sha256": old.sha256,
                        "commit": old.commit, "minimum_hotsheet_version": old.minimum_hotsheet_version,
                    })).collect::<Vec<_>>(),
                })}).collect::<Vec<_>>(),
                "skills": source.skills.iter().map(|skill| serde_json::json!({
                    "name": skill.name, "selected": source.selected_skills.contains(&skill.name),
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>();
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "owner": writer, "explicit_selection": config.explicit_selection,
                    "default_repository": sources::DEFAULT_REPOSITORY, "sources": items,
                }))?
            );
        }
        GuidanceCmd::CheckUpdates => {
            let updates = hotsheet_plugins::guidance_updates::check_project(project)?;
            println!("{}", serde_json::to_string_pretty(&updates)?);
        }
        GuidanceCmd::Review { source } => {
            let review =
                hotsheet_plugins::guidance_updates::review_project_source(project, &source)?;
            println!("{}", serde_json::to_string_pretty(&review)?);
        }
        GuidanceCmd::CheckRulesyncUpdates => {
            if hotsheet_plugins::setup::guidance_owner_in(project)? == "rulesync"
                && hotsheet_plugins::rulesync_consolidation::needs_review(
                    project,
                    &hotsheet_plugins::hotsheet_home(),
                )?
            {
                queue_consolidation(store, project, false)?;
            }
            let report = hotsheet_plugins::rulesync_updates::check_project(project);
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        GuidanceCmd::Register {
            id,
            repository,
            requested_ref,
            expected_commit,
        } => {
            let config = sources::register_checked(
                project,
                &id,
                &repository,
                &requested_ref,
                expected_commit.as_deref(),
            )?;
            let source = config
                .sources
                .iter()
                .find(|source| source.id == id)
                .unwrap();
            println!(
                "Registered {} at {} ({} rules, {} skills)",
                id,
                source.commit,
                source.rules.len(),
                source.skills.len()
            );
        }
        GuidanceCmd::ReviewBatch { sources_file } => {
            let requests: Vec<sources::BatchSourceRequest> =
                serde_json::from_slice(&std::fs::read(sources_file)?)?;
            let review = sources::review_batch(&requests)?;
            println!("{}", serde_json::to_string_pretty(&review)?);
        }
        GuidanceCmd::RegisterBatch { review_file } => {
            let review: sources::BatchReview =
                serde_json::from_slice(&std::fs::read(review_file)?)?;
            sources::register_batch_checked(project, &review)?;
            println!(
                "Registered {} pinned revision(s) across {} source(s)",
                review.pins.len(),
                review.requests.len()
            );
        }
        GuidanceCmd::Select {
            source,
            rules,
            skills,
        } => {
            sources::select(project, &source, &rules, &skills)?;
            println!(
                "Selected {} rule(s) and {} skill(s) from {source}; run `hotsheet-cli guidance --project <project> apply` to install them",
                rules.len(),
                skills.len()
            );
        }
        GuidanceCmd::Sections { disable, enable } => {
            let config = sources::load(project)?;
            let config = if disable.is_empty() && enable.is_empty() {
                config
            } else {
                if let Some(both) = disable.iter().find(|name| enable.contains(name)) {
                    bail!("cannot both --disable and --enable {both}");
                }
                let disabled = config
                    .disabled_sections
                    .iter()
                    .filter(|name| !enable.contains(name))
                    .chain(disable.iter())
                    .cloned()
                    .collect::<Vec<_>>();
                let saved = sources::set_disabled_sections(project, &disabled)?;
                eprintln!(
                    "Saved bundled guidance sections; run `hotsheet-cli guidance --project <project> apply` to write them"
                );
                saved
            };
            let sections = hotsheet_plugins::setup::bundled_sections()
                .into_iter()
                .map(|(name, version)| {
                    serde_json::json!({
                        "name": name,
                        "version": version,
                        "enabled": !config.disabled_sections.iter().any(|off| off == name),
                    })
                })
                .collect::<Vec<_>>();
            println!("{}", serde_json::to_string_pretty(&sections)?);
        }
        GuidanceCmd::CacheRuleVersion {
            source,
            rule,
            requested_ref,
            expected_commit,
        } => {
            sources::cache_older_rule(project, &source, &rule, &requested_ref, &expected_commit)?;
            println!(
                "Cached {rule} from {expected_commit} without changing {source}'s pin; choose its digest before applying"
            );
        }
        GuidanceCmd::ChooseRuleVersion {
            source,
            rule,
            sha256,
        } => {
            sources::select_rule_version(project, &source, &rule, sha256.as_deref())?;
            println!("Selected {rule} revision from {source}; apply guidance to install it");
        }
        GuidanceCmd::Apply => {
            if hotsheet_plugins::setup::guidance_owner_in(project)? == "rulesync" {
                let before = std::fs::read(project.join("AGENTS.md")).ok();
                sources::apply_rulesync(project)?;
                if std::fs::read(project.join("AGENTS.md")).ok() != before {
                    queue_consolidation(store, project, true)?;
                }
            } else {
                // HS2-762WT3: report each customized section the apply merges or holds.
                let notices = hotsheet_plugins::setup::guidance_apply_notices_in(project)?;
                hotsheet_plugins::setup::apply_selected_guidance_in(project)?;
                for notice in notices {
                    println!("Notice: {}", notice.message());
                }
            }
            println!("Applied selected guidance to {}", project.display());
            print_guidance_review(project);
        }
        GuidanceCmd::Merge {
            section,
            file,
            result_file,
            keep_mine,
            use_new,
            expected_sha256,
        } => {
            use hotsheet_plugins::setup::SectionResolution;
            let resolution = if keep_mine {
                Some(SectionResolution::KeepMine)
            } else if use_new {
                Some(SectionResolution::UseNew)
            } else if let Some(result) = result_file {
                let text = std::fs::read_to_string(&result)
                    .with_context(|| format!("reading {}", result.display()))?;
                Some(SectionResolution::Merged(text))
            } else {
                None
            };
            let review = match resolution {
                Some(resolution) => hotsheet_plugins::setup::resolve_guidance_section_in(
                    project,
                    &file,
                    &section,
                    &resolution,
                    expected_sha256.as_deref(),
                )?,
                None => {
                    hotsheet_plugins::setup::review_guidance_section_in(project, &file, &section)?
                }
            };
            println!("{}", serde_json::to_string_pretty(&review)?);
        }
        GuidanceCmd::Commit { check: _, apply } => {
            guidance_commit::run(project, apply)?;
        }
        GuidanceCmd::Owner {
            owner,
            preview,
            adopt_reviewed,
        } => {
            use hotsheet_plugins::setup;

            if owner != "rulesync" && (preview || adopt_reviewed.is_some()) {
                bail!("--preview and --adopt-reviewed require guidance owner rulesync");
            }
            if preview {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&setup::preview_rulesync_adoption_in(project)?)?
                );
                return Ok(());
            }
            let switched_to_rulesync = if let Some(approval) = adopt_reviewed {
                setup::adopt_reviewed_rulesync_in(project, &approval)?
            } else {
                let before = setup::guidance_owner_in(project)?;
                setup::set_guidance_owner_in(project, &owner)?;
                before != "rulesync" && owner == "rulesync"
            };
            if switched_to_rulesync {
                queue_consolidation(store, project, true)?;
            }
            println!(
                "Instruction guidance owner: {owner}. Existing instruction content was preserved."
            );
        }
    }
    Ok(())
}

fn cmd_permission_discard(project: &str, source_id: &str, confirm: bool) -> Result<()> {
    let home = hotsheet_plugins::hotsheet_home();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = registry
        .resolve(project)
        .context("registered project required for legacy-answer deletion")?;
    let store = checkout
        .verified_git_source(source_id)
        .context("verified linked Git source required")?;
    let source = home.join("permissions").join(format!(
        "{}.json",
        hotsheet_ticketing::git_connection_id(&store)
    ));
    if !source.is_file() {
        bail!("legacy permission vault is missing; reapprove actions in the project scope");
    }
    let legacy_project = store.root().display().to_string();
    let hosts = permission_discard_hosts(&home)?;
    if !hosts.is_empty() {
        let route = format!(
            "checkouts/{}/permissions/legacy",
            urlencoding_component(&checkout.id.to_string())
        );
        let probe = format!(
            "{route}/invalidate?source={}",
            urlencoding_component(source_id)
        );
        let mut hosted = Vec::with_capacity(hosts.len());
        for host in &hosts {
            let response = super::server::server_json_with_body(host, "GET", &probe, None)
                .with_context(|| format!("probing permission host {}", host.store_path))?;
            hosted.push(
                response["hosted"]
                    .as_bool()
                    .context("invalid permission host response")?,
            );
        }
        let index = unique_permission_host(&hosted)?;
        if confirm {
            let body = serde_json::json!({"source": source_id});
            for (candidate, host) in hosts.iter().enumerate() {
                let response = super::server::server_json_with_body(
                    host,
                    "POST",
                    &format!("{route}/invalidate"),
                    Some(&body),
                )
                .with_context(|| format!("invalidating permission host {}", host.store_path))?;
                if response["hosted"].as_bool() != Some(candidate == index) {
                    bail!("permission host inventory changed; no answers were deleted");
                }
            }
            if permission_discard_hosts(&home)? != hosts {
                bail!("permission host inventory changed; no answers were deleted");
            }
        }
        let result = if confirm {
            super::server::server_json_with_body(
                &hosts[index],
                "DELETE",
                &route,
                Some(&serde_json::json!({"source": source_id, "confirm": true})),
            )?
        } else {
            super::server::server_json_with_body(
                &hosts[index],
                "GET",
                &format!("{route}?source={}", urlencoding_component(source_id)),
                None,
            )?
        };
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    if !confirm {
        let count = hotsheet_aitools::count_legacy_permission_rules(&source, &legacy_project)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "project": checkout.alias,
                "checkout": checkout.permission_identity(),
                "source": source_id,
                "count": count,
            }))?
        );
        return Ok(());
    }
    let discarded = hotsheet_aitools::discard_legacy_permission_rules(&source, &legacy_project)?;
    println!("Discarded {discarded} legacy answer(s). Future actions require fresh approval.");
    Ok(())
}

fn unique_permission_host(hosted: &[bool]) -> Result<usize> {
    let mut selected = None;
    for (index, value) in hosted.iter().enumerate() {
        if *value && selected.replace(index).is_some() {
            bail!(
                "conflicting live Hot Sheet hosts serve this Git source; no answers were deleted"
            );
        }
    }
    selected.context("no live Hot Sheet host serves this Git source; no answers were deleted")
}

fn permission_discard_hosts(
    home: &Path,
) -> Result<Vec<hotsheet_cli::external_launch::ServerInstance>> {
    let directory = home.join("instances");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut records = std::fs::read_dir(&directory)
        .context("checking live server instance records")?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    records.sort();
    let mut hosts = Vec::new();
    let mut seen = HashMap::<u32, (String, hotsheet_sync::secret::SecretString)>::new();
    for path in records {
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let record: hotsheet_cli::external_launch::ServerInstance =
            serde_json::from_slice(&std::fs::read(&path)?)
                .with_context(|| format!("reading permission host record {}", path.display()))?;
        let store = Path::new(&record.store_path);
        if hotsheet_cli::external_launch::instance_path(home, store) != path {
            bail!(
                "permission host record has an unexpected store identity: {}",
                path.display()
            );
        }
        let host = hotsheet_cli::external_launch::discover_running_server(store, home)
            .with_context(|| format!("permission host {} is unavailable", record.store_path))?;
        if let Some((url, secret)) = seen.get(&host.pid) {
            if url != &host.url || secret != &host.secret {
                bail!(
                    "conflicting instance records for Hot Sheet host {}",
                    host.pid
                );
            }
        } else {
            seen.insert(host.pid, (host.url.clone(), host.secret.clone()));
            hosts.push(host);
        }
    }
    Ok(hosts)
}

pub(super) fn run(cmd: Cmd, ctx: &Ctx) -> Result<()> {
    let path = &ctx.path;
    let cwd = &ctx.cwd;
    match cmd {
        Cmd::Setup {
            tool,
            detect,
            refresh,
            on_open,
            diagnose: diagnostic,
            diagnose_tool,
            guidance_owner,
            project,
            json,
        } => {
            if diagnostic {
                diagnose::run(
                    path,
                    project.as_deref().unwrap_or(path),
                    diagnose_tool.as_deref(),
                    json,
                )
            } else {
                cmd_setup(
                    path,
                    tool,
                    detect,
                    if on_open {
                        Refresh::OnOpen
                    } else if refresh {
                        Refresh::Explicit
                    } else {
                        Refresh::No
                    },
                    project,
                    json,
                    guidance_owner,
                )
            }
        }
        Cmd::Plugin { cmd } => cmd_plugin(cmd),
        Cmd::AiTools {
            json,
            compatibility: true,
            ..
        } => compatibility::report(json),
        Cmd::AiTools {
            catalog_diagnostics: true,
            ..
        } => {
            let report = hotsheet_aitools::catalog_diagnostics::catalog_probe_diagnostics(
                &hotsheet_plugins::default_dirs(),
            );
            println!("{}", serde_json::to_string(&report)?);
            Ok(())
        }
        Cmd::AiTools { json, .. } => cmd_ai_tools(json),
        Cmd::AiSettings { cmd } => cmd_ai_settings(path, cwd, cmd),
        Cmd::Settings { cmd } => cmd_settings(path, cwd, cmd),
        Cmd::HostDisks { cmd } => cmd_host_disks(path, cwd, cmd),
        Cmd::TerminalRelay { cmd } => super::terminal_relay::run(cmd),
        Cmd::TerminalBrokers { cmd } => super::terminal_brokers::run(cmd),
        Cmd::Screensaver { cmd } => super::screensaver::run(cmd),
        Cmd::PermissionHook { agent } => cmd_permission_hook(agent.as_deref()),
        Cmd::ClaudeStatusLine { command } => super::claude_status_line::run(&command),
        Cmd::Guidance { project, cmd } => cmd_guidance(path, &project, cmd),
        Cmd::PermissionDiscard {
            project,
            source,
            confirm,
        } => cmd_permission_discard(&project, &source, confirm),
        Cmd::HookDiagnose { json } => cmd_hook_diagnose(json),
        Cmd::Launch {
            tool,
            project,
            ticket_store,
            create_ticket_store,
            args,
        } => cmd_launch(
            path,
            cwd,
            tool.as_deref(),
            project,
            ticket_store,
            create_ticket_store,
            args,
        ),
        Cmd::Trigger(args) => cmd_trigger(path, args),
        Cmd::Work(args) => cmd_work(path, args),
        _ => misrouted("setup"),
    }
}

/// HS2-XYX602: prepare the first tool in the saved order that `prepare` accepts for a
/// `trigger` or `work` without a tool argument, and print which one started. The saved order
/// is the project's (the `--project` checkout, else the current directory), else the machine's.
fn default_trigger(
    store_path: &Path,
    project: Option<&Path>,
    mut prepare: impl FnMut(
        &hotsheet_plugins::launch_order::LaunchProvider,
        Option<PathBuf>,
    ) -> Result<hotsheet_aitools::SafeTrigger>,
) -> Result<(String, hotsheet_aitools::SafeTrigger)> {
    let cwd = match project {
        Some(project) => project.to_path_buf(),
        None => std::env::current_dir()?,
    };
    let settings = settings_for_cli(store_path, &cwd);
    let (order, installed) = default_launch_order(store_path, &settings, |_| true)?;
    let started = hotsheet_cli::default_tool::start_first(order, |provider| {
        prepare(provider, project.map(Path::to_path_buf))
    })?;
    report_default_launch(&started.outcome, &started.provider.tool, &installed);
    Ok((started.provider.tool, started.prepared))
}

pub(crate) fn cmd_trigger(store_path: &Path, args: TriggerArgs) -> Result<()> {
    let TriggerArgs {
        tool,
        prompt,
        project,
        resume,
        mcp_config,
        permission_mode,
        envs,
        worker,
        shared_daemon,
    } = args;
    use hotsheet_aitools::{ConnectionRegistry, DoneReason, prepare_trigger};
    hotsheet_ai_drive::install();

    let (tool, safe) = match tool {
        Some(tool) => {
            let safe = prepare_trigger(
                store_path,
                &tool,
                project,
                mcp_config,
                permission_mode,
                envs,
                shared_daemon,
            )?;
            (tool, safe)
        }
        // HS2-XYX602: the saved order, each tool with its own saved permission mode unless
        // `--permission-mode` names one.
        None => default_trigger(store_path, project.as_deref(), |provider, project| {
            prepare_trigger(
                store_path,
                &provider.tool,
                project,
                mcp_config.clone(),
                permission_mode
                    .clone()
                    .or_else(|| provider.permission_mode.clone()),
                envs.clone(),
                shared_daemon,
            )
        })?,
    };
    let tool = tool.as_str();
    eprintln!("▶ driving {tool} in {} …", safe.cwd.display());
    let mut registry = ConnectionRegistry::new(30_000);
    let done = safe.run_turn(
        &prompt.unwrap_or_else(|| DEFAULT_TRIGGER_PROMPT.to_string()),
        // A one-off `--resume` from the command line has no recorded baseline, so its cost
        // includes the resumed session's earlier turns (HS2-4JPDJA).
        resume.as_deref().map(hotsheet_aitools::ResumeSession::id),
        worker,
        format!("cli-{}", std::process::id()),
        &mut registry,
        &mut stream_to_stdout,
    )?;
    println!();
    if let Some(sid) = &done.session_id {
        eprintln!("  session: {sid}");
    }
    match done.reason {
        DoneReason::Completed => {
            eprintln!("✔ {tool} turn completed");
            Ok(())
        }
        DoneReason::Failed {
            exit_code, message, ..
        } => bail!(
            "{tool} turn failed (exit {exit_code}){}",
            message
                .map(|message| format!(": {message}"))
                .unwrap_or_default()
        ),
        DoneReason::Interrupted => bail!("{tool} turn interrupted"),
    }
}

/// `hotsheet-cli work <tool>`: drive the tool one turn at a time until Up Next is
/// drained, a turn cap is hit, or the queue stops changing (thrash guard). The
/// north-star headless loop (HS2-118), reusing `trigger`'s HS2-103 launch safety.
pub(crate) fn cmd_work(store_path: &Path, args: WorkArgs) -> Result<()> {
    let WorkArgs {
        tool,
        project,
        max,
        max_stall,
        worker,
        shared_daemon,
    } = args;
    use hotsheet_aitools::{ConnectionRegistry, DoneReason, prepare_trigger};
    hotsheet_ai_drive::install();
    use hotsheet_cli::workloop::{Stall, queue_signature};

    let store = FsStore::open(store_path)?;
    let up_next_query = || TicketQuery {
        up_next_only: true,
        open_only: true,
        sort: SortKey::Priority,
        ..Default::default()
    };

    // Nothing to do? Exit before requiring setup / building the launch machinery.
    if ops::query(&store, &up_next_query())?.is_empty() {
        eprintln!("✔ Nothing Up Next — nothing to do.");
        return Ok(());
    }

    // The loop is the shared daemon's best case: one isolated CODEX_HOME + one codex
    // instance reused across every turn, torn down when this SafeTrigger drops (HS2-9M6T68).
    // HS2-XYX602: without a named tool the saved order is resolved once, here; a limit later in
    // the loop does not switch tools (HS2-E0QB55 owns mid-run limits).
    let safe = match tool {
        Some(tool) => prepare_trigger(
            store_path,
            &tool,
            project,
            None,
            None,
            vec![],
            shared_daemon,
        )?,
        None => {
            default_trigger(store_path, project.as_deref(), |provider, project| {
                prepare_trigger(
                    store_path,
                    &provider.tool,
                    project,
                    None,
                    provider.permission_mode.clone(),
                    vec![],
                    shared_daemon,
                )
            })?
            .1
        }
    };
    let mut registry = ConnectionRegistry::new(30_000);
    let mut stall = Stall::default();
    let mut completed = 0u32;
    // The tool's session/thread id, captured from turn 1 and passed as `resume` on every
    // subsequent turn so one session carries context across the loop (HS2-3C1XK3).
    let mut session: Option<String> = None;
    // The session's cumulative cost after the previous turn, so each resumed turn reports
    // only its own cost (HS2-4JPDJA).
    let mut session_cost: Option<f64> = None;
    for turn in 1..=max {
        let before = ops::query(&store, &up_next_query())?;
        if before.is_empty() {
            eprintln!(
                "✔ Up Next drained after {} turn(s) ({completed} completed).",
                turn - 1
            );
            return Ok(());
        }
        let top = &before[0];
        eprintln!(
            "── turn {turn}/{max}: {} — {} ({} up next) ──",
            top.slug,
            top.title,
            before.len()
        );

        let done = safe.run_turn(
            DEFAULT_TRIGGER_PROMPT_LOOP,
            session
                .as_deref()
                .map(|session_id| hotsheet_aitools::ResumeSession {
                    session_id,
                    cost_baseline_usd: session_cost,
                }),
            worker,
            format!("cli-{}", std::process::id()),
            &mut registry,
            &mut stream_to_stdout,
        )?;
        println!();
        // Remember the session so the next turn resumes it (first non-None wins).
        if session.is_none() {
            session = done.session_id.clone();
        }
        if done.session_id == session && done.session_cost_usd.is_some() {
            session_cost = done.session_cost_usd;
        }
        match done.reason {
            DoneReason::Completed => {}
            DoneReason::Failed {
                exit_code, message, ..
            } => eprintln!(
                "⚠ turn {turn} failed (exit {exit_code}){}",
                message
                    .map(|message| format!(": {message}"))
                    .unwrap_or_default()
            ),
            DoneReason::Interrupted => bail!("interrupted during turn {turn}"),
        }

        // Progress = the Up Next queue changed (a ticket left it, or any of them was
        // edited). No change across a whole turn trips the thrash guard.
        let after = ops::query(&store, &up_next_query())?;
        let progressed = queue_signature(&before) != queue_signature(&after);
        if after.len() < before.len() {
            completed += (before.len() - after.len()) as u32;
        }
        let streak = stall.record(progressed);
        if streak >= max_stall {
            bail!(
                "no progress for {max_stall} turns (top ticket {} — {}); stopping. \
                 The tool may be stuck — check it, then re-run.",
                top.slug,
                top.title
            );
        }
    }
    let remaining = ops::query(&store, &up_next_query())?.len();
    bail!("reached --max {max} turns with {remaining} ticket(s) still Up Next");
}

/// Native permission hook: stdin hook JSON → ask the running server → stdout decision.
/// Interactive PermissionRequest (Claude or Codex) and marked Claude headless PreToolUse
/// events use their respective response schemas. Any error emits nothing so the provider's
/// native flow remains authoritative, and the command always exits 0 so a hook cannot wedge it.
pub(crate) fn cmd_permission_hook(installed_agent: Option<&str>) -> Result<()> {
    use hotsheet_cli::permission_hook::{
        PermissionHookEvent, decision_from_server, hook_connection, hook_decision_json,
        hook_tool_action, permission_hook_event, permission_request_decision_json,
        permission_terminal_id, should_bridge_permission,
    };
    let input: serde_json::Value =
        serde_json::from_reader(std::io::stdin()).unwrap_or(serde_json::Value::Null);
    // HS2-5YCGH5: narrate an interactive Claude session in a Hot Sheet terminal. Best effort and
    // silent; never changes the hook's decision. HS2-23G0Z8: the same report of a main-session
    // tool call reads the worker's lost claims, and a Codex tool call asks for them, so a busy
    // session is told at its next tool call. They become model context only.
    let claim_notices = report_claude_activity_hook(installed_agent, &input)
        .or_else(|| codex_claim_notices(installed_agent, &input));
    // HS2-X0ZSZ8: a subagent starting, finishing or calling a tool is progress for the
    // checkout's store. Best effort and silent, like the narration report above.
    report_subagent_progress(installed_agent, &input);

    // Session lifecycle events report a halted or resumed AI session (HS2-HJ4D1H), and a session
    // that started or ended with these hooks active (HS2-EV1XK3), to the Hot Sheet terminal this
    // hook runs in. They never print a decision or context, and outside a Hot Sheet
    // terminal or without a reachable server they do nothing.
    if let Some(session) = hotsheet_cli::permission_hook::session_hook_event(&input) {
        let terminal = hook_terminal_id(installed_agent).unwrap_or_default();
        if let (false, Some((url, secret))) = (terminal.is_empty(), hook_server_route()) {
            let env_agent = hotsheet_cli::launched_env::value("HOTSHEET_AGENT");
            let agent = installed_agent.or(env_agent.as_deref());
            let session_id = input.get("session_id").and_then(serde_json::Value::as_str);
            if agent == Some("claude") {
                let _ = report_claude_turn_hook(&url, &secret, &terminal, &input);
            }
            if report_terminal_session(&url, &secret, &terminal, &session, agent, session_id)
                .is_ok()
                && let hotsheet_cli::permission_hook::SessionHookEvent::QuestionAsked {
                    tool_use_id,
                    ..
                } = &session
                && let Some(answers) = wait_for_terminal_question_answer(
                    &url,
                    &secret,
                    &terminal,
                    tool_use_id,
                    session_id,
                )
                && let Some(output) = hotsheet_cli::permission_hook::question_answer_json(
                    &input["tool_input"],
                    &answers,
                )
            {
                println!("{output}");
            }
        }
        return Ok(());
    }

    let event = permission_hook_event(&input);
    let headless_pre_tool = event == PermissionHookEvent::PreToolUse
        && std::env::var("HOTSHEET_CLAUDE_PRETOOLUSE").as_deref() == Ok("1");
    let headless_auto = std::env::var("HOTSHEET_CLAUDE_HEADLESS_AUTO").as_deref() == Ok("1")
        && installed_agent == Some("claude");
    // In an interactive Claude terminal, PreToolUse observes every harmless operation
    // before Claude evaluates its own rules. Leave those calls alone and wait for the
    // PermissionRequest event that means Claude would actually show a dialog.
    if !should_bridge_permission(event, headless_pre_tool) {
        if let Some(context) = claim_notices {
            println!(
                "{}",
                hotsheet_cli::permission_hook::tool_boundary_context_json(&context)
            );
        }
        return Ok(());
    }

    let project = hotsheet_cli::permission_hook::permission_project(
        hotsheet_cli::launched_env::value("HOTSHEET_PERMISSION_PROJECT")
            .or_else(|| hotsheet_cli::launched_env::value("HOTSHEET_PROJECT")),
        hook_under_shared_host(installed_agent),
    );
    let route = hook_server_route();
    let terminal_env = hook_terminal_id(installed_agent);
    let terminal = permission_terminal_id(event, terminal_env.as_deref());
    let fallback = || {
        // In Claude auto's headless mode, a native ask with no bridge answer may be
        // treated as approved. Deny it explicitly; ordinary interactive hooks still
        // defer to the provider's own permission UI on route failure.
        (headless_auto && event == PermissionHookEvent::PermissionRequest)
            .then_some(hotsheet_cli::permission_hook::HookDecision::Deny)
    };
    let Some(decision) = (match route {
        // Governed by a Hot Sheet server: raise a blocking request and honor the answer.
        Some((url, secret)) => {
            let (tool, action) = hook_tool_action(&input);
            let connection = hook_connection(&input);
            let env_agent = hotsheet_cli::launched_env::value("HOTSHEET_AGENT");
            let agent = installed_agent.or(env_agent.as_deref());
            let request = serde_json::json!({
                "project": project, "connection": connection, "tool": tool, "action": action,
                "agent": agent, "terminal_id": terminal,
                "session_id": input.get("session_id").and_then(serde_json::Value::as_str),
                "cwd": input.get("cwd").and_then(serde_json::Value::as_str),
            });
            match ask_server(&url, &secret, &request) {
                Ok(reply) => Some(decision_from_server(&reply)),
                // On route failure, headless auto denies its native ask; other hooks
                // preserve the provider's own permission flow.
                Err(_) => fallback(),
            }
        }
        // With no route, deny a headless auto ask; other hooks defer to the provider.
        None => fallback(),
    }) else {
        return Ok(());
    };
    let output = match event {
        PermissionHookEvent::PermissionRequest => permission_request_decision_json(decision),
        PermissionHookEvent::PreToolUse => {
            let mut output = hook_decision_json(decision);
            // A notice already read is never dropped: it rides on the decision.
            if let Some(context) = &claim_notices {
                output["hookSpecificOutput"]["additionalContext"] = context.as_str().into();
            }
            Some(output)
        }
        PermissionHookEvent::Other => None,
    };
    if let Some(output) = output {
        println!("{output}");
    }
    Ok(())
}

/// The inherited `HOTSHEET_TERMINAL_ID`, unless this hook runs under a shared host its agent's
/// plugin declares (the Codex app-server daemon), whose environment names whichever tab started
/// it (HS2-4J7WCV). The installed `--agent` decides which hosts apply, so a Claude hook never
/// reads the process table.
fn hook_terminal_id(installed_agent: Option<&str>) -> Option<String> {
    hotsheet_cli::permission_hook::trusted_terminal_id(
        hotsheet_cli::launched_env::value("HOTSHEET_TERMINAL_ID"),
        || hook_under_shared_host(installed_agent),
    )
}

/// Whether this hook runs under a host serving many sessions, whose inherited environment
/// belongs to whichever session started it (HS2-4J7WCV, HS2-HSFVHC).
fn hook_under_shared_host(installed_agent: Option<&str>) -> bool {
    use hotsheet_plugins::shared_host::{
        ANCESTOR_DEPTH, ancestor_commands, hook_identity_untrusted, shared_hosts_for,
    };
    let env_agent = hotsheet_cli::launched_env::value("HOTSHEET_AGENT");
    let agent = installed_agent.or(env_agent.as_deref());
    hook_identity_untrusted(agent, shared_hosts_for, || {
        ancestor_commands(ANCESTOR_DEPTH)
    })
}

/// Report a native Claude turn boundary without sending prompt or transcript content.
/// The server reads only numeric usage from the new transcript bytes after the start hook.
/// Forward an interactive Claude session's turn and tool hooks to the server's activity ingest
/// for its Hot Sheet terminal (HS2-5YCGH5), so the Announcer narrates terminal work as it does
/// driven turns. Only a Hot Sheet terminal session forwards: a Hot Sheet-driven headless session
/// (`HOTSHEET_CLAUDE_PRETOOLUSE`) already records its activity, and no terminal or no reachable
/// server sends nothing. A failed report is ignored.
///
/// HS2-23G0Z8: a main-session tool call also asks for the worker's lost claims; the returned
/// context is what the hook hands the model before the tool runs.
fn report_claude_activity_hook(
    installed_agent: Option<&str>,
    input: &serde_json::Value,
) -> Option<String> {
    if installed_agent != Some("claude")
        || std::env::var("HOTSHEET_CLAUDE_PRETOOLUSE").as_deref() == Ok("1")
    {
        return None;
    }
    let mut payload = hotsheet_cli::permission_hook::claude_activity_payload(input)?;
    if hotsheet_cli::permission_hook::asks_for_claim_notices(input) {
        payload["claim_notices"] = true.into();
    }
    let terminal = hook_terminal_id(installed_agent).filter(|id| !id.is_empty())?;
    let (url, secret) = hook_server_route()?;
    let endpoint = format!(
        "{}/terminals/{}/claude-activity",
        url.trim_end_matches('/'),
        urlencoding_component(&terminal)
    );
    post_for_claim_notices(&endpoint, &secret, &payload)
}

/// HS2-23G0Z8: a Codex session's main tool call in a Hot Sheet terminal reads its worker's lost
/// claims (`POST /terminals/{id}/claim-notices`). A hook under a shared app-server names no
/// terminal and asks nothing: its session could be any tab's.
fn codex_claim_notices(installed_agent: Option<&str>, input: &serde_json::Value) -> Option<String> {
    let env_agent = hotsheet_cli::launched_env::value("HOTSHEET_AGENT");
    if installed_agent.or(env_agent.as_deref()) != Some("codex")
        || !hotsheet_cli::permission_hook::asks_for_claim_notices(input)
    {
        return None;
    }
    let terminal = hook_terminal_id(installed_agent).filter(|id| !id.is_empty())?;
    let (url, secret) = hook_server_route()?;
    let endpoint = format!(
        "{}/terminals/{}/claim-notices",
        url.trim_end_matches('/'),
        urlencoding_component(&terminal)
    );
    let body = serde_json::json!({
        "agent": "codex",
        "session_id": input.get("session_id").and_then(serde_json::Value::as_str),
    });
    post_for_claim_notices(&endpoint, &secret, &body)
}

/// Post one bounded hook report and read any lost-claim context from the reply. A refused or
/// failed report reads nothing; the losses stay pending for the next tool call, the CLI or MCP.
fn post_for_claim_notices(
    endpoint: &str,
    secret: &str,
    body: &serde_json::Value,
) -> Option<String> {
    let mut response = hotsheet_http::agent()
        .post(endpoint)
        .header("X-Hotsheet-Secret", secret)
        .header("Content-Type", "application/json")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(2)))
        .build()
        .send(body.to_string())
        .ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let reply: serde_json::Value =
        serde_json::from_str(&response.body_mut().read_to_string().ok()?).ok()?;
    hotsheet_cli::permission_hook::claim_notice_context(&reply)
}

/// Report a Claude subagent's start, finish or tool call as progress for the store of the
/// checkout containing the session's directory (HS2-X0ZSZ8). A Hot Sheet terminal session is
/// skipped: the server already follows its subagent transcripts (HS2-JW6N67, HS2-PPZQX9), as
/// it records a driven headless session's turns. A session started anywhere else has no
/// inherited route, so the hook addresses the machine host the desktop app or a headless launch
/// runs. No host, no reachable server or a failed post sends nothing and changes no output.
fn report_subagent_progress(installed_agent: Option<&str>, input: &serde_json::Value) {
    if installed_agent != Some("claude")
        || std::env::var("HOTSHEET_CLAUDE_PRETOOLUSE").as_deref() == Ok("1")
    {
        return;
    }
    let Some(payload) = hotsheet_cli::permission_hook::subagent_progress_payload(input) else {
        return;
    };
    if hook_terminal_id(installed_agent).is_some() {
        return;
    }
    let Some((url, secret)) = hook_server_route().or_else(machine_host_route) else {
        return;
    };
    let endpoint = format!("{}/ai-hooks/subagent-progress", url.trim_end_matches('/'));
    let _ = hotsheet_http::agent()
        .post(&endpoint)
        .header("X-Hotsheet-Secret", &secret)
        .header("Content-Type", "application/json")
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(2)))
        .build()
        .send(payload.to_string());
}

/// The running machine host's route, for a hook that inherited none (HS2-X0ZSZ8).
fn machine_host_route() -> Option<(String, String)> {
    let home = hotsheet_plugins::hotsheet_home();
    let anchor = hotsheet_cli::external_launch::machine_host_store(&home);
    hotsheet_cli::external_launch::discover_local_host(
        &anchor,
        &home,
        hotsheet_cli::external_launch::HostScope::Machine,
    )
    .ok()
    .map(|server| (server.url, server.secret.into_inner()))
}

fn report_claude_turn_hook(
    url: &str,
    secret: &str,
    terminal: &str,
    input: &serde_json::Value,
) -> Result<()> {
    let event = match input
        .get("hook_event_name")
        .and_then(serde_json::Value::as_str)
    {
        Some("UserPromptSubmit") => "start",
        Some("Stop") => "stop",
        Some("StopFailure") => "failure",
        _ => return Ok(()),
    };
    let Some(session_id) = input.get("session_id").and_then(serde_json::Value::as_str) else {
        return Ok(());
    };
    let Some(transcript_path) = input
        .get("transcript_path")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(());
    };
    let endpoint = format!(
        "{}/terminals/{}/claude-turn",
        url.trim_end_matches('/'),
        urlencoding_component(terminal)
    );
    let body = serde_json::json!({
        "event": event, "session_id": session_id, "transcript_path": transcript_path
    })
    .to_string();
    // `Some((status, reply))` when the server refused the report.
    let send = || -> Result<Option<(u16, String)>> {
        let mut response = hotsheet_http::build(
            hotsheet_http::config()
                .http_status_as_error(false)
                .timeout_global(Some(std::time::Duration::from_secs(5))),
        )
        .post(&endpoint)
        .header("X-Hotsheet-Secret", secret)
        .header("Content-Type", "application/json")
        .send(&body)?;
        let status = response.status().as_u16();
        Ok((status >= 400).then(|| {
            (
                status,
                response.body_mut().read_to_string().unwrap_or_default(),
            )
        }))
    };
    let Some((status, reply)) = send()? else {
        return Ok(());
    };
    // A restarted server no longer knows this session (HS2-SSMDQ1): report it again
    // exactly as SessionStart did, then retry this boundary once.
    if !hotsheet_cli::permission_hook::claude_turn_needs_reconnect(status, &reply) {
        bail!("Claude turn report refused ({status})");
    }
    report_terminal_session(
        url,
        secret,
        terminal,
        &hotsheet_cli::permission_hook::SessionHookEvent::Connected,
        Some("claude"),
        Some(session_id),
    )?;
    if let Some((status, _)) = send()? {
        bail!("Claude turn report refused after reconnecting ({status})");
    }
    Ok(())
}

/// Set up and replace this process with a hook-capable interactive AI tool. Because the
/// child inherits the ordinary terminal, this behaves like invoking the tool directly.
pub(crate) fn cmd_launch(
    store: &Path,
    cwd: &Path,
    tool: Option<&str>,
    project: Option<PathBuf>,
    ticket_store: Option<PathBuf>,
    create_ticket_store: Option<PathBuf>,
    args: Vec<String>,
) -> Result<()> {
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    );
    let requested = project.unwrap_or_else(|| cwd.to_path_buf());
    let launch_dir = match registry.resolve(requested.to_string_lossy().as_ref()) {
        Ok(checkout) => PathBuf::from(checkout.root),
        Err(hotsheet_ticketing::checkouts::CheckoutError::NotFound(_)) => {
            hotsheet_sync::paths::canonicalize(&requested)
                .with_context(|| format!("project path does not exist: {}", requested.display()))?
        }
        Err(error) => return Err(error.into()),
    };
    let project = hotsheet_cli::launch_project_root(&launch_dir);
    let explicit = ticket_store.or_else(|| (store != Path::new(".")).then(|| store.to_path_buf()));
    let selected = if let Some(path) = explicit {
        FsStore::open(&path)
            .with_context(|| format!("{} is not a Hot Sheet ticket store", path.display()))?;
        Some(hotsheet_sync::paths::canonicalize(&path).unwrap_or(path))
    } else if let Some(path) = create_ticket_store {
        hotsheet_cli::init_store(
            &path,
            &StoreMetadata::new(hotsheet_ticketing::DEFAULT_TICKET_PREFIX),
        )?;
        Some(hotsheet_sync::paths::canonicalize(&path).unwrap_or(path))
    } else {
        None
    };
    let home = hotsheet_plugins::hotsheet_home();
    let bootstrap = home.join("server-bootstrap.hs2");
    if FsStore::open(&bootstrap).is_err() {
        FsStore::init(
            &bootstrap,
            &StoreMetadata::new(hotsheet_ticketing::DEFAULT_TICKET_PREFIX),
        )?;
    }
    let prepare = |tool: &str| -> Result<hotsheet_cli::external_launch::ExternalLaunch> {
        hotsheet_cli::setup::run_setup(&bootstrap, &project, Some(tool), false)?;
        hotsheet_cli::external_launch::ensure_running_server(&bootstrap, &home)?;
        hotsheet_cli::external_launch::prepare(&bootstrap, tool, args.clone(), &home)
    };
    let (tool, launch) = match tool {
        Some(tool) => (tool.to_string(), prepare(tool)?),
        // HS2-XYX602: the project's saved order, limited to tools with an interactive launch
        // and a native permission hook (the only ones this path can start).
        None => {
            let settings = match registry.resolve(project.to_string_lossy().as_ref()) {
                Ok(checkout) => checkout.settings(),
                Err(_) => settings_for_cli(store, &project),
            };
            let (order, installed) = default_launch_order(store, &settings, |tool| {
                hotsheet_plugins::find(&tool.id).is_some_and(|plugin| {
                    plugin.manifest.launch.is_some() && plugin.manifest.hooks.is_some()
                })
            })?;
            let started =
                hotsheet_cli::default_tool::start_first(order, |provider| prepare(&provider.tool))?;
            report_default_launch(&started.outcome, &started.provider.tool, &installed);
            (started.provider.tool, started.prepared)
        }
    };
    let tool = tool.as_str();
    let mut open_body = serde_json::json!({"root": project});
    if let Some(store) = selected.as_ref() {
        open_body["stores"] = serde_json::json!([store]);
    }
    let mut opened = hotsheet_http::agent()
        .post(&format!("{}/projects/open", launch.server.url))
        .header("X-Hotsheet-Secret", launch.server.secret.expose())
        .header("Content-Type", "application/json")
        .send(open_body.to_string())?;
    let opened: serde_json::Value = serde_json::from_str(&opened.body_mut().read_to_string()?)?;
    let checkout_id = opened["checkout"]["id"]
        .as_str()
        .context("project-open response did not include a checkout id")?;
    let program = hotsheet_aitools::launch_safety::resolve_program(&launch.program)?;
    let permission_project = format!("checkout:{checkout_id}");
    let usage_project = project.display().to_string();
    let usage_stores = registry
        .resolve(project.to_string_lossy().as_ref())?
        .sources
        .into_iter()
        .filter(|source| source.is_native_store())
        .map(|source| source.locator)
        .collect::<Vec<_>>();
    // The session's worker id: the instructions tell the AI to claim with it, and its claims
    // are released when the tool exits (HS2-1VAW1C).
    let worker = hotsheet_cli::launch_worker_id(tool, &Ulid::new());
    let mut command = hotsheet_ticketing::git::launch(&program);
    command
        .args(&launch.args)
        .current_dir(&launch_dir)
        .env("HOTSHEET_SERVER", &launch.server.url)
        .env("HOTSHEET_SECRET", launch.server.secret.expose())
        .env("HOTSHEET_PROJECT", usage_project)
        .env(
            "HOTSHEET_USAGE_STORES",
            serde_json::to_string(&usage_stores)?,
        )
        .env("HOTSHEET_PERMISSION_PROJECT", permission_project)
        .env("HOTSHEET_WORKER_ID", &worker)
        // The launched tool is an AI session: its mutations act as `ai` (HS2-RD4M29).
        .envs(hotsheet_aitools::ai_session_actor_env(&worker));
    // The record names the bootstrap store's server, never the checkout (HS2-PZRQC9).
    let mut child = hotsheet_cli::external_launch::tool_launch_context(&home, &bootstrap, &worker)
        .spawn(&mut command)
        .with_context(|| format!("launching {}", program.display()))?;
    // The tool owns the terminal: its interrupt, quit and hang-up signals are for it. Survive
    // them here (after the spawn, so the tool keeps default dispositions) to release its claims
    // once it exits, including when the terminal window closes.
    #[cfg(unix)]
    // SAFETY: setting a signal disposition to SIG_IGN has no handler to race with.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
    let status = child.wait()?;
    if let Ok(checkout) = registry.resolve(project.to_string_lossy().as_ref()) {
        for source in checkout
            .sources
            .iter()
            .filter(|source| source.is_native_store())
        {
            let Ok(store) = FsStore::open(&source.locator) else {
                continue;
            };
            match ops::release_worker_automatically(&store, now_ts(), &worker) {
                Ok(released) if !released.is_empty() => eprintln!(
                    "Released claims left by {tool}: {}",
                    released
                        .iter()
                        .map(|ticket| ticket.slug.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                Ok(_) => {}
                Err(error) => eprintln!("could not release {worker}'s claims: {error}"),
            }
        }
    }
    // HS2-FVRH24: `process::exit` skips main's post-command kick, so ask the host to sync the
    // release commits here, or say they may be local only.
    hotsheet_cli::sync_kick::kick_recorded_writes(&home);
    std::process::exit(hotsheet_cli::exit_code_of(status))
}

/// Probe the same authenticated server route that permission hooks resolve, without
/// posting a SessionStart or permission request. MCP availability is independent.
pub(crate) fn cmd_hook_diagnose(json: bool) -> Result<()> {
    let terminal_id = std::env::var("HOTSHEET_TERMINAL_ID")
        .ok()
        .filter(|id| !id.is_empty());
    let mut report = serde_json::json!({
        "mcp": "not_tested",
        "permission_bridge": "unconfigured",
        "terminal_id": terminal_id.clone(),
        "terminal_hook": "unknown",
        "last_hook_report": null,
    });
    if let Some((url, secret)) = hook_server_route() {
        let endpoint = format!("{}/permissions/bridge-probe", url.trim_end_matches('/'));
        let probe = hook_get_json(&endpoint, &secret);
        match probe {
            Ok(value)
                if value
                    .get("bridge_reachable")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true) =>
            {
                report["permission_bridge"] = "reachable".into();
                if let Some(id) = terminal_id.as_deref() {
                    let terminals =
                        hook_get_json(&format!("{}/terminals", url.trim_end_matches('/')), &secret);
                    match terminals {
                        Ok(terminals) => {
                            if let Some(terminal) = terminals
                                .as_array()
                                .and_then(|items| items.iter().find(|item| item["id"] == id))
                            {
                                report["terminal_hook"] =
                                    if terminal.get("ai_connection").is_some() {
                                        "active"
                                    } else {
                                        "not_active"
                                    }
                                    .into();
                                report["last_hook_report"] = terminal
                                    .get("last_hook_report")
                                    .cloned()
                                    .unwrap_or(serde_json::Value::Null);
                            } else {
                                report["terminal_hook"] = "terminal_not_found".into();
                            }
                        }
                        Err(_) => report["terminal_hook"] = "terminal_read_failed".into(),
                    }
                }
            }
            Ok(_) | Err(_) => report["permission_bridge"] = "unreachable".into(),
        }
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        println!("MCP: not tested (MCP connectivity does not prove terminal hooks are active).");
        println!(
            "Permission bridge: {}",
            report["permission_bridge"].as_str().unwrap_or("unknown")
        );
        println!(
            "Terminal hook: {}",
            report["terminal_hook"].as_str().unwrap_or("unknown")
        );
        if !report["last_hook_report"].is_null() {
            println!(
                "Last trusted hook report: {} at {}",
                report["last_hook_report"]["source"]
                    .as_str()
                    .unwrap_or("unknown"),
                report["last_hook_report"]["at"]
                    .as_str()
                    .unwrap_or("unknown")
            );
        }
        if report["terminal_hook"].as_str() != Some("active") {
            println!(
                "For Codex, run /hooks to review and trust Hot Sheet hooks, then restart the session. A successful bridge probe alone does not connect it."
            );
        }
    }
    Ok(())
}

/// Whether `setup` refreshes, and whether it honors `ai_setup.refresh_on_open` (HS2-K99RB5).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refresh {
    No,
    /// `setup --refresh`: always applies; the headless Allow.
    Explicit,
    /// `setup --refresh --on-open`: as opening a project does.
    OnOpen,
}

pub(crate) fn cmd_setup(
    store: &Path,
    tool: Option<String>,
    detect: bool,
    refresh_mode: Refresh,
    project: Option<PathBuf>,
    json: bool,
    guidance_owner: Option<String>,
) -> Result<()> {
    let refresh = refresh_mode != Refresh::No;
    let project_dir = project.unwrap_or_else(|| store.to_path_buf());
    // HS2-VZT5A4: format refusal precedes admission locks and every setup writer.
    // A project without store metadata still supports source-free setup.
    if store
        .join(hotsheet_ticketing::STORE_METADATA_FILE)
        .is_file()
    {
        FsStore::open_without_maintenance(store)?.metadata()?;
    }
    // HS2-7WVW4B: a refresh keeps an existing project current; it never recreates one that
    // is gone. The dev bridge refreshes on project open, and a refresh that started after a
    // test fixture removed its directory wrote the project's setup files back.
    if refresh && !project_dir.is_dir() {
        bail!(
            "project {} no longer exists; there is nothing to refresh",
            project_dir.display()
        );
    }
    if let Some(owner) = guidance_owner {
        let before = hotsheet_plugins::setup::guidance_owner_in(&project_dir)?;
        hotsheet_plugins::setup::set_guidance_owner_in(&project_dir, &owner)?;
        if before != "rulesync" && owner == "rulesync" {
            queue_consolidation(store, &project_dir, !json)?;
        }
        if tool.is_none() && !detect && !refresh {
            if json {
                println!("{}", serde_json::json!({"guidance_owner": owner}));
            } else {
                println!(
                    "Instruction guidance owner: {owner}. Existing instruction content was preserved."
                );
            }
            return Ok(());
        }
    }
    // Setup registers the code project without making a ticket source its identity.
    // An explicit existing store is linked, while a source-free project stays valid.
    let repository = hotsheet_ticketing::git::command()
        .args([
            "-C",
            project_dir.to_str().unwrap_or("."),
            "config",
            "--get",
            "remote.origin.url",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty());
    let home = hotsheet_plugins::hotsheet_home();
    // HS2-726EXJ: the machine bootstrap anchor is identified by its role, not by comparing
    // one spelling of its path; it is never linked as the project's ticket source. A store
    // that is not an admitted ticket source is not linked either: setup still completes
    // for the source-free project and names the recovery.
    let admitted = FsStore::open(store).is_ok()
        && hotsheet_ticketing::store_git::StoreRole::of(store)
            == hotsheet_ticketing::store_git::StoreRole::TicketSource
        && match hotsheet_ticketing::store_git::admit_store(
            store,
            hotsheet_ticketing::store_git::StoreRole::TicketSource,
        ) {
            Ok(()) => true,
            Err(error) => {
                eprintln!(
                    "warning: not linking {} as a ticket source: {error}",
                    store.display()
                );
                false
            }
        };
    let sources = if admitted {
        vec![hotsheet_ticketing::checkouts::TicketSource::git(store)]
    } else {
        Vec::new()
    };
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
        .open_registered_sources(
            // HS2-7QPJ05: the machine's one provider configuration, which the desktop
            // host also reads. Resolving it through the anchor merges the anchor's legacy
            // copy; an anchor that is not a store yet still names the machine registry.
            &hotsheet_ticketing::ProviderConfigRegistry::for_store_in(
                &home,
                &home.join("server-bootstrap.hs2"),
            )
            .ok()
            .filter(|registry| {
                registry.path() == hotsheet_ticketing::machine_provider_config_path(&home)
            })
            .unwrap_or_else(|| hotsheet_ticketing::ProviderConfigRegistry::for_machine(&home)),
            &project_dir,
            None,
            repository,
            hotsheet_ticketing::checkouts::OpenSourceSelection {
                sources,
                default_source: None,
                mode: hotsheet_ticketing::checkouts::OpenSourceMode::Discovered,
            },
        )?;
    // HS2-0VVX4W: headless setup and refresh install the durable hook CLI that generated
    // hooks name, so they outlive this binary's build profile. Diagnosis and the server's
    // own refreshes only reuse an installed copy.
    let apply = || -> Result<_> {
        Ok(if refresh {
            let report = if refresh_mode == Refresh::OnOpen {
                match hotsheet_cli::setup::refresh_setup_on_open(store, &project_dir)? {
                    hotsheet_cli::setup::OnOpenRefresh::Applied(report) => report,
                    hotsheet_cli::setup::OnOpenRefresh::Held { mode, changes } => {
                        return Ok(Err((mode, changes)));
                    }
                }
            } else {
                hotsheet_cli::setup::refresh_setup(store, &project_dir)?
            };
            if report.is_empty() && !json {
                println!("Setup is current; no applicable AI-tool integrations found.");
            }
            Ok((report.set_up, report.removed))
        } else {
            Ok((
                hotsheet_cli::run_setup(store, &project_dir, tool.as_deref(), detect)?,
                Vec::new(),
            ))
        })
    };
    // The project-open refresh the desktop bridge runs publishes only when it will apply;
    // a held (Ask/Off) refresh writes nothing, the machine home included.
    let publish = refresh_mode != Refresh::OnOpen
        || hotsheet_ticketing::Settings::with_legacy_stores(&project_dir, [store])
            .refresh_on_open()
            .is_ok_and(|mode| mode == hotsheet_ticketing::setup_refresh::RefreshOnOpen::Automatic);
    let applied = if publish {
        hotsheet_plugins::setup::with_hook_cli_publication(apply)?
    } else {
        apply()?
    };
    let (reports, removed) = match applied {
        Ok(applied) => applied,
        Err((mode, changes)) => {
            return print_held_refresh(store, &project_dir, mode, &changes, json);
        }
    };
    print_guidance_review(&project_dir);
    if json {
        println!(
            "{}",
            serde_json::to_string(&hotsheet_plugins::setup::RefreshReport {
                set_up: reports,
                removed
            })?
        );
        return Ok(());
    }
    for r in &reports {
        println!("Set up {} in {}:", r.tool, project_dir.display());
        for w in &r.wrote {
            println!("  wrote {w}");
        }
        for notice in &r.notices {
            println!("  Notice: {}", notice.message());
        }
    }
    // Disabled tools whose managed artifacts refresh removed (HS2-CAM9J5).
    for r in &removed {
        println!(
            "Removed disabled {} setup in {}:",
            r.tool,
            project_dir.display()
        );
        for path in &r.removed {
            println!("  removed {path}");
        }
        for path in &r.edited {
            println!("  edited {path}");
        }
    }
    Ok(())
}

/// HS2-K99RB5: the on-open refresh held by `ai_setup.refresh_on_open`. Nothing was written;
/// the output names the exact command that applies the update.
fn print_held_refresh(
    store: &Path,
    project: &Path,
    mode: hotsheet_ticketing::setup_refresh::RefreshOnOpen,
    changes: &[hotsheet_plugins::PlannedChange],
    json: bool,
) -> Result<()> {
    let apply = format!(
        "hotsheet-cli -C {} setup --refresh --project {}",
        store.display(),
        project.display()
    );
    if json {
        println!(
            "{}",
            serde_json::json!({
                "set_up": [],
                "removed": [],
                "held": {"mode": mode.as_str(), "changes": changes, "apply": apply},
            })
        );
        return Ok(());
    }
    match mode {
        hotsheet_ticketing::setup_refresh::RefreshOnOpen::Ask if changes.is_empty() => {
            println!("Setup is current; nothing to ask about.");
        }
        hotsheet_ticketing::setup_refresh::RefreshOnOpen::Ask => {
            println!(
                "{} is ask: Hot Sheet asks before updating generated AI tool files. Nothing was written. It would update:",
                hotsheet_ticketing::setup_refresh::SETTING
            );
            for change in changes {
                let verb = match change.action {
                    hotsheet_plugins::PlannedAction::Write => "write",
                    hotsheet_plugins::PlannedAction::Remove => "remove",
                };
                println!("  {verb} {}", change.path);
            }
            println!("To apply them, run: {apply}");
        }
        _ => {
            println!(
                "{} is off: opening the project does not update generated AI tool files. To update them now, run: {apply}",
                hotsheet_ticketing::setup_refresh::SETTING
            );
        }
    }
    Ok(())
}

fn print_guidance_review(project: &Path) {
    if !guidance_commit::project_supported(project) {
        return;
    }
    let (shell, quoted) = if cfg!(windows) {
        (
            " in PowerShell",
            format!("'{}'", project.to_string_lossy().replace('\'', "''")),
        )
    } else {
        ("", super::store::shell_quote_path(project))
    };
    eprintln!(
        "Review portable guidance{shell}: hotsheet-cli guidance --project {quoted} commit --check"
    );
}

pub(crate) fn cmd_plugin(cmd: PluginCmd) -> Result<()> {
    use hotsheet_cli::code_plugin;
    use hotsheet_plugin_host::TrustStore;
    use hotsheet_plugins::{PluginSource, all_plugins, default_dirs, machine_plugins_dir};
    match cmd {
        PluginCmd::List {
            project: Some(project),
        } => project_plugins::list(&project)?,
        PluginCmd::Info {
            id,
            project: Some(project),
        } => project_plugins::info(&project, &id)?,
        PluginCmd::Verify {
            id,
            project: Some(project),
        } => project_plugins::verify(&project, &id)?,
        PluginCmd::Trust {
            id,
            yes,
            project: Some(project),
            ..
        } => project_plugins::trust(&project, &id, yes)?,
        PluginCmd::Untrust { id, project } => project_plugins::untrust(&project, &id)?,
        PluginCmd::List { project: None } => {
            for p in all_plugins(&default_dirs()) {
                let src = match &p.source {
                    PluginSource::BuiltIn => "built-in".to_string(),
                    PluginSource::Disk(path) => path.display().to_string(),
                };
                let detected = p
                    .manifest
                    .detection
                    .binaries
                    .iter()
                    .any(|b| binary_on_path(b));
                println!(
                    "{:<10} {:<16} {:<9} {}",
                    p.id(),
                    p.manifest.product_name,
                    if detected { "detected" } else { "-" },
                    src
                );
            }
            // HS2-YJCPD5: a plugin dir that failed to load (e.g. an id or write target
            // refused by HS2-80JHZD) is named on stderr so stdout's table stays stable.
            for skipped in hotsheet_plugins::skipped_plugins(&default_dirs()) {
                eprintln!(
                    "warning: skipped plugin {}: {}",
                    skipped.path.display(),
                    skipped.reason
                );
            }
            // HS2-XY0VTN: code-bearing plugins, with their trust state in the third column.
            let store = TrustStore::new(&hotsheet_plugins::hotsheet_home());
            for installed in code_plugin::installed(&machine_plugins_dir()) {
                match &installed.manifest {
                    Ok(m) => {
                        let trust = match code_plugin::trust_state(&store, &m.id, &installed.dir)
                            .as_str()
                        {
                            "trusted" => "trusted",
                            "not trusted" => "untrusted",
                            "changed since trusted" => "changed",
                            // HS2-A14SKY: signer refusals.
                            "signer changed since trusted" => "signer",
                            "signing key expired" => "expired",
                            "signing key revoked" => "revoked",
                            _ => "unknown",
                        };
                        println!(
                            "{:<10} {:<16} {:<9} {}",
                            m.id,
                            m.display_name,
                            trust,
                            installed.dir.display()
                        );
                    }
                    Err(e) => eprintln!("warning: skipped plugin {}: {e}", installed.dir.display()),
                }
            }
        }
        PluginCmd::Info { id, project: None } => {
            if let Some((dir, m)) = code_plugin::find(&machine_plugins_dir(), &id) {
                let store = TrustStore::new(&hotsheet_plugins::hotsheet_home());
                let trust = code_plugin::trust_state(&store, &id, &dir);
                println!("{}", code_plugin::describe(&store, &m, &dir, Some(&trust)));
                return Ok(());
            }
            let p =
                hotsheet_plugins::find(&id).with_context(|| format!("unknown plugin '{id}'"))?;
            println!("{}", hotsheet_cli::plugin::describe(&p));
            let issues = hotsheet_cli::plugin::verify(&p);
            if issues.is_empty() {
                println!("  verify:     ok");
            } else {
                for i in &issues {
                    println!("  verify:     ! {i}");
                }
            }
        }
        PluginCmd::Verify { id, project: None } => {
            if let Some((dir, m)) = code_plugin::find(&machine_plugins_dir(), &id) {
                let home = hotsheet_plugins::hotsheet_home();
                if let Err(e) = TrustStore::new(&home).check(&id, &dir) {
                    bail!("{e}");
                }
                let result = code_plugin::verify_live(&home, &dir, &m);
                for note in &result.notes {
                    println!("  {note}");
                }
                for issue in &result.issues {
                    eprintln!("  ! {issue}");
                }
                if !result.issues.is_empty() {
                    bail!(
                        "plugin '{id}' failed verification ({} issue(s))",
                        result.issues.len()
                    );
                }
                println!("Plugin '{id}' passed verification.");
                return Ok(());
            }
            let p =
                hotsheet_plugins::find(&id).with_context(|| format!("unknown plugin '{id}'"))?;
            let issues = hotsheet_cli::plugin::verify(&p);
            if issues.is_empty() {
                println!("Plugin '{id}' passed verification.");
            } else {
                for i in &issues {
                    eprintln!("  ! {i}");
                }
                bail!(
                    "plugin '{id}' failed verification ({} issue(s))",
                    issues.len()
                );
            }
        }
        PluginCmd::Install {
            dir,
            yes,
            accept_new_signer,
        } => {
            if hotsheet_plugins::is_code_bearing_dir(&dir) {
                // HS2-XY0VTN: consent to install is the approval of these exact files.
                let m = code_plugin::read_source(&dir)?;
                let store = TrustStore::new(&hotsheet_plugins::hotsheet_home());
                println!("About to install and trust this plugin:");
                // HS2-CVX05G: approve exactly the digest shown here; HS2-A14SKY: and its
                // signer, refused before the prompt when consent could not succeed.
                let reviewed = code_plugin::review(&store, &m, &dir, None)?;
                println!("{}", reviewed.disclosure);
                reviewed
                    .consentable(&m.id, accept_new_signer)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                if !yes && !confirm("Install and trust this plugin? [y/N] ")? {
                    println!("Aborted.");
                    return Ok(());
                }
                let dest = machine_plugins_dir();
                let id =
                    code_plugin::install(&dir, &dest, &store, &reviewed.digest, accept_new_signer)?;
                println!(
                    "Installed and trusted plugin '{id}' in {}",
                    dest.join(&id).display()
                );
                return Ok(());
            }
            // Trust gate: disclose what the plugin writes + launches before installing.
            let p = hotsheet_plugins::Plugin::from_fs_dir(&dir)
                .with_context(|| format!("not a valid plugin directory: {}", dir.display()))?;
            println!("About to install this plugin:");
            println!("{}", hotsheet_cli::plugin::describe(&p));
            let issues = hotsheet_cli::plugin::verify(&p);
            if !issues.is_empty() {
                for i in &issues {
                    eprintln!("  ! {i}");
                }
                bail!("refusing to install: plugin failed verification");
            }
            if !yes && !confirm("Install this plugin? [y/N] ")? {
                println!("Aborted.");
                return Ok(());
            }
            let dest = machine_plugins_dir();
            let id = hotsheet_cli::plugin::install(&dir, &dest)?;
            println!("Installed plugin '{id}' into {}", dest.join(&id).display());
        }
        PluginCmd::Remove { id } => {
            if hotsheet_cli::plugin::remove(&id, &machine_plugins_dir())? {
                println!("Removed plugin '{id}'");
            } else {
                println!("No installed plugin '{id}'");
            }
            // HS2-XY0VTN: a reinstall must be trusted afresh.
            let store = TrustStore::new(&hotsheet_plugins::hotsheet_home());
            store.revoke(&id).map_err(|e| anyhow::anyhow!("{e}"))?;
        }
        PluginCmd::Trust {
            id,
            yes,
            project: None,
            accept_new_signer,
        } => {
            let (dir, m) = code_plugin::find(&machine_plugins_dir(), &id)
                .with_context(|| format!("no installed code-bearing plugin '{id}'"))?;
            let store = TrustStore::new(&hotsheet_plugins::hotsheet_home());
            let trust = code_plugin::trust_state(&store, &id, &dir);
            // HS2-CVX05G: approve exactly the digest shown, as `POST /plugins/{id}/trust` does.
            let reviewed = code_plugin::review(&store, &m, &dir, Some(&trust))?;
            println!("{}", reviewed.disclosure);
            reviewed
                .consentable(&id, accept_new_signer)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if !yes && !confirm("Trust this plugin as it is now? [y/N] ")? {
                println!("Aborted.");
                return Ok(());
            }
            let digest = store
                .approve_consented(&id, &dir, &reviewed.digest, accept_new_signer)
                .map_err(|e| match e {
                    hotsheet_plugin_host::TrustError::Changed {
                        approved, current, ..
                    } => code_plugin::changed_after_review(&id, &approved, &current),
                    other => anyhow::anyhow!("{other}"),
                })?;
            println!("Trusted plugin '{id}' at {digest}");
        }
        PluginCmd::Sign { dir, key } => plugin_signing::sign(&dir, &key)?,
        PluginCmd::VerifySignature { dir, json } => plugin_signing::verify(&dir, json)?,
        PluginCmd::Key { cmd } => plugin_signing::key(cmd)?,
    }
    Ok(())
}

pub(crate) fn cmd_ai_tools(json: bool) -> Result<()> {
    let tools = discovered_ai_tools();
    if json {
        println!("{}", serde_json::to_string(&tools)?);
    } else {
        for tool in tools {
            println!("{}\t{}", tool.id, tool.display_name);
        }
    }
    Ok(())
}

pub(crate) fn cmd_ai_settings(store: &Path, cwd: &Path, cmd: AiSettingsCmd) -> Result<()> {
    match cmd {
        AiSettingsCmd::Get { json, global } => {
            let defaults = effective_ai_defaults(store, cwd, global)?;
            if json {
                println!("{}", serde_json::to_string(&defaults)?);
            } else {
                println!("{}", defaults.tool);
                for backup in &defaults.fallback_tools {
                    println!("backup\t{backup}");
                }
                if let Some(model) = defaults.model {
                    println!("model\t{model}");
                }
                if let Some(effort) = defaults.effort {
                    println!("effort\t{effort}");
                }
                if let Some(mode) = defaults.permission_mode {
                    println!("permission_mode\t{mode}");
                }
            }
        }
        AiSettingsCmd::Set {
            tool,
            model,
            effort,
            permission_mode,
            global,
        } => {
            // Keep every other provider's choices; only the default provider changes.
            let current = effective_ai_defaults(store, cwd, global).ok();
            let mut order = tool.into_iter();
            let defaults = hotsheet_plugins::AiToolDefaults {
                tool: order
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("at least one --tool is required"))?,
                fallback_tools: order.collect(),
                model,
                effort,
                permission_mode,
                providers: current.map(|current| current.providers).unwrap_or_default(),
            };
            let saved = save_ai_defaults(store, cwd, global, &defaults)?;
            println!("{}", serde_json::to_string(&saved)?);
        }
        AiSettingsCmd::SetProvider {
            tool,
            model,
            effort,
            permission_mode,
            global,
        } => {
            let mut defaults = effective_ai_defaults(store, cwd, global)?;
            let entry = hotsheet_plugins::AiProviderDefaults {
                model,
                effort,
                permission_mode,
            };
            if defaults.tool == tool {
                defaults.model = entry.model.clone();
                defaults.effort = entry.effort.clone();
                defaults.permission_mode = entry.permission_mode.clone();
            }
            defaults.providers.insert(tool, entry);
            let saved = save_ai_defaults(store, cwd, global, &defaults)?;
            println!("{}", serde_json::to_string(&saved)?);
        }
    }
    Ok(())
}

/// The CLI refusal for `time_zone` outside the shared scope, with its stable code.
fn shared_only_time_zone() -> String {
    format!(
        "The project time zone is shared by every clone; set it without --scope or with --scope shared ({}).",
        hotsheet_ticketing::project_time_zone::TIME_ZONE_SHARED_ONLY
    )
}

pub(crate) fn cmd_settings(store: &Path, cwd: &Path, cmd: SettingsCmd) -> Result<()> {
    use hotsheet_ticketing::Scope;
    let parse_scope = |s: &Option<String>| -> Result<Option<Scope>> {
        match s.as_deref() {
            None => Ok(None),
            Some("global") => Ok(Some(Scope::Global)),
            Some("shared") => Ok(Some(Scope::Shared)),
            Some("local") => Ok(Some(Scope::Local)),
            Some(other) => bail!("invalid scope '{other}' (global|shared|local)"),
        }
    };
    let settings = settings_for_cli(store, cwd);
    match cmd {
        SettingsCmd::Get { key, scope } => {
            let requested_scope = parse_scope(&scope)?;
            // A feature area (HS2-3GJZGG) prints its effective `on`/`off`, default included.
            if hotsheet_ticketing::features::is_feature_key(&key) {
                if !matches!(requested_scope, None | Some(Scope::Global)) {
                    bail!("{key} is machine-wide; use --scope global");
                }
                let id = key.trim_start_matches(hotsheet_ticketing::features::SETTING_PREFIX);
                if hotsheet_ticketing::features::definition(id).is_none() {
                    bail!(hotsheet_ticketing::features::FeatureSettingError::Unknown(
                        id.to_owned()
                    ));
                }
                let stored = settings.get(&key, Scope::Global)?;
                let on = hotsheet_ticketing::features::is_on(id, stored.as_ref());
                println!("{}", if on { "on" } else { "off" });
                return Ok(());
            }
            // The project time zone is shared-only (HS2-SZF152): print the zone in effect,
            // `UTC` when unset, and name a hand-edited value that is not a zone.
            if key == hotsheet_ticketing::project_time_zone::TIME_ZONE_SETTING {
                if !matches!(requested_scope, None | Some(Scope::Shared)) {
                    bail!(shared_only_time_zone());
                }
                let zone = hotsheet_ticketing::project_time_zone::project_time_zone(&settings)?;
                if let Some(diagnostic) = zone.diagnostic() {
                    eprintln!("warning: {diagnostic}");
                }
                println!("{}", zone.name);
                return Ok(());
            }
            if key == hotsheet_ticketing::milestone_rollup::THRESHOLDS_SETTING {
                if let Some(scope) = requested_scope {
                    let spec = hotsheet_ticketing::settings_registry::require(&key)?;
                    hotsheet_ticketing::settings_registry::require_scope(spec, scope)?;
                }
                println!(
                    "{}",
                    serde_json::to_string(&settings.milestone_rollup_thresholds()?)?
                );
                return Ok(());
            }
            if key == hotsheet_ticketing::permission_automation::SETTING
                && !matches!(requested_scope, None | Some(Scope::Local))
            {
                bail!("{key} is project-local; use --scope local");
            }
            // HS2-K99RB5: the effective project-open refresh mode, the built-in included.
            if key == hotsheet_ticketing::setup_refresh::SETTING && requested_scope.is_none() {
                println!("{}", settings.refresh_on_open()?.as_str());
                return Ok(());
            }
            let value = match requested_scope {
                Some(s) => settings.get(&key, s)?,
                None if key == hotsheet_ticketing::permission_automation::SETTING => {
                    settings.get(&key, Scope::Local)?
                }
                None => settings.get_effective(&key)?,
            };
            match value {
                Some(v) => println!("{}", render_value(&v)),
                None => bail!("no setting '{key}'"),
            }
        }
        SettingsCmd::Set { key, value, scope } => {
            // Feature areas are machine-wide (HS2-3GJZGG): `on`, `off`, or `default` (clear), the
            // headless twin of App Settings › Features. Repeating a write changes nothing.
            if hotsheet_ticketing::features::is_feature_key(&key) {
                if !matches!(parse_scope(&scope)?, None | Some(Scope::Global)) {
                    bail!("{key} is machine-wide; use --scope global");
                }
                match hotsheet_ticketing::features::parse_setting(&key, &value)? {
                    Some(on) => settings.set(&key, serde_json::Value::Bool(on), Scope::Global)?,
                    None => {
                        settings.unset(&key, Scope::Global)?;
                    }
                }
                // Running clients re-read the choices on the event this announcement pushes.
                if let Err(error) = notify_running_servers("feature-settings/changed") {
                    eprintln!(
                        "warning: saved {key}, but open clients were not told about it: {error}"
                    );
                }
                println!("Set {key} in global (machine-wide)");
                return Ok(());
            }
            // Terminal memory limits are machine-wide (HS2-Y5DYC0): they default to the global
            // scope, refuse a project scope, and are range-checked like the Settings UI.
            let terminal_limit = hotsheet_ticketing::terminal_limits::is_terminal_limit_key(&key);
            // Host health thresholds are machine-wide too (HS2-DTAVQA), with REST parity.
            let host_health = hotsheet_ticketing::host_health::is_host_health_key(&key);
            // Standby settings are machine-wide as well (HS2-EQVZTZ), with REST parity.
            let standby = hotsheet_ticketing::standby::is_standby_key(&key);
            let permission_automation = key == hotsheet_ticketing::permission_automation::SETTING;
            let scope = match (
                parse_scope(&scope)?,
                terminal_limit || host_health || standby,
            ) {
                (Some(Scope::Global) | None, true) => Scope::Global,
                (Some(_), true) => bail!("{key} is machine-wide; use --scope global"),
                (Some(Scope::Local) | None, false) if permission_automation => Scope::Local,
                // HS2-K99RB5: the app setting by default; `--scope local` overrides one project.
                (None, false) if key == hotsheet_ticketing::setup_refresh::SETTING => Scope::Global,
                (Some(_), false) if permission_automation => {
                    bail!("{key} is project-local; use --scope local")
                }
                (scope, false) => scope.unwrap_or(Scope::Shared),
            };
            if terminal_limit {
                hotsheet_ticketing::terminal_limits::parse_terminal_limit(&key, &value)?;
            }
            if host_health {
                hotsheet_ticketing::host_health::parse_threshold(&key, &value)?;
            }
            // Parse as JSON (numbers/bools/arrays/objects), else store the raw string. A standby
            // value is stored exactly as its validator typed it.
            let parsed = if standby {
                hotsheet_ticketing::standby::parse_setting(&key, &value)?
            } else {
                serde_json::from_str(&value).unwrap_or(serde_json::Value::String(value))
            };
            if permission_automation {
                hotsheet_ticketing::permission_automation::parse(parsed.clone())?;
            }
            use hotsheet_cli::coordination::{
                DevelopmentPolicy, StrategyPolicy,
                development_strategy::DEVELOPMENT_POLICY_SETTING,
                strategy::STRATEGY_POLICY_SETTING,
            };
            match (scope, key.as_str()) {
                (Scope::Shared, STRATEGY_POLICY_SETTING) => {
                    let policy: StrategyPolicy = serde_json::from_value(parsed)?;
                    policy.write(&settings)?;
                }
                (Scope::Shared, DEVELOPMENT_POLICY_SETTING) => {
                    let policy: DevelopmentPolicy = serde_json::from_value(parsed)?;
                    // HS2-WK6MY7: the same capability rule as the named writers.
                    policy.replace(&settings, settings.project_root())?;
                }
                _ => {
                    // A coded refusal (HS2-SZF152) names its stable code for scripts.
                    settings
                        .set(&key, parsed, scope)
                        .map_err(|error| match error.code() {
                            Some(code) => anyhow::anyhow!("{error} ({code})"),
                            None => error.into(),
                        })?;
                }
            }
            if matches!(
                key.as_str(),
                hotsheet_ticketing::terminal_limits::HISTORY_LINES_SETTING
                    | hotsheet_ticketing::terminal_limits::REPLAY_BYTES_SETTING
            ) && let Err(error) = notify_running_servers("terminal-limits/reconcile")
            {
                eprintln!("warning: saved {key}, but running terminals were not resized: {error}");
            }
            // Running clients re-read standby settings on the event this announcement pushes
            // (HS2-A5BTTK), so a headless change reaches them without a reload.
            if standby && let Err(error) = notify_running_servers("standby-settings/changed") {
                eprintln!("warning: saved {key}, but open clients were not told about it: {error}");
            }
            let where_ = match scope {
                Scope::Global => "global (machine-wide)",
                Scope::Shared => "shared (committed)",
                Scope::Local => "local (gitignored)",
            };
            println!("Set {key} in {where_}");
        }
        SettingsCmd::Unset { key, scope } => {
            let Some(scope) = parse_scope(&Some(scope))? else {
                bail!("--scope is required");
            };
            if let Some(spec) = hotsheet_ticketing::settings_registry::spec(&key) {
                hotsheet_ticketing::settings_registry::require_scope(spec, scope)?;
            }
            if settings.unset(&key, scope)? {
                println!("Removed {key} from {}", scope.as_str());
            } else {
                println!("{key} was not set in {}", scope.as_str());
            }
        }
        SettingsCmd::List { scope } => {
            let mut map = match parse_scope(&scope)? {
                Some(s) => settings.map(s)?,
                None => settings.effective()?,
            };
            // Only the shared scope sets the project time zone (HS2-SZF152).
            if scope.is_none() {
                let key = hotsheet_ticketing::project_time_zone::TIME_ZONE_SETTING;
                match settings.get(key, Scope::Shared)? {
                    Some(value) => map.insert(key.to_owned(), value),
                    None => map.remove(key),
                };
            }
            if map.is_empty() {
                println!("(no settings)");
            }
            for (k, v) in &map {
                println!("{k} = {}", render_value(v));
            }
        }
    }
    Ok(())
}

fn notify_running_servers(path: &str) -> Result<()> {
    hotsheet_launch::external_launch::notify_running_servers(
        &hotsheet_plugins::hotsheet_home(),
        path,
    )
}

#[derive(Args)]
pub(crate) struct TriggerArgs {
    /// The tool to drive (e.g. `claude`, `codex`). A named tool is used as given and never falls
    /// back. Omit it to start the first available tool in the saved AI order (`ai-settings`):
    /// the default, then its backups, skipping a tool at its usage limit or one that cannot be
    /// prepared. The tool that started is printed (HS2-XYX602).
    tool: Option<String>,
    /// The turn content. Defaults to a "work the top Up Next ticket" prompt.
    #[arg(long)]
    prompt: Option<String>,
    /// Project directory the tool runs in (defaults to the store path).
    #[arg(long)]
    project: Option<PathBuf>,
    /// Resume a prior session id (channel tools).
    #[arg(long)]
    resume: Option<String>,
    /// Restrict a channel tool to only this MCP config (`--strict-mcp-config`), so it
    /// can't reach anything but the Hot Sheet shim (HS2-103 isolation).
    #[arg(long)]
    mcp_config: Option<PathBuf>,
    /// Permission mode for headless work: a Claude mode (e.g. `acceptEdits`,
    /// `bypassPermissions`), or a Codex approval policy (e.g. `on-request`). Defaults to
    /// the plugin's declared default. This run has no permission bridge, so any Codex
    /// approval it raises is declined, never granted (HS2-0G1FP6).
    #[arg(long)]
    permission_mode: Option<String>,
    /// Set an env var for the launched tool (repeatable): `--env CODEX_HOME=/path`.
    #[arg(long = "env")]
    envs: Vec<String>,
    /// Register the connection as a self-claim worker rather than the main session.
    #[arg(long)]
    worker: bool,
    /// Codex only: drive the shared app-server **daemon** for the (isolated) CODEX_HOME
    /// — reuse one codex instance across turns instead of a fresh process per turn
    /// (HS2-B7C66H). Needs the managed standalone install available to symlink.
    #[arg(long = "shared-daemon")]
    shared_daemon: bool,
}

#[derive(Args)]
pub(crate) struct WorkArgs {
    /// The tool to drive (e.g. `claude`). A named tool is used as given and never falls back.
    /// Omit it to start the first available tool in the saved AI order (`ai-settings`), chosen
    /// once when the loop starts and kept for every turn. The tool that started is printed
    /// (HS2-XYX602).
    tool: Option<String>,
    /// Project directory the tool runs in (defaults to the store path).
    #[arg(long)]
    project: Option<PathBuf>,
    /// Maximum turns before stopping (a hard safety cap).
    #[arg(long, default_value_t = 50)]
    max: u32,
    /// Stop after this many consecutive turns that change nothing (thrash guard).
    #[arg(long = "max-stall", default_value_t = 3)]
    max_stall: u32,
    /// Register connections as a self-claim worker rather than the main session.
    #[arg(long)]
    worker: bool,
    /// Codex only: drive the shared app-server **daemon** for the isolated CODEX_HOME —
    /// one codex instance reused across the whole loop's turns instead of a fresh
    /// process per turn (HS2-B7C66H); the daemon is stopped when the loop ends.
    #[arg(long = "shared-daemon")]
    shared_daemon: bool,
}

#[derive(Subcommand)]
pub(crate) enum PluginCmd {
    /// List built-in + installed plugins, with provenance and whether each is detected.
    List {
        /// List the code-bearing packages this project carries under
        /// `.hotsheet2/plugins/` instead, with this machine's trust in each (HS2-4V38T2).
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
    },
    /// Show what a plugin declares it will write + launch (the trust disclosure).
    Info {
        id: String,
        /// A package from this project's `.hotsheet2/plugins/` (HS2-4V38T2).
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
    },
    /// Install an external plugin from a directory into the machine plugin dir.
    Install {
        dir: PathBuf,
        /// Skip the confirmation prompt (non-interactive install).
        #[arg(long)]
        yes: bool,
        /// Re-consent to a code-bearing plugin signed by a different key than the one
        /// pinned when it was first trusted, or no longer signed (HS2-A14SKY).
        #[arg(long)]
        accept_new_signer: bool,
    },
    /// Verify a plugin: AI-tool plugins structurally (loads, known MCP format, safe write
    /// targets); code-bearing plugins also by starting them over each transport.
    Verify {
        id: String,
        /// A package from this project's `.hotsheet2/plugins/`; it must be trusted for
        /// this checkout (HS2-4V38T2).
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
    },
    /// Remove an installed external plugin by id (and its trust approval).
    Remove { id: String },
    /// Trust a code-bearing plugin as its files are now (docs/38 §38.7). Needed after
    /// any change to an installed plugin's files.
    Trust {
        id: String,
        /// Skip the confirmation prompt.
        #[arg(long)]
        yes: bool,
        /// Trust a package from this project's `.hotsheet2/plugins/`, for this checkout
        /// on this machine only. A collaborator's change to its files needs this again
        /// (HS2-4V38T2).
        #[arg(long, value_name = "DIR")]
        project: Option<PathBuf>,
        /// Re-consent to a signer other than the pinned one, or to an unsigned package
        /// where a key is pinned (HS2-A14SKY).
        #[arg(long, conflicts_with = "project")]
        accept_new_signer: bool,
    },
    /// Remove this machine's approval of a project's package (HS2-4V38T2).
    Untrust {
        id: String,
        /// The project whose `.hotsheet2/plugins/` holds it.
        #[arg(long, value_name = "DIR")]
        project: PathBuf,
    },
    /// Sign a code-bearing plugin directory with an author key, writing
    /// `hotsheet-plugin.sig` (HS2-A14SKY).
    Sign {
        dir: PathBuf,
        /// The key file from `plugin key generate`.
        #[arg(long, value_name = "FILE")]
        key: PathBuf,
    },
    /// Check a plugin directory's signature against this machine's pinned signers and
    /// revoked keys: the same verdict consent shows (HS2-A14SKY).
    VerifySignature {
        dir: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Author keys and this machine's signer pins and revocations (HS2-A14SKY).
    Key {
        #[command(subcommand)]
        cmd: PluginKeyCmd,
    },
}

#[derive(Subcommand)]
pub(crate) enum PluginKeyCmd {
    /// Write a new Ed25519 author key file (owner-only permissions; never overwrites).
    Generate {
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// When the key stops being accepted: RFC 3339 or YYYY-MM-DD (UTC).
        #[arg(long, value_name = "WHEN")]
        expires: Option<String>,
    },
    /// List pinned signers and revoked keys.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Revoke a key on this machine by fingerprint; packages it signed are refused at
    /// consent and before every start. Repeating it changes nothing.
    Revoke { fingerprint: String },
}

#[derive(Subcommand)]
pub(crate) enum SettingsCmd {
    /// Read a setting (effective precedence global < shared < local, unless --scope is given).
    Get {
        key: String,
        /// global | shared | local (default: the effective value).
        #[arg(long)]
        scope: Option<String>,
    },
    /// Write a setting. Value is parsed as JSON if possible, else stored as a string.
    Set {
        key: String,
        value: String,
        /// global | shared | local (default: shared).
        #[arg(long)]
        scope: Option<String>,
    },
    /// List settings (effective, unless --scope is given).
    List {
        #[arg(long)]
        scope: Option<String>,
    },
    /// Remove a setting from one scope (Reset), so a wider scope or the built-in default
    /// applies again. Repeating it changes nothing (HS2-K99RB5).
    Unset {
        key: String,
        /// global | shared | local.
        #[arg(long)]
        scope: String,
    },
}

#[derive(Subcommand)]
pub(crate) enum HostDisksCmd {
    /// List the store's disk, every detected disk, and every saved choice with its decision.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Count a detected or saved disk in host health.
    Monitor { id: String },
    /// Stop counting a disk; the choice is kept, so it does not ask again.
    Ignore { id: String },
    /// Monitor the volume holding PATH, including mounts detection skips (a network share).
    Add { path: std::path::PathBuf },
    /// Forget a saved choice; a still-connected detected disk asks again.
    Forget { id: String },
}

/// `hotsheet-cli host-disks` (HS2-KBVZV1): the headless twin of App Settings → Host Health Disks,
/// writing the same machine-wide `host_health.disks` setting through the same workflow as
/// `PUT`/`POST`/`DELETE /host-health/disks`. A running server applies it on its next sample.
pub(crate) fn cmd_host_disks(store: &Path, cwd: &Path, cmd: HostDisksCmd) -> Result<()> {
    use hotsheet_ticketing::host_health_disks::{
        self as disks, STORE_VOLUME_ID, VolumeIds, add_disk, detected_volumes, forget_disk,
        load_choices, save_choices, set_monitor,
    };
    let settings = settings_for_cli(store, cwd);
    let mut choices = load_choices(&settings)?;
    let store_device = disks::space(store).map(|(_, _, device)| device);
    let detected: Vec<disks::Volume> = detected_volumes(&mut VolumeIds::default())
        .into_iter()
        .filter(|volume| Some(volume.device) != store_device)
        .collect();
    let present: Vec<(String, String, String)> = detected
        .iter()
        .map(|volume| {
            (
                volume.id.clone(),
                volume.label.clone(),
                volume.mount.display().to_string(),
            )
        })
        .collect();
    match cmd {
        HostDisksCmd::List { json } => {
            let mut rows = vec![serde_json::json!({
                "id": STORE_VOLUME_ID, "label": disks::volume_name(store), "mount": store.display().to_string(),
                "decision": "included", "present": true, "store": true, "manual": false,
            })];
            for (id, label, mount) in &present {
                let decision = match choices.get(id) {
                    Some(choice) if choice.monitor => "included",
                    Some(_) => "excluded",
                    None => "pending",
                };
                rows.push(serde_json::json!({
                    "id": id, "label": label, "mount": mount, "decision": decision,
                    "present": true, "store": false,
                    "manual": choices.get(id).is_some_and(|choice| choice.manual),
                }));
            }
            for (id, choice) in &choices {
                if present.iter().any(|(known, _, _)| known == id) {
                    continue;
                }
                // An added mount is present while something is mounted there.
                let mounted = choice.manual
                    && disks::space(Path::new(&choice.mount)).is_some_and(|(_, _, device)| {
                        Some(device) != store_device
                            && Path::new(&choice.mount)
                                .parent()
                                .and_then(disks::space)
                                .map(|(_, _, parent)| parent)
                                != Some(device)
                    });
                rows.push(serde_json::json!({
                    "id": id, "label": choice.label, "mount": choice.mount,
                    "decision": if choice.monitor { "included" } else { "excluded" },
                    "present": mounted, "store": false, "manual": choice.manual,
                }));
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                for row in rows {
                    let present = if row["present"] == true {
                        "connected"
                    } else {
                        "not connected"
                    };
                    println!(
                        "{}\t{}\t{}\t{}\t{}",
                        row["id"].as_str().unwrap_or_default(),
                        row["decision"].as_str().unwrap_or_default(),
                        present,
                        row["label"].as_str().unwrap_or_default(),
                        row["mount"].as_str().unwrap_or_default(),
                    );
                }
            }
        }
        HostDisksCmd::Monitor { id } => {
            set_monitor(&mut choices, &id, true, &present)?;
            save_choices(&settings, &choices)?;
            println!("monitoring {id}");
        }
        HostDisksCmd::Ignore { id } => {
            set_monitor(&mut choices, &id, false, &present)?;
            save_choices(&settings, &choices)?;
            println!("ignoring {id}");
        }
        HostDisksCmd::Add { path } => {
            let path = if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            };
            let (id, choice) = add_disk(&mut choices, &path, store, &detected)?;
            save_choices(&settings, &choices)?;
            println!("monitoring {id} ({} at {})", choice.label, choice.mount);
        }
        HostDisksCmd::Forget { id } => {
            if forget_disk(&mut choices, &id) {
                save_choices(&settings, &choices)?;
                println!("forgot {id}");
            } else {
                println!("no saved choice for {id}");
            }
        }
    }
    Ok(())
}

#[derive(Subcommand)]
pub(crate) enum AiSettingsCmd {
    /// Print the effective defaults: this project's, else the machine-wide fallback.
    Get {
        #[arg(long)]
        json: bool,
        /// Read only the machine-wide fallback.
        #[arg(long)]
        global: bool,
    },
    /// Save this project's default provider with its model and effort (machine-local project
    /// settings), or the machine-wide fallback.
    Set {
        /// Repeat in preference order: first is primary, later values are backups.
        #[arg(long, required = true)]
        tool: Vec<String>,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        /// The chat permission mode (HS2-NHRDMW): a Claude `--permission-mode` such as
        /// `acceptEdits`/`auto`/`plan`, or a Codex approval policy such as `on-request`.
        #[arg(long)]
        permission_mode: Option<String>,
        /// Save the machine-wide fallback used by projects without their own choice.
        #[arg(long)]
        global: bool,
    },
    /// Save one provider's default model and effort without changing the default provider
    /// (HS2-EK24KF); used whenever that provider is picked without an explicit model.
    SetProvider {
        #[arg(long)]
        tool: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        /// The provider's chat permission mode (HS2-NHRDMW).
        #[arg(long)]
        permission_mode: Option<String>,
        /// Change the machine-wide fallback instead of this project.
        #[arg(long)]
        global: bool,
    },
}

/// The default "play" prompt: work the top Up Next ticket end to end, headless.
pub(crate) const DEFAULT_TRIGGER_PROMPT: &str = "Read the Hot Sheet Up Next queue (hotsheet tools or \
`hotsheet-cli ls --up-next`), take the highest-priority ticket, set it started, implement \
it, and mark it completed with a note on what you did. If nothing is Up Next, say so and \
stop.";

/// The CLI's per-turn event sink: stream assistant output to stdout, note permission asks.
pub(crate) fn stream_to_stdout(ev: &hotsheet_aitools::TurnEvent) {
    use hotsheet_aitools::TurnEvent;
    match ev {
        TurnEvent::Output(text) => {
            print!("{text}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
        }
        TurnEvent::PermissionAsked(p) => {
            eprintln!("\n[permission] {} — {}", p.tool, p.summary)
        }
        TurnEvent::Usage(u) => {
            eprintln!("\n[usage] {} in / {} out", u.tokens_in, u.tokens_out)
        }
        // Native activity is for the attributed server sink. Do not dump raw tool inputs
        // into a CLI transcript; assistant output remains the human-facing stream.
        TurnEvent::NativeActivity { .. } => {}
        TurnEvent::Done(_) => {}
    }
}

/// The per-turn prompt for the `work` loop: like the trigger default, but explicit that
/// exactly one ticket should be taken this turn (the loop drives the next one).
pub(crate) const DEFAULT_TRIGGER_PROMPT_LOOP: &str = "Read the Hot Sheet Up Next queue (hotsheet tools \
or `hotsheet-cli ls --up-next`) and take ONLY the single highest-priority ticket: set it \
started, implement it, and mark it completed with a note on what you did. Do just that one \
ticket this turn, then stop. If nothing is Up Next, say so and stop.";

/// POST the ask to the server's `/permissions/ask`, returning its JSON reply.
/// The running Hot Sheet server a hook should talk to: the project's discovered instance, else
/// the URL and secret the terminal was launched with.
pub(crate) fn hook_server_route() -> Option<(String, String)> {
    let project = hotsheet_cli::launched_env::value("HOTSHEET_PROJECT").unwrap_or_default();
    let home = hotsheet_plugins::hotsheet_home();
    let is_checkout =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
            .resolve(&project)
            .is_ok();
    let current = (!project.is_empty())
        .then(|| {
            let bootstrap = home.join("server-bootstrap.hs2");
            if is_checkout {
                hotsheet_cli::external_launch::discover_running_server(&bootstrap, &home)
            } else {
                hotsheet_cli::external_launch::discover_running_server(Path::new(&project), &home)
            }
            .ok()
        })
        .flatten();
    current
        .map(|server| (server.url, server.secret.into_inner()))
        .or_else(|| {
            Some((
                hotsheet_cli::launched_env::value("HOTSHEET_SERVER")?,
                hotsheet_cli::launched_env::value("HOTSHEET_SECRET")?,
            ))
        })
}

pub(crate) fn hook_get_json(url: &str, secret: &str) -> Result<serde_json::Value> {
    let body = hotsheet_http::agent()
        .get(url)
        .header("X-Hotsheet-Secret", secret)
        .config()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .call()?
        .body_mut()
        .read_to_string()?;
    Ok(serde_json::from_str(&body)?)
}

/// Report a session lifecycle event against the hook's terminal: `POST` (halted) or `DELETE`
/// (resumed) `/terminals/{id}/halt`, and `POST` (session started) or `DELETE` (ended)
/// `/terminals/{id}/ai-connection`.
pub(crate) fn report_terminal_session(
    url: &str,
    secret: &str,
    terminal: &str,
    session: &hotsheet_cli::permission_hook::SessionHookEvent,
    agent: Option<&str>,
    session_id: Option<&str>,
) -> Result<()> {
    use hotsheet_cli::permission_hook::SessionHookEvent;
    let endpoint = |route: &str| {
        format!(
            "{}/terminals/{}/{route}",
            url.trim_end_matches('/'),
            urlencoding_component(terminal)
        )
    };
    let post = |route: &str, body: serde_json::Value| -> Result<()> {
        hotsheet_http::agent()
            .post(&endpoint(route))
            .header("X-Hotsheet-Secret", secret)
            .header("Content-Type", "application/json")
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(5)))
            .build()
            .send(body.to_string())?;
        Ok(())
    };
    let delete = |route: &str, session_id: Option<&str>| -> Result<()> {
        let url = match session_id.filter(|id| !id.is_empty()) {
            Some(id) => format!(
                "{}?session_id={}",
                endpoint(route),
                urlencoding_component(id)
            ),
            None => endpoint(route),
        };
        hotsheet_http::agent()
            .delete(&url)
            .header("X-Hotsheet-Secret", secret)
            .config()
            .timeout_global(Some(std::time::Duration::from_secs(5)))
            .build()
            .call()?;
        Ok(())
    };
    match session {
        SessionHookEvent::QuestionAsked {
            question,
            tool_use_id,
            questions,
        } => post(
            "question",
            serde_json::json!({ "question": question, "tool_use_id": tool_use_id, "session_id": session_id, "questions": questions }),
        ),
        SessionHookEvent::QuestionResolved { tool_use_id } => {
            let mut url = format!(
                "{}?tool_use_id={}",
                endpoint("question"),
                urlencoding_component(tool_use_id)
            );
            if let Some(session_id) = session_id {
                url.push_str("&session_id=");
                url.push_str(&urlencoding_component(session_id));
            }
            hotsheet_http::agent()
                .delete(&url)
                .header("X-Hotsheet-Secret", secret)
                .config()
                .timeout_global(Some(std::time::Duration::from_secs(5)))
                .build()
                .call()?;
            Ok(())
        }
        SessionHookEvent::Halted {
            error_type,
            message,
        } => post(
            "halt",
            serde_json::json!({ "error_type": error_type, "message": message, "agent": agent }),
        ),
        SessionHookEvent::Resumed => delete("halt", None),
        SessionHookEvent::Connected => post(
            "ai-connection",
            connection_body(agent, session_id, &|key| std::env::var(key).ok()),
        ),
        SessionHookEvent::Disconnected => delete("ai-connection", session_id),
    }
}

/// The `SessionStart` report body: the agent, its session id, and the address the server
/// messages the session through (`docs/13` §13.12). The address fields come from the
/// reporter registered for the agent (HS2-THVXSE; `hotsheet_ai_drive::install()` registers
/// the first-party ones). The tool-home field is always present, `null` when the agent
/// reports none, so the body keeps its historical shape. A messaging token stays in server
/// memory and is never served back (HS2-M15CHN).
pub(crate) fn connection_body(
    agent: Option<&str>,
    session_id: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> serde_json::Value {
    let mut body = serde_json::json!({
        "agent": agent,
        "session_id": session_id,
        (hotsheet_aitools::session_push::TOOL_HOME_FIELD): null,
    });
    for (field, value) in hotsheet_aitools::session_push::report_fields(agent, env) {
        body[field] = value.into();
    }
    body
}

pub(crate) fn wait_for_terminal_question_answer(
    url: &str,
    secret: &str,
    terminal: &str,
    tool_use_id: &str,
    session_id: Option<&str>,
) -> Option<serde_json::Value> {
    let mut endpoint = format!(
        "{}/terminals/{}/question?tool_use_id={}",
        url.trim_end_matches('/'),
        urlencoding_component(terminal),
        urlencoding_component(tool_use_id),
    );
    if let Some(session_id) = session_id {
        endpoint.push_str("&session_id=");
        endpoint.push_str(&urlencoding_component(session_id));
    }
    use hotsheet_cli::permission_hook::{
        QUESTION_LONG_POLL, QUESTION_LONG_POLL_HEADER, QuestionPoll, QuestionWaitEnd,
    };
    // HS2-6D7454: the server holds each poll until the answer or its long-poll interval; an
    // older server that ignores `wait_ms` replies at once without the long-poll header.
    let poll_url = format!("{endpoint}&wait_ms={}", QUESTION_LONG_POLL.as_millis());
    let poll = || match hotsheet_http::agent()
        .get(&poll_url)
        .header("X-Hotsheet-Secret", secret)
        .config()
        .timeout_global(Some(
            QUESTION_LONG_POLL + std::time::Duration::from_secs(10),
        ))
        .build()
        .call()
    {
        Ok(response) if response.status().as_u16() == 204 => QuestionPoll::Waiting {
            held: response.headers().contains_key(QUESTION_LONG_POLL_HEADER),
        },
        Ok(mut response) => {
            let reply = response
                .body_mut()
                .read_to_string()
                .ok()
                .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok());
            match reply {
                Some(reply) if reply["native"] != true => reply
                    .get("answers")
                    .cloned()
                    .map_or(QuestionPoll::Native, QuestionPoll::Answered),
                _ => QuestionPoll::Native,
            }
        }
        Err(ureq::Error::StatusCode(_)) => QuestionPoll::Gone,
        Err(_) => QuestionPoll::Unreachable,
    };
    let started = std::time::Instant::now();
    // Claude's installed hook timeout is just over one day. Leave a small margin so Claude
    // gets its native prompt if nobody answers or the server disappears.
    match hotsheet_cli::permission_hook::wait_for_question_answer(
        std::time::Duration::from_secs(86_400),
        poll,
        std::thread::sleep,
        || started.elapsed(),
    ) {
        QuestionWaitEnd::Answered(answers) => Some(answers),
        QuestionWaitEnd::Native | QuestionWaitEnd::TimedOut => None,
        QuestionWaitEnd::Abandoned => {
            // A refused poll, or a server still unreachable after the bounded reconnects,
            // returns Claude to its native prompt. Clear the matching notice when the server
            // is still reachable; a newer session/tool cannot be removed.
            let _ = hotsheet_http::agent()
                .delete(&endpoint)
                .header("X-Hotsheet-Secret", secret)
                .config()
                .timeout_global(Some(std::time::Duration::from_secs(2)))
                .build()
                .call();
            None
        }
    }
}

pub(crate) fn ask_server(
    url: &str,
    secret: &str,
    request: &serde_json::Value,
) -> Result<serde_json::Value> {
    let endpoint = format!("{}/permissions/ask", url.trim_end_matches('/'));
    let text = hotsheet_http::agent()
        .post(&endpoint)
        .header("X-Hotsheet-Secret", secret)
        .header("Content-Type", "application/json")
        .send(request.to_string())?
        .body_mut()
        .read_to_string()?;
    Ok(serde_json::from_str(&text)?)
}

/// Validate and store AI defaults, keeping choices for providers that are not installed now.
pub(crate) fn save_ai_defaults(
    store: &Path,
    cwd: &Path,
    global: bool,
    defaults: &hotsheet_plugins::AiToolDefaults,
) -> Result<hotsheet_plugins::AiToolDefaults> {
    let tools = discovered_ai_tools();
    let (settings, scope) = ai_settings_target(store, cwd, global);
    let previous = stored_ai_defaults(&settings, scope)?;
    let prepared =
        hotsheet_plugins::prepare_ai_defaults_for_save(&tools, defaults, previous.as_ref())
            .map_err(anyhow::Error::msg)?;
    settings.set(
        "ai.defaults",
        hotsheet_plugins::ai_defaults_for_storage(&prepared),
        scope,
    )?;
    Ok(hotsheet_plugins::sanitize_ai_defaults(&tools, prepared))
}

/// Render a JSON setting value for the terminal: a bare string prints unquoted;
/// everything else prints as compact JSON.
pub(crate) fn render_value(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod permission_discard_tests {
    use super::unique_permission_host;

    #[test]
    fn hs2_54ebk3_requires_exactly_one_host() {
        assert_eq!(unique_permission_host(&[false, true, false]).unwrap(), 1);
        assert!(unique_permission_host(&[false, false]).is_err());
        assert!(
            unique_permission_host(&[true, true])
                .unwrap_err()
                .to_string()
                .contains("conflicting")
        );
    }
}

#[cfg(test)]
mod default_tool_argument_tests {
    use clap::Parser;

    use crate::{Cli, Cmd};

    fn parse(args: &'static [&'static str]) -> Cmd {
        // The full debug clap tree exceeds the default test thread stack (HS2-H0MF53).
        std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                Cli::try_parse_from(std::iter::once("hotsheet-cli").chain(args.iter().copied()))
                    .unwrap()
                    .command
            })
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn hs2_xyx602_launch_tool_is_optional_and_trailing_args_stay_the_tools() {
        let Cmd::Launch { tool, args, .. } = parse(&["launch", "--", "--flag", "codex"]) else {
            panic!("launch did not parse as launch");
        };
        assert_eq!(tool, None);
        assert_eq!(args, ["--flag", "codex"]);
        let Cmd::Launch { tool, args, .. } = parse(&["launch", "claude", "--", "--flag"]) else {
            panic!("launch did not parse as launch");
        };
        assert_eq!(tool.as_deref(), Some("claude"));
        assert_eq!(args, ["--flag"]);
    }

    #[test]
    fn hs2_xyx602_trigger_and_work_tool_is_optional() {
        let Cmd::Trigger(trigger) = parse(&["trigger", "--prompt", "hi"]) else {
            panic!("trigger did not parse as trigger");
        };
        assert_eq!(trigger.tool, None);
        let Cmd::Trigger(trigger) = parse(&["trigger", "codex"]) else {
            panic!("trigger did not parse as trigger");
        };
        assert_eq!(trigger.tool.as_deref(), Some("codex"));
        let Cmd::Work(work) = parse(&["work", "--max", "2"]) else {
            panic!("work did not parse as work");
        };
        assert_eq!(work.tool, None);
    }
}
