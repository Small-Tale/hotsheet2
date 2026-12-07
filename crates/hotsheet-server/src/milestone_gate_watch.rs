//! HS2-FVRRQ4 and HS2-TKQXYQ: replay local gate and admission invalidations.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use hotsheet_jobs::ChangeWaiter;
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::orchestration::{
    RunEventJournal, RunEventKind, VerdictObservations, milestone_admission_checkouts,
    milestone_gate_checkouts,
};

use crate::{AppState, ChangeEvent};

const RECHECK: Duration = Duration::from_secs(1);
const PAGE_SIZE: usize = 256;
const CHANGE_KIND: &str = "milestone_risk_changed";

#[derive(Clone, Copy, PartialEq, Eq)]
struct JournalPosition {
    length: u64,
    modified: SystemTime,
}

#[derive(Default)]
struct JournalCursor {
    position: Option<JournalPosition>,
    sequence: u64,
}

#[derive(Default)]
struct GateFollower {
    cursors: HashMap<String, JournalCursor>,
}

/// HS2-K8AJBK: when another machine's gate verdicts for a checkout lapse, that
/// checkout's milestone risk changes without any request. The follower keeps each
/// checkout's earliest live expiry and wakes for it: a deadline, never a poll. The
/// stored files are reread only when their directory changed or a deadline passed.
#[derive(Default)]
struct VerdictExpiries {
    deadlines: BTreeMap<String, u64>,
    stamp: Option<SystemTime>,
}

impl VerdictExpiries {
    /// The checkouts whose verdicts lapsed by `now_ms`, after refreshing the deadlines.
    fn lapsed(&mut self, verdicts: &VerdictObservations, now_ms: u64) -> BTreeSet<String> {
        let lapsed: BTreeSet<String> = self
            .deadlines
            .iter()
            .filter(|(_, at)| **at <= now_ms)
            .map(|(checkout, _)| checkout.clone())
            .collect();
        let stamp = fs::metadata(verdicts.directory())
            .and_then(|metadata| metadata.modified())
            .ok();
        if !lapsed.is_empty() || stamp != self.stamp || self.stamp.is_none() {
            self.stamp = stamp;
            self.deadlines = verdicts.deadlines(now_ms).into_iter().collect();
        }
        lapsed
    }

    /// How long until the next deadline, if one is sooner than `limit`.
    fn wait(&self, now_ms: u64, limit: Duration) -> Duration {
        self.deadlines.values().min().map_or(limit, |at| {
            Duration::from_millis(at.saturating_sub(now_ms)).min(limit)
        })
    }
}

impl GateFollower {
    fn changed_checkouts(
        &mut self,
        home: &Path,
        directory: &Path,
        checkouts: &CheckoutRegistry,
    ) -> (BTreeSet<String>, bool) {
        let mut affected = BTreeSet::new();
        let mut more = false;
        let Ok(entries) = fs::read_dir(directory) else {
            return (affected, more);
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(owner) = name.to_str().and_then(|name| name.strip_suffix(".jsonl")) else {
                continue;
            };
            // The journal reads the rotated segment, but only the active one is appended.
            if owner.ends_with(".1") || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let position = entry.metadata().ok().and_then(|metadata| {
                Some(JournalPosition {
                    length: metadata.len(),
                    modified: metadata.modified().ok()?,
                })
            });
            let cursor = self.cursors.entry(owner.to_owned()).or_default();
            if position.is_some() && cursor.position == position {
                continue;
            }
            let Ok(journal) = RunEventJournal::new(home, owner) else {
                continue;
            };
            let Ok(page) = journal.milestone_risk_changes(cursor.sequence, PAGE_SIZE) else {
                continue;
            };
            let gap = page.gap && cursor.sequence != 0;
            let mut changed_gates = BTreeSet::new();
            let mut admissions = BTreeSet::new();
            for entry in page.entries {
                let event = entry.record;
                if let Some(run_id) = event.run_id {
                    if event.kind == RunEventKind::Gate {
                        changed_gates.insert(run_id);
                    } else {
                        admissions.insert((run_id, event.at_ms));
                    }
                }
            }
            let mut destinations = BTreeSet::new();
            if gap || !changed_gates.is_empty() {
                let Ok(checkouts) =
                    milestone_gate_checkouts(home, checkouts, owner, &changed_gates, gap)
                else {
                    continue;
                };
                destinations.extend(checkouts);
            }
            if !gap && !admissions.is_empty() {
                let now_ms = jiff::Timestamp::now().as_millisecond().max(0) as u64;
                let Ok(checkouts) =
                    milestone_admission_checkouts(home, checkouts, owner, &admissions, now_ms)
                else {
                    continue;
                };
                destinations.extend(checkouts);
            }
            affected.extend(destinations);
            cursor.sequence = page.cursor;
            more |= page.more;
            // Stamped before reading so a racing append is found on the next pass.
            cursor.position = if page.more { None } else { position };
        }
        (affected, more)
    }
}

impl AppState {
    /// HS2-FVRRQ4, HS2-K8AJBK: tell clients to reread a checkout's milestone risk.
    pub(crate) fn emit_milestone_risk_changed(&self, checkout_id: &str) {
        self.emit(ChangeEvent {
            kind: CHANGE_KIND.to_owned(),
            ..crate::watcher::milestones_change_event(checkout_id)
        });
    }

    /// Keep milestone risk current when a CLI process writes a gate or admits work. Idle
    /// checks use directory metadata. Shutdown cancels the thread's file wait.
    pub fn spawn_milestone_gate_follower(&self) {
        let state = self.clone();
        let tasks = self.orchestration_tasks().threads().clone();
        let _ = self
            .orchestration_tasks()
            .threads()
            .spawn("milestone-gates", move || {
                let home = state.machine_home();
                let Ok(journal) = RunEventJournal::new(home, "milestone-gates") else {
                    return;
                };
                let directory = journal.directory();
                let waiter = ChangeWaiter::starting(&[directory]).ok();
                let _stop = waiter
                    .as_ref()
                    .map(|waiter| tasks.on_stop(waiter.cancel_handle()));
                let mut follower = GateFollower::default();
                let verdicts = VerdictObservations::new(home);
                let mut expiries = VerdictExpiries::default();
                let mut pending = BTreeSet::new();
                while !state.is_stopping() {
                    let (affected, more) =
                        follower.changed_checkouts(home, directory, &state.checkout_registry);
                    pending.extend(affected);
                    let now_ms = jiff::Timestamp::now().as_millisecond().max(0) as u64;
                    pending.extend(expiries.lapsed(&verdicts, now_ms));
                    if !pending.is_empty()
                        && let Ok(checkouts) = state.checkout_registry.list()
                    {
                        for checkout in checkouts
                            .into_iter()
                            .filter(|checkout| pending.contains(&checkout.id))
                        {
                            state.emit(ChangeEvent {
                                kind: CHANGE_KIND.to_owned(),
                                ..crate::watcher::milestones_change_event(&checkout.id)
                            });
                        }
                        pending.clear();
                    }
                    if more {
                        continue;
                    }
                    let now_ms = jiff::Timestamp::now().as_millisecond().max(0) as u64;
                    let wait = expiries.wait(now_ms, RECHECK);
                    if let Some(waiter) = &waiter {
                        let _ = waiter.wait(wait);
                    } else {
                        tasks.wait_stop(wait);
                    }
                }
            });
    }
}
