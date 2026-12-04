//! HS2-FVRRQ4 and HS2-TKQXYQ: replay local gate and admission invalidations.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use hotsheet_jobs::ChangeWaiter;
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::orchestration::{
    RunEventJournal, RunEventKind, milestone_admission_checkouts, milestone_gate_checkouts,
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
                let mut pending = BTreeSet::new();
                while !state.is_stopping() {
                    let (affected, more) =
                        follower.changed_checkouts(home, directory, &state.checkout_registry);
                    pending.extend(affected);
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
                    if let Some(waiter) = &waiter {
                        let _ = waiter.wait(RECHECK);
                    } else {
                        tasks.wait_stop(RECHECK);
                    }
                }
            });
    }
}
