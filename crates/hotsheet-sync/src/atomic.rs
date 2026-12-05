//! Atomic operations shared by Hot Sheet's diagnostic counters.

use std::sync::atomic::{AtomicU64, Ordering};

/// Increment a diagnostic counter with relaxed ordering and return its new value.
/// Once the counter reaches `u64::MAX`, further increments leave it saturated.
pub fn saturating_increment_relaxed(counter: &AtomicU64) -> u64 {
    let mut current = counter.load(Ordering::Relaxed);
    loop {
        let next = current.saturating_add(1);
        match counter.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(actual) => current = actual,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn hs2_c800t6_saturating_increment_returns_the_new_value_without_wrapping() {
        let counter = AtomicU64::new(u64::MAX - 2);
        assert_eq!(saturating_increment_relaxed(&counter), u64::MAX - 1);
        assert_eq!(saturating_increment_relaxed(&counter), u64::MAX);
        assert_eq!(saturating_increment_relaxed(&counter), u64::MAX);
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }

    #[test]
    fn hs2_c800t6_concurrent_increments_return_each_new_value_once() {
        let counter = AtomicU64::new(0);
        let start = Barrier::new(4);
        let mut observed = std::thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 0..4 {
                workers.push(scope.spawn(|| {
                    start.wait();
                    (0..32)
                        .map(|_| saturating_increment_relaxed(&counter))
                        .collect::<Vec<_>>()
                }));
            }
            let mut values = Vec::new();
            for worker in workers {
                values.extend(worker.join().unwrap());
            }
            values
        });
        observed.sort_unstable();
        assert_eq!(observed, (1..=128).collect::<Vec<_>>());
        assert_eq!(counter.load(Ordering::Relaxed), 128);
    }
}
