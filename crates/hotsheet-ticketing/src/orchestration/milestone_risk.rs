//! HS2-DXZRHA. The latest run's standing red gates, qualified on the reading checkout.
//! This shares the target-line view's binding and source mapping, but selects by run age
//! across owners instead of preferring the highest-priority plan card.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
};

use crate::checkouts::CheckoutRegistry;

use super::{
    BindingRegistry, GateFilter, GateRegistry, GateState, GateVerdict, MAX_OBSERVED_VERDICTS,
    ManifestStore, ObservedVerdict, OrchestrationError, ProjectSites, RunRegistry,
    TargetDestination, TargetRef, VerdictObservations,
};

#[derive(Clone)]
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

/// Only an acknowledged placement that clears standing red risk wakes its checkout.
pub fn milestone_admission_checkouts(
    home: &Path,
    checkouts: &CheckoutRegistry,
    owner: &str,
    admissions: &BTreeSet<(String, u64)>,
    now_ms: u64,
) -> Result<BTreeSet<String>, OrchestrationError> {
    let run_ids = admissions
        .iter()
        .map(|(run_id, _)| run_id.clone())
        .collect();
    Ok(
        milestone_gate_checkouts(home, checkouts, owner, &run_ids, false)?
            .into_iter()
            .filter(|checkout| {
                let (current, replay) = milestone_verdicts(
                    home,
                    checkouts,
                    checkout,
                    now_ms,
                    Some((owner, admissions)),
                );
                replay.is_some_and(|tickets| {
                    tickets.into_iter().any(|(ticket, evidence)| {
                        evidence.had_red()
                            && !current.get(&ticket).is_some_and(|verdict| verdict.failed)
                    })
                })
            })
            .collect(),
    )
}

pub(crate) fn milestone_red_gates(
    home: &Path,
    checkouts: &CheckoutRegistry,
    checkout_id: &str,
    now_ms: u64,
) -> HashSet<String> {
    milestone_verdicts(home, checkouts, checkout_id, now_ms, None)
        .0
        .into_iter()
        .filter_map(|(id, verdict)| verdict.failed.then_some(id))
        .collect()
}

type Verdicts = HashMap<String, Verdict>;
type AdmissionKey = (String, u64);
type JournalAdmissions<'a> = (&'a str, &'a BTreeSet<AdmissionKey>);

#[derive(Default)]
struct AdmissionReplay {
    before: Option<(u64, String)>,
    verdicts: Vec<(Verdict, Option<u64>)>,
}

impl AdmissionReplay {
    fn record(&mut self, verdict: &Verdict, admitted_at_ms: Option<u64>, follows_admission: bool) {
        if follows_admission && let Some(at_ms) = admitted_at_ms {
            let key = (at_ms, verdict.run_id.clone());
            if self.before.as_ref().is_none_or(|first| key < *first) {
                self.before = Some(key);
            }
        }
        self.verdicts.push((verdict.clone(), admitted_at_ms));
    }

    fn had_red(self) -> bool {
        let Some((before_ms, before_id)) = self.before else {
            return false;
        };
        // Include only admissions already eligible immediately before the journal
        // acknowledgement. Newer acknowledgements may already be durable on the
        // next page or in another owner's journal.
        self.verdicts
            .into_iter()
            .filter(|(verdict, admitted)| {
                admitted.is_none_or(|at_ms| {
                    (at_ms, verdict.run_id.as_str()) < (before_ms, before_id.as_str())
                })
            })
            .map(|(verdict, _)| verdict)
            .max_by(|a, b| (a.created_at_ms, &a.run_id).cmp(&(b.created_at_ms, &b.run_id)))
            .is_some_and(|verdict| verdict.failed)
    }
}
/// Whose targets a verdict read covers: a checkout hosted here, which also reads the
/// verdicts other machines pushed for it, or a remote destination this machine pushes
/// its own verdicts to (HS2-K8AJBK).
enum VerdictsFor<'a> {
    Local(&'a str),
    Remote {
        registration_id: &'a str,
        checkout_id: &'a str,
    },
}

fn milestone_verdicts(
    home: &Path,
    checkouts: &CheckoutRegistry,
    checkout_id: &str,
    now_ms: u64,
    admissions: Option<JournalAdmissions<'_>>,
) -> (Verdicts, Option<HashMap<String, AdmissionReplay>>) {
    verdicts_for(
        home,
        checkouts,
        VerdictsFor::Local(checkout_id),
        now_ms,
        admissions,
    )
}

/// HS2-K8AJBK: this machine's standing verdict for each ticket of the checkout that
/// `registration_id` serves as `checkout_id`, by the same run and gate rule as local
/// milestone risk. Only the verdict and its run time leave this machine.
pub fn destination_verdicts(
    home: &Path,
    checkouts: &CheckoutRegistry,
    registration_id: &str,
    checkout_id: &str,
) -> Vec<ObservedVerdict> {
    let mut verdicts: Vec<_> = verdicts_for(
        home,
        checkouts,
        VerdictsFor::Remote {
            registration_id,
            checkout_id,
        },
        0,
        None,
    )
    .0
    .into_iter()
    .filter_map(|(ticket, verdict)| {
        let (connection_id, native_id) = ticket.split_once(':')?;
        Some(ObservedVerdict {
            connection_id: connection_id.to_owned(),
            native_id: native_id.to_owned(),
            verdict: if verdict.failed {
                GateVerdict::Red
            } else {
                GateVerdict::Clear
            },
            ordered_at_ms: verdict.created_at_ms,
        })
    })
    .collect();
    verdicts.sort();
    verdicts.truncate(MAX_OBSERVED_VERDICTS);
    verdicts
}

fn verdicts_for(
    home: &Path,
    checkouts: &CheckoutRegistry,
    scope: VerdictsFor<'_>,
    now_ms: u64,
    admissions: Option<JournalAdmissions<'_>>,
) -> (Verdicts, Option<HashMap<String, AdmissionReplay>>) {
    let bindings = BindingRegistry::new(home);
    let runs = RunRegistry::new(home);
    let gates = GateRegistry::new(home);
    let mut targets_by_owner: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let bound = match scope {
        VerdictsFor::Local(checkout_id) => bindings.bound_here(checkout_id),
        VerdictsFor::Remote {
            registration_id,
            checkout_id,
        } => bindings.bound_remote(registration_id, checkout_id),
    };
    for target in bound.unwrap_or_default() {
        targets_by_owner
            .entry(target.owner_checkout_id)
            .or_default()
            .push(target.target_id);
    }

    let mut latest = HashMap::new();
    let mut replay = admissions.map(|_| HashMap::<String, AdmissionReplay>::new());
    let mut record = |ticket: String, verdict: Verdict, admitted_at_ms, follows_admission| {
        if let Some(replay) = &mut replay {
            replay.entry(ticket.clone()).or_default().record(
                &verdict,
                admitted_at_ms,
                follows_admission,
            );
        }
        keep_latest(&mut latest, ticket, verdict);
    };
    for (owner, targets) in targets_by_owner {
        let owner_runs = runs.list(&owner, false).unwrap_or_default();
        if owner_runs.is_empty() {
            continue;
        }
        let sites = owner_sites(checkouts, &bindings, &owner);
        let mut gate_evidence = HashMap::new();
        for gate in gates
            .list(&owner, &GateFilter::default())
            .unwrap_or_default()
        {
            *gate_evidence.entry(gate.run_id).or_insert(false) |= gate.state == GateState::Failed;
        }
        for run in owner_runs {
            let failed = gate_evidence.get(&run.run_id).copied();
            let admitted_at_ms = if failed.is_none() {
                let Some(admission) = run.confirmed_admission() else {
                    continue;
                };
                Some(admission.at_ms)
            } else {
                // An explicit gate qualifies the run independently of admission.
                None
            };
            let follows_admission = admissions.is_some_and(|(admitted_owner, events)| {
                admitted_owner == owner
                    && admitted_at_ms
                        .is_some_and(|at_ms| events.contains(&(run.run_id.clone(), at_ms)))
            });
            let from = &run.target.target_id;
            let Some(to) = targets.iter().find(|target| *target == from).or_else(|| {
                targets
                    .iter()
                    .find(|target| sites.same_project(target, from))
            }) else {
                continue;
            };
            let connection = sites.connection_on(from, &run.target.connection_id, to);
            record(
                format!("{connection}:{}", run.target.native_id),
                Verdict {
                    created_at_ms: run.created_at_ms,
                    failed: failed.unwrap_or(false),
                    run_id: run.run_id,
                },
                admitted_at_ms,
                follows_admission,
            );
        }
    }
    // HS2-K8AJBK: other machines' verdicts for a checkout hosted here. Display lines
    // carry no run, so they never qualify a verdict; the typed projection does. The
    // requester orders same-millisecond verdicts deterministically.
    if let VerdictsFor::Local(checkout_id) = scope {
        for entry in VerdictObservations::new(home).live(checkout_id, now_ms) {
            for observed in entry.verdicts {
                record(
                    format!("{}:{}", observed.connection_id, observed.native_id),
                    Verdict {
                        created_at_ms: observed.ordered_at_ms,
                        failed: observed.verdict == GateVerdict::Red,
                        run_id: format!("remote:{}", entry.requester),
                    },
                    None,
                    false,
                );
            }
        }
    }
    (latest, replay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_tkqxyq_admissions_on_separate_pages_cannot_hide_the_first_red_clear() {
        let red = Verdict {
            created_at_ms: 1,
            run_id: "old-gated".into(),
            failed: true,
        };
        let first = Verdict {
            created_at_ms: 10,
            run_id: "first".into(),
            failed: false,
        };
        let second = Verdict {
            created_at_ms: 20,
            run_id: "second".into(),
            failed: false,
        };
        // Same millisecond, distinct ordered run ids. The second acknowledgement
        // already exists when the first event is followed.
        for first_event in [false, true] {
            let mut replay = AdmissionReplay::default();
            replay.record(&second, Some(40), !first_event);
            replay.record(&red, None, false);
            replay.record(&first, Some(40), first_event);
            assert_eq!(replay.had_red(), first_event);
        }
    }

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
