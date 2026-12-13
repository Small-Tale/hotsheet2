//! The backend contract. Every call blocks; async callers run it on a blocking thread.

use std::time::Duration;

use crate::cancel::WaitCancel;
use crate::codec::MetadataCodecs;
use crate::error::ClaimError;
use crate::model::{
    AcquireRequest, Capabilities, Claim, Grant, Namespace, ResourceRef, WaitOutcome,
};

/// One claim backend. Implementations must make `acquire` atomic (compare-and-swap) and
/// hand out a fencing token greater than every earlier one for that resource, or else
/// advertise [`crate::Guarantee::AdvisoryOnly`]. Expiry always uses the backend's clock.
pub trait ClaimBackend: Send + Sync {
    /// What this backend guarantees and how it waits.
    fn capabilities(&self) -> Capabilities;

    /// The metadata codecs keyed for this backend's configuration.
    fn codecs(&self) -> Result<MetadataCodecs, ClaimError>;

    /// Take the resource now, or fail with [`ClaimError::HeldBy`].
    fn acquire(&self, target: &ResourceRef, request: &AcquireRequest) -> Result<Grant, ClaimError>;

    /// Take the resource, blocking up to `timeout` for a release or an expiry. Fails with
    /// [`ClaimError::WaitTimedOut`] naming the holder. Never polls on a fixed interval.
    fn acquire_wait(
        &self,
        target: &ResourceRef,
        request: &AcquireRequest,
        timeout: Duration,
    ) -> Result<Grant, ClaimError>;

    /// Extend the token's own claim to `duration` from the backend's now.
    fn renew(&self, renewal_token: &str, duration: Duration) -> Result<Claim, ClaimError>;

    /// End the token's own claim early and revoke the token. Returns the ended claim.
    fn release(&self, renewal_token: &str) -> Result<Claim, ClaimError>;

    /// The live claim on a resource, if any. Never acquires.
    fn get(&self, target: &ResourceRef) -> Result<Option<Claim>, ClaimError>;

    /// Every live claim in a namespace, by resource name.
    fn list(&self, namespace: &Namespace) -> Result<Vec<Claim>, ClaimError>;

    /// HS2-YDZAFH: every namespace this backend keeps state for, sorted. A namespace in
    /// the list may hold no live claim; one that is not listed holds none. Never
    /// creates anything.
    fn namespaces(&self) -> Result<Vec<Namespace>, ClaimError>;

    /// Block until the resource is free or `timeout` passes, without acquiring it.
    fn wait_free(&self, target: &ResourceRef, timeout: Duration)
    -> Result<WaitOutcome, ClaimError>;

    /// HS2-2W2PTX: [`Self::wait_free`] that `cancel` can end early, with
    /// [`ClaimError::Interrupted`]. The default only honours a cancel made before the
    /// wait starts and otherwise waits like [`Self::wait_free`]; a backend that parks on
    /// a signal of its own (the local backend) overrides it to wake at once.
    fn wait_free_cancellable(
        &self,
        target: &ResourceRef,
        timeout: Duration,
        cancel: &WaitCancel,
    ) -> Result<WaitOutcome, ClaimError> {
        if cancel.is_cancelled() {
            return Err(ClaimError::Interrupted);
        }
        self.wait_free(target, timeout)
    }

    /// Check a fencing token a protected resource received. `Ok` only while it is the
    /// live claim's token; [`ClaimError::NotHolder`] once a later grant exists and
    /// [`ClaimError::Expired`] once the lease lapsed while its history is retained.
    fn verify_fencing(&self, target: &ResourceRef, fencing_token: u64) -> Result<(), ClaimError>;
}
