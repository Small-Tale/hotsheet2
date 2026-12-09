use super::StartupSteps;
use std::time::{Duration, Instant};

/// HS2-RSRATT: each step reports only its own time, and the total covers every step since
/// the start, so a slow step stands out instead of inflating the steps after it.
#[test]
fn hs2_rsratt_each_startup_step_reports_its_own_time() {
    let start = Instant::now();
    let mut steps = StartupSteps::starting_at(start);
    let first = start + Duration::from_millis(40);
    let second = first + Duration::from_secs(150);
    let third = second + Duration::from_millis(5);

    assert_eq!(steps.split_at(first), Duration::from_millis(40));
    assert_eq!(steps.split_at(second), Duration::from_secs(150));
    assert_eq!(steps.split_at(third), Duration::from_millis(5));
    assert_eq!(steps.total_at(third), Duration::from_millis(150_045));
}

/// A mark that is not after the previous one reports zero rather than panicking.
#[test]
fn hs2_rsratt_an_out_of_order_mark_reports_zero() {
    let start = Instant::now() + Duration::from_secs(1);
    let mut steps = StartupSteps::starting_at(start);
    assert_eq!(
        steps.split_at(start - Duration::from_millis(10)),
        Duration::ZERO
    );
    assert_eq!(
        steps.total_at(start - Duration::from_millis(10)),
        Duration::ZERO
    );
}

/// The logging marks run without a subscriber and keep the running total.
#[test]
fn hs2_rsratt_logging_marks_advance_the_split() {
    let mut steps = StartupSteps::start();
    steps.step("synthetic step");
    steps.bound();
    assert!(steps.total_at(Instant::now()) < Duration::from_secs(60));
}
