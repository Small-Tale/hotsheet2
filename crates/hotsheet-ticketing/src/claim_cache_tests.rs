//! HS2-J5AG96: the cached claim lookup must give the uncached answer after every claim,
//! release, renewal, lease expiry, rewrite, corruption and deletion, in any order.

use super::*;
use crate::metrics::{active_ticket_for_workers, active_ticket_for_workers_cached};
use crate::ops::{self, NewTicket};
use crate::store::StoreMetadata;
use hotsheet_model::{Timestamp, Ulid};
use std::fs;

const T0: &str = "2026-08-19T01:00:00Z";
const LEASE: &str = "2026-08-19T01:30:00Z";
const AFTER_LEASE: &str = "2026-08-19T02:00:00Z";

/// The worker sets every step is checked against: each worker alone, both, and nobody.
const ASKS: [&[&str]; 4] = [&["w1"], &["w2"], &["w1", "w2"], &["nobody"]];

struct Fixture {
    _dir: tempfile::TempDir,
    store: FsStore,
    cache: ClaimCandidateCache,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        Self {
            _dir: dir,
            store,
            // Zero racy window, so the reuse counts below are deterministic.
            cache: ClaimCandidateCache::with_racy_window(Duration::ZERO),
        }
    }

    fn ticket(&self, title: &str) -> Ulid {
        ops::create(
            &self.store,
            Ulid::new(),
            "HS",
            Timestamp::new("2026-08-19T00:00:00Z"),
            NewTicket {
                title: title.into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id
    }

    fn claim(&self, id: &Ulid, worker: &str) {
        ops::claim(
            &self.store,
            id,
            &Timestamp::new(T0),
            Timestamp::new(LEASE),
            worker,
            None,
        )
        .unwrap();
    }

    fn release(&self, id: &Ulid, worker: &str) {
        ops::release(&self.store, id, Timestamp::new(T0), worker, false).unwrap();
    }

    /// The cached answer for every worker set at `now`, asserted equal to the uncached
    /// answer from a full walk.
    fn check_at(&mut self, now: &str) -> Vec<Option<String>> {
        let now = Timestamp::new(now);
        ASKS.iter()
            .map(|workers| {
                let cached =
                    active_ticket_for_workers_cached(&self.store, &mut self.cache, workers, &now)
                        .unwrap();
                let uncached = active_ticket_for_workers(&self.store, workers, &now).unwrap();
                assert_eq!(cached, uncached, "workers {workers:?}");
                cached
            })
            .collect()
    }

    fn check(&mut self) -> Vec<Option<String>> {
        self.check_at(T0)
    }
}

fn some(id: &Ulid) -> Option<String> {
    Some(id.to_string())
}

/// How many files one cached lookup re-reads now (`check` asks four times).
fn reads_now(f: &mut Fixture) -> usize {
    f.cache
        .started_tickets_claimed_by(&f.store, &["w1"])
        .unwrap();
    f.cache.last_reads()
}

#[test]
fn hs2_j5ag96_repeated_claim_release_cycles_match_the_walk() {
    let mut f = Fixture::new();
    let a = f.ticket("a");
    f.ticket("idle");
    assert_eq!(f.check(), [None, None, None, None]);
    for _ in 0..3 {
        f.claim(&a, "w1");
        assert_eq!(f.check(), [some(&a), None, some(&a), None]);
        // Asking again re-reads nothing.
        f.check();
        assert_eq!(f.cache.last_reads(), 0);
        f.release(&a, "w1");
        assert_eq!(f.check(), [None, None, None, None]);
    }
}

#[test]
fn hs2_j5ag96_interleaved_workers_and_tickets_match_the_walk() {
    let mut f = Fixture::new();
    let a = f.ticket("a");
    let b = f.ticket("b");
    f.claim(&a, "w1");
    f.claim(&b, "w2");
    // Two live claims across the asked workers are ambiguous.
    assert_eq!(f.check(), [some(&a), some(&b), None, None]);
    f.release(&a, "w1");
    assert_eq!(f.check(), [None, some(&b), some(&b), None]);
    // Another worker takes the ticket the first released.
    f.claim(&a, "w2");
    assert_eq!(
        f.check(),
        [None, None, None, None],
        "w2 now holds two tickets"
    );
    f.release(&b, "w2");
    assert_eq!(f.check(), [None, some(&a), some(&a), None]);
    f.claim(&b, "w1");
    assert_eq!(f.check(), [some(&b), some(&a), None, None]);
}

#[test]
fn hs2_j5ag96_out_of_order_and_expired_claims_match_the_walk() {
    let mut f = Fixture::new();
    let a = f.ticket("a");
    let b = f.ticket("b");
    // A release before any claim leaves nothing to attribute, whatever it returns.
    let _ = ops::release(&f.store, &a, Timestamp::new(T0), "w1", false);
    assert_eq!(f.check(), [None, None, None, None]);
    // Claims arrive in the opposite order to ticket creation; a renewal rewrites the file.
    f.claim(&b, "w1");
    f.claim(&a, "w2");
    ops::renew(
        &f.store,
        &b,
        Timestamp::new(T0),
        Timestamp::new(LEASE),
        "w1",
    )
    .unwrap();
    assert_eq!(f.check(), [some(&b), some(&a), None, None]);
    // The same files, seen after the leases expire, hold nothing; no file was re-read.
    assert_eq!(f.check_at(AFTER_LEASE), [None, None, None, None]);
    assert_eq!(f.cache.last_reads(), 0);
    // A forced release by someone else, then deletion of the other claimed ticket.
    ops::release(&f.store, &b, Timestamp::new(T0), "operator", true).unwrap();
    fs::remove_file(f.store.ticket_path(&a)).unwrap();
    assert_eq!(f.check(), [None, None, None, None]);
}

#[test]
fn hs2_j5ag96_another_process_rewrite_is_seen_without_a_watcher() {
    let mut f = Fixture::new();
    let a = f.ticket("a");
    assert_eq!(f.check(), [None, None, None, None]);
    // A second handle on the same directory stands in for another process (CLI, git pull).
    let other = FsStore::open(f.store.root()).unwrap();
    ops::claim(
        &other,
        &a,
        &Timestamp::new(T0),
        Timestamp::new(LEASE),
        "w2",
        None,
    )
    .unwrap();
    assert_eq!(reads_now(&mut f), 1, "only the rewritten file is re-read");
    assert_eq!(f.check(), [None, some(&a), some(&a), None]);
}

#[test]
fn hs2_j5ag96_a_racy_entry_is_re_read_until_it_settles() {
    let mut f = Fixture::new();
    f.cache = ClaimCandidateCache::new();
    let a = f.ticket("a");
    f.claim(&a, "w1");
    f.check();
    // Just written, so within the racy window: the next lookup re-reads it.
    f.check();
    assert_eq!(f.cache.last_reads(), 1);
}

#[test]
fn hs2_j5ag96_corrupt_files_block_only_possible_claims() {
    let mut f = Fixture::new();
    let a = f.ticket("a");
    let b = f.ticket("b");
    f.claim(&a, "w1");
    f.claim(&b, "w2");
    let path = f.store.ticket_path(&b);
    let healthy = fs::read_to_string(&path).unwrap();
    assert!(healthy.contains("claimed_by: w2"), "{healthy}");
    let broken = healthy.replace("<!-- hotsheet:body:end -->", "");
    assert_ne!(broken, healthy);
    fs::write(&path, &broken).unwrap();
    // w2's corrupt claim cannot hide or be confused with w1's.
    assert_eq!(f.check(), [some(&a), None, None, None]);
    // Without a plain holder the corrupt file may be anyone's claim.
    let unknown = broken.replace("claimed_by: w2\n", "");
    assert_ne!(unknown, broken);
    fs::write(&path, &unknown).unwrap();
    assert_eq!(f.check(), [None, None, None, None]);
    // Repaired, it is read once more and answers again.
    fs::write(&path, &healthy).unwrap();
    assert_eq!(reads_now(&mut f), 1);
    assert_eq!(f.check(), [some(&a), some(&b), None, None]);
}
