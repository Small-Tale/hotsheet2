//! The largest growing Hot Sheet-managed directory for the Disk card (HS2-KK02QB,
//! `docs/host-health.md` "Largest growing directory").
//!
//! - **What it measures:** only paths Hot Sheet manages: each registered checkout's git worktrees
//!   (whole), the checkout's own top-level `target` and `node_modules`, its ticket stores, the
//!   machine home, and Hot Sheet's own temporary directories. User content is never walked.
//! - **When:** hourly in a server-side background job, and at once when a This Mac card opens (a
//!   host-channel client follows the snapshot topic) while the newest walk is older than
//!   [`ON_DEMAND_STALE_MS`]. Both share one [`WALK_BUDGET`], one size history, and one result.
//! - **Honesty:** a walk that runs out of budget reports `partial`, naming only directories it
//!   measured completely; nothing is estimated.
//! - **Privacy:** the directory label, relative to its root (`worktrees/hs2-x`), appears only in
//!   the host-health snapshot (`GET /host-health` and its checkout-authorized host-channel form).
//!   The change event carries a status code, and logs carry counts and timings only.

use crate::AppState;
use crate::realtime::ChannelName;
use hotsheet_sync::LockExt;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// One walk's time budget, shared by every directory it measures.
pub(crate) const WALK_BUDGET: Duration = Duration::from_secs(2);
/// The background cadence: a walk an hour after the previous one.
pub(crate) const SAMPLE_INTERVAL_MS: u64 = 60 * 60 * 1000;
/// Opening a This Mac card walks at once only when the newest walk is older than this.
pub(crate) const ON_DEMAND_STALE_MS: u64 = 15 * 60 * 1000;
/// Hot Sheet's own entries in the temporary directory (HS2-N7G94F prefixes, the wake marker).
const TEMP_PREFIXES: [&str; 3] = ["hs2-shim-", "hotsheet-ai-probe-", "hotsheet2-wake"];

/// What kind of Hot Sheet-managed directory grew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GrowthKind {
    Worktree,
    BuildCache,
    Packages,
    Data,
    Temp,
}

/// `baseline`: nothing comparable yet; `measured`: every directory was walked; `partial`: the
/// budget ran out, so only the directories walked completely were compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GrowthStatus {
    Baseline,
    Measured,
    Partial,
}

impl GrowthStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Baseline => "baseline",
            Self::Measured => "measured",
            Self::Partial => "partial",
        }
    }
}

/// `signals.disk.growth` in the host-health snapshot.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct DiskGrowth {
    pub(crate) status: GrowthStatus,
    /// When this walk finished (RFC 3339).
    pub(crate) sampled_at: Option<String>,
    /// The largest grower relative to its root, such as `worktrees/hs2-x`; `null` when nothing
    /// compared grew.
    pub(crate) directory: Option<String>,
    pub(crate) kind: Option<GrowthKind>,
    pub(crate) grew_bytes: Option<u64>,
    /// When the size it grew from was measured (RFC 3339).
    pub(crate) since: Option<String>,
    /// Directories walked completely in this walk, of `directories` known.
    pub(crate) measured: u32,
    pub(crate) directories: u32,
}

/// One measured directory: its label and the paths whose sizes add up to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    pub(crate) label: String,
    pub(crate) kind: GrowthKind,
    pub(crate) paths: Vec<PathBuf>,
}

impl Unit {
    fn key(&self) -> String {
        self.paths
            .iter()
            .map(|path| path.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// One registered checkout, as the walk needs it.
#[derive(Debug, Clone)]
pub(crate) struct CheckoutRoot {
    pub(crate) alias: String,
    pub(crate) root: PathBuf,
    pub(crate) stores: Vec<PathBuf>,
}

/// Every root Hot Sheet manages on this machine.
#[derive(Debug, Clone, Default)]
pub(crate) struct ManagedRoots {
    pub(crate) checkouts: Vec<CheckoutRoot>,
    pub(crate) data: Vec<PathBuf>,
    pub(crate) temp: Option<PathBuf>,
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| "root".into(), |name| name.to_string_lossy().into_owned())
}

fn canonical(path: &Path) -> PathBuf {
    hotsheet_sync::paths::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A checkout's linked git worktrees, read from `.git/worktrees/*/gitdir` (no `git` process).
fn git_worktrees(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root.join(".git").join("worktrees")) else {
        return Vec::new();
    };
    let mut worktrees: Vec<PathBuf> = entries
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("gitdir")).ok())
        .filter_map(|gitdir| {
            let gitdir = PathBuf::from(gitdir.trim());
            let worktree = gitdir.parent()?.to_path_buf();
            worktree.is_dir().then(|| canonical(&worktree))
        })
        .collect();
    worktrees.sort();
    worktrees
}

/// The directories to measure, in a stable order. A worktree is measured whole, so a checkout
/// that is itself another checkout's worktree adds no separate `target` or `node_modules`.
/// `target` and `node_modules` stay listed while absent (0 bytes), so a cleaned cache that fills
/// again shows its growth.
pub(crate) fn discover(roots: &ManagedRoots) -> Vec<Unit> {
    let mut units = Vec::new();
    let mut seen = BTreeSet::new();
    let mut push = |units: &mut Vec<Unit>, unit: Unit| {
        if seen.insert(unit.key()) {
            units.push(unit);
        }
    };
    let worktrees: BTreeSet<PathBuf> = roots
        .checkouts
        .iter()
        .flat_map(|checkout| git_worktrees(&checkout.root))
        .collect();
    for worktree in &worktrees {
        push(
            &mut units,
            Unit {
                label: format!("worktrees/{}", name_of(worktree)),
                kind: GrowthKind::Worktree,
                paths: vec![worktree.clone()],
            },
        );
    }
    for checkout in &roots.checkouts {
        let root = canonical(&checkout.root);
        if !root.is_dir() {
            continue;
        }
        if !worktrees.contains(&root) {
            for (dir, kind) in [
                ("target", GrowthKind::BuildCache),
                ("node_modules", GrowthKind::Packages),
            ] {
                push(
                    &mut units,
                    Unit {
                        label: format!("{}/{dir}", checkout.alias),
                        kind,
                        paths: vec![root.join(dir)],
                    },
                );
            }
        }
        for store in &checkout.stores {
            let store = canonical(store);
            if store.is_dir() && !worktrees.iter().any(|worktree| store.starts_with(worktree)) {
                push(
                    &mut units,
                    Unit {
                        label: format!("stores/{}", name_of(&store)),
                        kind: GrowthKind::Data,
                        paths: vec![store],
                    },
                );
            }
        }
    }
    for data in &roots.data {
        let data = canonical(data);
        if data.is_dir() {
            push(
                &mut units,
                Unit {
                    label: format!("data/{}", name_of(&data)),
                    kind: GrowthKind::Data,
                    paths: vec![data],
                },
            );
        }
    }
    if let Some(temp) = &roots.temp {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(temp)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                TEMP_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
            })
            .map(|entry| entry.path())
            .collect();
        paths.sort();
        // One unit whatever the per-process names are, so its total compares across walks.
        units.push(Unit {
            label: "temp/hotsheet".into(),
            kind: GrowthKind::Temp,
            paths: if paths.is_empty() {
                vec![temp.join(TEMP_PREFIXES[0])]
            } else {
                paths
            },
        });
    }
    units
}

/// Space a file takes on disk: allocated blocks where the platform reports them.
fn allocated(metadata: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.blocks().saturating_mul(512)
    }
    #[cfg(not(unix))]
    {
        metadata.len()
    }
}

/// Sum the space under `paths` without following symlinks. A missing path is 0 bytes and an
/// unreadable directory adds nothing. `None` when `out_of_budget` says stop first.
pub(crate) fn walk(paths: &[PathBuf], out_of_budget: &mut dyn FnMut() -> bool) -> Option<u64> {
    let mut total = 0_u64;
    let mut pending: Vec<PathBuf> = paths.to_vec();
    while let Some(path) = pending.pop() {
        if out_of_budget() {
            return None;
        }
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        total = total.saturating_add(allocated(&metadata));
        if metadata.is_dir()
            && let Ok(entries) = std::fs::read_dir(&path)
        {
            pending.extend(entries.flatten().map(|entry| entry.path()));
        }
    }
    Some(total)
}

/// The sizes and attempts carried between walks.
#[derive(Debug, Default)]
pub(crate) struct GrowthTracker {
    /// Each unit's last complete size and when it was measured.
    sizes: HashMap<String, (u64, u64)>,
    /// Each unit's last attempt, in attempt order, so a walk starts with the units the previous
    /// ones did not reach and a unit cut off by the budget does not block the rest.
    attempts: HashMap<String, u64>,
    attempt_seq: u64,
    last_walk_ms: Option<u64>,
}

impl GrowthTracker {
    /// Milliseconds until the hourly walk is due (0 when it is).
    pub(crate) fn due_in(&self, now: u64) -> u64 {
        self.last_walk_ms.map_or(0, |last| {
            last.saturating_add(SAMPLE_INTERVAL_MS).saturating_sub(now)
        })
    }

    /// Whether an open card should walk now.
    pub(crate) fn stale(&self, now: u64) -> bool {
        self.last_walk_ms
            .is_none_or(|last| now.saturating_sub(last) >= ON_DEMAND_STALE_MS)
    }

    /// Walk `units` stalest first until `out_of_budget`, then compare with the previous sizes.
    pub(crate) fn sample(
        &mut self,
        units: &[Unit],
        now: u64,
        out_of_budget: &mut dyn FnMut() -> bool,
    ) -> DiskGrowth {
        let mut order: Vec<usize> = (0..units.len()).collect();
        order.sort_by_key(|index| {
            self.attempts
                .get(&units[*index].key())
                .copied()
                .unwrap_or(0)
        });
        let mut sizes = vec![None; units.len()];
        for index in order {
            if out_of_budget() {
                break;
            }
            self.attempt_seq += 1;
            self.attempts.insert(units[index].key(), self.attempt_seq);
            sizes[index] = walk(&units[index].paths, out_of_budget);
        }
        self.record(units, &sizes, now)
    }

    /// Compare each completely measured unit with its own previous size.
    pub(crate) fn record(&mut self, units: &[Unit], sizes: &[Option<u64>], now: u64) -> DiskGrowth {
        let keys: Vec<String> = units.iter().map(Unit::key).collect();
        let mut compared = 0_u32;
        let mut best: Option<(usize, u64, u64)> = None;
        for (index, size) in sizes.iter().enumerate() {
            let Some(bytes) = *size else { continue };
            if let Some((previous, at)) = self.sizes.get(&keys[index]).copied() {
                compared += 1;
                let grew = bytes.saturating_sub(previous);
                if grew > 0 && best.is_none_or(|(_, most, _)| grew > most) {
                    best = Some((index, grew, at));
                }
            }
            self.sizes.insert(keys[index].clone(), (bytes, now));
        }
        // A directory that is gone starts over if it returns.
        let known: BTreeSet<&String> = keys.iter().collect();
        self.sizes.retain(|key, _| known.contains(key));
        self.attempts.retain(|key, _| known.contains(key));
        self.last_walk_ms = Some(now);
        let measured = sizes.iter().filter(|size| size.is_some()).count() as u32;
        let directories = units.len() as u32;
        let status = if compared == 0 {
            GrowthStatus::Baseline
        } else if measured < directories {
            GrowthStatus::Partial
        } else {
            GrowthStatus::Measured
        };
        let unit = best.map(|(index, _, _)| &units[index]);
        DiskGrowth {
            status,
            sampled_at: super::rfc3339(now),
            directory: unit.map(|unit| unit.label.clone()),
            kind: unit.map(|unit| unit.kind),
            grew_bytes: best.map(|(_, grew, _)| grew),
            since: best.and_then(|(_, _, at)| super::rfc3339(at)),
            measured,
            directories,
        }
    }
}

/// The roots this server's machine manages: every registered checkout, the server's store, and
/// the machine home.
pub(crate) fn managed_roots(state: &AppState) -> ManagedRoots {
    let checkouts = state
        .checkout_registry
        .list()
        .unwrap_or_default()
        .into_iter()
        .map(|checkout| CheckoutRoot {
            alias: checkout.alias,
            root: PathBuf::from(checkout.root),
            stores: checkout.stores.into_iter().map(PathBuf::from).collect(),
        })
        .collect();
    ManagedRoots {
        checkouts,
        data: vec![
            state.store.root().to_path_buf(),
            state.machine_home().to_path_buf(),
        ],
        temp: Some(std::env::temp_dir()),
    }
}

/// Whether a This Mac card is open: a host-channel client follows the snapshot topic.
pub(crate) fn card_open(state: &AppState) -> bool {
    state
        .realtime()
        .wanted(ChannelName::Host, super::PRIVATE_SNAPSHOT_TOPIC)
}

/// How the job finds the roots: [`managed_roots`] in production, temporary roots in tests.
pub(crate) type RootsFn = fn(&AppState) -> ManagedRoots;

/// Run one walk within `budget` and publish its result.
pub(crate) async fn walk_once(
    state: &AppState,
    tracker: std::sync::Arc<std::sync::Mutex<GrowthTracker>>,
    budget: Duration,
    roots: RootsFn,
) {
    let walk_state = state.clone();
    let Ok(growth) = tokio::task::spawn_blocking(move || {
        let units = discover(&roots(&walk_state));
        let started = Instant::now();
        let mut out_of_budget = || started.elapsed() >= budget;
        let growth = tracker.with_lock(|tracker| {
            tracker.sample(&units, crate::client_drive::now_ms(), &mut out_of_budget)
        });
        // Counts and timings only: directory names never reach the log.
        tracing::debug!(
            directories = growth.directories,
            measured = growth.measured,
            status = growth.status.as_str(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "host health disk growth walk"
        );
        growth
    })
    .await
    else {
        return;
    };
    apply(state, growth);
}

/// Put the result in the snapshot; when it changed, publish the snapshot and a nameless event.
pub(crate) fn apply(state: &AppState, growth: DiskGrowth) {
    let status = growth.status.as_str();
    let changed = state.host_health.monitor.with_lock(|monitor| {
        let changed = monitor.set_disk_growth(growth);
        if changed {
            super::publish_snapshot(state, monitor.snapshot());
        }
        changed
    });
    if changed {
        super::emit_event(
            state,
            &super::Emission {
                id: "disk_growth",
                status,
                reason: None,
            },
        );
    }
}

/// Whether to walk now: the hourly walk is due, or a card is open and the newest walk is stale.
pub(crate) fn should_walk(tracker: &GrowthTracker, now: u64, card_open: bool) -> bool {
    tracker.due_in(now) == 0 || (card_open && tracker.stale(now))
}

/// The background job: walk when the hourly walk is due, or when a card opens and the newest
/// walk is stale. It waits on a timer for the hour and on host-channel demand for a card;
/// clients never poll.
pub(crate) async fn run(state: AppState) {
    run_with(state, managed_roots).await;
}

pub(crate) async fn run_with(state: AppState, roots: RootsFn) {
    let tracker = std::sync::Arc::new(std::sync::Mutex::new(GrowthTracker::default()));
    let mut demand = state.realtime().subscribe_demand(ChannelName::Host);
    loop {
        let now = crate::client_drive::now_ms();
        let open = card_open(&state);
        let (walk, due) =
            tracker.with_lock(|tracker| (should_walk(tracker, now, open), tracker.due_in(now)));
        if walk {
            walk_once(&state, tracker.clone(), WALK_BUDGET, roots).await;
            continue;
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(due)) => {}
            changed = demand.changed() => if changed.is_err() { return },
            () = state.stopping() => return,
        }
    }
}

#[cfg(test)]
#[path = "disk_growth_tests.rs"]
mod tests;
