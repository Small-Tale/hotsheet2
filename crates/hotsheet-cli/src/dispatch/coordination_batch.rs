//! Headless batch integration commands (HS2-9G0M3V) and their ci-staged variants
//! (HS2-GT57BQ). Git and ticket-store facts are read here; the fenced transitions live in
//! `hotsheet_cli::coordination::batch` and `::batch_staged`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use hotsheet_cli::coordination::batch::{
    BatchCandidate, BatchFailure, BatchLedger, priority_rank, select_batch,
};
use hotsheet_cli::coordination::batch_replay::replay_verified_completions;
use hotsheet_cli::coordination::batch_staged::StagingOpen;
use hotsheet_cli::coordination::batch_staged::cadence_status;
use hotsheet_cli::coordination::development_strategy::DevelopmentPolicy;
use hotsheet_cli::coordination::release_train::train_status;
use hotsheet_cli::coordination::{
    Assignment, Coordinator, HandoffEvidence, Phase, StrategyPolicy, TransitionKind,
};
use hotsheet_ticketing::{FsStore, TicketRef, git_connection_id};
use serde::Deserialize;

use super::{CoordinationCmd, Ctx, git_output, require_current_main, require_pushed_main};

pub(super) fn run(
    coordinator: &Coordinator,
    ctx: &Ctx,
    project: &Path,
    command: CoordinationCmd,
    now: i64,
) -> Result<serde_json::Value> {
    let policy = || -> Result<_> {
        let settings =
            StrategyPolicy::settings_for_checkout(project, &hotsheet_plugins::hotsheet_home())?;
        Ok(StrategyPolicy::read(&settings)?)
    };
    // HS2-GT57BQ: batch and ci-staged keep their own breaker thresholds.
    let limits = || -> Result<_> {
        let strategy = coordinator
            .state()?
            .integrator
            .map(|session| session.strategy)
            .unwrap_or_default();
        Ok(policy()?.circuit_breaker_for(strategy))
    };
    Ok(match command {
        CoordinationCmd::BatchPlan { max } => {
            let candidates = candidates(coordinator, ctx, project, now)?;
            let plan = select_batch(candidates, max);
            serde_json::to_value(plan)?
        }
        CoordinationCmd::BatchOpen {
            integrator,
            batch,
            assignments,
            remote,
        } => {
            let state = coordinator.state()?;
            let mut members = Vec::with_capacity(assignments.len());
            for id in assignments {
                let a = state
                    .assignments
                    .get(&id)
                    .ok_or_else(|| anyhow::anyhow!("unknown assignment {id}"))?;
                members.push((id.clone(), changed_paths(project, a)?));
            }
            let staged = state
                .integrator
                .as_ref()
                .is_some_and(|session| session.strategy.rules().staged_integration);
            if staged {
                let staging = StagingOpen {
                    branch: policy()?.staging_branch(),
                    main_commit: remote_ref(project, &remote, "main")?,
                };
                serde_json::to_value(coordinator.batch_open_staged(
                    &integrator.id,
                    &integrator.session,
                    now,
                    &batch,
                    members,
                    limits()?,
                    staging,
                )?)?
            } else {
                serde_json::to_value(coordinator.batch_open(
                    &integrator.id,
                    &integrator.session,
                    now,
                    &batch,
                    members,
                    limits()?,
                )?)?
            }
        }
        CoordinationCmd::BatchAbort {
            integrator,
            batch,
            reason,
        } => serde_json::to_value(coordinator.batch_abort(
            &integrator.id,
            &integrator.session,
            now,
            &batch,
            &reason,
        )?)?,
        CoordinationCmd::BatchPushed {
            integrator,
            batch,
            main_commit,
            shipping,
            smoke_checks,
        } => {
            require_current_main(project, &main_commit)?;
            require_pushed_main(project, None)?;
            let mapped = shipping_map(project, shipping, &main_commit, "batch main commit")?;
            serde_json::to_value(coordinator.batch_pushed(
                &integrator.id,
                &integrator.session,
                now,
                &batch,
                &main_commit,
                mapped,
                smoke_checks,
            )?)?
        }
        CoordinationCmd::BatchResult {
            integrator,
            batch,
            run,
            conclusion,
        } => serde_json::to_value(coordinator.batch_result(
            &integrator.id,
            &integrator.session,
            now,
            &batch,
            &run,
            conclusion,
            limits()?,
        )?)?,
        CoordinationCmd::BatchFollowUps {
            integrator,
            batch,
            failures,
            attribution_file,
        } => {
            let mut recorded = Vec::new();
            for raw in failures {
                let (key, follow_up) = raw.split_once('=').ok_or_else(|| {
                    anyhow::anyhow!("failure must be <key>=<follow-up slug>, got {raw}")
                })?;
                recorded.push(BatchFailure {
                    key: key.to_owned(),
                    follow_up: follow_up.to_owned(),
                    follow_up_ticket: None,
                    suspects: Vec::new(),
                });
            }
            if let Some(path) = attribution_file {
                recorded.extend(attributed_failures(&std::fs::read(path)?)?);
            }
            for failure in &mut recorded {
                failure.follow_up_ticket = Some(follow_up_ticket(ctx, &failure.follow_up)?);
            }
            serde_json::to_value(coordinator.batch_follow_ups(
                &integrator.id,
                &integrator.session,
                now,
                &batch,
                recorded,
            )?)?
        }
        CoordinationCmd::BatchRecover {
            integrator,
            run,
            main_commit,
        } => {
            let ledger = coordinator.batch_ledger()?.unwrap_or_default();
            if let Some(red) = &ledger.breaker.last_red_main
                && ledger.breaker.tripped.is_some()
            {
                let ancestry =
                    git_output(project, &["merge-base", "--is-ancestor", red, &main_commit])?;
                ensure!(
                    ancestry.status.success(),
                    "the green run's commit {main_commit} does not contain the last red batch push {red}"
                );
            }
            serde_json::to_value(coordinator.batch_recover(
                &integrator.id,
                &integrator.session,
                now,
                &run,
                &main_commit,
            )?)?
        }
        CoordinationCmd::BatchStaged {
            integrator,
            batch,
            staged_commit,
            shipping,
            smoke_checks,
            remote,
        } => {
            let ledger = coordinator.batch_ledger()?.unwrap_or_default();
            let staging = ledger
                .batches
                .get(&batch)
                .and_then(|b| b.staging.clone())
                .ok_or_else(|| anyhow::anyhow!("batch {batch} is not a staged batch"))?;
            let pushed = remote_ref(project, &remote, &staging.branch)?;
            ensure!(
                pushed == staged_commit,
                "the staged commit must equal {remote}/{} after the push ({pushed})",
                staging.branch
            );
            require_ancestor(
                project,
                &staging.base_commit,
                &staged_commit,
                "the staged commit does not descend from the batch base",
            )?;
            let mapped = shipping_map(project, shipping, &staged_commit, "staged commit")?;
            serde_json::to_value(coordinator.batch_staged(
                &integrator.id,
                &integrator.session,
                now,
                &batch,
                &staged_commit,
                mapped,
                smoke_checks,
            )?)?
        }
        CoordinationCmd::BatchPromote {
            integrator,
            batch,
            main_commit,
            remote,
        } => {
            let main = remote_ref(project, &remote, "main")?;
            ensure!(
                main == main_commit,
                "promotion records the remote-tracking {remote}/main ({main}); fast-forward main with scripts/push.sh --promote first"
            );
            // HS2-RCKZSE: under a release train the promotion records its departure. A
            // replay of an already promoted batch needs none: its record is idempotent.
            let train = match coordinator.train_status(now)? {
                Some(status) => status.open_departure.map(|open| open.id),
                None => None,
            };
            serde_json::to_value(coordinator.batch_promote_on_train(
                &integrator.id,
                &integrator.session,
                now,
                &batch,
                &main_commit,
                train.as_deref(),
            )?)?
        }
        CoordinationCmd::BatchRestage {
            integrator,
            batch,
            reason,
            holds,
        } => serde_json::to_value(coordinator.batch_restage(
            &integrator.id,
            &integrator.session,
            now,
            &batch,
            &reason,
            holds,
        )?)?,
        CoordinationCmd::BatchReleaseHold {
            integrator,
            batch,
            assignment,
            reason,
        } => serde_json::to_value(coordinator.batch_release_hold(
            &integrator.id,
            &integrator.session,
            now,
            &batch,
            &assignment,
            &reason,
        )?)?,
        CoordinationCmd::BatchReplay {
            integrator,
            ledger,
            ticket_branch,
            sources,
            dry_run,
        } => {
            let mut mapped = BTreeMap::new();
            for raw in sources {
                let (carried, local) = raw.split_once('=').ok_or_else(|| {
                    anyhow::anyhow!("source must be <carried connection>=<connection>, got {raw}")
                })?;
                mapped.insert(carried.to_owned(), local.to_owned());
            }
            let bytes = std::fs::read(&ledger).map_err(|error| {
                anyhow::anyhow!(
                    "cannot read the carried ledger {}: {error}",
                    ledger.display()
                )
            })?;
            let carried = Coordinator::decode_carried_ledger(&bytes)
                .map_err(|error| anyhow::anyhow!("{}: {error}", error.code()))?;
            let project_id = coordinator.state()?.project_id;
            let receipts = super::super::managed_completion::batch_replay_receipts(
                &hotsheet_plugins::hotsheet_home(),
                &carried,
                &project_id,
                &ticket_branch,
                &mapped,
            )?;
            let replays = replay_verified_completions(&carried, |operation| {
                receipts.get(operation).cloned().unwrap_or(Ok(None))
            });
            let report = coordinator
                .batch_replay(
                    &integrator.id,
                    &integrator.session,
                    now,
                    carried,
                    replays,
                    dry_run,
                )
                .map_err(|error| anyhow::anyhow!("{}: {error}", error.code()))?;
            serde_json::to_value(report)?
        }
        CoordinationCmd::BatchStatus => {
            let ledger = coordinator.batch_ledger()?.unwrap_or_default();
            ledger_report(&coordinator.state()?, &ledger, project, now)?
        }
        CoordinationCmd::TrainStatus => {
            serde_json::json!({ "release_train": coordinator.train_status(now)? })
        }
        CoordinationCmd::TrainDepart {
            requested_by,
            reason,
        } => serde_json::to_value(coordinator.train_depart(
            now,
            requested_by.as_deref(),
            reason.as_deref(),
        )?)?,
        _ => unreachable!("only batch commands are routed here"),
    })
}

/// The ledger plus its ci-staged summary (HS2-GT57BQ): which batches are in CI, awaiting
/// promotion or red, and which tickets wait on them.
fn ledger_report(
    state: &hotsheet_cli::coordination::State,
    ledger: &BatchLedger,
    project: &Path,
    now: i64,
) -> Result<serde_json::Value> {
    let mut report = serde_json::to_value(ledger)?;
    report["breaker"] = serde_json::to_value(ledger.breaker_report())?;
    if let Some(staging) = Coordinator::staging_report(state, ledger) {
        report["staging"] = serde_json::to_value(staging)?;
    }
    let settings =
        StrategyPolicy::settings_for_checkout(project, &hotsheet_plugins::hotsheet_home())?;
    let (policy, integration) = DevelopmentPolicy::read_pair(&settings)?;
    let selection = policy.resolve(&integration, None, None)?;
    if let Some(goal) = selection.green_main_goal_minutes {
        report["cadence"] = serde_json::to_value(cadence_status(ledger, goal, now))?;
    }
    if let Some(train) = selection.custom.and_then(|custom| custom.release_train) {
        report["train"] = serde_json::to_value(train_status(ledger, &train, now))?;
    }
    Ok(report)
}

/// The SHA of `<remote>/<branch>` as last fetched or pushed.
fn remote_ref(project: &Path, remote: &str, branch: &str) -> Result<String> {
    ensure!(
        !remote.is_empty()
            && remote
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')),
        "use a named remote"
    );
    let reference = format!("refs/remotes/{remote}/{branch}");
    let out = git_output(project, &["rev-parse", "--verify", "--quiet", &reference])?;
    ensure!(
        out.status.success(),
        "{reference} is unknown; fetch {remote} first"
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn require_ancestor(project: &Path, ancestor: &str, descendant: &str, message: &str) -> Result<()> {
    let ancestry = git_output(
        project,
        &["merge-base", "--is-ancestor", ancestor, descendant],
    )?;
    ensure!(ancestry.status.success(), "{message}");
    Ok(())
}

/// `<assignment>=<sha>` shipping arguments, each contained in `tip`.
fn shipping_map(
    project: &Path,
    shipping: Vec<String>,
    tip: &str,
    what: &str,
) -> Result<BTreeMap<String, Vec<String>>> {
    let mut mapped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for raw in shipping {
        let (assignment, sha) = raw.split_once('=').ok_or_else(|| {
            anyhow::anyhow!("shipping must be <assignment>=<full sha>, got {raw}")
        })?;
        require_ancestor(
            project,
            sha,
            tip,
            &format!("shipping commit {sha} is not contained in the {what}"),
        )?;
        mapped
            .entry(assignment.to_owned())
            .or_default()
            .push(sha.to_owned());
    }
    Ok(mapped)
}

/// Ready code handoffs with the facts batch selection needs.
fn candidates(
    coordinator: &Coordinator,
    ctx: &Ctx,
    project: &Path,
    now: i64,
) -> Result<Vec<BatchCandidate>> {
    let snapshot = coordinator.snapshot(now)?;
    let store = ctx
        .path
        .join(hotsheet_ticketing::STORE_METADATA_FILE)
        .exists()
        .then(|| FsStore::open_without_maintenance(&ctx.path))
        .transpose()?;
    let connection = store.as_ref().map(git_connection_id);
    // HS2-GT57BQ: a suspect held by a re-staged batch waits for its review return.
    let ledger = coordinator.batch_ledger()?.unwrap_or_default();
    let held = |id: &str| {
        ledger
            .batches
            .values()
            .find(|b| b.staging.as_ref().is_some_and(|s| s.holds(id)))
    };
    let mut candidates = Vec::new();
    for a in snapshot.state.assignments.values() {
        if a.phase != Phase::Handoff
            || a.returned_for_review()
            || !matches!(a.handoff, Some(HandoffEvidence::Code { .. }))
        {
            continue;
        }
        let mut blocker = None;
        let mut rank = priority_rank(hotsheet_model::Priority::Default);
        match (&store, &connection) {
            (Some(store), Some(connection)) if *connection == a.ticket.connection_id => {
                let ticket = store.read_ticket(&a.ticket.native_id.parse()?)?;
                rank = priority_rank(ticket.priority);
            }
            _ => {
                blocker = Some(format!(
                    "ticket source {} is not the selected local store",
                    a.ticket.connection_id
                ));
            }
        }
        if snapshot
            .live_claims
            .iter()
            .any(|claim| claim.ticket == a.ticket)
        {
            blocker = Some("its ticket claim is still live".into());
        }
        // HS2-CK4S3F: provisional work its integration rule holds back waits too.
        if let Err(rule) = coordinator.speculation_integration_rule(&a.id) {
            blocker = Some(rule.to_string());
        }
        if let Some(batch) = held(&a.id) {
            blocker = Some(format!(
                "it is held as a suspect of re-staged batch {}; review-return it or release the hold",
                batch.id
            ));
        }
        let paths = match changed_paths(project, a) {
            Ok(paths) => paths,
            Err(error) => {
                blocker.get_or_insert(format!("its commit cannot be inspected: {error}"));
                Vec::new()
            }
        };
        candidates.push(BatchCandidate {
            assignment: a.id.clone(),
            ticket: a.ticket.clone(),
            slug: a.slug.clone(),
            priority_rank: rank,
            handoff_at: handoff_at(a),
            paths,
            blocker,
        });
    }
    Ok(candidates)
}

fn handoff_at(a: &Assignment) -> String {
    a.transitions
        .iter()
        .rev()
        .find(|t| t.kind == TransitionKind::Handoff)
        .map(|t| t.at.clone())
        .unwrap_or_default()
}

/// The declared scope plus every path the handoff commit changes since its base.
fn changed_paths(project: &Path, a: &Assignment) -> Result<Vec<String>> {
    let Some(HandoffEvidence::Code { commit, .. }) = &a.handoff else {
        bail!("assignment {} is not a code handoff", a.id);
    };
    let diff = git_output(
        project,
        &["diff", "--name-only", "-z", "--no-renames", &a.base, commit],
    )?;
    ensure!(
        diff.status.success(),
        "could not diff {}..{commit}: {}",
        a.base,
        String::from_utf8_lossy(&diff.stderr).trim()
    );
    let mut paths: Vec<String> = String::from_utf8(diff.stdout)?
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .chain(a.scope.iter().cloned())
        .collect();
    paths.sort();
    paths.dedup();
    Ok(paths)
}

#[derive(Deserialize)]
struct AttributionOutput {
    filed: Vec<FiledFailure>,
}

#[derive(Deserialize)]
struct FiledFailure {
    key: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    slug: Option<String>,
    #[serde(default)]
    links: Vec<String>,
}

/// The non-flaky failures an HS2-HAHX20 attribution run filed. A flaky failure is not caused
/// by the batch; it gets its own flake bug and no batch debt.
fn attributed_failures(bytes: &[u8]) -> Result<Vec<BatchFailure>> {
    let output: AttributionOutput = serde_json::from_slice(bytes)
        .map_err(|error| anyhow::anyhow!("invalid attribution output: {error}"))?;
    let mut failures = Vec::new();
    for filed in output.filed {
        if filed.kind.as_deref() == Some("flaky") {
            continue;
        }
        let Some(slug) = filed.slug else {
            bail!(
                "attribution failure {} has no filed follow-up; rerun the attribution",
                filed.key
            );
        };
        failures.push(BatchFailure {
            key: filed.key,
            follow_up: slug,
            follow_up_ticket: None,
            suspects: filed.links,
        });
    }
    Ok(failures)
}

fn follow_up_ticket(ctx: &Ctx, slug: &str) -> Result<TicketRef> {
    ensure!(
        ctx.path
            .join(hotsheet_ticketing::STORE_METADATA_FILE)
            .exists(),
        "follow-up verification needs the selected local ticket store"
    );
    let store = FsStore::open_without_maintenance(&ctx.path)?;
    let ticket = store
        .find_ticket_by_slug(slug)?
        .ok_or_else(|| anyhow::anyhow!("follow-up {slug} is not in the selected ticket store"))?;
    Ok(TicketRef {
        connection_id: git_connection_id(&store),
        native_id: ticket.id.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_9g0m3v_attribution_output_maps_failures_and_skips_flaky_entries() {
        let failures = attributed_failures(
            br#"{"filed":[
                {"key":"k1","kind":"failure","slug":"HS2-AAA111","links":["HS2-X"],"action":"created"},
                {"key":"k2","kind":"flaky","slug":"HS2-BBB222","links":[]}
            ]}"#,
        )
        .unwrap();
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].key, "k1");
        assert_eq!(failures[0].follow_up, "HS2-AAA111");
        assert_eq!(failures[0].suspects, ["HS2-X"]);
        assert!(
            attributed_failures(br#"{"filed":[{"key":"k3","kind":"failure"}]}"#)
                .unwrap_err()
                .to_string()
                .contains("no filed follow-up")
        );
        assert!(attributed_failures(b"{}").is_err());
    }
}
