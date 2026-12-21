//! Filesystem subscriptions wake active calls. Lease deadlines renew availability;
//! they never query the ticket queue or issue network requests (HS2-76VMYG).

use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::sync::mpsc;
use std::time::Duration;

use hotsheet_jobs::wake::WakeListener;
use hotsheet_jobs::watch::{
    BackgroundWatcher, Delivery, Event, EventKind, RecursiveMode, StreamProbe, WatchStatus,
    event::ModifyKind, rescan_event,
};
use hotsheet_ticketing::FileLock;
use sha2::{Digest, Sha256};

use super::source_support::provider_registry_conflict;
use super::{CoordinationError, Coordinator, RequestRefusal, Role, Snapshot, WaitRequest};

type StarvationNotifier<'a> =
    dyn FnMut(&super::starvation::Notice) -> super::starvation::NoticeOutcome + 'a;

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

impl Coordinator {
    /// HS2-HQJTR6: a background watcher over `paths`, which must include the coordination
    /// directory, that reports [`WatchStatus::Live`] only once its stream delivers a probe
    /// written there. A backlogged `fseventsd` accepts a registration and then holds its
    /// events for minutes; until the probe arrives, the waiter's re-check reads the local
    /// state on its own, so a write made around the moment it armed wakes it within that
    /// re-check instead of the backlog.
    pub(super) fn proven_watcher<F, S>(
        &self,
        paths: &[(&std::path::Path, RecursiveMode)],
        handler: F,
        status: S,
    ) -> BackgroundWatcher
    where
        F: FnMut(Delivery) + Send + 'static,
        S: FnMut(WatchStatus) + Send + 'static,
    {
        let probe = StreamProbe::new(&self.directory);
        #[cfg(test)]
        if let Some(stream) = self.stream.lock().expect("test stream lock").clone() {
            return BackgroundWatcher::start_proven_with(
                paths,
                probe.reported_by(&stream),
                handler,
                status,
                stream.start_stream(),
            );
        }
        BackgroundWatcher::start_proven(paths, probe, handler, status)
    }

    /// HS2-6YGPF9: listen for this pool's writers, who wake their waiters directly after
    /// each durable write, and hand `deliver` the file they wrote as a change event. The
    /// waiter's own relevance and cursor checks then decide, exactly as for a file event,
    /// so a lease renewal still schedules no queue scan. Bind before the first read. An
    /// unsupported platform or an unsafe channel directory leaves the file events alone.
    ///
    /// HS2-WMTD66: also listen on the selected store's ticket channel, which ticket writers
    /// signal after each durable ticket write, delivered as a change under `<store>/tickets`.
    /// Its key is computed here, when the directory exists, so it matches the writers'.
    pub(super) fn producer_wake<F>(&self, deliver: F) -> Vec<WakeListener>
    where
        F: FnMut(Delivery) + Clone + Send + 'static,
    {
        #[cfg(test)]
        if !self
            .producer_wake
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return Vec::new();
        }
        let tickets = self.source.join("tickets");
        let channels = [
            (self.wake.clone(), self.directory.clone()),
            (
                hotsheet_jobs::wake::WakeChannel::for_path(&tickets),
                tickets.clone(),
            ),
        ];
        channels
            .into_iter()
            .filter_map(|(channel, directory)| {
                let mut deliver = deliver.clone();
                channel
                    .listen(move |name| {
                        deliver(Ok(Event::new(EventKind::Modify(ModifyKind::Any))
                            .add_path(directory.join(name))));
                    })
                    .ok()
            })
            .collect()
    }

    fn lock_waiter(&self, request: &WaitRequest) -> Result<FileLock, CoordinationError> {
        // The OS releases this lock on SIGKILL too. A duplicate waiter must not renew
        // another process's availability or consume the same assignment.
        let key = format!(
            "{:x}",
            Sha256::digest(format!("{:?}:{}", request.role, request.id))
        );
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join(format!("wait-{key}.lock")))?;
        FileLock::try_acquire(file)?.ok_or_else(|| {
            CoordinationError::Conflict("another active wait owns this session".into())
        })
    }

    pub fn next(&self, request: &WaitRequest) -> Result<Snapshot, CoordinationError> {
        self.next_observing(request, None)
    }

    /// Run the normal availability wait, delivering each newly claimed starvation
    /// event outside the pool lock through the caller's notifier dispatcher.
    pub fn next_with_starvation_notices(
        &self,
        request: &WaitRequest,
        notify: &mut dyn FnMut(&super::starvation::Notice) -> super::starvation::NoticeOutcome,
    ) -> Result<Snapshot, CoordinationError> {
        self.next_observing(request, Some(notify))
    }

    fn wait_snapshot(
        &self,
        request: &WaitRequest,
        registered: bool,
        sampled_at: &mut i64,
        notify: &mut Option<&mut StarvationNotifier<'_>>,
        attempted: &mut BTreeSet<u64>,
    ) -> Result<Snapshot, CoordinationError> {
        loop {
            let mut snapshot = self.snapshot(*sampled_at)?;
            if !registered {
                return Ok(snapshot);
            }
            let attempts = notify.is_some().then_some(&*attempted);
            let observation =
                self.observe_starvation(request, &snapshot, *sampled_at, &now, attempts)?;
            if let (Some(notify), Some(notice)) = (notify.as_deref_mut(), observation.notice) {
                // The next candidate is sampled again after each dispatch. A notifier can
                // take time or trigger a ticket/worker/settings change itself, so a list
                // collected before another delivery is never authority to send later.
                if self.claim_starvation_notice(request, &notice, &snapshot, *sampled_at, &now)? {
                    attempted.insert(notice.sequence);
                    let outcome = notify(&notice);
                    self.finish_starvation_notice(request, &notice, outcome, &now)?;
                }
                *sampled_at = now();
                continue;
            }
            if observation.changed {
                snapshot = self.snapshot(*sampled_at)?;
            }
            return Ok(snapshot);
        }
    }

    fn next_observing(
        &self,
        request: &WaitRequest,
        mut notify: Option<&mut StarvationNotifier<'_>>,
    ) -> Result<Snapshot, CoordinationError> {
        let _waiter = self.lock_waiter(request)?;
        let (sender, receiver) = mpsc::channel();
        std::fs::create_dir_all(&self.registry_home)?;
        // HS2-7QPJ05: platform events name canonical paths (`/private/var` on macOS), and
        // the provider registry now lives directly in the home, so compare against it.
        let registry_home = hotsheet_sync::paths::canonicalize(&self.registry_home)
            .unwrap_or_else(|_| self.registry_home.clone());
        let registry_file = registry_home.join("checkouts.json");
        // HS2-7QPJ05: provider configuration is the machine's one registry in the home.
        let providers_file =
            hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&registry_home, &self.source)
                .map_err(provider_registry_conflict)?
                .path()
                .to_path_buf();
        let providers_directory = providers_file
            .parent()
            .map_or_else(|| registry_home.clone(), std::path::Path::to_path_buf);
        let tickets = self.source.join("tickets");
        // A shared delay edit must wake a pending authority wait, including the first
        // write that creates the settings directory (HS2-JXQJKR).
        let settings_directory = self.project.join(".hotsheet2");
        let settings_file = settings_directory.join("settings.json");
        let mut settings_directory_watched = settings_directory.is_dir();
        let mut watched = vec![
            (self.directory.as_path(), RecursiveMode::NonRecursive),
            (self.source.as_path(), RecursiveMode::NonRecursive),
            (registry_home.as_path(), RecursiveMode::NonRecursive),
        ];
        if !watched.iter().any(|(path, _)| *path == providers_directory) {
            watched.push((providers_directory.as_path(), RecursiveMode::NonRecursive));
        }
        if tickets.is_dir() {
            watched.push((tickets.as_path(), RecursiveMode::Recursive));
        }
        if request.role != Role::Worker {
            add_settings_watches(
                &mut watched,
                &self.project,
                &settings_directory,
                settings_directory_watched,
            );
        }
        // HS2-SFQ7C0: a server publishing or withdrawing a webhook watch proof changes
        // source coverage, so it wakes this wait like any other registry change.
        let watch_proofs = hotsheet_ticketing::watch_proofs::proof_dir(&registry_home);
        std::fs::create_dir_all(&watch_proofs)?;
        watched.push((watch_proofs.as_path(), RecursiveMode::NonRecursive));
        // HS2-SHA5NM: a server records each verified pull request delivery here, so the
        // integrator wakes to re-read that pull request without polling the code host.
        let pr_signals = hotsheet_ticketing::pr_signals::signal_dir(&registry_home);
        std::fs::create_dir_all(&pr_signals)?;
        watched.push((pr_signals.as_path(), RecursiveMode::NonRecursive));
        // Subscribe before reading/registering: a producer may arrive at any startup
        // point, and durable state closes the watch/reconnect race. Every path is
        // registered before the platform watcher starts once (HS2-N1QDZW). HS2-F6F42W:
        // the stream starts on its own thread (seconds on a loaded Mac), so the first read
        // below happens at once; the stream going live, or a refused start while it is
        // retried, is a rescan that reads again.
        // HS2-HQJTR6: live only once the stream delivers a probe written after it started,
        // so a lagging stream keeps the re-check below reading instead of trusting events.
        let status = sender.clone();
        let written = sender.clone();
        let watcher = self.proven_watcher(
            &watched,
            move |event: Delivery| {
                let _ = sender.send(event); // the receiver may be gone; nothing to tell
            },
            move |_| {
                let _ = status.send(Ok(rescan_event())); // a finished wait has dropped its receiver
            },
        );
        // HS2-6YGPF9: a pool writer also wakes this wait directly, so a stream that falls
        // behind after it was proven cannot hold a coordination change back.
        let _producer = self.producer_wake(move |event| {
            let _ = written.send(event); // the receiver may be gone; nothing to tell
        });
        let mut renew_at = now() + request.lease_seconds / 2;
        // HS2-TWZW7X: a dispatcher may start before dispatcher authority exists. It then
        // waits on genuine state events without registering, and says why.
        // HS2-NEY1QH: the first registration records the strategy; renewals below keep it.
        // HS2-6WFCZR: the first registration records the stated preferences; renewals
        // below keep them, so every wait replays them like the route and lease.
        let mut registered = self.try_register_full(
            request.role,
            &request.id,
            &request.generation,
            now(),
            request.lease_seconds,
            request.return_route.clone(),
            request.strategy,
            request.preferences.clone(),
        )?;
        let mut snapshot_checked_at = now();
        let mut attempted = BTreeSet::new();
        let mut snapshot = self.wait_snapshot(
            request,
            registered,
            &mut snapshot_checked_at,
            &mut notify,
            &mut attempted,
        )?;
        let mut state_cursor = Self::state_cursor(&snapshot.state, snapshot_checked_at)?;
        // A refusal recorded before this wait is reported now; only a new one wakes it.
        let initial_refusal = refusal(request, &snapshot);
        // A stopped run reaches every waiter, registered or not.
        if (registered || snapshot.state.stopped.is_some())
            && ready(request, &snapshot, initial_refusal.as_ref())
        {
            return Ok(snapshot);
        }
        if registered {
            eprintln!("Waiting on local assignment/ticket events; availability registered.");
            if let Some(reason) = snapshot
                .worker_matches
                .get(&request.id)
                .and_then(|m| m.idle_reason.as_ref())
            {
                eprintln!("Idle: {reason}.");
            }
            if let Some(refused) = &initial_refusal {
                eprintln!(
                    "Request {} refused: {}{}.",
                    refused.slug,
                    refused.reason,
                    refused
                        .detail
                        .as_ref()
                        .map(|detail| format!(" ({detail})"))
                        .unwrap_or_default()
                );
            }
        } else {
            eprintln!(
                "Waiting on local assignment/ticket events; dispatcher not registered: assignment authority is the integrator (schema {}).",
                snapshot.state.version
            );
            #[cfg(test)]
            if let Some(hook) = self
                .waiting_unregistered
                .lock()
                .expect("test hook lock")
                .take()
            {
                hook();
            }
        }
        loop {
            let current = now();
            // HS2-TWZW7X: only real deadlines wake a wait. An unregistered dispatcher has no
            // lease to renew, and without peers or claims it blocks on genuine events alone.
            let peer_expiry = snapshot
                .state
                .integrator
                .iter()
                .chain(snapshot.state.dispatcher.iter())
                .chain(snapshot.state.workers.values())
                .filter(|s| s.expires_at > snapshot_checked_at)
                .map(|s| s.expires_at)
                .min();
            let claim_expiry = claim_deadline(request.role, &snapshot, snapshot_checked_at);
            let departure = train_deadline(request.role, &snapshot, snapshot_checked_at);
            let starvation = starvation_deadline(request.role, &snapshot, snapshot_checked_at);
            let deadline = [
                registered.then_some(renew_at),
                peer_expiry,
                claim_expiry,
                departure,
                starvation,
            ]
            .into_iter()
            .flatten()
            .min();
            let mut ticket_changed = false;
            let mut ledger_changed = false;
            let mut relevant_event = false;
            let mut settings_replaced = false;
            // HS2-F6F42W: until the stream is live nothing reports a change, so read again
            // at the re-check interval (local files only).
            let pending = watcher.recheck();
            let timeout = deadline.map(|deadline| {
                Duration::from_secs(u64::try_from(deadline - current).unwrap_or_default())
            });
            let timeout = match (timeout, pending) {
                (Some(timeout), Some(pending)) => Some(timeout.min(pending)),
                (timeout, pending) => timeout.or(pending),
            };
            let received = match timeout {
                Some(timeout) => receiver.recv_timeout(timeout),
                None => receiver
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            match received {
                Ok(Ok(event))
                    if event.need_rescan()
                        || matches!(
                            event.kind,
                            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
                        ) =>
                {
                    settings_replaced = settings_directory_replaced(&event, &settings_directory);
                    // HS2-RCKZSE: a commanded train departure writes only the batch ledger.
                    // HS2-SHA5NM: so does a pull request read that moves no assignment.
                    ledger_changed = event.paths.iter().any(|p| {
                        p.file_name().is_some_and(|n| {
                            n == super::batch::LEDGER_FILE
                                || n == super::pull_request::PR_LEDGER_FILE
                                || n == super::starvation::LEDGER_FILE
                        })
                    });
                    relevant_event = event.need_rescan()
                        || ledger_changed
                        || event.paths.iter().any(|p| {
                            p.starts_with(&tickets)
                                || p == &registry_file
                                || p == &providers_file
                                || p.starts_with(&watch_proofs)
                                || p.starts_with(&pr_signals)
                                || p == &settings_file
                                || p == &settings_directory
                                || p.file_name().is_some_and(|n| n == "state.json")
                        });
                    ticket_changed = event.need_rescan()
                        || event.paths.iter().any(|p| {
                            p.starts_with(&tickets)
                                || p == &registry_file
                                || p == &providers_file
                                || p.starts_with(&watch_proofs)
                                || p.starts_with(&pr_signals)
                                || p == &settings_file
                                || p == &settings_directory
                        });
                }
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    return Err(CoordinationError::Storage(format!(
                        "coordination watch failed; reconnect and reconcile durable state: {error}"
                    )));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(CoordinationError::Storage(
                        "coordination watch disconnected; reconnect".into(),
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if pending.is_some() {
                        relevant_event = true;
                        ticket_changed = true;
                    }
                }
            }
            let current = now();
            if registered && current >= renew_at {
                self.register(
                    request.role,
                    &request.id,
                    &request.generation,
                    current,
                    request.lease_seconds,
                    request.return_route.clone(),
                )?;
                renew_at = current + request.lease_seconds / 2;
            }
            let claim_expired = claim_expiry.is_some_and(|at| current >= at);
            let departed = departure.is_some_and(|at| current >= at);
            let starvation_due = starvation.is_some_and(|at| current >= at);
            if !relevant_event
                && !claim_expired
                && !departed
                && !starvation_due
                && peer_expiry.is_none_or(|at| current < at)
            {
                continue;
            }
            if request.role != Role::Worker {
                reconcile_settings_watch(
                    &watcher,
                    &settings_directory,
                    &mut settings_directory_watched,
                    settings_replaced,
                );
            }
            let mut state = self.state()?;
            if !registered && Self::require_dispatcher_authority(&state).is_ok() {
                #[cfg(test)]
                if let Some(hook) = self
                    .before_dispatcher_register
                    .lock()
                    .expect("test hook lock")
                    .take()
                {
                    hook();
                }
                // Atomic: a concurrent return to integrator authority leaves this waiter
                // unregistered and waiting, rather than ending it with a refusal.
                registered = self.try_register(
                    request.role,
                    &request.id,
                    &request.generation,
                    current,
                    request.lease_seconds,
                    request.return_route.clone(),
                )?;
                #[cfg(test)]
                if let Some(hook) = self
                    .after_dispatcher_register
                    .lock()
                    .expect("test hook lock")
                    .take()
                {
                    hook();
                }
                renew_at = current + request.lease_seconds / 2;
                state = self.state()?;
            }
            // A lease extension changes no semantic state. In particular, it must not
            // cause a timer-driven queue scan in this or another waiting process.
            let next_cursor = Self::state_cursor(&state, current)?;
            if next_cursor != state_cursor
                || (request.role != Role::Worker
                    && (ticket_changed
                        || claim_expired
                        || ledger_changed
                        || departed
                        || starvation_due))
            {
                snapshot_checked_at = current;
                snapshot = self.wait_snapshot(
                    request,
                    registered,
                    &mut snapshot_checked_at,
                    &mut notify,
                    &mut attempted,
                )?;
                state_cursor = Self::state_cursor(&snapshot.state, snapshot_checked_at)?;
                if (registered || snapshot.state.stopped.is_some())
                    && ready(request, &snapshot, initial_refusal.as_ref())
                {
                    return Ok(snapshot);
                }
            } else {
                // Elapsed peer deadlines were reconciled; never reuse them as a wake.
                snapshot.state = state;
                snapshot_checked_at = current;
            }
        }
    }
}

/// Keep the parent's nonrecursive watch so a replaced settings directory is observable
/// even when the platform's earlier directory watch referred to its old identity.
pub(super) fn add_settings_watches<'a>(
    watched: &mut Vec<(&'a std::path::Path, RecursiveMode)>,
    project: &'a std::path::Path,
    settings_directory: &'a std::path::Path,
    directory_exists: bool,
) {
    if !watched.iter().any(|(path, _)| *path == project) {
        watched.push((project, RecursiveMode::NonRecursive));
    }
    if directory_exists && !watched.iter().any(|(path, _)| *path == settings_directory) {
        watched.push((settings_directory, RecursiveMode::NonRecursive));
    }
}

/// A report naming the directory itself can represent a replacement on a coalescing
/// stream. File-only modifications need no watcher re-registration.
pub(super) fn settings_directory_replaced(
    event: &Event,
    settings_directory: &std::path::Path,
) -> bool {
    event.paths.iter().any(|path| path == settings_directory)
        && matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
        )
}

fn settings_watch_change(watched: bool, exists: bool, replaced: bool) -> (bool, bool) {
    (
        watched && (replaced || !exists),
        exists && (replaced || !watched),
    )
}

pub(super) fn reconcile_settings_watch(
    watcher: &BackgroundWatcher,
    directory: &std::path::Path,
    watched: &mut bool,
    replaced: bool,
) {
    let exists = directory.is_dir();
    let (remove, add) = settings_watch_change(*watched, exists, replaced);
    let removed = [directory];
    let added = [(directory, RecursiveMode::NonRecursive)];
    watcher.change(
        if remove { &removed } else { &[] },
        if add { &added } else { &[] },
    );
    *watched = exists;
}

// Workers wait for their mailbox, not queue eligibility. Scheduling an unrelated
// claim deadline without refreshing queue facts would leave an elapsed zero timeout.
pub(super) fn claim_deadline(role: Role, snapshot: &Snapshot, checked_at: i64) -> Option<i64> {
    if role == Role::Worker {
        return None;
    }
    snapshot
        .live_claims
        .iter()
        .map(|t| t.expires_at)
        .filter(|at| *at > checked_at)
        .min()
}

/// HS2-RCKZSE: the integrator wakes once at the next release train departure, a one-shot
/// deadline like a claim expiry, so a scheduled train leaves without any polling.
pub(super) fn train_deadline(role: Role, snapshot: &Snapshot, checked_at: i64) -> Option<i64> {
    if role != Role::Integrator {
        return None;
    }
    snapshot
        .batches
        .as_ref()?
        .train
        .as_ref()?
        .next_departure_at
        .filter(|at| *at > checked_at)
}

/// Only the assignment authority schedules the next unelapsed starvation boundary.
pub(super) fn starvation_deadline(role: Role, snapshot: &Snapshot, checked_at: i64) -> Option<i64> {
    match (role, snapshot.state.authority) {
        (Role::Integrator, super::Authority::Integrator)
        | (Role::Dispatcher, super::Authority::Dispatcher) => {
            snapshot.starvation_deadline.filter(|at| *at > checked_at)
        }
        _ => None,
    }
}

/// The authority's refusal of this exact worker session's pending request (HS2-6WFCZR).
fn refusal(request: &WaitRequest, snapshot: &Snapshot) -> Option<RequestRefusal> {
    if request.role != Role::Worker {
        return None;
    }
    snapshot
        .state
        .workers
        .get(&request.id)
        .filter(|session| session.generation == request.generation)
        .and_then(|session| session.preferences.refusal.clone())
}

pub(super) fn ready(
    request: &WaitRequest,
    snapshot: &Snapshot,
    initial: Option<&RequestRefusal>,
) -> bool {
    if snapshot.state.stopped.is_some() {
        return true;
    }
    match request.role {
        Role::Worker => {
            snapshot
                .state
                .active_assignment(&request.id)
                .is_some_and(|a| a.generation == request.generation)
                // A newly recorded refusal wakes the worker once (HS2-6WFCZR).
                || refusal(request, snapshot).is_some_and(|current| Some(&current) != initial)
        }
        Role::Integrator | Role::Dispatcher => request
            .after
            .as_ref()
            .is_none_or(|after| after != &snapshot.cursor),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coordination::{ReturnRoute, State, tests::fixture};

    #[test]
    fn hs2_jxqjkr_settings_watch_keeps_parent_and_rearms_recreated_directory() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path();
        let settings = project.join(".hotsheet2");
        let mut watched = Vec::new();
        add_settings_watches(&mut watched, project, &settings, false);
        assert_eq!(watched, [(project, RecursiveMode::NonRecursive)]);
        add_settings_watches(&mut watched, project, &settings, true);
        assert_eq!(
            watched,
            [
                (project, RecursiveMode::NonRecursive),
                (settings.as_path(), RecursiveMode::NonRecursive)
            ]
        );
        assert_eq!(settings_watch_change(false, true, true), (false, true));
        assert_eq!(settings_watch_change(true, true, false), (false, false));
        assert_eq!(settings_watch_change(true, false, true), (true, false));
        assert_eq!(settings_watch_change(true, true, true), (true, true));
        let replaced = Event::new(EventKind::Modify(ModifyKind::Any)).add_path(settings.clone());
        assert!(settings_directory_replaced(&replaced, &settings));
        let ordinary =
            Event::new(EventKind::Modify(ModifyKind::Any)).add_path(settings.join("settings.json"));
        assert!(!settings_directory_replaced(&ordinary, &settings));
    }

    fn request() -> WaitRequest {
        WaitRequest {
            role: Role::Worker,
            id: "synthetic-worker".into(),
            generation: "generation-1".into(),
            lease_seconds: 120,
            return_route: ReturnRoute::HumanRelay,
            after: None,
            strategy: Default::default(),
            preferences: Default::default(),
        }
    }

    #[test]
    fn hs2_r745nb_next_reports_duplicate_wait_without_registering_it() {
        let (_root, coordinator) = fixture();
        let request = request();
        let before = coordinator.state().unwrap();
        let _active = coordinator.lock_waiter(&request).unwrap();
        let error = coordinator.next(&request).unwrap_err();
        assert_eq!((error.code(), error.status()), ("conflict", 409));
        assert_eq!(error.to_string(), "another active wait owns this session");
        assert_eq!(coordinator.state().unwrap(), before);
    }

    #[test]
    fn hs2_r745nb_next_preserves_corrupt_state_and_releases_the_wait_lock() {
        let (_root, coordinator) = fixture();
        let path = coordinator.directory.join("state.json");
        let bytes = b"{";
        std::fs::write(&path, bytes).unwrap();
        let diagnostic = serde_json::from_slice::<State>(bytes)
            .unwrap_err()
            .to_string();

        let request = request();
        let error = coordinator.next(&request).unwrap_err();
        assert_eq!((error.code(), error.status()), ("corrupt", 500));
        assert_eq!(error.to_string(), diagnostic);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert!(coordinator.lock_waiter(&request).is_ok());
    }
}
