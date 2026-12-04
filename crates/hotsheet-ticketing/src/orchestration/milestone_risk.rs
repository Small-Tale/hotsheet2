//! HS2-DXZRHA. The latest run's standing red gates, qualified on the reading checkout.
//! This shares the target-line view's binding and source mapping, but selects by run age
//! across owners instead of preferring the highest-priority plan card.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

use crate::checkouts::CheckoutRegistry;

use super::{
    BindingRegistry, GateFilter, GateRegistry, GateState, LineObservations, ManifestStore,
    OrchestrationError, ProjectSites, RunRegistry, TargetDestination, TargetRef,
};

struct Verdict {
    created_at_ms: u64,
    run_id: String,
    failed: bool,
}

fn keep_latest(latest: &mut HashMap<String, Verdict>, ticket: String, verdict: Verdict) {
    if latest.get(&ticket).is_none_or(|current| {
        (verdict.created_at_ms, &verdict.run_id) > (current.created_at_ms, &current.run_id)
    }) {
        latest.insert(ticket, verdict);
    }
}

fn owner_sites(
    checkouts: &CheckoutRegistry,
    bindings: &BindingRegistry,
    owner: &str,
) -> ProjectSites {
    let Some(manifest) = checkouts
        .resolve(owner)
        .ok()
        .and_then(|checkout| ManifestStore::new(Path::new(&checkout.root)).read().ok())
    else {
        return ProjectSites::default();
    };
    let sites = ProjectSites::of(&manifest.targets);
    if sites.is_empty() {
        return sites;
    }
    let bound = manifest
        .targets
        .iter()
        .filter_map(|target| {
            bindings
                .get(&TargetRef {
                    owner_checkout_id: owner.to_owned(),
                    target_id: target.target_id.clone(),
                })
                .ok()
        })
        .collect::<Vec<_>>();
    sites.with_sources(bound.iter().map(|binding| {
        (
            binding.target.target_id.as_str(),
            binding
                .last_confirmed_sources
                .iter()
                .map(|source| (source.connection_id.as_str(), source.identity.as_str()))
                .collect(),
        )
    }))
}

/// HS2-FVRRQ4. A gate can affect the milestone roll-up of the run's reviewed
/// local target or a checkout bound to a sibling site of that target. On a
/// journal retention gap, re-read each local destination of that owner.
pub fn milestone_gate_checkouts(
    home: &Path,
    checkouts: &CheckoutRegistry,
    owner: &str,
    changed_runs: &BTreeSet<String>,
    gap: bool,
) -> Result<BTreeSet<String>, OrchestrationError> {
    let bindings = BindingRegistry::new(home);
    let destinations = bindings
        .read_file()?
        .bindings
        .into_iter()
        .filter_map(|record| match record.destination {
            Some(TargetDestination::Local { checkout_id, .. })
                if record.target.owner_checkout_id == owner =>
            {
                Some((record.target.target_id, checkout_id, record.sources))
            }
            _ => None,
        });
    if gap {
        return Ok(destinations.map(|(_, checkout, _)| checkout).collect());
    }

    let targets: Vec<_> = RunRegistry::new(home)
        .list(owner, false)?
        .into_iter()
        .filter(|run| changed_runs.contains(&run.run_id))
        .map(|run| run.target)
        .collect();
    if targets.is_empty() {
        return Ok(BTreeSet::new());
    }
    let sites = owner_sites(checkouts, &bindings, owner);
    Ok(destinations
        .filter(|(target, _, sources)| {
            targets.iter().any(|from| {
                if !sites.same_project(target, &from.target_id) {
                    return false;
                }
                let connection = sites.connection_on(&from.target_id, &from.connection_id, target);
                sources
                    .iter()
                    .any(|source| source.connection_id == connection)
            })
        })
        .map(|(_, checkout, _)| checkout)
        .collect())
}

pub(crate) fn milestone_red_gates(
    home: &Path,
    checkouts: &CheckoutRegistry,
    checkout_id: &str,
    now_ms: u64,
) -> HashSet<String> {
    let bindings = BindingRegistry::new(home);
    let runs = RunRegistry::new(home);
    let gates = GateRegistry::new(home);
    let mut targets_by_owner: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for target in bindings.bound_here(checkout_id).unwrap_or_default() {
        targets_by_owner
            .entry(target.owner_checkout_id)
            .or_default()
            .push(target.target_id);
    }

    let mut latest = HashMap::new();
    for (owner, targets) in targets_by_owner {
        let owner_runs = runs.list(&owner, false).unwrap_or_default();
        if owner_runs.is_empty() {
            continue;
        }
        let sites = owner_sites(checkouts, &bindings, &owner);
        let failed_runs: HashSet<_> = gates
            .list(&owner, &GateFilter::default())
            .unwrap_or_default()
            .into_iter()
            .filter(|gate| gate.state == GateState::Failed)
            .map(|gate| gate.run_id)
            .collect();
        for run in owner_runs {
            let from = &run.target.target_id;
            let Some(to) = targets.iter().find(|target| *target == from).or_else(|| {
                targets
                    .iter()
                    .find(|target| sites.same_project(target, from))
            }) else {
                continue;
            };
            let connection = sites.connection_on(from, &run.target.connection_id, to);
            keep_latest(
                &mut latest,
                format!("{connection}:{}", run.target.native_id),
                Verdict {
                    created_at_ms: run.created_at_ms,
                    failed: failed_runs.contains(&run.run_id),
                    run_id: run.run_id,
                },
            );
        }
    }
    for observation in LineObservations::new(home).live(checkout_id, now_ms) {
        for line in observation.lines {
            let Some(run) = line.item.run else { continue };
            let target = line.item.target;
            keep_latest(
                &mut latest,
                format!("{}:{}", target.connection_id, target.native_id),
                Verdict {
                    created_at_ms: run.created_at_ms,
                    failed: [run.ci_gate, run.deployment_gate, run.review_gate]
                        .contains(&Some(GateState::Failed)),
                    run_id: run.run_id,
                },
            );
        }
    }
    latest
        .into_iter()
        .filter_map(|(id, verdict)| verdict.failed.then_some(id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_dxzrha_latest_verdict_is_independent_of_order_and_qualified_by_source() {
        for newest_first in [false, true] {
            let mut latest = HashMap::new();
            for newest in [newest_first, !newest_first] {
                keep_latest(
                    &mut latest,
                    "source-a:123".into(),
                    Verdict {
                        created_at_ms: if newest { 200 } else { 100 },
                        run_id: if newest { "new" } else { "old" }.into(),
                        failed: !newest,
                    },
                );
            }
            keep_latest(
                &mut latest,
                "source-b:123".into(),
                Verdict {
                    created_at_ms: 100,
                    run_id: "other".into(),
                    failed: true,
                },
            );
            assert!(!latest["source-a:123"].failed);
            assert!(latest["source-b:123"].failed);
        }
    }
}
