//! Git-backed ticket, note, attachment, transfer, and people commands.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Args, Subcommand};
use hotsheet_model::{
    Confidence, NoteKind, ProjectTicketRef, ReviewRequest, StartedPhase, Status, Ulid,
    to_file_string,
};
use hotsheet_ticketing::ProviderIdentity;
use hotsheet_ticketing::{
    FsStore, NewTicket, Person, Roster, TicketCollection, TicketPatch, TicketQuery,
    git_connection_id, ops,
};

use crate::{
    Cmd, NoteCmd, confidence_change, default_index_path, now_ts, parse_close_reason,
    parse_confidence_arg, parse_note_kind, parse_priority, parse_review_kind, parse_status_str,
    read_note_input, resolve, validate_note_modifiers,
};

use super::{Ctx, misrouted};

pub(super) fn run(cmd: Cmd, ctx: &Ctx) -> Result<()> {
    let path = &ctx.path;
    let actor = ctx.actor.as_ref();
    match cmd {
        Cmd::ManagedComplete(args) => super::managed_completion::run(args, ctx),
        Cmd::ManagedHandover(args) => super::managed_completion::run_handover(args, ctx),
        Cmd::ManagedAdmission(args) => super::managed_completion::run_admission(args, ctx),
        Cmd::New(args) => cmd_new(actor, path, args),
        Cmd::LinkFollowUp { source, target } => cmd_link_follow_up(path, &source, &target),
        Cmd::Ls { filters } => cmd_ls(path, &filters),
        Cmd::Show { id } => cmd_show(path, &id),
        Cmd::Note {
            command:
                NoteCmd::Doctor {
                    id,
                    note,
                    all,
                    finding,
                    checkout,
                    json,
                },
        } => match (id, all) {
            (Some(_), true) => bail!("note doctor takes a ticket id or --all, not both"),
            (None, false) => bail!("note doctor needs a ticket id, or --all to sweep the store"),
            (Some(id), false) => {
                anyhow::ensure!(finding.is_none(), "--finding requires --all");
                cmd_note_doctor(path, &id, note.as_deref(), json)
            }
            (None, true) => {
                anyhow::ensure!(note.is_none(), "--note cannot be combined with --all");
                match checkout {
                    Some(checkout) => cmd_note_doctor_checkout_sweep(
                        &hotsheet_plugins::hotsheet_home().join("checkouts.json"),
                        &checkout,
                        finding.as_deref(),
                        json,
                    ),
                    None => cmd_note_doctor_sweep(path, finding.as_deref(), json),
                }
            }
        },
        Cmd::Batch { ids, update } => cmd_batch(actor, path, &ids, update),
        Cmd::DeleteNote { id, note_id } => cmd_delete_note(path, &id, &note_id),
        Cmd::Attach(args) => cmd_attach(path, args),
        Cmd::AttachmentRename {
            id,
            attachment,
            filename,
        } => cmd_attachment_rename(path, &id, &attachment, &filename),
        Cmd::AttachmentDelete { id, attachment } => cmd_attachment_delete(path, &id, &attachment),
        Cmd::AttachmentMetadata {
            id,
            attachments,
            file,
        } => cmd_attachment_metadata(path, &id, &attachments, &file),
        Cmd::Annotate {
            id,
            attachment,
            file,
            clear,
            json,
        } => cmd_annotate(path, &id, &attachment, file.as_deref(), clear, json, actor),
        Cmd::AttachmentActor {
            id,
            attachment_ids,
            actor_role,
            actor_id,
            actor_name,
        } => cmd_attachment_actor(
            path,
            &id,
            &attachment_ids,
            &actor_role,
            actor_id,
            actor_name,
        ),
        Cmd::Edit { id, update } => cmd_edit(actor, path, &id, TicketEdit::prepare(update)?, false),
        Cmd::Close {
            id,
            reason,
            duplicate_of,
            commits,
            no_commit,
        } => cmd_close(
            actor,
            path,
            &id,
            &reason,
            duplicate_of,
            &hotsheet_ticketing::completion_remote::CommitClaim { commits, no_commit },
        ),
        Cmd::Restore { id } => cmd_restore(path, &id),
        Cmd::Copy { id, to } => cmd_copy(path, &id, &to),
        Cmd::Move { id, to, yes } => cmd_move(path, &id, &to, yes),
        Cmd::Assign {
            id,
            to,
            clear,
            review,
            remove_review,
        } => cmd_assign(path, &id, to, clear, review, &remove_review),
        Cmd::People { cmd } => cmd_people(path, cmd),
        Cmd::Read { id } => cmd_read(path, &id),
        Cmd::Groups { json, all } => super::groups::cmd_groups(path, json, all),
        Cmd::TicketGroup { cmd } => super::groups::cmd_group(path, cmd),
        Cmd::Milestones { json, all } => super::milestones::cmd_milestones(path, json, all),
        Cmd::Milestone { cmd } => super::milestones::cmd_milestone(path, cmd),
        Cmd::ConfidenceReport { json } => cmd_confidence_report(path, json),
        Cmd::PhaseReport { since, until, json } => {
            cmd_phase_report(path, since.as_deref(), until.as_deref(), json)
        }
        Cmd::Digest { since, until, json } => cmd_digest(path, &since, until.as_deref(), json),
        Cmd::Metrics {
            action: Some(action),
            ..
        } => super::usage_reroute::run(action),
        Cmd::Metrics {
            action: None,
            refresh_codex,
            roll_up,
            prune_before,
            team,
        } => cmd_metrics(path, refresh_codex, roll_up, prune_before, team),
        Cmd::Reprice {
            apply,
            rebuild_ledger,
            json,
        } => cmd_reprice(path, apply, rebuild_ledger, json),
        _ => misrouted("tickets"),
    }
}

pub(crate) fn cmd_new(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    path: &PathBuf,
    args: NewArgs,
) -> Result<()> {
    let NewArgs {
        title,
        title_flag,
        category,
        priority,
        details,
        up_next,
        tags,
        blocked_by,
        follow_up_to,
        project,
        group,
        milestone,
        due,
        on_behalf_of,
    } = args;
    let created_by = super::providers::creator(actor, on_behalf_of.as_deref())?;
    let priority = priority.as_str();
    let title = title
        .or(title_flag)
        .context("a title is required (positional or --title)")?;
    let store = FsStore::open(path)?;
    let prefix = store.metadata()?.ticket_prefix;
    let blocked_by = ops::resolve_blockers(&store, None, &blocked_by)?;
    let group = super::groups::resolve_for_store(&store, group.map(Some))?.flatten();
    let milestone = super::milestones::resolve_link(&store, milestone.map(Some))?.flatten();
    let source = follow_up_to
        .as_deref()
        .map(|id| resolve(&store, id))
        .transpose()?;
    let project = if source.is_some() {
        let requested = project.context(
            "--project is required with --follow-up-to to preserve a qualified ticket identity",
        )?;
        let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            hotsheet_plugins::hotsheet_home().join("checkouts.json"),
        )
        .resolve(&requested)
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        let connection = git_connection_id(&store);
        if !checkout
            .sources
            .iter()
            .any(|item| item.is_native_store() && item.connection_id == connection)
        {
            bail!("--project must identify a checkout linked to this ticket store");
        }
        Some(checkout.id)
    } else {
        None
    };
    let ticket = ops::create_by(
        &store,
        Ulid::new(),
        &prefix,
        now_ts(),
        NewTicket {
            group,
            milestone,
            due_on: due,
            title,
            category,
            priority: parse_priority(priority)?,
            status: Status::NotStarted,
            details: details.unwrap_or_default(),
            tags,
            up_next,
            blocked_by,
        },
        created_by,
    )?;
    println!(
        "Created {} ({})",
        ticket.slug,
        store.ticket_path(&ticket.id).display()
    );
    if let (Some(source), Some(project_id)) = (source, project) {
        let target = ProjectTicketRef {
            project_id,
            connection_id: git_connection_id(&store),
            native_id: ticket.id.to_string(),
        };
        if let Err(error) = ops::add_follow_up(&store, &source.id, target.clone(), now_ts()) {
            eprintln!(
                "Warning: follow-up target {} was created, but its source link was not saved: {error}. Repair only the link with `hotsheet-cli -C {} link-follow-up {} {}`.",
                ticket.slug,
                path.display(),
                source.slug,
                target.qualified()
            );
        }
    }
    Ok(())
}

pub(crate) fn cmd_link_follow_up(path: &PathBuf, source: &str, target: &str) -> Result<()> {
    let store = FsStore::open(path)?;
    let source = resolve(&store, source)?;
    let target = ProjectTicketRef::from_qualified(target)
        .context("target must be a qualified @project/connection:native ticket reference")?;
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_plugins::hotsheet_home().join("checkouts.json"),
    )
    .resolve_source(&target.project_id, &target.connection_id)
    .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    ops::add_follow_up(&store, &source.id, target.clone(), now_ts())?;
    println!("Linked {} to {}", source.slug, target.qualified());
    Ok(())
}

pub(crate) fn cmd_ls(path: &PathBuf, f: &LsFilters) -> Result<()> {
    let store = FsStore::open(path)?;
    let index = hotsheet_index::Index::open_reconciled(&default_index_path(&store)?, &store)?;
    // `me` in a person filter → this store's git user.email; an unresolvable `me` errors
    // rather than silently matching everyone (HS2-TCDTCH, docs/10 §10.3).
    let resolve_person = |v: &Option<String>| -> Result<Option<String>> {
        match v {
            None => Ok(None),
            Some(raw) if raw.eq_ignore_ascii_case(hotsheet_ticketing::ME) => {
                hotsheet_ticketing::current_user_email(path)
                    .map(Some)
                    .ok_or_else(|| anyhow::anyhow!("cannot resolve 'me': no git user.email set"))
            }
            Some(raw) => Ok(Some(raw.clone())),
        }
    };
    let page_after = match &f.page_after {
        Some(s) => Some(
            index
                .resolve_id(s)?
                .ok_or_else(|| anyhow::anyhow!("page-after: no ticket '{s}'"))?,
        ),
        None => None,
    };
    let query = TicketQuery {
        // Validate enum filters up front so a typo errors instead of matching none.
        status: f.status.as_deref().map(parse_status_str).transpose()?,
        collection: f.collection,
        priority: f.priority.as_deref().map(parse_priority).transpose()?,
        category: f.category.clone(),
        tags: f.tags.clone(),
        text: f.text.clone(),
        up_next_only: f.up_next,
        open_only: f.open,
        close_reason: f
            .close_reason
            .as_deref()
            .map(parse_close_reason)
            .transpose()?,
        closed: f.closed.then_some(true),
        assignee: resolve_person(&f.assignee)?,
        review_requested: resolve_person(&f.review_requested)?,
        review_by: resolve_person(&f.review_by)?,
        needs_review: f.needs_review.then_some(true),
        ai_created: f.ai_created.then_some(true),
        claimed: f.claimed_filter(),
        blocked: f.blocked_filter(),
        lifecycles: hotsheet_ticketing::parse_lifecycle_list(&f.lifecycles.join(","))
            .map_err(|error| anyhow::anyhow!(error))?,
        group: f.group.clone(),
        group_ids: match f.group.as_deref() {
            Some(input) => super::groups::filter_ids(&FsStore::open(path)?, input)?,
            None => Vec::new(),
        },
        has_group: f.has_group_filter(),
        milestone_ids: f
            .milestone
            .as_deref()
            .map(|input| super::milestones::filter_ids(&store, input)),
        has_milestone: f.has_milestone_filter(),
        due_before: f
            .due_before
            .as_deref()
            .map(hotsheet_model::validate_due_on)
            .transpose()?,
        due_milestone_ids: f
            .due_before
            .as_deref()
            .map(|date| super::milestones::due_milestone_ids(&store, date.trim()))
            .unwrap_or_default(),
        created_after: f.created_after.clone(),
        created_before: f.created_before.clone(),
        updated_after: f.updated_after.clone(),
        updated_before: f.updated_before.clone(),
        completed_after: f.completed_after.clone(),
        completed_before: f.completed_before.clone(),
        verified_after: f.verified_after.clone(),
        verified_before: f.verified_before.clone(),
        has_attachment: f.has_attachment.then_some(true),
        has_media_annotation: f.has_media_annotation.then_some(true),
        attachment_patterns: f.attachment_patterns.clone(),
        min_confidence: f.min_confidence,
        max_confidence: f.max_confidence,
        sort: f.sort.parse().map_err(|e: String| anyhow::anyhow!(e))?,
        descending: f.desc,
        limit: f.limit,
        page_after,
        ..Default::default()
    };
    let tickets = index.query(&query)?;

    if tickets.is_empty() {
        println!("(no tickets)");
        return Ok(());
    }
    // Per-user unread state comes from the local (gitignored) overlay (HS2-21).
    let overlay = hotsheet_ticketing::LocalOverlay::new(path.clone());
    // HS2-9KZSD4: grouped rows show the project's group name.
    let group_names = if tickets.iter().any(|t| t.group.is_some()) {
        super::groups::registry_for(&FsStore::open(path)?)
            .map(|registry| registry.names())
            .transpose()?
    } else {
        None
    };
    let milestone_titles = super::milestones::Titles::for_rows(&store, &tickets);
    for t in &tickets {
        let up = if t.up_next { "*" } else { " " };
        let is_unread =
            Ulid::from_string(&t.id)
                .ok()
                .is_some_and(|id| match overlay.last_read(&id) {
                    Ok(None) => true,
                    Ok(Some(read_at)) => t
                        .updated_at
                        .as_deref()
                        .is_none_or(|updated_at| updated_at > read_at.as_str()),
                    Err(_) => false,
                });
        let unread = if is_unread { "●" } else { " " };
        let confidence = t
            .latest_confidence
            .map(|score| format!("  [{score}% confidence]"))
            .unwrap_or_default();
        // HS2-PDSHNN: a grouped ticket names its group; ungrouped rows are unchanged.
        let group = t
            .group
            .as_deref()
            .map(|value| {
                let name = super::groups::display_name(group_names.as_ref(), value);
                format!("  {{{name}}}")
            })
            .unwrap_or_default();
        // HS2-A820C1: a linked ticket names its milestone and its own due date.
        let milestone = t
            .milestone
            .as_deref()
            .map(|id| format!("  [{}]", milestone_titles.title(id)))
            .unwrap_or_default();
        let due = t
            .due_on
            .as_deref()
            .map(|due| format!("  (due {due})"))
            .unwrap_or_default();
        println!(
            "{up}{unread} {:<12} {:<12} {}{group}{milestone}{due}{confidence}",
            t.slug,
            t.status.as_deref().unwrap_or_default(),
            t.title
        );
    }
    Ok(())
}

pub(crate) fn cmd_copy(src_path: &Path, id: &str, to: &Path) -> Result<()> {
    let src = FsStore::open(src_path)?;
    let dest =
        FsStore::open(to).with_context(|| format!("opening destination store {}", to.display()))?;
    let ticket =
        ops::resolve(&src, id)?.ok_or_else(|| anyhow::anyhow!("no ticket matching '{id}'"))?;
    let copied = ops::copy_ticket(&src, &dest, &ticket.id, Ulid::new(), now_ts())?;
    println!(
        "Copied {} → {} in {} (copied_from {})",
        ticket.slug,
        copied.slug,
        to.display(),
        ticket.slug
    );
    Ok(())
}

pub(crate) fn cmd_move(src_path: &Path, id: &str, to: &Path, yes: bool) -> Result<()> {
    let src = FsStore::open(src_path)?;
    let dest =
        FsStore::open(to).with_context(|| format!("opening destination store {}", to.display()))?;
    let ticket =
        ops::resolve(&src, id)?.ok_or_else(|| anyhow::anyhow!("no ticket matching '{id}'"))?;

    // Retention + exposure caveat (docs/02 §2.13) — git never forgets.
    eprintln!(
        "warning: moving {} does NOT remove it from {}'s git history or remote; and moving \
         INTO a shared store exposes it (the sync engine will push it). True purge needs a \
         manual history rewrite.",
        ticket.slug,
        src_path.display()
    );
    if !yes {
        bail!("re-run with --yes to confirm the move (see the retention/exposure warning above)");
    }

    // HS2-TM3JDS: the tombstone names the destination's instance id, never its path.
    let out = ops::move_ticket(&src, &dest, &ticket.id, now_ts())?;
    println!(
        "Moved {} → {} in {} (tombstone left in {})",
        ticket.slug,
        out.moved.slug,
        to.display(),
        src_path.display()
    );
    Ok(())
}

pub(crate) fn cmd_assign(
    path: &Path,
    id: &str,
    to: Vec<String>,
    clear: bool,
    review: Vec<String>,
    remove_review: &[String],
) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket =
        ops::resolve(&store, id)?.ok_or_else(|| anyhow::anyhow!("no ticket matching '{id}'"))?;

    // `--clear` empties the set; otherwise `--to` (if any) replaces it; else leave unchanged.
    let set_assignees = if clear {
        Some(Vec::new())
    } else if !to.is_empty() {
        Some(to)
    } else {
        None
    };

    let now = now_ts();
    let reviews = review
        .iter()
        .map(|spec| {
            let (who, kind) = spec
                .split_once(':')
                .with_context(|| format!("--review expects email:kind, got '{spec}'"))?;
            Ok(ReviewRequest {
                who: who.to_string(),
                kind: parse_review_kind(kind)?,
                by: Ulid::new(),
                at: now.clone(),
                requested_by: None,
            })
        })
        .collect::<Result<Vec<_>>>()?;

    let t = ops::assign_changes(
        &store,
        &ticket.id,
        now,
        set_assignees,
        reviews,
        remove_review,
    )?;
    let names = if t.assignees.is_empty() {
        "(none)".to_string()
    } else {
        t.assignees.join(", ")
    };
    println!(
        "Assigned {} → {names}{}",
        t.slug,
        if t.review_requests.is_empty() {
            String::new()
        } else {
            format!("  ({} review request(s))", t.review_requests.len())
        }
    );
    Ok(())
}

pub(crate) fn cmd_people(path: &Path, cmd: PeopleCmd) -> Result<()> {
    FsStore::open(path)?; // validate it's a store (people.json lives at its root)
    match cmd {
        PeopleCmd::List => {
            let roster = Roster::load(path)?;
            if roster.people.is_empty() {
                println!("(no people)");
            }
            for p in &roster.people {
                println!("{:<32} {}", p.email, p.name.as_deref().unwrap_or(""));
            }
        }
        PeopleCmd::Add {
            email,
            name,
            github,
        } => {
            let mut roster = Roster::load(path)?;
            roster.upsert(Person {
                email: email.clone(),
                name,
                github,
            });
            roster.save(path)?;
            println!("Added {email} to people.json (commit to share it with the team)");
        }
        PeopleCmd::SeedGithub { repo, api_base } => {
            if !repo
                .split_once('/')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('/'))
            {
                bail!("--repo expects owner/name");
            }
            let token = hotsheet_ticketing::KeyRegistry::new(
                hotsheet_plugins::hotsheet_home(),
                hotsheet_ticketing::OsKeychain,
            )
            .get("github")?;
            let agent = hotsheet_http::build(hotsheet_http::config().user_agent("hotsheet2"));
            let get = |url: &str| -> Result<serde_json::Value> {
                let mut response = agent
                    .get(url)
                    .header("Authorization", &format!("Bearer {token}"))
                    .header("Accept", "application/vnd.github+json")
                    .call()
                    .map_err(|e| anyhow::anyhow!("GitHub API: {e}"))?;
                Ok(serde_json::from_str(
                    &response.body_mut().read_to_string()?,
                )?)
            };
            let collaborators = get(&format!(
                "{}/repos/{repo}/collaborators?per_page=100",
                api_base.trim_end_matches('/')
            ))?;
            let mut profiles = Vec::new();
            for login in collaborators
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.get("login").and_then(serde_json::Value::as_str))
            {
                let v = get(&format!("{}/users/{login}", api_base.trim_end_matches('/')))?;
                profiles.push(hotsheet_ticketing::roster::GitHubProfile {
                    login: login.to_owned(),
                    name: v
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                    email: v
                        .get("email")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned),
                });
            }
            let mut roster = Roster::load(path)?;
            let (changed, skipped) =
                hotsheet_ticketing::roster::seed_github_profiles(&mut roster, profiles);
            roster.save(path)?;
            println!(
                "Seeded {changed} people from GitHub; skipped {} without public email{}",
                skipped.len(),
                if skipped.is_empty() {
                    String::new()
                } else {
                    format!(": {}", skipped.join(", "))
                }
            );
        }
    }
    Ok(())
}

pub(crate) fn cmd_read(path: &PathBuf, id: &str) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket =
        ops::resolve(&store, id)?.ok_or_else(|| anyhow::anyhow!("no ticket matching '{id}'"))?;
    hotsheet_ticketing::LocalOverlay::new(path.clone()).mark_read(&ticket.id, &now_ts())?;
    println!("Marked {} read.", ticket.slug);
    Ok(())
}

/// Show the usage/cost rollup for the store (`hotsheet-cli metrics`, docs/14).
pub(crate) fn cmd_metrics(
    path: &Path,
    refresh_codex: bool,
    roll_up: Option<String>,
    prune_before: Option<String>,
    team: bool,
) -> Result<()> {
    use hotsheet_ticketing::metrics;
    let store = FsStore::open(path)?;

    if refresh_codex {
        let worker = std::env::var("HOTSHEET_WORKER_ID").unwrap_or_default();
        let added = metrics::codex_work::capture_current_session(&store, &worker)?;
        eprintln!("Captured {added} Codex Work usage event(s) from this session");
    }

    if let Some(day) = roll_up.as_deref() {
        metrics::roll_up_through(&store, day)?;
        eprintln!("✔ rolled up through {day}");
    }
    if let Some(day) = prune_before.as_deref() {
        let n = metrics::prune_raw_before(&store, day)?;
        eprintln!("✔ pruned {n} settled raw file(s) before {day}");
    }

    // DB-free read path: settled rollup + live tail (or the cross-contributor team sum).
    let r = if team {
        metrics::team_summary(&store)?
    } else {
        metrics::summary_settled(&store)?
    };
    println!(
        "Usage{}: {} events · {} tokens in / {} out · ${:.4} total",
        if team { " (team)" } else { "" },
        r.events,
        r.tokens_in,
        r.tokens_out,
        r.cost_usd
    );
    if !r.by_model.is_empty() {
        println!("By model:");
        for (m, c) in &r.by_model {
            println!("  {m}: ${c:.4}");
        }
    }
    if !r.by_day.is_empty() {
        println!("By day:");
        for (d, c) in &r.by_day {
            println!("  {d}: ${c:.4}");
        }
    }
    Ok(())
}

/// Preview by default; an explicit --apply replaces the local correction projection.
pub(crate) fn cmd_reprice(
    path: &Path,
    apply: bool,
    rebuild_ledger: bool,
    json: bool,
) -> Result<()> {
    use hotsheet_ticketing::metrics::reprice;
    let store = FsStore::open(path)?;
    let report = if apply {
        reprice::apply(&store, rebuild_ledger)?
    } else {
        reprice::preview(&store)?
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        for row in &report.rows {
            let rate = |value: Option<f64>| {
                value.map_or_else(|| "n/a".to_owned(), |value| format!("${value:.4}"))
            };
            println!(
                "{} {} revision {}: ${:.6} -> ${:.6} (delta ${:+.6}); USD/Mtok input ${:.4}, cache read {}, 5m write {}, 1h write {}, output ${:.4}",
                row.event_id,
                row.model,
                row.price_revision,
                row.previous_cost_usd,
                row.effective_cost_usd,
                row.delta_usd,
                row.rate.input_per_mtok,
                rate(row.rate.cache_read_per_mtok),
                rate(row.rate.cache_write_5m_per_mtok),
                rate(row.rate.cache_write_1h_per_mtok),
                row.rate.output_per_mtok,
            );
        }
        println!(
            "{}: {} eligible, {} changed",
            if apply { "Applied" } else { "Preview" },
            report.rows.len(),
            report.changed
        );
    }
    Ok(())
}

pub(crate) fn cmd_show(path: &PathBuf, needle: &str) -> Result<()> {
    let ticket = read_ticket(path, needle)?;
    print!("{}", to_file_string(&ticket));
    Ok(())
}

fn read_ticket(path: &PathBuf, needle: &str) -> Result<hotsheet_model::Ticket> {
    let store = FsStore::open(path)?;
    let ticket = if let Ok(id) = Ulid::from_string(needle) {
        store.read_ticket(&id)?
    } else {
        let index = hotsheet_index::Index::open_reconciled(&default_index_path(&store)?, &store)?;
        let id = index
            .resolve_id(needle)?
            .with_context(|| format!("no ticket matching '{needle}'"))?;
        store.read_ticket(&id)?
    };
    Ok(ticket)
}

fn cmd_note_doctor(path: &PathBuf, needle: &str, note: Option<&str>, json: bool) -> Result<()> {
    let ticket = read_ticket(path, needle)?;
    let note_id = note.map(Ulid::from_string).transpose()?;
    if let Some(id) = note_id {
        anyhow::ensure!(
            ticket.notes.iter().any(|candidate| candidate.id == id),
            "note '{id}' not found"
        );
    }
    let report = hotsheet_model::note_doctor::diagnose_notes(&ticket, note_id);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
    } else if report.findings.is_empty() {
        println!("No note findings.");
    } else {
        for finding in report.findings {
            println!(
                "{} {}: {} {}",
                finding.note_id, finding.id, finding.description, finding.proposed_operation
            );
        }
    }
    Ok(())
}

/// The store-wide sweep (HS2-AYSFZ1): read only the open ticket files the index lists.
fn cmd_note_doctor_sweep(path: &Path, finding: Option<&str>, json: bool) -> Result<()> {
    // Validate the filter before opening the index so a typo fails fast.
    hotsheet_model::note_doctor::parse_finding_filter(finding)?;
    let store = FsStore::open(path)?;
    let index = hotsheet_index::Index::open_reconciled(&default_index_path(&store)?, &store)?;
    let tickets = hotsheet_index::read_listed_tickets(&store, &index.open_ticket_ids()?)?;
    let sweep = hotsheet_model::note_doctor::sweep_notes(&tickets, finding)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&sweep)?);
        return Ok(());
    }
    if sweep.tickets.is_empty() {
        println!(
            "No note findings in {} open tickets.",
            sweep.tickets_scanned
        );
        return Ok(());
    }
    for ticket in &sweep.tickets {
        println!("{} {}", ticket.slug, ticket.title);
        for finding in &ticket.findings {
            println!(
                "  {} {}: {} {}",
                finding.note_id, finding.id, finding.description, finding.proposed_operation
            );
        }
    }
    println!(
        "{} of {} open tickets have note findings.",
        sweep.tickets.len(),
        sweep.tickets_scanned
    );
    Ok(())
}

/// The checkout-wide sweep (HS2-ZD72B0): every Markdown/Git store linked to the checkout
/// is swept through its index; other providers and unreadable stores are listed, not skipped.
fn cmd_note_doctor_checkout_sweep(
    registry: &Path,
    reference: &str,
    finding: Option<&str>,
    json: bool,
) -> Result<()> {
    hotsheet_model::note_doctor::parse_finding_filter(finding)?;
    let checkout = hotsheet_ticketing::checkouts::CheckoutRegistry::new(registry)
        .resolve(reference)
        .with_context(|| format!("resolving checkout '{reference}'"))?;
    let sweep = hotsheet_ticketing::note_doctor_checkout::sweep_checkout_notes(
        &checkout.id,
        &checkout.sources,
        finding,
        |source| {
            let read = || -> Result<Vec<hotsheet_model::Ticket>> {
                let store = FsStore::open(Path::new(&source.locator))?;
                let index =
                    hotsheet_index::Index::open_reconciled(&default_index_path(&store)?, &store)?;
                Ok(hotsheet_index::read_listed_tickets(
                    &store,
                    &index.open_ticket_ids()?,
                )?)
            };
            read().map_err(|error| format!("linked Git store could not be read: {error:#}"))
        },
    )?;
    if json {
        println!("{}", serde_json::to_string_pretty(&sweep)?);
        return Ok(());
    }
    for ticket in &sweep.tickets {
        println!(
            "{} {} [{}]",
            ticket.ticket.slug, ticket.ticket.title, ticket.connection_id
        );
        for finding in &ticket.ticket.findings {
            println!(
                "  {} {}: {} {}",
                finding.note_id, finding.id, finding.description, finding.proposed_operation
            );
        }
    }
    for source in &sweep.sources {
        match &source.reason {
            None => println!(
                "Source {} ({}): {} open tickets scanned.",
                source.connection_id, source.provider, source.tickets_scanned
            ),
            Some(reason) => println!(
                "Source {} ({}): {}: {reason}.",
                source.connection_id,
                source.provider,
                match source.status {
                    hotsheet_ticketing::note_doctor_checkout::SourceSweepStatus::Unavailable =>
                        "unavailable",
                    _ => "unsupported",
                }
            ),
        }
    }
    println!(
        "{} of {} open tickets have note findings.",
        sweep.tickets.len(),
        sweep.tickets_scanned
    );
    Ok(())
}

pub(crate) fn cmd_attach(path: &PathBuf, args: AttachArgs) -> Result<()> {
    let AttachArgs {
        id,
        files,
        json,
        batch_id,
        batch_label,
        actor_role,
        actor_id,
        actor_name,
        purpose,
    } = args;
    let (needle, files) = (id.as_str(), files.as_slice());
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, needle)?;
    let batch_id = Some(batch_id.unwrap_or_else(|| format!("batch-{}", Ulid::new())));
    let role = actor_role
        .or_else(|| std::env::var("HOTSHEET_ACTOR_ROLE").ok())
        .unwrap_or_else(|| "unknown".into());
    let role = parse_attachment_actor_role(&role)?;
    let purpose = purpose
        .as_deref()
        .map(|value| {
            value.parse::<hotsheet_model::AttachmentPurpose>().map_err(|_| {
                anyhow::anyhow!(
                    "--purpose must be problem_evidence, correctness_evidence, reference, or other"
                )
            })
        })
        .transpose()?;
    let actor = Some(hotsheet_model::AttachmentActor {
        identity: actor_id.or_else(|| std::env::var("HOTSHEET_ACTOR_ID").ok()),
        display_name: actor_name,
        role,
    });
    let mut attached = Vec::new();
    for file in files {
        let filename = file
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| anyhow::anyhow!("attachment path has no UTF-8 filename"))?;
        let bytes = std::fs::read(file)?;
        let attachment_id = Ulid::new();
        let (updated, written) = store.write_attachment_with_metadata(
            &ticket.id,
            attachment_id,
            now_ts(),
            filename,
            &bytes,
            hotsheet_model::AttachmentMetadata {
                batch_id: batch_id.clone(),
                batch_label: batch_label.clone(),
                actor: actor.clone(),
                purpose,
            },
        )?;
        let filename = updated
            .attachments
            .iter()
            .find(|attachment| attachment.id == attachment_id)
            .map(|attachment| attachment.filename.as_str())
            .unwrap_or(filename);
        if !json {
            println!("Attached {}", ops::attachment_reference(None, filename));
            println!(
                "Durable attachment id: {attachment_id} ({})",
                written.display()
            );
        }
        attached.push(serde_json::json!({"id": attachment_id.to_string(), "filename": filename}));
    }
    if json {
        println!("{}", serde_json::to_string(&attached)?);
    }
    Ok(())
}

pub(crate) fn cmd_attachment_rename(
    path: &Path,
    id: &str,
    attachment: &str,
    filename: &str,
) -> Result<()> {
    if filename.trim().is_empty() {
        bail!("filename is required");
    }
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let attachment_id = Ulid::from_string(attachment)
        .with_context(|| format!("invalid attachment ULID '{attachment}'"))?;
    let updated = store.rename_attachment(&ticket.id, &attachment_id, now_ts(), filename)?;
    println!("{}", serde_json::to_string_pretty(&updated)?);
    Ok(())
}

pub(crate) fn cmd_attachment_delete(path: &Path, id: &str, attachment: &str) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let attachment_id = Ulid::from_string(attachment)
        .with_context(|| format!("invalid attachment ULID '{attachment}'"))?;
    let updated = store.remove_attachment(&ticket.id, &attachment_id, now_ts())?;
    println!("{}", serde_json::to_string_pretty(&updated)?);
    Ok(())
}

pub(crate) fn cmd_attachment_metadata(
    path: &Path,
    id: &str,
    attachments: &[String],
    file: &Path,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let mut content = String::new();
    if file == Path::new("-") {
        std::io::stdin().read_to_string(&mut content)?;
    } else {
        content = std::fs::read_to_string(file)
            .with_context(|| format!("reading attachment metadata {}", file.display()))?;
    }
    let metadata: hotsheet_model::AttachmentMetadata = serde_json::from_str(&content)?;
    metadata.validate().map_err(anyhow::Error::msg)?;
    let mut seen = HashSet::new();
    let ids = attachments
        .iter()
        .map(|raw| {
            let id = Ulid::from_string(raw)
                .with_context(|| format!("invalid attachment ULID '{raw}'"))?;
            if !seen.insert(id) {
                bail!("attachment ids must be unique");
            }
            Ok(id)
        })
        .collect::<Result<Vec<_>>>()?;
    let updated = store.set_attachment_metadata(&ticket.id, &ids, metadata, now_ts())?;
    println!("{}", serde_json::to_string_pretty(&updated)?);
    Ok(())
}

pub(crate) fn cmd_annotate(
    path: &PathBuf,
    needle: &str,
    attachment: &str,
    file: Option<&Path>,
    clear: bool,
    json: bool,
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, needle)?;
    let matches = ticket
        .attachments
        .iter()
        .filter(|item| item.id.to_string() == attachment || item.filename == attachment)
        .collect::<Vec<_>>();
    let [target] = matches.as_slice() else {
        bail!("attachment '{attachment}' must identify one attachment on {needle}");
    };
    let annotations: Vec<hotsheet_model::MediaAnnotation> = if clear {
        Vec::new()
    } else {
        let file = file.context("--file is required unless --clear is set")?;
        let input = if file == Path::new("-") {
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            input
        } else {
            std::fs::read_to_string(file)?
        };
        let value: serde_json::Value = serde_json::from_str(&input)?;
        let value = value.get("annotations").cloned().unwrap_or(value);
        serde_json::from_value(value)?
    };
    let updated = store.set_attachment_annotations_with_activity(
        &ticket.id,
        &target.id,
        annotations,
        hotsheet_ticketing::actor::note_actor(actor),
        Ulid::new(),
        now_ts(),
    )?;
    let result = updated
        .attachments
        .iter()
        .find(|item| item.id == target.id)
        .context("updated attachment missing")?;
    if json {
        println!("{}", serde_json::to_string(result)?);
    } else {
        println!(
            "Updated annotations for {} ({})",
            result.filename, result.id
        );
    }
    Ok(())
}

pub(crate) fn cmd_attachment_actor(
    path: &PathBuf,
    needle: &str,
    attachment_ids: &[String],
    actor_role: &str,
    actor_id: Option<String>,
    actor_name: Option<String>,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, needle)?;
    let role = parse_attachment_actor_role(actor_role)?;
    let actor = Some(hotsheet_model::AttachmentActor {
        identity: actor_id.or_else(|| std::env::var("HOTSHEET_ACTOR_ID").ok()),
        display_name: actor_name,
        role,
    });
    let attachment_ids = attachment_ids
        .iter()
        .map(|id| Ulid::from_string(id).with_context(|| format!("invalid attachment id {id}")))
        .collect::<Result<Vec<_>>>()?;
    for id in &attachment_ids {
        if !ticket
            .attachments
            .iter()
            .any(|attachment| &attachment.id == id)
        {
            bail!("attachment {id} does not belong to {}", ticket.slug);
        }
    }
    // Preserve grouping and purpose while correcting provenance. The store method applies
    // one metadata value set, so update attachments individually when their metadata differs.
    for id in &attachment_ids {
        let attachment = ticket
            .attachments
            .iter()
            .find(|attachment| &attachment.id == id)
            .unwrap();
        store.set_attachment_metadata(
            &ticket.id,
            &[*id],
            hotsheet_model::AttachmentMetadata {
                batch_id: attachment.batch_id.clone(),
                batch_label: attachment.batch_label.clone(),
                actor: actor.clone(),
                purpose: attachment.purpose,
            },
            now_ts(),
        )?;
        println!("Updated attachment {id} actor to {actor_role}");
    }
    Ok(())
}

/// The ticket's blocker set after `--remove-blocked-by`, then `--add-blocked-by`
/// (HS2-CHH28E). Removal matches a slug or ULID that resolves, or the raw ULID of a blocker
/// that no longer exists. Kept blockers stay as stored; additions pass the shared
/// self-block and dependency-cycle checks.
fn adjusted_blockers(
    store: &FsStore,
    ticket: &hotsheet_model::Ticket,
    add: &[String],
    remove: &[String],
) -> Result<Vec<Ulid>> {
    let mut removed = Vec::with_capacity(remove.len());
    for needle in remove {
        removed.push(match ops::resolve(store, needle)? {
            Some(found) => found.id,
            None => Ulid::from_string(needle)
                .map_err(|_| anyhow::anyhow!("no ticket matching '{needle}'"))?,
        });
    }
    let mut ids: Vec<Ulid> = ticket
        .blocked_by
        .iter()
        .filter(|id| !removed.contains(id))
        .copied()
        .collect();
    for id in ops::resolve_blockers(store, Some(&ticket.id), add)? {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    Ok(ids)
}

pub(crate) fn cmd_edit(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    path: &PathBuf,
    id: &str,
    edit: TicketEdit,
    quiet: bool,
) -> Result<()> {
    let TicketEdit {
        title,
        details,
        category,
        priority,
        status,
        started_phase,
        clear_started_phase,
        tags,
        blocked_by,
        clear_blocked_by,
        add_blocked_by,
        remove_blocked_by,
        blocked_reason,
        clear_blocked_reason,
        group,
        group_resolved,
        milestone,
        milestone_resolved,
        due_on,
        up_next,
        no_up_next,
        note,
        note_kind,
        note_summary,
        response_to,
        note_confidence,
        edit_note,
        commit_claim,
    } = edit;
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let edit_note = edit_note
        .map(|note_id| {
            Ulid::from_string(&note_id)
                .map_err(|_| anyhow::anyhow!("invalid note ULID '{note_id}'"))
        })
        .transpose()?;
    if let Some(note_id) = edit_note
        && !ticket.notes.iter().any(|note| note.id == note_id)
    {
        bail!("note '{note_id}' was not found on ticket '{}'", ticket.slug);
    }
    // HS2-J4G9GB: an invalid existing-note link refuses the edit before any field writes.
    if let (Some(note_id), Some(Some(request_id))) = (edit_note, response_to.as_ref()) {
        ops::validate_note_response_link(&ticket, &note_id, note_kind, request_id)?;
    }
    let up_next = if up_next {
        Some(true)
    } else if no_up_next {
        Some(false)
    } else {
        None
    };
    // Present (non-empty) --blocked-by replaces the set; --clear-blocked-by empties it;
    // neither leaves it unchanged.
    let blocked_by = if clear_blocked_by {
        Some(Vec::new())
    } else if !add_blocked_by.is_empty() || !remove_blocked_by.is_empty() {
        Some(adjusted_blockers(
            &store,
            &ticket,
            &add_blocked_by,
            &remove_blocked_by,
        )?)
    } else if blocked_by.is_empty() {
        None
    } else {
        Some(ops::resolve_blockers(
            &store,
            Some(&ticket.id),
            &blocked_by,
        )?)
    };
    let group = if group_resolved {
        group
    } else {
        super::groups::resolve_for_store(&store, group)?
    };
    let milestone = if milestone_resolved {
        milestone
    } else {
        super::milestones::resolve_link(&store, milestone)?
    };
    let patch = TicketPatch {
        group,
        milestone,
        due_on,
        actor: hotsheet_ticketing::actor::note_actor(actor),
        title,
        details,
        category,
        priority: priority.as_deref().map(parse_priority).transpose()?,
        status: status.as_deref().map(parse_status_str).transpose()?,
        started_phase: if clear_started_phase {
            Some(None)
        } else {
            started_phase
                .as_deref()
                .map(parse_started_phase)
                .transpose()?
                .map(Some)
        },
        tags: (!tags.is_empty()).then_some(tags),
        up_next,
        blocked_by,
        follow_ups: None,
        blocked_reason: if clear_blocked_reason {
            Some(None)
        } else {
            blocked_reason.map(Some)
        },
    };
    // Role-specific rules run before any write (HS2-RD4M29).
    let note = note.filter(|t| !t.is_empty());
    let scores_now = match &edit_note {
        Some(_) => matches!(note_confidence, Some(Some(_))),
        None => note.is_some() && note_confidence.flatten().is_some(),
    };
    let completes = hotsheet_ticketing::actor::completes(ticket.status, patch.status);
    hotsheet_ticketing::actor::check_completion(
        actor,
        &ticket.slug,
        completes,
        scores_now || hotsheet_ticketing::actor::scored_in_current_cycle(&ticket),
    )?;
    let remote = check_remote_commits(actor, completes, &ticket.slug, path, &commit_claim)?;
    let mut updated = ops::update(&store, &ticket.id, now_ts(), patch)?;
    if let Some(recorded) = hotsheet_ticketing::completion_remote::record(
        &store,
        &updated.id,
        now_ts(),
        actor,
        &remote,
    )? {
        updated = recorded;
    }
    let mut warnings = note
        .as_deref()
        .map(|text| ops::attachment_reference_warnings(&store, &updated, text))
        .unwrap_or_default();
    // HS2-K6KG1T: an edit that ends a claim says so instead of a bare "Updated".
    warnings.extend(ops::claim_released_by_edit_notice(&ticket, &updated));
    let mut written_note = None;
    let mut appended_note = None;
    if let Some(note_id) = edit_note {
        let edit = ops::NoteEditInput {
            kind: note_kind,
            text: note,
            summary: note_summary,
            confidence: note_confidence,
            actor: hotsheet_ticketing::actor::note_actor(actor),
            allow_feedback_prompt_edit: false,
            response_to,
        };
        if !edit.is_empty() {
            updated = ops::edit_note_with_metadata(&store, &ticket.id, &note_id, now_ts(), edit)?;
            written_note = Some(note_id);
        }
    } else if let Some(text) = note {
        let note_id = Ulid::new();
        written_note = Some(note_id);
        if note_kind.is_none_or(|kind| kind == NoteKind::Regular) {
            appended_note = Some(note_id);
        }
        updated = ops::add_note_with_metadata(
            &store,
            &ticket.id,
            note_id,
            now_ts(),
            note_kind.unwrap_or(NoteKind::Regular),
            ops::NoteMetadataInput {
                kind_explicit: note_kind.is_some(),
                human_edited: false,
                summary: note_summary.flatten(),
                confidence: note_confidence.flatten(),
                actor: hotsheet_ticketing::actor::note_actor(actor),
                ai_feedback: None,
                response_to: response_to.flatten(),
            },
            text,
        )?;
    }
    // HS2-C1CFSH: an explicit regular note never opens a request; say so.
    warnings.extend(
        written_note
            .into_iter()
            .flat_map(|id| ops::note_feedback_marker_warning(&updated, &id)),
    );
    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    // HS2-XG3RP6: a person's note reaches an AI session through a running server, which
    // routes it with the app's rules; the CLI says where it went.
    let delivery = appended_note
        .filter(|_| super::feedback_notify::may_notify(actor, &updated))
        .map(|note_id| {
            let cwd = std::env::current_dir().unwrap_or_else(|_| path.clone());
            super::feedback_notify::route_saved_note(path, &cwd, &updated, note_id)
        });
    if !quiet {
        println!("Updated {}", updated.slug);
        if let Some(delivery) = delivery {
            println!("{delivery}");
        }
        if let Some(nudge) = completion_phase_nudge(ticket.status, &updated) {
            eprintln!("{nudge}");
        }
    }
    Ok(())
}

/// HS2-JS7E61: completing a ticket whose phase history skipped `working` or
/// `initial_testing` gets a reminder, since `phase-report` measures those phases. Tickets
/// that never recorded a phase, and edits that do not complete, stay silent. The same
/// reminder reaches MCP and HTTP callers (HS2-8N7QZ2).
fn completion_phase_nudge(before: Status, updated: &hotsheet_model::Ticket) -> Option<String> {
    if before == Status::Completed {
        return None;
    }
    hotsheet_ticketing::phase_report::ticket_completion_phase_reminder(updated)
}

pub(crate) fn cmd_batch(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    path: &PathBuf,
    ids: &[String],
    update: TicketEditArgs,
) -> Result<()> {
    let mut edit = TicketEdit::prepare(update)?;
    // HS2-PDSHNN, HS2-9KZSD4: resolve the group once for the whole selection.
    if matches!(edit.group, Some(Some(_))) {
        let store = FsStore::open(path)?;
        edit.group = super::groups::resolve_for_store(&store, edit.group.take())?;
        edit.group_resolved = true;
    }
    // HS2-A820C1: resolve the milestone once too, so an unknown title writes nothing.
    if matches!(edit.milestone, Some(Some(_))) {
        let store = FsStore::open(path)?;
        edit.milestone = super::milestones::resolve_link(&store, edit.milestone.take())?;
        edit.milestone_resolved = true;
    }
    let mut updated = Vec::new();
    let mut errors = Vec::new();
    for id in ids {
        match cmd_edit(actor, path, id, edit.clone(), true) {
            Ok(()) => updated.push(resolve(&FsStore::open(path)?, id)?.slug),
            Err(error) => errors.push(serde_json::json!({
                "id": id,
                "message": error.to_string(),
            })),
        }
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "updated": updated,
            "errors": errors,
        }))?
    );
    Ok(())
}

pub(crate) fn cmd_delete_note(path: &Path, id: &str, note_id: &str) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let note_id =
        Ulid::from_string(note_id).map_err(|_| anyhow::anyhow!("invalid note ULID '{note_id}'"))?;
    ops::delete_note(&store, &ticket.id, &note_id, now_ts())?;
    println!("Deleted note {note_id} from {}", ticket.slug);
    Ok(())
}

pub(crate) fn cmd_confidence_report(path: &Path, json: bool) -> Result<()> {
    let store = FsStore::open(path)?;
    let tickets = store.list_tickets_resilient()?.tickets;
    let report = hotsheet_ticketing::calibration::calibration(&tickets);
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "Completion confidence calibration: {} completions, {} scored",
        report.completions, report.scored
    );
    println!(
        "{:<11} {:>6} {:>11} {:>8} {:>8} {:>7} {:>11} {:>9}",
        "band", "range", "completions", "verified", "reopened", "pending", "reopen-rate", "mean"
    );
    for band in &report.bands {
        let rate = band
            .reopen_rate
            .map(|rate| format!("{:.0}%", rate * 100.0))
            .unwrap_or_else(|| "-".into());
        let mean = band
            .mean_confidence
            .map(|mean| format!("{mean:.1}"))
            .unwrap_or_else(|| "-".into());
        println!(
            "{:<11} {:>6} {:>11} {:>8} {:>8} {:>7} {:>11} {:>9}",
            band.band,
            band.range,
            band.completions,
            band.verified,
            band.reopened,
            band.pending,
            rate,
            mean
        );
    }
    println!(
        "Reopen rate counts resolved completions only (verified or reopened). A well-calibrated \
         rubric reopens less as the band rises."
    );
    Ok(())
}

/// A `--since`/`--until` bound: a `YYYY-MM-DD` day (midnight UTC) or an RFC 3339 instant.
fn report_bound(flag: &str, raw: &str) -> Result<hotsheet_model::Timestamp> {
    hotsheet_ticketing::phase_report::parse_report_bound(flag, raw).map_err(anyhow::Error::from)
}

/// A digest bound: `24h`/`7d` before now, or a day or instant as `report_bound` reads it.
fn digest_bound(flag: &str, raw: &str, now: time::OffsetDateTime) -> Result<time::OffsetDateTime> {
    let raw = raw.trim();
    let relative = raw
        .strip_suffix('h')
        .map(|n| (n, 3600))
        .or_else(|| raw.strip_suffix('d').map(|n| (n, 86_400)));
    if let Some((count, unit)) = relative
        && let Ok(count) = count.parse::<i64>()
    {
        if count <= 0 {
            anyhow::bail!("{flag} must be a positive span such as 24h or 7d");
        }
        return Ok(now - time::Duration::seconds(count * unit));
    }
    report_bound(flag, raw)?
        .instant()
        .with_context(|| format!("{flag} is not a valid day or instant: {raw}"))
}

/// HS2-JK134R: the finished main CI runs in `[since, until)` that checkouts linking the store
/// reported, read from the server's machine-local CI status cache (never from a provider).
/// No cache, or no linked checkout, lists none.
fn cached_main_ci(
    store_root: &Path,
    since: time::OffsetDateTime,
    until: time::OffsetDateTime,
) -> Vec<hotsheet_index::digest::DigestCiRun> {
    let home = hotsheet_ticketing::machine_home::hotsheet_home();
    let Ok(bytes) = std::fs::read(home.join("ci-status.json")) else {
        return Vec::new();
    };
    let cache = hotsheet_index::digest::parse_ci_cache(&bytes);
    let canonical =
        |path: &Path| hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let store = canonical(store_root);
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let linked: Vec<String> = registry
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter(|checkout| {
            checkout
                .sources
                .iter()
                .filter(|source| source.is_native_store())
                .map(|source| source.locator.as_str())
                .chain(checkout.stores.iter().map(String::as_str))
                .chain(std::iter::once(checkout.root.as_str()))
                .any(|path| canonical(Path::new(path)) == store)
        })
        .map(|checkout| checkout.id)
        .collect();
    hotsheet_index::digest::main_ci_runs(&cache, &linked, since, until)
}

/// `hotsheet-cli digest` (HS2-D33WPH): the store's activity digest for `[since, until)`.
pub(crate) fn cmd_digest(path: &Path, since: &str, until: Option<&str>, json: bool) -> Result<()> {
    let now = time::OffsetDateTime::now_utc();
    let since = digest_bound("--since", since, now)?;
    let until = until
        .map(|raw| digest_bound("--until", raw, now))
        .transpose()?
        .unwrap_or(now);
    if since >= until {
        anyhow::bail!("--since must be before --until");
    }
    let store = FsStore::open(path)?;
    let index = hotsheet_index::Index::open_reconciled(&default_index_path(&store)?, &store)?;
    let mut digest = hotsheet_index::digest::build(&index, &store, since, until)?;
    digest.main_ci = cached_main_ci(store.root(), since, until);
    if json {
        println!("{}", serde_json::to_string_pretty(&digest)?);
    } else {
        let project = store.root().file_name().map_or_else(
            || "this store".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        print!("{}", hotsheet_index::digest::render_text(&digest, &project));
    }
    Ok(())
}

pub(crate) fn cmd_phase_report(
    path: &Path,
    since: Option<&str>,
    until: Option<&str>,
    json: bool,
) -> Result<()> {
    use hotsheet_ticketing::phase_report::{format_duration, phase_report};
    let since = since.map(|raw| report_bound("--since", raw)).transpose()?;
    let until = until.map(|raw| report_bound("--until", raw)).transpose()?;
    let store = FsStore::open(path)?;
    let tickets = store.list_tickets_resilient()?.tickets;
    let report = phase_report(
        &tickets,
        since.as_ref(),
        until.as_ref(),
        time::OffsetDateTime::now_utc(),
    );
    if json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    let range = match (&report.since, &report.until) {
        (None, None) => "all time".to_string(),
        (since, until) => format!(
            "{} to {}",
            since.as_deref().unwrap_or("the start"),
            until.as_deref().unwrap_or("now")
        ),
    };
    println!(
        "Phase durations: {} completed tickets ({range}), {} with phase history",
        report.completed_tickets, report.tickets_with_phases
    );
    println!(
        "{:<16} {:>7}  {:>8} {:>8} {:>8}  {:>8} {:>8} {:>8}",
        "phase", "tickets", "median", "p75", "p90", "active", "p75", "p90"
    );
    for row in &report.phases {
        println!(
            "{:<16} {:>7}  {:>8} {:>8} {:>8}  {:>8} {:>8} {:>8}",
            row.label,
            row.tickets,
            format_duration(row.wall.median_ms),
            format_duration(row.wall.p75_ms),
            format_duration(row.wall.p90_ms),
            format_duration(row.active.median_ms),
            format_duration(row.active.p75_ms),
            format_duration(row.active.p90_ms),
        );
    }
    println!(
        "Per-ticket time in each phase. Wall time spans the phase; active time counts only \
         live-claim time, excluding unclaimed and idle gaps. --json adds every ticket."
    );
    Ok(())
}

pub(crate) fn cmd_close(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    path: &PathBuf,
    id: &str,
    reason: &str,
    duplicate_of: Option<String>,
    commit_claim: &hotsheet_ticketing::completion_remote::CommitClaim,
) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let reason_enum = parse_close_reason(reason)?;
    let completes = hotsheet_ticketing::actor::close_completes(ticket.status, reason_enum);
    hotsheet_ticketing::actor::check_completion(
        actor,
        &ticket.slug,
        completes,
        hotsheet_ticketing::actor::scored_in_current_cycle(&ticket),
    )?;
    let remote = check_remote_commits(actor, completes, &ticket.slug, path, commit_claim)?;
    let dup = match duplicate_of {
        Some(d) => Some(resolve(&store, &d)?.id.to_string()),
        None => None,
    };
    let closed = ops::close_as(
        &store,
        &ticket.id,
        now_ts(),
        reason_enum,
        dup,
        hotsheet_ticketing::actor::note_actor(actor).as_ref(),
    )?;
    hotsheet_ticketing::completion_remote::record(&store, &closed.id, now_ts(), actor, &remote)?;
    println!("Closed {} ({reason})", closed.slug);
    if let Some(nudge) = completion_phase_nudge(ticket.status, &closed) {
        eprintln!("{nudge}");
    }
    Ok(())
}

pub(crate) fn cmd_restore(path: &PathBuf, id: &str) -> Result<()> {
    let store = FsStore::open(path)?;
    let ticket = resolve(&store, id)?;
    let restored = ops::restore(&store, &ticket.id, now_ts())?;
    println!(
        "Restored {} to {}",
        restored.slug,
        format!("{:?}", restored.status).to_lowercase()
    );
    Ok(())
}

#[derive(Args)]
pub(crate) struct NewArgs {
    /// Ticket title (positional). Alternatively pass --title.
    title: Option<String>,
    /// Ticket title (alias for the positional form).
    #[arg(long = "title")]
    title_flag: Option<String>,
    #[arg(long, default_value = "issue")]
    category: String,
    #[arg(long, default_value = "default")]
    priority: String,
    #[arg(long)]
    details: Option<String>,
    /// Mark the new ticket Up Next.
    #[arg(long)]
    up_next: bool,
    /// Add a tag (repeatable): `--tag a --tag b`.
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// Blocker ticket (slug or ULID), repeatable: `--blocked-by HS2-ABC --blocked-by HS2-DEF`.
    #[arg(long = "blocked-by")]
    blocked_by: Vec<String>,
    /// Source ticket (slug or ULID) to receive a typed follow-up relation.
    #[arg(long)]
    follow_up_to: Option<String>,
    /// Project checkout id for the qualified follow-up identity.
    #[arg(long, requires = "follow_up_to")]
    project: Option<String>,
    /// Put the new ticket in this group (HS2-PDSHNN). An existing group's spelling is reused.
    #[arg(long)]
    group: Option<String>,
    /// Link the new ticket to this milestone (HS2-A820C1): its id, or inside a checkout its
    /// title. An unknown title is refused; a link never creates a milestone.
    #[arg(long)]
    milestone: Option<String>,
    /// The ticket's own due date, `YYYY-MM-DD` (HS2-A820C1).
    #[arg(long)]
    due: Option<String>,
    /// Record that an AI created this ticket because a person asked for it (HS2-BZQ5V6):
    /// `human`. Requires `--actor-role ai`; omit it for tickets the AI files on its own.
    #[arg(long, value_name = "human")]
    on_behalf_of: Option<String>,
}

#[derive(Args)]
pub(crate) struct AttachArgs {
    id: String,
    #[arg(required = true)]
    files: Vec<PathBuf>,
    /// Print attachment ids and filenames as JSON.
    #[arg(long)]
    json: bool,
    #[arg(long)]
    batch_id: Option<String>,
    #[arg(long)]
    batch_label: Option<String>,
    #[arg(long)]
    actor_role: Option<String>,
    #[arg(long)]
    actor_id: Option<String>,
    #[arg(long)]
    actor_name: Option<String>,
    #[arg(long)]
    purpose: Option<String>,
}

#[derive(Subcommand)]
pub(crate) enum PeopleCmd {
    /// List the roster (email → name).
    List,
    /// Add or update a person (matched by email).
    Add {
        /// The person's git email (their identity).
        email: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        github: Option<String>,
    },
    /// Seed people.json from GitHub collaborators that expose a public email.
    SeedGithub {
        /// Repository as owner/name.
        #[arg(long)]
        repo: String,
        /// GitHub API root (override for GitHub Enterprise/testing).
        #[arg(long, default_value = "https://api.github.com")]
        api_base: String,
    },
}

/// Field edits shared by `edit` (one ticket) and `batch` (many tickets).
#[derive(Args)]
pub(crate) struct TicketEditArgs {
    #[arg(long)]
    title: Option<String>,
    #[arg(long)]
    details: Option<String>,
    #[arg(long)]
    category: Option<String>,
    #[arg(long)]
    priority: Option<String>,
    /// One of not_started|started|completed|verified|backlog|archive|deleted|moved.
    #[arg(long)]
    status: Option<String>,
    /// Progress within Started (analyzing|planning|working|initial_testing|integrating|final_testing).
    #[arg(long, conflicts_with = "clear_started_phase")]
    started_phase: Option<String>,
    /// Clear the Started phase.
    #[arg(long)]
    clear_started_phase: bool,
    /// Replace the tag list (repeatable): `--tag a --tag b`.
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// Replace the blocker set (slug or ULID), repeatable. Ignored if --clear-blocked-by is set.
    #[arg(
        long = "blocked-by",
        conflicts_with_all = ["clear_blocked_by", "add_blocked_by", "remove_blocked_by"]
    )]
    blocked_by: Vec<String>,
    /// Clear all blockers.
    #[arg(long, conflicts_with_all = ["add_blocked_by", "remove_blocked_by"])]
    clear_blocked_by: bool,
    /// Add a blocker (slug or ULID) to the existing set, repeatable; one already in the set
    /// is kept once. A dependency cycle is refused (HS2-CHH28E).
    #[arg(long = "add-blocked-by")]
    add_blocked_by: Vec<String>,
    /// Remove a blocker (slug or ULID) from the existing set, repeatable; one that is not in
    /// the set changes nothing (HS2-CHH28E).
    #[arg(long = "remove-blocked-by")]
    remove_blocked_by: Vec<String>,
    /// Set the user-facing explanation for why this ticket is blocked.
    #[arg(long, conflicts_with = "clear_blocked_reason")]
    blocked_reason: Option<String>,
    /// Clear the blocked reason without changing dependency blockers.
    #[arg(long)]
    clear_blocked_reason: bool,
    /// Put the ticket in this group; a ticket has at most one (HS2-PDSHNN). An existing
    /// group's spelling is reused.
    #[arg(long, conflicts_with = "clear_group")]
    group: Option<String>,
    /// Remove the ticket from its group.
    #[arg(long)]
    clear_group: bool,
    /// Link the ticket to this milestone; a ticket has at most one (HS2-A820C1). An id, or
    /// inside a checkout a title; an unknown title is refused. Does not change `updated_at`.
    #[arg(long, conflicts_with = "clear_milestone")]
    milestone: Option<String>,
    /// Unlink the ticket from its milestone.
    #[arg(long)]
    clear_milestone: bool,
    /// Set the ticket's own due date, `YYYY-MM-DD` (HS2-A820C1). Does not change `updated_at`.
    #[arg(long, conflicts_with = "clear_due")]
    due: Option<String>,
    /// Clear the ticket's own due date.
    #[arg(long)]
    clear_due: bool,
    /// Mark Up Next.
    #[arg(long, conflicts_with = "no_up_next")]
    up_next: bool,
    /// Clear Up Next.
    #[arg(long)]
    no_up_next: bool,
    /// Append a note to the ticket.
    #[arg(long)]
    note: Option<String>,
    /// Read the note body from a UTF-8 file, or from stdin with `-`.
    #[arg(long, value_name = "PATH", conflicts_with = "note")]
    note_file: Option<PathBuf>,
    /// Permit literal `\\n` text outside Markdown code spans/blocks.
    #[arg(long, requires = "note")]
    allow_literal_backslash_n: bool,
    /// Edit this existing note ULID instead of appending a note.
    #[arg(long)]
    edit_note: Option<String>,
    /// A commit holding this ticket's work; repeatable. An AI completion verifies these
    /// are on the remote instead of searching for slug-first commits (HS2-R8ZH4K).
    #[arg(long = "commit", value_name = "SHA")]
    commits: Vec<String>,
    /// The ticket has no code commits: an AI completion skips the remote-commit check
    /// and records the opt-out in the ticket history (HS2-R8ZH4K).
    #[arg(long, conflicts_with = "commits")]
    no_commit: bool,
    /// Explicit appended kind, or correction with --edit-note: regular | activity | feedback_needed | status.
    #[arg(long)]
    note_kind: Option<String>,
    /// Concise plain-text timeline headline for an activity/status note.
    #[arg(long, conflicts_with = "clear_note_summary")]
    note_summary: Option<String>,
    /// Clear an existing note's timeline headline.
    #[arg(long, requires = "edit_note", conflicts_with = "note_summary")]
    clear_note_summary: bool,
    /// Feedback request note ULID answered by the appended note, or by the note named by
    /// --edit-note (HS2-J4G9GB).
    #[arg(long, conflicts_with = "clear_response_to")]
    response_to: Option<String>,
    /// Remove the response link from the note named by --edit-note.
    #[arg(long, requires = "edit_note")]
    clear_response_to: bool,
    /// AI completion confidence (integer 0-100) recorded on the appended note, or the
    /// corrected score of the note named by --edit-note (note text then optional).
    #[arg(long, value_name = "0-100", value_parser = parse_confidence_arg)]
    note_confidence: Option<Confidence>,
    /// Remove the completion confidence from the note named by --edit-note.
    #[arg(long, requires = "edit_note", conflicts_with = "note_confidence")]
    clear_note_confidence: bool,
}

/// Filters + sort for index-backed `ls`.
#[derive(Args)]
pub(crate) struct LsFilters {
    /// Only this status.
    #[arg(long)]
    status: Option<String>,
    /// Only tickets in this collection: queue, archive, trash, or all (excludes trash).
    #[arg(long)]
    collection: Option<TicketCollection>,
    /// Only this priority.
    #[arg(long)]
    priority: Option<String>,
    /// Only this category.
    #[arg(long)]
    category: Option<String>,
    /// Must carry every given tag (repeatable).
    #[arg(long = "tag")]
    tags: Vec<String>,
    /// Case-insensitive substring across title, details, and note text.
    #[arg(long)]
    text: Option<String>,
    /// Only Up Next tickets.
    #[arg(long)]
    up_next: bool,
    /// Only tickets in every listed search state, the web search's `is:` values
    /// (HS2-GSM9AG): repeatable or comma-separated, e.g. `--is started,needs-review`.
    #[arg(long = "is", value_delimiter = ',')]
    lifecycles: Vec<String>,
    /// Only open tickets, including unclosed Backlog tickets in Git stores.
    #[arg(long)]
    open: bool,
    /// Only tickets closed with this reason (completed|not_planned|duplicate|obsolete|works_as_designed).
    #[arg(long = "close-reason")]
    close_reason: Option<String>,
    /// Only tickets that have a close reason set.
    #[arg(long)]
    closed: bool,
    /// Only tickets assigned to this person (git email, or `me` for your git identity).
    #[arg(long)]
    assignee: Option<String>,
    /// Only tickets with a review request for this person (git email, or `me`).
    #[arg(long = "review-requested")]
    review_requested: Option<String>,
    /// Only tickets whose review was requested by this person (git email, or `me`).
    #[arg(long = "review-by")]
    review_by: Option<String>,
    /// Only tickets with unanswered feedback or a pending review request.
    #[arg(long)]
    needs_review: bool,
    /// Only tickets created on an AI's own initiative.
    #[arg(long)]
    ai_created: bool,
    /// Only tickets with a recorded worker claim. Use --is active to check its lease.
    #[arg(long, conflicts_with = "unclaimed")]
    claimed: bool,
    /// Only tickets without a recorded worker claim.
    #[arg(long)]
    unclaimed: bool,
    /// Only tickets with a non-empty blocked reason (HS2-BSYW6F).
    #[arg(long, conflicts_with = "unblocked")]
    blocked: bool,
    /// Only tickets without a blocked reason; dependencies may still be open (HS2-BSYW6F).
    #[arg(long)]
    unblocked: bool,
    /// Only tickets in this group, matched without regard to case or spacing (HS2-PDSHNN).
    #[arg(long)]
    group: Option<String>,
    /// Only tickets that are in a group.
    #[arg(long, conflicts_with = "no_group")]
    has_group: bool,
    /// Only tickets that are in no group.
    #[arg(long, conflicts_with = "group")]
    no_group: bool,
    /// Only tickets linked to this milestone: its id, or inside a checkout its title
    /// (HS2-A820C1).
    #[arg(long)]
    milestone: Option<String>,
    /// Only tickets linked to a milestone.
    #[arg(long, conflicts_with = "no_milestone")]
    has_milestone: bool,
    /// Only tickets linked to no milestone.
    #[arg(long, conflicts_with = "milestone")]
    no_milestone: bool,
    /// Only tickets whose effective due date (their own, or their open milestone's when
    /// earlier) is on or before this `YYYY-MM-DD` date.
    #[arg(long, value_name = "YYYY-MM-DD")]
    due_before: Option<String>,
    /// Creation timestamp at or after this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    created_after: Option<String>,
    /// Creation timestamp at or before this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    created_before: Option<String>,
    /// Last update timestamp at or after this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    updated_after: Option<String>,
    /// Last update timestamp at or before this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    updated_before: Option<String>,
    /// Completion timestamp at or after this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    completed_after: Option<String>,
    /// Completion timestamp at or before this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    completed_before: Option<String>,
    /// Verification timestamp at or after this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    verified_after: Option<String>,
    /// Verification timestamp at or before this date or RFC 3339 timestamp.
    #[arg(long, value_name = "DATE")]
    verified_before: Option<String>,
    /// Only tickets with an attachment.
    #[arg(long)]
    has_attachment: bool,
    /// Only tickets with a media annotation on an attachment.
    #[arg(long)]
    has_media_annotation: bool,
    /// Only tickets with an attachment filename matching each pattern (repeatable, * wildcard).
    #[arg(long = "attachment", value_name = "PATTERN")]
    attachment_patterns: Vec<String>,
    /// Only completed/verified tickets whose derived confidence is at least this (0-100).
    #[arg(long, value_name = "0-100", value_parser = clap::value_parser!(u8).range(0..=100))]
    min_confidence: Option<u8>,
    /// Only completed/verified tickets whose derived confidence is at most this (0-100).
    #[arg(long, value_name = "0-100", value_parser = clap::value_parser!(u8).range(0..=100))]
    max_confidence: Option<u8>,
    /// Sort key: id | created | updated | priority | status | title | confidence
    /// (least confident first, unscored last).
    #[arg(long, default_value = "id")]
    sort: String,
    /// Sort in descending order.
    #[arg(long)]
    desc: bool,
    /// Cap the number of rows shown (after sort).
    #[arg(long)]
    limit: Option<usize>,
    /// Keyset cursor (a ULID): show rows strictly after this one, in `sort` order. Page a
    /// large store without OFFSET — pass the last slug/ULID of the previous page.
    #[arg(long = "page-after")]
    page_after: Option<String>,
}

impl LsFilters {
    /// `Some(true)` for `--claimed`, `Some(false)` for `--unclaimed`, else `None`.
    fn claimed_filter(&self) -> Option<bool> {
        match (self.claimed, self.unclaimed) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }

    /// `Some(true)` for `--blocked`, `Some(false)` for `--unblocked`, else `None`.
    fn blocked_filter(&self) -> Option<bool> {
        match (self.blocked, self.unblocked) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }

    /// `Some(true)` for `--has-milestone`, `Some(false)` for `--no-milestone`, else `None`.
    fn has_milestone_filter(&self) -> Option<bool> {
        match (self.has_milestone, self.no_milestone) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }

    /// `Some(true)` for `--has-group`, `Some(false)` for `--no-group`, else `None`.
    fn has_group_filter(&self) -> Option<bool> {
        match (self.has_group, self.no_group) {
            (true, _) => Some(true),
            (_, true) => Some(false),
            _ => None,
        }
    }
}

pub(crate) fn parse_attachment_actor_role(
    value: &str,
) -> Result<hotsheet_model::AttachmentActorRole> {
    match value {
        "human" => Ok(hotsheet_model::AttachmentActorRole::Human),
        "ai" => Ok(hotsheet_model::AttachmentActorRole::Ai),
        "system" => Ok(hotsheet_model::AttachmentActorRole::System),
        "unknown" => Ok(hotsheet_model::AttachmentActorRole::Unknown),
        _ => anyhow::bail!("--actor-role must be human, ai, system, or unknown"),
    }
}

/// A validated ticket edit: [`TicketEditArgs`] with its note input read and checked.
#[derive(Clone)]
pub(crate) struct TicketEdit {
    title: Option<String>,
    details: Option<String>,
    category: Option<String>,
    priority: Option<String>,
    status: Option<String>,
    started_phase: Option<String>,
    clear_started_phase: bool,
    tags: Vec<String>,
    blocked_by: Vec<String>,
    clear_blocked_by: bool,
    /// Incremental blocker changes applied to the current set (HS2-CHH28E).
    add_blocked_by: Vec<String>,
    remove_blocked_by: Vec<String>,
    blocked_reason: Option<String>,
    clear_blocked_reason: bool,
    /// Absent leaves the group; `Some(None)` clears it (HS2-PDSHNN).
    group: Option<Option<String>>,
    /// A batch already chose the spelling for its whole selection.
    group_resolved: bool,
    /// Absent leaves the milestone; `Some(None)` clears it (HS2-A820C1).
    milestone: Option<Option<String>>,
    /// A batch already resolved the milestone for its whole selection.
    milestone_resolved: bool,
    /// Absent leaves the own due date; `Some(None)` clears it (HS2-A820C1).
    due_on: Option<Option<String>>,
    up_next: bool,
    no_up_next: bool,
    note: Option<String>,
    note_kind: Option<NoteKind>,
    note_summary: Option<Option<String>>,
    /// `Some(None)` removes an existing note's link (HS2-J4G9GB).
    response_to: Option<Option<String>>,
    note_confidence: Option<Option<Confidence>>,
    edit_note: Option<String>,
    /// What an AI completion claims about the ticket's commits (HS2-R8ZH4K).
    commit_claim: hotsheet_ticketing::completion_remote::CommitClaim,
}

impl TicketEdit {
    /// Read `--note`/`--note-file` and validate the note modifiers before any write.
    fn prepare(args: TicketEditArgs) -> Result<Self> {
        let note = read_note_input(args.note, args.note_file, args.allow_literal_backslash_n)?;
        let response_to = if args.clear_response_to {
            Some(None)
        } else {
            args.response_to.map(Some)
        };
        if args.edit_note.is_none()
            && response_to.is_some()
            && note.as_deref().is_none_or(str::is_empty)
        {
            anyhow::bail!("--response-to requires --note or --note-file");
        }
        let note_confidence = confidence_change(args.note_confidence, args.clear_note_confidence);
        let note_summary = if args.clear_note_summary {
            Some(None)
        } else {
            args.note_summary.map(Some)
        };
        validate_note_modifiers(
            &note,
            args.note_kind.as_ref(),
            note_summary.as_ref().map(Option::as_ref),
            note_confidence,
            args.edit_note.as_ref(),
            response_to.is_some(),
        )?;
        Ok(Self {
            title: args.title,
            details: args.details,
            category: args.category,
            priority: args.priority,
            status: args.status,
            started_phase: args.started_phase,
            clear_started_phase: args.clear_started_phase,
            tags: args.tags,
            blocked_by: args.blocked_by,
            clear_blocked_by: args.clear_blocked_by,
            add_blocked_by: args.add_blocked_by,
            remove_blocked_by: args.remove_blocked_by,
            blocked_reason: args.blocked_reason,
            clear_blocked_reason: args.clear_blocked_reason,
            group: if args.clear_group {
                Some(None)
            } else {
                args.group.map(Some)
            },
            group_resolved: false,
            milestone: if args.clear_milestone {
                Some(None)
            } else {
                args.milestone.map(Some)
            },
            milestone_resolved: false,
            due_on: if args.clear_due {
                Some(None)
            } else {
                args.due.map(Some)
            },
            up_next: args.up_next,
            no_up_next: args.no_up_next,
            note,
            note_kind: args.note_kind.as_deref().map(parse_note_kind).transpose()?,
            note_summary,
            response_to,
            note_confidence,
            edit_note: args.edit_note,
            commit_claim: hotsheet_ticketing::completion_remote::CommitClaim {
                commits: args.commits,
                no_commit: args.no_commit,
            },
        })
    }
}

/// HS2-R8ZH4K: an AI completion's commits must be on the remote. The code checkout is
/// the registered checkout containing the working directory, else any checkout linked to
/// this store; without one the check is skipped with a warning.
fn check_remote_commits(
    actor: Option<&hotsheet_ticketing::actor::MutationActor>,
    completes: bool,
    slug: &str,
    store_path: &std::path::Path,
    claim: &hotsheet_ticketing::completion_remote::CommitClaim,
) -> Result<hotsheet_ticketing::completion_remote::Outcome> {
    use hotsheet_ticketing::completion_remote as remote;
    if !completes || !actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai) {
        return Ok(remote::Outcome::NotApplicable);
    }
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
        hotsheet_ticketing::machine_home::hotsheet_home().join("checkouts.json"),
    );
    let mut candidates = remote::checkout_candidates(&registry, store_path, None);
    if let Ok(cwd) = std::env::current_dir() {
        let cwd = hotsheet_sync::paths::canonicalize(&cwd).unwrap_or(cwd);
        candidates.sort_by_key(|root| {
            !hotsheet_sync::paths::canonicalize(root).is_ok_and(|root| cwd.starts_with(root))
        });
    }
    let repo = remote::code_checkout(&candidates, store_path);
    let outcome = remote::check(actor, completes, slug, repo.as_deref(), claim, true)?;
    if let Some(warning) = outcome.warning() {
        eprintln!("warning: {warning}");
    }
    Ok(outcome)
}

pub(crate) fn parse_started_phase(s: &str) -> Result<StartedPhase> {
    s.parse().map_err(|_| {
        anyhow::anyhow!(
            "invalid started phase '{s}' (analyzing|planning|working|initial_testing|integrating|final_testing)"
        )
    })
}
