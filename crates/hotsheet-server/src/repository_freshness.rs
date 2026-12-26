//! The server's per-checkout remote-tip observations (HS2-QFCZFM).
//!
//! Event-driven only, per the maintainer's choice on HS2-QFCZFM: a checkout's upstream is
//! checked once when a client first reads its repository status (the project opening) and
//! again on each explicit check (`POST /checkouts/{reference}/repository/freshness`).
//! HS2-1XZ36Z adds remote-change hints as a third trigger. Nothing runs on a timer.
//!
//! Checks for one checkout are serialized and coalesced: a request that waited behind a
//! running check reuses that check's answer instead of contacting the remote again. A check
//! publishes `repository_changed` only when its result differs from the previous one, so a
//! repeated check of an unchanged tip is silent.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hotsheet_sync::LockExt as _;
use hotsheet_ticketing::remote_freshness::{self, Observation, RemoteFreshness, UpstreamLookup};

#[derive(Default)]
pub(crate) struct RepositoryFreshness {
    slots: Mutex<HashMap<String, Arc<Slot>>>,
}

#[derive(Default)]
struct Slot {
    /// Serializes this checkout's checks.
    gate: tokio::sync::Mutex<()>,
    state: Mutex<SlotState>,
}

#[derive(Default)]
struct SlotState {
    observation: Option<Observation>,
    /// Finished checks, so a waiter can tell that one completed while it queued.
    generation: u64,
    /// Upstreams (remote, ref) whose automatic first check has started.
    opened: HashSet<(String, String)>,
}

/// What a check found, and whether clients should hear about it.
pub(crate) struct CheckOutcome {
    pub(crate) freshness: RemoteFreshness,
    pub(crate) changed: bool,
}

impl RepositoryFreshness {
    fn slot(&self, checkout_id: &str) -> Arc<Slot> {
        self.slots
            .lock_or_recover()
            .entry(checkout_id.to_owned())
            .or_default()
            .clone()
    }

    /// The last observation for the checkout, if any check has finished.
    pub(crate) fn observation(&self, checkout_id: &str) -> Option<Observation> {
        self.slot(checkout_id)
            .state
            .lock_or_recover()
            .observation
            .clone()
    }

    /// Claim the automatic first check of `lookup`'s upstream for this server's lifetime.
    /// True exactly once per checkout and upstream, and never without an upstream.
    pub(crate) fn claim_first_check(&self, checkout_id: &str, lookup: &UpstreamLookup) -> bool {
        let UpstreamLookup::Ready(upstream) = lookup else {
            return false;
        };
        self.slot(checkout_id)
            .state
            .lock_or_recover()
            .opened
            .insert((upstream.remote.clone(), upstream.remote_ref.clone()))
    }

    /// Check the checkout's upstream now, or reuse a check that finished while this one
    /// waited. Runs Git on the blocking pool.
    pub(crate) async fn check(
        &self,
        checkout_id: &str,
        root: PathBuf,
    ) -> Result<CheckOutcome, String> {
        let slot = self.slot(checkout_id);
        let requested = slot.state.lock_or_recover().generation;
        let _gate = slot.gate.lock().await;
        let (coalesced, previous) = {
            let state = slot.state.lock_or_recover();
            (state.generation > requested, state.observation.clone())
        };
        if coalesced {
            // A check finished while this request queued: reuse its answer.
            let freshness = tokio::task::spawn_blocking(move || read(&root, previous.as_ref()))
                .await
                .map_err(|error| format!("repository freshness task failed: {error}"))??;
            return Ok(CheckOutcome {
                freshness,
                changed: false,
            });
        }
        let prior = previous.clone();
        let (lookup, tracking_tip, observation) = tokio::task::spawn_blocking(move || {
            remote_freshness::check(&root, prior.as_ref(), now_ms)
        })
        .await
        .map_err(|error| format!("repository freshness task failed: {error}"))?
        .map_err(|error| error.to_string())?;
        let changed = match (&previous, &observation) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(previous), Some(next)) => !previous.same_result(next),
        };
        let freshness =
            remote_freshness::view(&lookup, tracking_tip.as_deref(), observation.as_ref());
        let mut state = slot.state.lock_or_recover();
        if let UpstreamLookup::Ready(upstream) = &lookup {
            // An explicit check also covers the open: a later first read starts no other.
            state
                .opened
                .insert((upstream.remote.clone(), upstream.remote_ref.clone()));
        }
        if observation.is_some() {
            state.observation = observation;
        }
        state.generation += 1;
        Ok(CheckOutcome { freshness, changed })
    }
}

/// The checkout's freshness from local refs and `observation`, without the network.
pub(crate) fn read(
    root: &std::path::Path,
    observation: Option<&Observation>,
) -> Result<RemoteFreshness, String> {
    let status =
        hotsheet_ticketing::repository_status::snapshot(root).map_err(|error| error.to_string())?;
    let (lookup, tracking_tip) = remote_freshness::local_upstream(root, status.branch.as_deref());
    Ok(remote_freshness::view(
        &lookup,
        tracking_tip.as_deref(),
        observation,
    ))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
