use std::sync::Arc;
use std::time::Duration;

use hotsheet_ticketing::secrets::{
    KeychainAccessObserver, KeychainAccessOutcome, observe_keychain_access,
};
use serde::Serialize;
use tokio::sync::watch;

const MAX_WAIT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CredentialAccessPhase {
    #[default]
    Idle,
    Waiting,
    Denied,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct CredentialAccessSnapshot {
    pub(crate) revision: u64,
    pub(crate) phase: CredentialAccessPhase,
}

#[derive(Default)]
struct Reads {
    snapshot: CredentialAccessSnapshot,
    active: usize,
    newest: u64,
    outcome: Option<KeychainAccessOutcome>,
}

impl Reads {
    fn phase(&mut self, phase: CredentialAccessPhase) -> bool {
        if self.snapshot.phase == phase {
            return false;
        }
        self.snapshot.phase = phase;
        self.snapshot.revision += 1;
        true
    }
}

/// One server's startup credential reads. Watching this state never loads a credential.
pub(crate) struct CredentialAccess(watch::Sender<Reads>);

impl Default for CredentialAccess {
    fn default() -> Self {
        Self(watch::channel(Reads::default()).0)
    }
}

impl CredentialAccess {
    pub(crate) fn observe<T>(self: &Arc<Self>, operation: impl FnOnce() -> T) -> T {
        observe_keychain_access(self.clone(), operation)
    }

    pub(crate) async fn watch(&self, after: Option<u64>, wait_ms: u64) -> CredentialAccessSnapshot {
        let mut current = self.0.subscribe();
        let snapshot = current.borrow_and_update().snapshot;
        if after == Some(snapshot.revision) && wait_ms > 0 {
            let wait = Duration::from_millis(wait_ms).min(MAX_WAIT);
            let _ = tokio::time::timeout(wait, current.changed()).await; // An idle watch returns the current snapshot.
        }
        current.borrow().snapshot
    }
}

impl KeychainAccessObserver for CredentialAccess {
    fn access_started(&self) -> u64 {
        let mut newest = 0;
        self.0.send_if_modified(|reads| {
            reads.active += 1;
            reads.newest += 1;
            reads.outcome = None;
            newest = reads.newest;
            reads.phase(CredentialAccessPhase::Waiting)
        });
        newest
    }

    fn access_finished(&self, sequence: u64, outcome: KeychainAccessOutcome) {
        self.0.send_if_modified(|reads| {
            reads.active -= 1;
            if sequence == reads.newest {
                reads.outcome = Some(outcome);
            }
            if reads.active > 0 {
                return false;
            }
            reads.phase(match reads.outcome {
                Some(KeychainAccessOutcome::Denied) => CredentialAccessPhase::Denied,
                Some(KeychainAccessOutcome::Unavailable) => CredentialAccessPhase::Unavailable,
                _ => CredentialAccessPhase::Idle,
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hs2_286111_reads_wake_one_revision_and_use_the_newest_outcome() {
        let access = CredentialAccess::default();
        assert_eq!(
            access.watch(None, 0).await,
            CredentialAccessSnapshot::default()
        );

        let waiting = access.watch(Some(0), 1_000);
        tokio::pin!(waiting);
        assert!(futures_util::poll!(&mut waiting).is_pending());
        let old = access.access_started();
        let current = access.access_started();
        let snapshot = waiting.await;
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.phase, CredentialAccessPhase::Waiting);

        let settled = access.watch(Some(1), 1_000);
        tokio::pin!(settled);
        assert!(futures_util::poll!(&mut settled).is_pending());
        access.access_finished(current, KeychainAccessOutcome::Denied);
        assert!(futures_util::poll!(&mut settled).is_pending());
        access.access_finished(old, KeychainAccessOutcome::Answered);
        let snapshot = settled.await;
        assert_eq!(snapshot.revision, 2);
        assert_eq!(snapshot.phase, CredentialAccessPhase::Denied);

        let retry = access.access_started();
        assert_eq!(
            access.watch(None, 0).await.phase,
            CredentialAccessPhase::Waiting
        );
        access.access_finished(retry, KeychainAccessOutcome::Answered);
        let snapshot = access.watch(None, 0).await;
        assert_eq!(snapshot.revision, 4);
        assert_eq!(snapshot.phase, CredentialAccessPhase::Idle);
    }
}
