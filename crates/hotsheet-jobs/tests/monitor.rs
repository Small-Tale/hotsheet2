//! HS2-5TC1GQ: the monitor's step function against the real store, a hand-moved clock and
//! a scripted source. Process lifecycle is covered through the built CLI in
//! `crates/hotsheet-cli/tests/job_monitor.rs`.

mod common;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use common::{CHECKOUT, Fixture, LEASE_MS, LOST_AFTER_MS, external, fixture, new_job};
use hotsheet_jobs::{
    CURRENT_STEP_KEY, CancelReply, Capabilities, ExternalRef, FIXTURE_KIND, FeedLine,
    FixtureWatchSource, Job, Liveness, Monitor, MonitorConfig, MonitorControl, MonitorExit,
    NoProbe, Observation, Observed, Outcome, Poll, ProducerFamily, Status, Step, StepStatus,
    UNREACHABLE_POLLS_KEY, UNREACHABLE_REASON_KEY, UNREACHABLE_SINCE_KEY, Unreachable,
    WATCH_STATE_KEY, WATCH_UNREACHABLE, Wake, WatchError, WatchSource,
};

const POLL_MS: u64 = 100;
const RENEW_MS: u64 = LEASE_MS / 3;

#[derive(Default)]
struct Script {
    replies: VecDeque<Result<Poll, WatchError>>,
    polls: Vec<u64>,
    cancels: usize,
    cancel_reply: Option<CancelReply>,
    forgotten: Vec<String>,
}

/// Answers polls from a queue; an empty queue answers "not modified".
#[derive(Clone, Default)]
struct Scripted(Arc<Mutex<Script>>);

impl Scripted {
    fn push(&self, reply: Result<Poll, WatchError>) {
        self.0.lock().unwrap().replies.push_back(reply);
    }

    fn observe(&self, state: Observed) {
        self.push(Ok(Poll::Observed(Box::new(Observation::new(state)))));
    }

    fn polls(&self) -> Vec<u64> {
        self.0.lock().unwrap().polls.clone()
    }

    fn cancels(&self) -> usize {
        self.0.lock().unwrap().cancels
    }

    fn reply_to_cancel(&self, reply: CancelReply) {
        self.0.lock().unwrap().cancel_reply = Some(reply);
    }
}

impl WatchSource for Scripted {
    fn kind(&self) -> &str {
        "fixture"
    }

    fn poll(&mut self, _job: &Job, now_ms: u64) -> Result<Poll, WatchError> {
        let mut script = self.0.lock().unwrap();
        script.polls.push(now_ms);
        script.replies.pop_front().unwrap_or(Ok(Poll::NotModified))
    }

    fn cancel(&mut self, _job: &Job) -> CancelReply {
        let mut script = self.0.lock().unwrap();
        script.cancels += 1;
        script
            .cancel_reply
            .clone()
            .unwrap_or(CancelReply::Unsupported)
    }

    fn forget(&mut self, job_id: &str) {
        self.0.lock().unwrap().forgotten.push(job_id.to_owned());
    }
}

fn monitor_config() -> MonitorConfig {
    MonitorConfig {
        poll_ms: POLL_MS,
        max_poll_ms: 400,
        max_error_ms: 1_600,
        idle_exit_ms: 2_000,
        ..MonitorConfig::default()
    }
}

fn monitor(fx: &Fixture, owner: &str, source: &Scripted) -> Monitor {
    let mut monitor = Monitor::new(fx.store.clone(), owner, monitor_config());
    monitor.register(Box::new(source.clone()));
    monitor
}

fn outcome(text: &str) -> Outcome {
    Outcome {
        summary: Some(text.into()),
        refs: BTreeMap::new(),
    }
}

/// Moves the manual clock to each requested wake time and stops after a set number.
struct Stepper<'a> {
    fx: &'a Fixture,
    stop_after: Option<usize>,
    waits: usize,
}

impl MonitorControl for Stepper<'_> {
    fn wait_until(&mut self, wake_ms: u64) -> Wake {
        self.waits += 1;
        if self.stop_after.is_some_and(|limit| self.waits > limit) {
            return Wake::Stop;
        }
        assert!(self.waits < 10_000, "the monitor never finished");
        self.fx.clock.set(wake_ms.max(self.fx.store.now_ms()));
        Wake::Continue
    }
}

#[test]
fn it_attaches_to_a_queued_watch_job_and_reports_what_it_observes() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    let mut steps = Step::new("build", "Build");
    steps.status = StepStatus::Active;
    source.push(Ok(Poll::Observed(Box::new(Observation {
        steps: Some(vec![steps.clone()]),
        eta_finish_at_ms: Some(2_000_000),
        latest: BTreeMap::from([("current_step".to_owned(), "Build".to_owned())]),
        url: Some("https://ci.example.test/run/1".into()),
        feed: vec![FeedLine::info("run started")],
        ..Observation::new(Observed::Running)
    }))));

    let mut monitor = monitor(&fx, "monitor-a", &source);
    assert_eq!(monitor.kinds(), ["fixture"]);
    let tick = monitor.tick().unwrap();
    assert_eq!((tick.watching, tick.idle_ms), (1, 0));
    assert_eq!(tick.next_wake_ms, fx.store.now_ms() + POLL_MS);

    let job = fx.get(&job.id);
    assert_eq!(job.status, Status::Running);
    let lease = job.lease.clone().unwrap();
    assert_eq!((lease.owner.as_str(), lease.generation), ("monitor-a", 1));
    assert_eq!(job.steps, [steps]);
    assert_eq!(job.eta().unwrap().finish_at_ms, 2_000_000);
    assert_eq!(job.latest["current_step"], "Build");
    assert_eq!(job.url.as_deref(), Some("https://ci.example.test/run/1"));
    let feed = fx.store.read_feed(CHECKOUT, &job.id, 0, 10).unwrap();
    assert_eq!(feed.entries[0].text, "run started");
    assert_eq!(source.polls().len(), 1);
}

#[test]
fn a_url_is_published_only_for_a_kind_that_declares_it() {
    let fx = fixture();
    let source = Scripted::default();
    let mut plain = new_job(ProducerFamily::Watch);
    plain.capabilities = Capabilities::default();
    let job = fx.store.create(plain).unwrap();
    source.push(Ok(Poll::Observed(Box::new(Observation {
        url: Some("https://ci.example.test/run/1".into()),
        ..Observation::new(Observed::Running)
    }))));
    monitor(&fx, "monitor-a", &source).tick().unwrap();
    let job = fx.get(&job.id);
    assert_eq!((job.status, job.url), (Status::Running, None));
}

#[test]
fn it_serves_only_watch_jobs_of_kinds_it_has_a_source_for() {
    let fx = fixture();
    let source = Scripted::default();
    let owned = fx.create(ProducerFamily::Owned);
    let reported = fx.create(ProducerFamily::Reported);
    let mut other_kind = new_job(ProducerFamily::Watch);
    other_kind.kind.name = "some-other-ci".into();
    let other_kind = fx.store.create(other_kind).unwrap();
    let mut anonymous = new_job(ProducerFamily::Watch);
    anonymous.external = None;
    let anonymous = fx.store.create(anonymous).unwrap();
    let (finished, _) = fx.job_in(ProducerFamily::Watch, Status::Succeeded);

    let before = fx.store.revision(CHECKOUT).unwrap();
    let mut monitor = monitor(&fx, "monitor-a", &source);
    let tick = monitor.tick().unwrap();
    assert_eq!(tick.watching, 0);
    assert_eq!(
        fx.store.revision(CHECKOUT).unwrap(),
        before,
        "nothing written"
    );
    for id in [&owned.id, &reported.id, &other_kind.id, &anonymous.id] {
        assert_eq!(fx.get(id).status, Status::Queued);
    }
    assert_eq!(fx.get(&finished.id).status, Status::Succeeded);
    assert!(source.polls().is_empty());
}

#[test]
fn it_renews_the_lease_between_polls_and_writes_nothing_when_nothing_is_due() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Waiting);
    let mut monitor = Monitor::new(
        fx.store.clone(),
        "monitor-a",
        MonitorConfig {
            poll_ms: 10 * LEASE_MS,
            max_poll_ms: 10 * LEASE_MS,
            ..monitor_config()
        },
    );
    monitor.register(Box::new(source.clone()));
    let first = monitor.tick().unwrap();
    assert_eq!(first.next_wake_ms, fx.store.now_ms() + RENEW_MS);
    let attached = fx.get(&job.id);

    // Ticks before anything is due change nothing on disk.
    for _ in 0..3 {
        fx.clock.advance(RENEW_MS / 4);
        monitor.tick().unwrap();
        assert_eq!(fx.get(&job.id), attached);
    }
    // The poll interval is far longer than the lease: renewals alone keep the Job live.
    for _ in 0..12 {
        fx.clock.advance(RENEW_MS);
        let tick = monitor.tick().unwrap();
        assert_eq!(tick.watching, 1);
        let job = fx.get(&job.id);
        assert_eq!(job.liveness(fx.store.now_ms()), Liveness::Live);
        assert_eq!(job.lease.unwrap().expires_ms, fx.store.now_ms() + LEASE_MS);
    }
    assert_eq!(source.polls().len(), 1, "renewals alone, no extra poll");
    assert!(
        fx.store
            .reconcile(CHECKOUT, &NoProbe)
            .unwrap()
            .lost
            .is_empty()
    );
}

#[test]
fn unchanged_polls_back_off_to_a_ceiling_and_a_change_resets_the_interval() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Waiting);
    let mut monitor = monitor(&fx, "monitor-a", &source);
    let start = fx.store.now_ms();
    let mut control = Stepper {
        fx: &fx,
        stop_after: Some(60),
        waits: 0,
    };
    // Six unchanged polls, then a change, then unchanged again.
    for _ in 0..6 {
        source.push(Ok(Poll::NotModified));
    }
    source.observe(Observed::Running);
    assert_eq!(monitor.run(&mut control).unwrap(), MonitorExit::Stopped);

    let polls: Vec<u64> = source.polls().iter().map(|at| at - start).collect();
    let gaps: Vec<u64> = polls.windows(2).map(|pair| pair[1] - pair[0]).collect();
    // 100 after the first observation, then +50% each time up to the 400 ceiling,
    // back to 100 after the change, and growing again.
    assert_eq!(
        &gaps[..10],
        [100, 150, 225, 337, 400, 400, 400, 100, 150, 225]
    );
    assert_eq!(fx.get(&job.id).status, Status::Running);
}

#[test]
fn failed_polls_back_off_keep_the_lease_and_clear_when_the_source_recovers() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Running);
    for _ in 0..6 {
        source.push(Err(WatchError::Transient {
            retry_after_ms: None,
            reason: Unreachable::Server,
        }));
    }
    source.push(Err(WatchError::Transient {
        retry_after_ms: Some(5_000),
        reason: Unreachable::RateLimited,
    }));
    source.observe(Observed::Running);
    let mut monitor = monitor(&fx, "monitor-a", &source);
    let start = fx.store.now_ms();
    let mut marked = false;
    while source.polls().len() < 9 {
        let tick = monitor.tick().unwrap();
        assert_eq!(tick.watching, 1);
        let job = fx.get(&job.id);
        // The monitor is alive throughout: the Job never stalls while polls fail.
        assert_eq!(job.liveness(fx.store.now_ms()), Liveness::Live);
        assert_eq!(job.status, Status::Running);
        marked |= job.latest.get(WATCH_STATE_KEY).map(String::as_str) == Some("retrying");
        fx.clock.set(tick.next_wake_ms);
    }
    assert!(marked, "the retry state was visible while polls failed");
    let polls: Vec<u64> = source.polls().iter().map(|at| at - start).collect();
    let gaps: Vec<u64> = polls.windows(2).map(|pair| pair[1] - pair[0]).collect();
    // Doubling from the base, capped at 1600, and the provider's own delay wins when longer.
    assert_eq!(gaps, [100, 200, 400, 800, 1_600, 1_600, 1_600, 5_000]);
    let job = fx.get(&job.id);
    assert!(!job.latest.contains_key(WATCH_STATE_KEY));
    assert_eq!(job.lease.unwrap().generation, 1);
}

fn unreachable(reason: Unreachable) -> Result<Poll, WatchError> {
    Err(WatchError::Transient {
        retry_after_ms: None,
        reason,
    })
}

/// Step on the clock until the source has been polled once more.
fn poll_once(fx: &Fixture, monitor: &mut Monitor, source: &Scripted) {
    let polled = source.polls().len();
    while source.polls().len() == polled {
        let tick = monitor.tick().unwrap();
        if source.polls().len() == polled {
            fx.clock.set(tick.next_wake_ms.max(fx.store.now_ms() + 1));
        }
    }
}

/// HS2-SG75V9: an outage records when it began and why. Later failures and a new monitor
/// keep the start, a new reason replaces the reason, and the first good poll clears both.
#[test]
fn hs2_sg75v9_an_outage_keeps_its_start_across_failures_and_restarts_until_a_poll_succeeds() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    let outage = |fx: &Fixture| {
        let job = fx.get(&job.id);
        (
            job.latest.get(UNREACHABLE_SINCE_KEY).cloned(),
            job.latest.get(UNREACHABLE_REASON_KEY).cloned(),
        )
    };
    source.observe(Observed::Running);
    source.push(unreachable(Unreachable::Offline));
    source.push(unreachable(Unreachable::Offline));
    source.push(unreachable(Unreachable::Credentials));
    let mut first = monitor(&fx, "monitor-a", &source);
    first.tick().unwrap();
    assert_eq!(outage(&fx), (None, None));

    // The first failure sets the start.
    poll_once(&fx, &mut first, &source);
    let began = fx.store.now_ms().to_string();
    assert_eq!(outage(&fx), (Some(began.clone()), Some("offline".into())));
    assert_eq!(fx.get(&job.id).latest[WATCH_STATE_KEY], "retrying");

    // A repeated failure keeps it; a new reason keeps it and replaces the reason.
    poll_once(&fx, &mut first, &source);
    assert_eq!(outage(&fx), (Some(began.clone()), Some("offline".into())));
    poll_once(&fx, &mut first, &source);
    assert_eq!(
        outage(&fx),
        (Some(began.clone()), Some("credentials".into()))
    );

    // A new monitor reads the start from the Job instead of restarting it.
    first.release_all();
    fx.clock.advance(POLL_MS);
    source.push(unreachable(Unreachable::Server));
    let mut second = monitor(&fx, "monitor-b", &source);
    poll_once(&fx, &mut second, &source);
    assert_eq!(fx.get(&job.id).lease.unwrap().owner, "monitor-b");
    assert_eq!(outage(&fx), (Some(began), Some("server".into())));

    // The first good poll, even an unchanged one, clears the outage.
    poll_once(&fx, &mut second, &source);
    assert_eq!(outage(&fx), (None, None));
    assert!(!fx.get(&job.id).latest.contains_key(WATCH_STATE_KEY));

    // A later outage starts afresh.
    source.push(unreachable(Unreachable::Offline));
    poll_once(&fx, &mut second, &source);
    assert_eq!(
        outage(&fx),
        (Some(fx.store.now_ms().to_string()), Some("offline".into()))
    );
}

const GIVE_UP_MS: u64 = 10_000;
const GIVE_UP_POLLS: u32 = 5;

/// HS2-405WN6: the test monitor with small give-up bounds.
fn giving_up(fx: &Fixture, owner: &str, source: &Scripted) -> Monitor {
    let mut monitor = Monitor::new(
        fx.store.clone(),
        owner,
        MonitorConfig {
            give_up_after_ms: GIVE_UP_MS,
            give_up_after_polls: GIVE_UP_POLLS,
            ..monitor_config()
        },
    );
    monitor.register(Box::new(source.clone()));
    monitor
}

fn failed_polls(fx: &Fixture, id: &str) -> Option<u32> {
    fx.get(id)
        .latest
        .get(UNREACHABLE_POLLS_KEY)
        .map(|polls| polls.parse().unwrap())
}

/// HS2-405WN6: the shipped bounds are the maintainer's choice: 7 days and 72 failed polls.
#[test]
fn hs2_405wn6_the_shipped_give_up_bounds_are_a_week_and_72_failed_polls() {
    let config = MonitorConfig::default();
    assert_eq!(config.give_up_after_ms, 7 * 24 * 60 * 60 * 1_000);
    assert_eq!(config.give_up_after_polls, 72);
    // 72 polls at the 5-minute failure ceiling is six hours of awake polling.
    assert_eq!(
        u64::from(config.give_up_after_polls) * config.max_error_ms,
        6 * 60 * 60 * 1_000
    );
}

/// HS2-405WN6: a machine that slept past the wall-time bound attempted no polls, so waking
/// up offline does not give the watch up. Only the count of polls actually attempted can
/// complete the second bound.
#[test]
fn hs2_405wn6_a_sleep_past_the_wall_time_bound_does_not_give_up() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    for _ in 0..GIVE_UP_POLLS {
        source.push(unreachable(Unreachable::Offline));
    }
    let mut monitor = giving_up(&fx, "monitor-a", &source);
    poll_once(&fx, &mut monitor, &source);
    let began = fx.store.now_ms();
    assert_eq!(failed_polls(&fx, &job.id), Some(1));

    // Asleep far past the wall-time bound; the first poll after waking still fails.
    fx.clock.advance(GIVE_UP_MS * 10);
    poll_once(&fx, &mut monitor, &source);
    let woke = fx.get(&job.id);
    assert!(woke.status.is_active());
    assert_eq!(woke.liveness(fx.store.now_ms()), Liveness::Live);
    assert_eq!(woke.latest[UNREACHABLE_SINCE_KEY], began.to_string());
    assert_eq!(failed_polls(&fx, &job.id), Some(2));

    // Polls attempted while awake complete the count, and only then is it given up.
    for attempted in 3..GIVE_UP_POLLS {
        poll_once(&fx, &mut monitor, &source);
        assert!(fx.get(&job.id).status.is_active());
        assert_eq!(failed_polls(&fx, &job.id), Some(attempted));
    }
    poll_once(&fx, &mut monitor, &source);
    let done = fx.get(&job.id);
    assert_eq!(done.status, Status::Failed);
    let refs = done.outcome.unwrap().refs;
    assert_eq!(refs[WATCH_STATE_KEY], WATCH_UNREACHABLE);
    assert_eq!(refs[UNREACHABLE_SINCE_KEY], began.to_string());
    assert_eq!(refs[UNREACHABLE_REASON_KEY], "offline");
    assert_eq!(refs[UNREACHABLE_POLLS_KEY], GIVE_UP_POLLS.to_string());
    assert!(!refs.contains_key("gate"), "a CI gate reads it as unknown");
}

/// HS2-405WN6: an awake machine that keeps failing reaches the poll count early, then is
/// given up by the first failed poll at or past the wall-time bound, not before.
#[test]
fn hs2_405wn6_awake_failures_give_up_at_the_wall_time_bound() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    for _ in 0..100 {
        source.push(unreachable(Unreachable::Server));
    }
    let mut monitor = giving_up(&fx, "monitor-a", &source);
    poll_once(&fx, &mut monitor, &source);
    let began = fx.store.now_ms();
    let mut last_alive = began;
    loop {
        poll_once(&fx, &mut monitor, &source);
        if !fx.get(&job.id).status.is_active() {
            break;
        }
        last_alive = fx.store.now_ms();
    }
    let gave_up = fx.store.now_ms();
    assert!(last_alive - began < GIVE_UP_MS, "it lived until the bound");
    assert!(
        gave_up - began >= GIVE_UP_MS,
        "it gave up only at the bound"
    );
    let attempted = u32::try_from(source.polls().len()).unwrap();
    assert!(attempted > GIVE_UP_POLLS);
    let done = fx.get(&job.id);
    assert_eq!(done.status, Status::Failed);
    let outcome = done.outcome.unwrap();
    assert_eq!(outcome.refs[WATCH_STATE_KEY], WATCH_UNREACHABLE);
    assert_eq!(outcome.refs[UNREACHABLE_REASON_KEY], "server");
    // Every poll attempted failed and was counted.
    assert_eq!(outcome.refs[UNREACHABLE_POLLS_KEY], attempted.to_string());
    assert!(outcome.summary.unwrap().contains("unreachable (server)"));

    // The Job no longer holds the monitor, which leaves when idle.
    let tick = monitor.tick().unwrap();
    assert_eq!(tick.watching, 0);
    let polled = source.polls().len();
    let mut control = Stepper {
        fx: &fx,
        stop_after: None,
        waits: 0,
    };
    assert_eq!(monitor.run(&mut control).unwrap(), MonitorExit::Idle);
    assert_eq!(source.polls().len(), polled, "no poll after giving up");
}

/// HS2-405WN6: the failed-poll count is kept on the Job, so a new monitor continues it;
/// a poll that succeeds before the bound clears it, and a later outage counts afresh.
#[test]
fn hs2_405wn6_the_count_survives_a_restart_and_a_recovery_resets_it() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    for _ in 0..3 {
        source.push(unreachable(Unreachable::Credentials));
    }
    let mut first = giving_up(&fx, "monitor-a", &source);
    for _ in 0..3 {
        poll_once(&fx, &mut first, &source);
    }
    assert_eq!(failed_polls(&fx, &job.id), Some(3));
    first.release_all();

    // A new monitor continues the count, well past the wall-time bound.
    fx.clock.advance(GIVE_UP_MS);
    source.push(unreachable(Unreachable::Credentials));
    let mut second = giving_up(&fx, "monitor-b", &source);
    poll_once(&fx, &mut second, &source);
    assert!(fx.get(&job.id).status.is_active());
    assert_eq!(failed_polls(&fx, &job.id), Some(4));

    // The provider answers before the count is reached: the outage is cleared.
    poll_once(&fx, &mut second, &source);
    assert_eq!(failed_polls(&fx, &job.id), None);
    assert!(!fx.get(&job.id).latest.contains_key(UNREACHABLE_SINCE_KEY));

    // A later outage starts its own count and its own wall time.
    source.push(unreachable(Unreachable::Offline));
    poll_once(&fx, &mut second, &source);
    assert_eq!(failed_polls(&fx, &job.id), Some(1));
    assert_eq!(
        fx.get(&job.id).latest[UNREACHABLE_SINCE_KEY],
        fx.store.now_ms().to_string()
    );
    assert!(fx.get(&job.id).status.is_active());
}

#[test]
fn an_operation_that_no_longer_exists_fails_the_job() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.push(Err(WatchError::Gone));
    let mut monitor = monitor(&fx, "monitor-a", &source);
    assert_eq!(monitor.tick().unwrap().watching, 0);
    let job = fx.get(&job.id);
    assert_eq!(job.status, Status::Failed);
    assert_eq!(job.outcome.unwrap().refs[WATCH_STATE_KEY], "gone");
}

#[test]
fn outcomes_finish_the_job_and_the_monitor_exits_when_idle() {
    let fx = fixture();
    let source = Scripted::default();
    let passed = fx.create(ProducerFamily::Watch);
    let mut second = new_job(ProducerFamily::Watch);
    second.checkout_id = "other-ba9876543210".into();
    let failed = fx.store.create(second).unwrap();
    // One monitor serves both checkouts; polls alternate between the two Jobs.
    source.observe(Observed::Waiting);
    source.observe(Observed::Waiting);
    source.observe(Observed::Succeeded(outcome("green")));
    source.observe(Observed::Failed(outcome("red")));

    let mut monitor = monitor(&fx, "monitor-a", &source);
    let started = fx.store.now_ms();
    let mut control = Stepper {
        fx: &fx,
        stop_after: None,
        waits: 0,
    };
    assert_eq!(monitor.run(&mut control).unwrap(), MonitorExit::Idle);

    let passed = fx.get(&passed.id);
    assert_eq!(passed.status, Status::Succeeded);
    assert_eq!(passed.outcome, Some(outcome("green")));
    let failed = fx.store.get("other-ba9876543210", &failed.id).unwrap();
    assert_eq!(failed.status, Status::Failed);
    assert_eq!(failed.outcome, Some(outcome("red")));
    assert_eq!(source.polls().len(), 4, "no poll after the outcomes");
    // It stayed for the idle window after the last Job finished, then left.
    assert_eq!(fx.store.now_ms(), started + POLL_MS + 2_000);
    let forgotten = source.0.lock().unwrap().forgotten.clone();
    assert!(forgotten.contains(&passed.id) && forgotten.contains(&failed.id));
}

#[test]
fn an_idle_monitor_picks_up_a_job_created_before_the_window_ends() {
    let fx = fixture();
    let source = Scripted::default();
    let mut monitor = monitor(&fx, "monitor-a", &source);
    let tick = monitor.tick().unwrap();
    assert_eq!((tick.watching, tick.idle_ms), (0, 0));
    assert_eq!(tick.next_wake_ms, fx.store.now_ms() + 2_000);
    fx.clock.advance(1_500);
    assert_eq!(monitor.tick().unwrap().idle_ms, 1_500);

    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Running);
    let tick = monitor.tick().unwrap();
    assert_eq!((tick.watching, tick.idle_ms), (1, 0));
    assert_eq!(fx.get(&job.id).status, Status::Running);
}

#[test]
fn a_cancel_is_sent_once_and_lands_when_the_source_reports_it() {
    let fx = fixture();
    let source = Scripted::default();
    source.reply_to_cancel(CancelReply::Requested);
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Running);
    let mut monitor = monitor(&fx, "monitor-a", &source);
    monitor.tick().unwrap();

    fx.store.request_cancel(CHECKOUT, &job.id).unwrap();
    // The request is not a transition: the Job keeps running until the provider says so.
    source.observe(Observed::Running);
    monitor.tick().unwrap();
    assert_eq!(source.cancels(), 1);
    assert_eq!(
        source.polls().len(),
        2,
        "a cancel is followed by a prompt poll"
    );
    assert_eq!(fx.get(&job.id).status, Status::Running);
    fx.clock.advance(POLL_MS);
    monitor.tick().unwrap();
    assert_eq!(source.cancels(), 1, "the cancel is not sent again");

    source.observe(Observed::Cancelled(outcome("cancelled upstream")));
    fx.clock.advance(400);
    assert_eq!(monitor.tick().unwrap().watching, 0);
    let job = fx.get(&job.id);
    assert_eq!(job.status, Status::Cancelled);
    assert_eq!(job.outcome, Some(outcome("cancelled upstream")));
}

#[test]
fn a_cancel_the_provider_cannot_do_leaves_the_job_as_it_was() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Running);
    let mut monitor = monitor(&fx, "monitor-a", &source);
    monitor.tick().unwrap();

    fx.store.request_cancel(CHECKOUT, &job.id).unwrap();
    monitor.tick().unwrap();
    let after = fx.get(&job.id);
    assert_eq!(after.status, Status::Running);
    assert_eq!(after.cancel_requested_ms, None);
    assert_eq!(
        after.cancel_failure.as_deref(),
        Some("This operation cannot be cancelled from here")
    );

    // A refusal's text is kept as one bounded line; a second request is tried again.
    source.reply_to_cancel(CancelReply::Failed(format!("no\n{}", "x".repeat(500))));
    fx.store.request_cancel(CHECKOUT, &job.id).unwrap();
    monitor.tick().unwrap();
    assert_eq!(source.cancels(), 2);
    let after = fx.get(&job.id);
    let failure = after.cancel_failure.unwrap();
    assert!(
        failure.starts_with("no x") && failure.len() == 200,
        "{failure}"
    );
    assert_eq!(
        (after.status, after.cancel_requested_ms),
        (Status::Running, None)
    );
}

#[test]
fn stop_watching_ends_the_job_without_cancelling_the_operation() {
    let fx = fixture();
    let source = Scripted::default();
    source.reply_to_cancel(CancelReply::Requested);
    let job = fx.create(ProducerFamily::Watch);
    // HS2-SHB5Q0: the run was mid-step when the user stopped watching.
    let mut test = Step::new("test", "test");
    test.status = StepStatus::Active;
    test.total = Some(1);
    test.done = Some(0);
    source.push(Ok(Poll::Observed(Box::new(Observation {
        steps: Some(vec![test]),
        ..Observation::new(Observed::Running)
    }))));
    let mut monitor = monitor(&fx, "monitor-a", &source);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).steps[0].status, StepStatus::Active);

    fx.store.stop_watching(CHECKOUT, &job.id).unwrap();
    let tick = monitor.tick().unwrap();
    assert_eq!(tick.watching, 0);
    let job = fx.get(&job.id);
    assert_eq!(job.status, Status::Cancelled);
    // The finished Job shows no active step; the step keeps its last measurement.
    assert_eq!(job.steps[0].status, StepStatus::Cancelled);
    assert_eq!((job.steps[0].done, job.steps[0].total), (Some(0), Some(1)));
    assert_eq!(job.outcome.unwrap().refs["cancel"], "stopped_watching");
    assert_eq!(source.cancels(), 0, "the external operation was left alone");
    assert_eq!(source.polls().len(), 1);
}

#[test]
fn a_dead_monitors_job_stalls_and_the_next_monitor_takes_it_over() {
    let fx = fixture();
    let first_source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    first_source.observe(Observed::Running);
    let mut first = monitor(&fx, "monitor-a", &first_source);
    first.tick().unwrap();

    // The first monitor dies without a word. A second one cannot take a live lease.
    let second_source = Scripted::default();
    let mut second = monitor(&fx, "monitor-b", &second_source);
    assert_eq!(second.tick().unwrap().watching, 0);
    assert!(second_source.polls().is_empty());

    fx.clock.advance(LEASE_MS);
    assert_eq!(
        fx.get(&job.id).liveness(fx.store.now_ms()),
        Liveness::Stalled
    );
    second_source.observe(Observed::Running);
    assert_eq!(second.tick().unwrap().watching, 1);
    let taken = fx.get(&job.id);
    let lease = taken.lease.clone().unwrap();
    assert_eq!((lease.owner.as_str(), lease.generation), ("monitor-b", 2));
    assert_eq!(taken.liveness(fx.store.now_ms()), Liveness::Live);

    // If the first monitor was only slow, it finds its lease gone and lets go quietly.
    first_source.observe(Observed::Failed(outcome("stale")));
    fx.clock.advance(POLL_MS);
    assert_eq!(first.tick().unwrap().watching, 0);
    let after = fx.get(&job.id);
    assert_eq!(after.status, Status::Running);
    assert_eq!(after.lease.unwrap().owner, "monitor-b");
    assert_eq!(first_source.polls().len(), 1, "it did not even poll");
}

#[test]
fn a_lost_watch_job_is_reattached_with_its_recorded_operation() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Waiting);
    monitor(&fx, "monitor-a", &source).tick().unwrap();

    fx.clock.advance(LEASE_MS + LOST_AFTER_MS);
    fx.store.reconcile(CHECKOUT, &NoProbe).unwrap();
    assert_eq!(fx.get(&job.id).status, Status::Lost);

    let next = Scripted::default();
    next.observe(Observed::Succeeded(outcome("green")));
    let mut second = monitor(&fx, "monitor-b", &next);
    second.tick().unwrap();
    let job = fx.get(&job.id);
    assert_eq!(job.status, Status::Succeeded);
    assert_eq!(job.external, Some(external()));
    assert_eq!(job.lease.unwrap().generation, 2);
}

#[test]
fn a_stopped_monitor_releases_its_jobs_for_the_next_one() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Running);
    let mut first = monitor(&fx, "monitor-a", &source);
    let mut control = Stepper {
        fx: &fx,
        stop_after: Some(0),
        waits: 0,
    };
    assert_eq!(first.run(&mut control).unwrap(), MonitorExit::Stopped);
    let released = fx.get(&job.id);
    assert_eq!(released.status, Status::Running, "a stop is not an outcome");
    assert_eq!(released.liveness(fx.store.now_ms()), Liveness::Stalled);

    // No clock movement: the next monitor resumes at once.
    let next = Scripted::default();
    next.observe(Observed::Running);
    let mut second = monitor(&fx, "monitor-b", &next);
    assert_eq!(second.tick().unwrap().watching, 1);
    assert_eq!(fx.get(&job.id).lease.unwrap().owner, "monitor-b");
}

#[test]
fn the_fixture_source_answers_unchanged_files_as_conditional_polls() {
    let fx = fixture();
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, body: serde_json::Value| {
        std::fs::write(
            dir.path().join(format!("{name}.json")),
            serde_json::to_vec(&body).unwrap(),
        )
        .unwrap();
    };
    let mut new = new_job(ProducerFamily::Watch);
    new.kind.name = FIXTURE_KIND.into();
    new.external = Some(ExternalRef {
        system: FIXTURE_KIND.into(),
        id: "op-1".into(),
    });
    let job = fx.store.create(new).unwrap();
    let mut monitor = Monitor::new(fx.store.clone(), "monitor-a", monitor_config());
    monitor.register(Box::new(FixtureWatchSource::new(dir.path())));

    // No file yet: a transient failure, retried.
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).latest[WATCH_STATE_KEY], "retrying");

    write(
        "op-1",
        serde_json::json!({
            "etag": "1", "state": "running", "cancel": "requested", "feed": ["started"],
            "steps": [
                {"id": "build", "parent": null, "label": "Build", "status": "succeeded",
                 "done": null, "total": null, "unit": null, "weight": 1},
                {"id": "test", "parent": null, "label": "Test", "status": "active",
                 "done": 1, "total": 2, "unit": "suites", "weight": 1}
            ]
        }),
    );
    for _ in 0..3 {
        fx.clock.advance(2_000);
        monitor.tick().unwrap();
    }
    let running = fx.get(&job.id);
    assert_eq!(running.status, Status::Running);
    assert!((running.progress().unwrap().fraction - 0.75).abs() < 1e-9);
    assert!(!running.latest.contains_key(WATCH_STATE_KEY));
    let polls = std::fs::read_to_string(dir.path().join("op-1.polls")).unwrap();
    assert_eq!(polls, "full\nconditional\nconditional\n");

    fx.store.request_cancel(CHECKOUT, &job.id).unwrap();
    monitor.tick().unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("op-1.cancels")).unwrap(),
        "cancel\n"
    );
    write(
        "op-1",
        serde_json::json!({"etag": "2", "state": "cancelled", "summary": "stopped by request"}),
    );
    fx.clock.advance(2_000);
    monitor.tick().unwrap();
    let done = fx.get(&job.id);
    assert_eq!(done.status, Status::Cancelled);
    let outcome = done.outcome.unwrap();
    assert_eq!(outcome.summary.as_deref(), Some("stopped by request"));
    assert_eq!(outcome.refs["operation"], "op-1");
}

#[test]
fn the_fixture_source_refuses_names_that_could_leave_its_directory() {
    let fx = fixture();
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.json");
    std::fs::write(&outside, br#"{"etag":"1","state":"succeeded"}"#).unwrap();
    let inner = dir.path().join("inner");
    std::fs::create_dir(&inner).unwrap();
    let mut new = new_job(ProducerFamily::Watch);
    new.kind.name = FIXTURE_KIND.into();
    new.external = Some(ExternalRef {
        system: FIXTURE_KIND.into(),
        id: "../outside".into(),
    });
    let job = fx.store.create(new).unwrap();
    let mut monitor = Monitor::new(fx.store.clone(), "monitor-a", monitor_config());
    monitor.register(Box::new(FixtureWatchSource::new(&inner)));
    monitor.tick().unwrap();
    let job = fx.get(&job.id);
    assert_eq!(job.status, Status::Waiting);
    assert_eq!(job.latest[WATCH_STATE_KEY], "retrying");
}

/// File watchers can replay events from just before they started; wait those out.
/// Every file below `dir` a [`hotsheet_jobs::ChangeWaiter`] reports changes to (all but
/// lock files), with its length and modification time (HS2-MBZHRX).
fn watched_contents(
    dir: &std::path::Path,
) -> Vec<(std::path::PathBuf, u64, std::time::SystemTime)> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            let meta = std::fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                pending.push(path.clone());
            } else if path.extension().is_some_and(|ext| ext == "lock") {
                continue;
            }
            found.push((path, meta.len(), meta.modified().unwrap()));
        }
    }
    found.sort();
    found
}

fn settle(waiter: &hotsheet_jobs::ChangeWaiter) {
    while waiter.wait(std::time::Duration::from_millis(300)) {}
}

/// HS2-3N936X: report every file whose [`watched_contents`] entry differs between `before`
/// and `after` on `stream`, as the platform would report those writes.
fn report_changes(
    stream: &hotsheet_jobs::watch::InProcessStream,
    before: &[(std::path::PathBuf, u64, std::time::SystemTime)],
    after: &[(std::path::PathBuf, u64, std::time::SystemTime)],
) -> usize {
    let mut changed: Vec<&std::path::PathBuf> = after
        .iter()
        .filter(|entry| !before.contains(entry))
        .chain(before.iter().filter(|entry| !after.contains(entry)))
        .map(|(path, _, _)| path)
        .collect();
    changed.sort();
    changed.dedup();
    for path in &changed {
        stream.changed(path);
    }
    changed.len()
}

#[test]
fn wait_for_change_wakes_on_a_store_write_and_times_out_without_one() {
    use std::time::{Duration, Instant};

    let fx = fixture();
    let job = fx.create(ProducerFamily::Watch);
    let since = fx.store.revision(CHECKOUT).unwrap();

    // Nothing changes: the call returns the same revision after its timeout.
    let started = Instant::now();
    let unchanged = fx
        .store
        .wait_for_change(CHECKOUT, since, Duration::from_millis(150))
        .unwrap();
    assert_eq!(unchanged, since);
    assert!(started.elapsed() >= Duration::from_millis(150));

    // A write from another thread ends the wait long before its timeout.
    let writer = {
        let (store, id) = (fx.store.clone(), job.id.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100));
            store.stop_watching(CHECKOUT, &id).unwrap();
        })
    };
    let started = Instant::now();
    let changed = fx
        .store
        .wait_for_change(CHECKOUT, since, Duration::from_secs(60))
        .unwrap();
    writer.join().unwrap();
    assert_eq!(changed, since + 1);
    assert!(started.elapsed() < Duration::from_secs(30));

    // A caller that is already behind does not wait at all.
    let started = Instant::now();
    let behind = fx
        .store
        .wait_for_change(CHECKOUT, since, Duration::from_secs(60))
        .unwrap();
    assert_eq!(behind, since + 1);
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn an_idle_monitor_step_wakes_no_watcher() {
    use std::time::Duration;

    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Waiting);
    let mut monitor = Monitor::new(
        fx.store.clone(),
        "monitor-a",
        MonitorConfig {
            poll_ms: 10 * LEASE_MS,
            max_poll_ms: 10 * LEASE_MS,
            ..monitor_config()
        },
    );
    monitor.register(Box::new(source.clone()));
    monitor.tick().unwrap();

    let jobs = fx.home.path().join("jobs");
    // HS2-3N936X: the waiter runs on the in-process stream, which is handed exactly the
    // files the steps change; under an `fseventsd` backlog the platform stream's start and
    // the store write's delivery ran past the test runner's limit. The waiter's real-stream
    // coverage is in `tests/waiter.rs` and `wait_for_change_wakes_on_a_store_write_*`.
    let stream = hotsheet_jobs::watch::InProcessStream::default();
    let waiter =
        hotsheet_jobs::ChangeWaiter::watching_with(&[&jobs], stream.start_stream()).unwrap();
    assert!(waiter.is_live());
    // Steps with nothing due take locks and read, but change nothing a watcher reports.
    // Otherwise every step would wake the monitor again, forever. HS2-MBZHRX: the watcher
    // reports a create, modify or remove of any file but a lock file, so compare exactly
    // that instead of waiting for silence. A late platform event from the first tick
    // arrived after a quiet window on a loaded host and failed the old timing check.
    let before = watched_contents(&jobs);
    for _ in 0..5 {
        monitor.tick().unwrap();
        fx.store.reconcile(CHECKOUT, &NoProbe).unwrap();
        fx.store.list(CHECKOUT).unwrap();
    }
    let idle = watched_contents(&jobs);
    assert_eq!(
        idle, before,
        "an idle step changed a file the watcher reports"
    );
    assert_eq!(report_changes(&stream, &before, &idle), 0);
    settle(&waiter);

    // A real change does wake it, and shows in the same comparison.
    fx.store.stop_watching(CHECKOUT, &job.id).unwrap();
    let after = watched_contents(&jobs);
    assert_ne!(after, before);
    assert!(report_changes(&stream, &before, &after) > 0);
    assert!(
        waiter.wait(Duration::from_secs(5)),
        "a store write must wake the watcher"
    );
}

#[test]
fn a_monitor_that_slept_past_its_lease_keeps_its_jobs() {
    let fx = fixture();
    let source = Scripted::default();
    let job = fx.create(ProducerFamily::Watch);
    source.observe(Observed::Running);
    let mut monitor = monitor(&fx, "monitor-a", &source);
    monitor.tick().unwrap();

    // The machine slept far past the lease and the grace window, and nobody took over.
    fx.clock.advance(10 * (LEASE_MS + LOST_AFTER_MS));
    source.observe(Observed::Running);
    let tick = monitor.tick().unwrap();
    assert_eq!(tick.watching, 1);
    let after = fx.get(&job.id);
    assert_eq!(
        after.status,
        Status::Running,
        "it did not declare its own Job lost"
    );
    assert_eq!(after.lease.as_ref().unwrap().generation, 1);
    assert_eq!(after.liveness(fx.store.now_ms()), Liveness::Live);
    assert_eq!(source.polls().len(), 2);
}

/// HS2-ECWG50: one waiter over several directories wakes on a change in any of them.
#[test]
fn hs2_ecwg50_a_waiter_over_several_directories_wakes_on_each() {
    use std::time::Duration;

    let root = tempfile::tempdir().unwrap();
    let (first, second) = (root.path().join("first"), root.path().join("second/deep"));
    // HS2-3N936X: on the in-process stream, which routes each reported write to the
    // directories the waiter registered; `tests/waiter.rs` keeps the real-stream waiter.
    let stream = hotsheet_jobs::watch::InProcessStream::default();
    let waiter =
        hotsheet_jobs::ChangeWaiter::watching_with(&[&first, &second], stream.start_stream())
            .unwrap();
    assert!(
        first.is_dir() && second.is_dir(),
        "missing directories are created"
    );
    assert_eq!(stream.starts(), 1, "both directories, one start");
    settle(&waiter);
    for (directory, name) in [(&first, "a"), (&second, "b"), (&first, "c")] {
        let path = directory.join(name);
        std::fs::write(&path, b"x").unwrap();
        stream.changed(&path);
        assert!(
            waiter.wait(Duration::from_secs(5)),
            "a write under {name} must wake the waiter"
        );
        settle(&waiter);
    }
    // A write outside the waiter's directories does not reach it.
    let outside = root.path().join("second/beside");
    std::fs::write(&outside, b"x").unwrap();
    stream.changed(&outside);
    assert!(!waiter.wait(Duration::from_millis(700)));
    // A lock file is only ever locked: touching one is not a change.
    let lock = second.join("token.lock");
    std::fs::write(&lock, b"").unwrap();
    stream.changed(&lock);
    assert!(!waiter.wait(Duration::from_millis(700)));
}

fn reading(state: Observed, step: Option<&str>) -> Result<Poll, WatchError> {
    let latest = step
        .map(|name| BTreeMap::from([(CURRENT_STEP_KEY.to_owned(), name.to_owned())]))
        .unwrap_or_default();
    Ok(Poll::Observed(Box::new(Observation {
        latest,
        ..Observation::new(state)
    })))
}

#[test]
fn hs2_hr83e5_a_final_reading_clears_the_current_step_unless_it_names_one() {
    let fx = fixture();
    let source = Scripted::default();
    let green = fx.create(ProducerFamily::Watch);
    let mut second = new_job(ProducerFamily::Watch);
    second.checkout_id = "other-ba9876543210".into();
    let red = fx.store.create(second).unwrap();
    // Polls alternate between the two Jobs: both run through stages, then one
    // finishes green with no step named and the other red naming the failed stage.
    source.push(reading(Observed::Running, Some("Build")));
    source.push(reading(Observed::Running, Some("Build")));
    source.push(reading(Observed::Running, Some("Deploy")));
    source.push(reading(Observed::Running, Some("Test")));
    source.push(reading(Observed::Succeeded(outcome("green")), None));
    source.push(reading(Observed::Failed(outcome("red")), Some("Test")));

    let mut monitor = monitor(&fx, "monitor-a", &source);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&green.id).latest[CURRENT_STEP_KEY], "Build");
    let mut control = Stepper {
        fx: &fx,
        stop_after: None,
        waits: 0,
    };
    assert_eq!(monitor.run(&mut control).unwrap(), MonitorExit::Idle);

    let green = fx.get(&green.id);
    assert_eq!(green.status, Status::Succeeded);
    assert!(
        !green.latest.contains_key(CURRENT_STEP_KEY),
        "a finished run is in no step: {:?}",
        green.latest
    );
    let red = fx.store.get("other-ba9876543210", &red.id).unwrap();
    assert_eq!(red.status, Status::Failed);
    assert_eq!(
        red.latest[CURRENT_STEP_KEY], "Test",
        "the failed stage stays named"
    );
}

#[test]
fn hs2_x6q8zj_monitor_refreshes_journal_evidence_without_guessing_from_pids() {
    use hotsheet_jobs::{Acquire, ActiveStatus};
    use hotsheet_process_journal::{ExitReason, LaunchMeta, ProcessJournal, Purpose};
    let fx = fixture();
    let journal = ProcessJournal::at(fx.home.path());
    let record = journal
        .start(LaunchMeta {
            pid: std::process::id(),
            supervisor_pid: std::process::id(),
            supervisor: "synthetic-owner".into(),
            purpose: Purpose::ValidationStep,
            project_id: None,
            session_id: None,
            binary_revision: None,
        })
        .unwrap();
    let mut ids = Vec::new();
    for launch_id in [
        Some(record.launch_id.clone()),
        Some("unknown-launch".into()),
        None,
    ] {
        let job = fx.create(ProducerFamily::Owned);
        fx.store
            .acquire(
                CHECKOUT,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id,
                    external: None,
                },
            )
            .unwrap();
        ids.push(job.id);
    }
    let mut monitor = Monitor::new(fx.store.clone(), "monitor-a", MonitorConfig::default())
        .with_process_journal(journal.clone());
    fx.clock.advance(LEASE_MS);
    monitor.tick().unwrap();
    for id in &ids {
        assert_eq!(fx.get(id).status, Status::Running);
    }
    // The same PID is still alive, but this exact recorded launch has ended.
    journal
        .finish(&record.launch_id, ExitReason::Killed)
        .unwrap();
    let fresh = fx.create(ProducerFamily::Owned);
    fx.store
        .acquire(
            CHECKOUT,
            &fresh.id,
            Acquire {
                owner: "fresh-producer".into(),
                status: ActiveStatus::Running,
                launch_id: Some(record.launch_id.clone()),
                external: None,
            },
        )
        .unwrap();
    monitor.tick().unwrap();
    assert_eq!(fx.get(&ids[0]).status, Status::Lost);
    assert_eq!(
        fx.get(&fresh.id).status,
        Status::Running,
        "an unexpired lease is preserved"
    );
    for id in &ids[1..] {
        assert_eq!(fx.get(id).status, Status::Running);
    }
    fx.clock.advance(LOST_AFTER_MS);
    monitor.tick().unwrap();
    for id in &ids {
        assert_eq!(fx.get(id).status, Status::Lost);
    }
    assert_eq!(fx.get(&fresh.id).status, Status::Lost);
}

#[test]
fn hs2_x6q8zj_missing_journal_keeps_the_existing_lease_grace() {
    let fx = fixture();
    let job = fx.create(ProducerFamily::Owned);
    fx.start(&job.id, "producer-a");
    let bad_home = fx.home.path().join("not-a-directory");
    std::fs::write(&bad_home, "synthetic").unwrap();
    let mut monitor = Monitor::new(fx.store.clone(), "monitor-a", MonitorConfig::default())
        .with_process_journal(hotsheet_process_journal::ProcessJournal::at(&bad_home));
    fx.clock.advance(LEASE_MS);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).status, Status::Running);
    fx.clock.advance(LOST_AFTER_MS);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).status, Status::Lost);
}
