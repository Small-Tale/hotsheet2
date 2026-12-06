//! HS2-NA5TH8: diagnostics for operations that preserve their fallback after failure.
use std::sync::atomic::AtomicU64;

use hotsheet_sync::atomic::saturating_increment_relaxed;
use hotsheet_ticketing::orchestration::{OrchestrationError, valid_identifier};

static FAILURES: AtomicU64 = AtomicU64::new(0);

/// Report a failed best-effort operation by stable code and retain its original fallback.
pub fn best_effort<T>(
    operation: &'static str,
    checkout_id: Option<&str>,
    subject_id: Option<&str>,
    result: Result<T, OrchestrationError>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            record_best_effort_failure(operation, checkout_id, subject_id, error.code());
            None
        }
    }
}

/// Report a failure already classified by its caller. Pass static codes and opaque ids only.
pub fn record_best_effort_failure(
    operation: &'static str,
    checkout_id: Option<&str>,
    subject_id: Option<&str>,
    code: &'static str,
) {
    let failure_count = saturating_increment_relaxed(&FAILURES);
    tracing::warn!(
        operation,
        checkout_id = checkout_id.filter(|id| valid_identifier(id).is_ok()),
        subject_id = subject_id.filter(|id| valid_identifier(id).is_ok()),
        code,
        failure_count,
        "orchestration best-effort operation failed"
    );
}
