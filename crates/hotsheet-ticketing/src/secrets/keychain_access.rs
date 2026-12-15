use std::cell::RefCell;
use std::sync::Arc;

/// A content-free result from the native Keychain call. A missing item is an answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeychainAccessOutcome {
    Answered,
    Denied,
    Unavailable,
}

/// Observe only the native access made by one explicitly scoped operation.
pub trait KeychainAccessObserver: Send + Sync {
    fn access_started(&self) -> u64;
    fn access_finished(&self, sequence: u64, outcome: KeychainAccessOutcome);
}

thread_local! {
    static OBSERVER: RefCell<Option<Arc<dyn KeychainAccessObserver>>> = const { RefCell::new(None) };
}

struct ObserverScope(Option<Arc<dyn KeychainAccessObserver>>);

impl Drop for ObserverScope {
    fn drop(&mut self) {
        OBSERVER.replace(self.0.take());
    }
}

/// Install an observer only on the current thread for this synchronous operation.
pub fn observe_keychain_access<T>(
    observer: Arc<dyn KeychainAccessObserver>,
    operation: impl FnOnce() -> T,
) -> T {
    let _scope = ObserverScope(OBSERVER.replace(Some(observer)));
    operation()
}

#[cfg(any(test, target_os = "macos"))]
pub(super) fn observe_native_keychain_access<T>(
    access: impl FnOnce() -> (T, KeychainAccessOutcome),
) -> T {
    struct PendingAccess {
        observer: Arc<dyn KeychainAccessObserver>,
        sequence: u64,
        outcome: KeychainAccessOutcome,
    }

    impl Drop for PendingAccess {
        fn drop(&mut self) {
            self.observer.access_finished(self.sequence, self.outcome);
        }
    }

    let Some(observer) = OBSERVER.with(|current| current.borrow().clone()) else {
        return access().0;
    };
    let mut pending = PendingAccess {
        sequence: observer.access_started(),
        observer,
        outcome: KeychainAccessOutcome::Unavailable,
    };
    let (result, outcome) = access();
    pending.outcome = outcome;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<Option<KeychainAccessOutcome>>>);

    impl KeychainAccessObserver for Recorder {
        fn access_started(&self) -> u64 {
            let mut events = self.0.lock().unwrap();
            events.push(None);
            events.len() as u64
        }

        fn access_finished(&self, sequence: u64, outcome: KeychainAccessOutcome) {
            let mut events = self.0.lock().unwrap();
            assert_eq!(sequence, events.len() as u64);
            events.push(Some(outcome));
        }
    }

    #[test]
    fn hs2_286111_observes_only_native_reads_in_the_current_scope() {
        use KeychainAccessOutcome::{Answered, Denied, Unavailable};
        let outer = Arc::new(Recorder::default());
        let inner = Arc::new(Recorder::default());
        assert_eq!(observe_native_keychain_access(|| (10, Answered)), 10);
        observe_keychain_access(outer.clone(), || {
            assert_eq!(observe_native_keychain_access(|| (11, Answered)), 11);
            observe_keychain_access(inner.clone(), || {
                assert_eq!(observe_native_keychain_access(|| (12, Denied)), 12);
            });
            let interrupted = std::panic::catch_unwind(|| {
                observe_native_keychain_access::<()>(|| panic!("synthetic interrupted native read"))
            });
            assert!(interrupted.is_err());
        });
        assert_eq!(observe_native_keychain_access(|| (13, Answered)), 13);
        assert_eq!(
            *outer.0.lock().unwrap(),
            [None, Some(Answered), None, Some(Unavailable)]
        );
        assert_eq!(*inner.0.lock().unwrap(), [None, Some(Denied)]);
    }
}
