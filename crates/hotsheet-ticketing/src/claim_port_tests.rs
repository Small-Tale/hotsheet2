//! HS2-VPZGJK: a Git store bound to an `external` or `upstash_redis` configuration claims
//! through the port. An in-memory port stands in for the shared backend; two copies of
//! one store stand in for two clones. Synthetic names only.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hotsheet_model::{Status, Ulid};

use crate::claim_backends::{BackendConfiguration, BackendKind, Scope, git_store_sources};
use crate::ops::{self, NewTicket, OpError};
use crate::store::StoreMetadata;

use super::*;

/// `(source, ticket)` to `(worker, label)`.
type Holders = BTreeMap<(String, String), (String, Option<String>)>;

/// One shared backend: the holder of each `(source, ticket)`.
#[derive(Default)]
struct FakeBackend {
    held: Mutex<Holders>,
    offline: AtomicBool,
    calls: AtomicUsize,
    leases: Mutex<Vec<Duration>>,
}

impl FakeBackend {
    fn holder(&self, ticket: &Ulid) -> Option<String> {
        self.held
            .lock()
            .unwrap()
            .iter()
            .find(|((_, t), _)| *t == ticket.to_string())
            .map(|(_, (worker, _))| worker.clone())
    }

    /// Another machine's worker takes the ticket directly in the backend.
    fn take(&self, source: &str, ticket: &Ulid, worker: &str) {
        self.held.lock().unwrap().insert(
            (source.to_owned(), ticket.to_string()),
            (worker.to_owned(), Some(format!("label of {worker}"))),
        );
    }

    fn lapse(&self, ticket: &Ulid) {
        self.held
            .lock()
            .unwrap()
            .retain(|(_, t), _| *t != ticket.to_string());
    }
}

impl TicketClaimPort for FakeBackend {
    fn acquire(&self, request: &PortRequest<'_>) -> Result<(), PortRefusal> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.offline.load(Ordering::SeqCst) {
            return Err(PortRefusal::Unreachable("synthetic outage".into()));
        }
        self.leases.lock().unwrap().push(request.lease);
        let key = (request.sources[0].clone(), request.ticket.to_owned());
        let mut held = self.held.lock().unwrap();
        if let Some((worker, label)) = held.get(&key)
            && worker != request.worker
        {
            return Err(PortRefusal::Held {
                holder: label.clone().unwrap_or_else(|| worker.clone()),
            });
        }
        held.insert(
            key,
            (request.worker.to_owned(), request.label.map(str::to_owned)),
        );
        Ok(())
    }

    fn release(&self, request: &PortRequest<'_>) -> Result<bool, PortRefusal> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let key = (request.sources[0].clone(), request.ticket.to_owned());
        let mut held = self.held.lock().unwrap();
        if held.get(&key).is_some_and(|(w, _)| w == request.worker) {
            held.remove(&key);
            return Ok(true);
        }
        Ok(false)
    }
}

struct Pair {
    _dir: tempfile::TempDir,
    a: FsStore,
    b: FsStore,
    tickets: Vec<Ulid>,
    backend: Arc<FakeBackend>,
}

fn now() -> Timestamp {
    Timestamp::from_datetime(time::OffsetDateTime::now_utc())
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn bind(store: &FsStore, kind: BackendKind) {
    let source = git_store_sources(store).remove(0);
    Scope::Project {
        root: store.root().to_path_buf(),
    }
    .update(|r| {
        let mut config = BackendConfiguration::new("shared", kind)?;
        match kind {
            BackendKind::External => {
                config.settings.insert("plugin".into(), "vault".into());
            }
            BackendKind::UpstashRedis => {
                config
                    .settings
                    .insert("url".into(), "https://example.invalid".into());
            }
            _ => {}
        }
        r.upsert_configuration(config)?;
        r.bind_source(&source, "shared");
        Ok(())
    })
    .unwrap();
}

/// A store with `count` tickets, copied as a second clone after `bind`ing it to `kind`.
fn pair(count: usize, kind: Option<BackendKind>) -> Pair {
    let dir = tempfile::tempdir().unwrap();
    let a = FsStore::init(dir.path().join("a"), &StoreMetadata::new("CP")).unwrap();
    let tickets = (0..count)
        .map(|n| {
            let id = Ulid::new();
            ops::create(
                &a,
                id,
                "CP",
                now(),
                NewTicket {
                    title: format!("synthetic ticket {n}"),
                    ..NewTicket::default()
                },
            )
            .unwrap();
            id
        })
        .collect();
    if let Some(kind) = kind {
        bind(&a, kind);
    }
    copy_dir(a.root(), &dir.path().join("b"));
    let b = FsStore::open(dir.path().join("b")).unwrap();
    Pair {
        _dir: dir,
        a,
        b,
        tickets,
        backend: Arc::new(FakeBackend::default()),
    }
}

impl Pair {
    fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        with_port(Arc::clone(&self.backend) as Arc<dyn TicketClaimPort>, f)
    }

    fn source(&self) -> String {
        git_store_sources(&self.a).remove(0)
    }
}

fn claim(store: &FsStore, id: &Ulid, worker: &str) -> Result<Ticket, OpError> {
    ops::claim(store, id, &now(), now().plus_minutes(30), worker, None)
}

#[test]
fn hs2_vpzgjk_both_clones_share_the_store_source_key() {
    let p = pair(1, Some(BackendKind::External));
    assert_eq!(git_store_sources(&p.a)[0], git_store_sources(&p.b)[0]);
    assert!(p.source().starts_with("store:"));
}

#[test]
fn hs2_vpzgjk_two_clones_never_hold_one_ticket() {
    for kind in [BackendKind::External, BackendKind::UpstashRedis] {
        let p = pair(1, Some(kind));
        let t = p.tickets[0];
        p.run(|| {
            let claimed = claim(&p.a, &t, "worker-a").unwrap();
            assert_eq!(claimed.claimed_by.as_deref(), Some("worker-a"));
            assert_eq!(p.backend.holder(&t).as_deref(), Some("worker-a"));
            // Clone b's frontmatter still reads the ticket as free; the backend refuses.
            match claim(&p.b, &t, "worker-b") {
                Err(OpError::WrongWorker { holder, worker, .. }) => {
                    assert_eq!(holder, "worker-a");
                    assert_eq!(worker, "worker-b");
                }
                other => panic!("{kind:?}: expected a refusal, got {other:?}"),
            }
            assert_eq!(p.b.read_ticket(&t).unwrap().claimed_by, None);
            assert_eq!(p.backend.holder(&t).as_deref(), Some("worker-a"));
        });
    }
}

#[test]
fn hs2_vpzgjk_the_lease_sent_is_the_claims_own() {
    let p = pair(1, Some(BackendKind::External));
    p.run(|| {
        claim(&p.a, &p.tickets[0], "worker-a").unwrap();
    });
    let lease = p.backend.leases.lock().unwrap()[0];
    assert!(
        lease > Duration::from_secs(29 * 60) && lease <= Duration::from_secs(30 * 60),
        "{lease:?}"
    );
}

#[test]
fn hs2_vpzgjk_claim_next_skips_a_ticket_held_in_the_backend() {
    let p = pair(2, Some(BackendKind::External));
    p.run(|| {
        let first = ops::claim_next(&p.a, &now(), now().plus_minutes(30), "worker-a", None)
            .unwrap()
            .unwrap();
        // b does not yet see a's claim in its frontmatter, so it tries the same ticket
        // first, is refused by the backend and takes the other one.
        let second = ops::claim_next(&p.b, &now(), now().plus_minutes(30), "worker-b", None)
            .unwrap()
            .unwrap();
        assert_ne!(first.id, second.id);
        assert_eq!(p.backend.holder(&first.id).as_deref(), Some("worker-a"));
        assert_eq!(p.backend.holder(&second.id).as_deref(), Some("worker-b"));
        // Nothing left that the backend grants.
        assert!(
            ops::claim_next(&p.b, &now(), now().plus_minutes(30), "worker-c", None)
                .unwrap()
                .is_none()
        );
    });
}

#[test]
fn hs2_vpzgjk_claim_next_across_stores_goes_through_the_backend() {
    let p = pair(1, Some(BackendKind::External));
    p.run(|| {
        p.backend.take(&p.source(), &p.tickets[0], "elsewhere");
        let taken = ops::claim_next_across_with_eta(
            &[&p.a],
            &now(),
            now().plus_minutes(30),
            "worker-a",
            None,
            None,
        )
        .unwrap();
        assert!(taken.is_none(), "{taken:?}");
        p.backend.lapse(&p.tickets[0]);
        let (_, ticket) = ops::claim_next_across_with_eta(
            &[&p.a],
            &now(),
            now().plus_minutes(30),
            "worker-a",
            None,
            None,
        )
        .unwrap()
        .unwrap();
        assert_eq!(ticket.id, p.tickets[0]);
        assert_eq!(p.backend.holder(&ticket.id).as_deref(), Some("worker-a"));
    });
}

#[test]
fn hs2_vpzgjk_renew_goes_through_the_backend() {
    let p = pair(1, Some(BackendKind::External));
    let t = p.tickets[0];
    p.run(|| {
        claim(&p.a, &t, "worker-a").unwrap();
        ops::renew(&p.a, &t, now(), now().plus_minutes(60), "worker-a").unwrap();
        let leases = p.backend.leases.lock().unwrap().clone();
        assert_eq!(leases.len(), 2);
        assert!(leases[1] > Duration::from_secs(59 * 60), "{leases:?}");

        // The backend lapsed the claim and nobody took it: renew takes it again.
        p.backend.lapse(&t);
        ops::renew(&p.a, &t, now(), now().plus_minutes(30), "worker-a").unwrap();
        assert_eq!(p.backend.holder(&t).as_deref(), Some("worker-a"));

        // Another holder took it in the backend: renew is refused naming that holder and
        // the frontmatter keeps its last lease.
        p.backend.lapse(&t);
        p.backend.take(&p.source(), &t, "worker-b");
        let before = p.a.read_ticket(&t).unwrap();
        match ops::renew(&p.a, &t, now(), now().plus_minutes(30), "worker-a") {
            Err(OpError::WrongWorker { holder, .. }) => assert_eq!(holder, "label of worker-b"),
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert_eq!(p.a.read_ticket(&t).unwrap(), before);
    });
}

#[test]
fn hs2_vpzgjk_a_live_claim_taken_before_binding_moves_into_the_backend_at_renew() {
    let p = pair(2, None);
    let (t, held) = (p.tickets[0], p.tickets[1]);
    p.run(|| {
        claim(&p.a, &t, "worker-a").unwrap();
        claim(&p.a, &held, "worker-a").unwrap();
        bind(&p.a, BackendKind::External);
        assert_eq!(
            p.backend.holder(&t),
            None,
            "binding moves nothing by itself"
        );
        ops::renew(&p.a, &t, now(), now().plus_minutes(30), "worker-a").unwrap();
        assert_eq!(p.backend.holder(&t).as_deref(), Some("worker-a"));
        // A holder that took the other ticket in the backend first keeps it.
        p.backend.take(&p.source(), &held, "worker-b");
        assert!(matches!(
            ops::renew(&p.a, &held, now(), now().plus_minutes(30), "worker-a"),
            Err(OpError::WrongWorker { .. })
        ));
    });
}

#[test]
fn hs2_vpzgjk_release_and_terminal_states_free_the_backend_claim() {
    let p = pair(3, Some(BackendKind::External));
    let [released, completed, forced] = [p.tickets[0], p.tickets[1], p.tickets[2]];
    p.run(|| {
        for t in [released, completed, forced] {
            claim(&p.a, &t, "worker-a").unwrap();
        }
        ops::release(&p.a, &released, now(), "worker-a", false).unwrap();
        assert_eq!(p.backend.holder(&released), None);

        ops::update(
            &p.a,
            &completed,
            now(),
            ops::TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(p.a.read_ticket(&completed).unwrap().claimed_by, None);
        assert_eq!(p.backend.holder(&completed), None);

        // A forced release by another worker cannot release the holder's backend claim
        // from here, so it lapses at its lease on the backend's clock.
        ops::release(&p.a, &forced, now(), "operator", true).unwrap();
        assert_eq!(p.a.read_ticket(&forced).unwrap().claimed_by, None);
        // ...and after the release, the ticket is claimable again once it lapses.
        p.backend.lapse(&forced);
        claim(&p.b, &forced, "worker-b").unwrap();
        assert_eq!(p.backend.holder(&forced).as_deref(), Some("worker-b"));
    });
}

#[test]
fn hs2_vpzgjk_an_unreachable_backend_fails_closed() {
    let p = pair(1, Some(BackendKind::UpstashRedis));
    let t = p.tickets[0];
    p.run(|| {
        p.backend.offline.store(true, Ordering::SeqCst);
        match claim(&p.a, &t, "worker-a") {
            Err(OpError::Store(StoreError::ClaimBackendUnreachable(message))) => {
                assert!(message.contains("'shared' is unreachable"), "{message}");
                assert!(message.contains("nothing was claimed"), "{message}");
            }
            other => panic!("expected unreachable, got {other:?}"),
        }
        assert_eq!(p.a.read_ticket(&t).unwrap().claimed_by, None);
        assert!(matches!(
            ops::claim_next(&p.a, &now(), now().plus_minutes(30), "worker-a", None),
            Err(StoreError::ClaimBackendUnreachable(_))
        ));
        p.backend.offline.store(false, Ordering::SeqCst);
        claim(&p.a, &t, "worker-a").unwrap();
        p.backend.offline.store(true, Ordering::SeqCst);
        let before = p.a.read_ticket(&t).unwrap();
        assert!(matches!(
            ops::renew(&p.a, &t, now(), now().plus_minutes(30), "worker-a"),
            Err(OpError::Store(StoreError::ClaimBackendUnreachable(_)))
        ));
        assert_eq!(p.a.read_ticket(&t).unwrap(), before);
    });
}

#[test]
fn hs2_vpzgjk_without_the_port_a_bound_store_refuses_to_claim() {
    let p = pair(1, Some(BackendKind::External));
    match claim(&p.a, &p.tickets[0], "worker-a") {
        Err(OpError::Store(StoreError::Io(error))) => assert!(
            error
                .to_string()
                .contains("need a Hot Sheet program with resource claims"),
            "{error}"
        ),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(p.a.read_ticket(&p.tickets[0]).unwrap().claimed_by, None);
}

#[test]
fn hs2_vpzgjk_the_distributed_work_loop_refuses_a_port_bound_store() {
    let p = pair(1, Some(BackendKind::External));
    p.run(|| {
        let error = crate::distwork::select_and_claim(&p.a, "worker-a", 30, &now()).unwrap_err();
        assert!(
            error.to_string().contains("use claim-next instead"),
            "{error}"
        );
    });
    assert_eq!(p.backend.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn hs2_vpzgjk_unbound_and_local_bound_stores_never_reach_the_port() {
    for kind in [None, Some(BackendKind::Local)] {
        let p = pair(1, kind);
        let t = p.tickets[0];
        p.run(|| {
            claim(&p.a, &t, "worker-a").unwrap();
            ops::renew(&p.a, &t, now(), now().plus_minutes(30), "worker-a").unwrap();
            ops::release(&p.a, &t, now(), "worker-a", false).unwrap();
            ops::claim_next(&p.a, &now(), now().plus_minutes(30), "worker-a", None).unwrap();
            assert!(port_gate(&p.a).unwrap().is_none());
        });
        assert_eq!(p.backend.calls.load(Ordering::SeqCst), 0, "{kind:?}");
    }
}

#[test]
fn hs2_vpzgjk_served_kinds() {
    assert!(served_by_port(BackendKind::External));
    assert!(served_by_port(BackendKind::UpstashRedis));
    assert!(!served_by_port(BackendKind::GitRef));
    assert!(!served_by_port(BackendKind::Local));
}

#[test]
fn hs2_vpzgjk_the_lease_is_at_least_one_second() {
    let at = Timestamp::new("2026-12-19T10:00:00Z");
    assert_eq!(lease_from(&at, None), Duration::from_secs(1));
    assert_eq!(
        lease_from(&at, Some(&Timestamp::new("2026-12-19T09:00:00Z"))),
        Duration::from_secs(1)
    );
    assert_eq!(
        lease_from(&at, Some(&Timestamp::new("2026-12-19T10:05:00Z"))),
        Duration::from_secs(300)
    );
}

/// A claim the backend granted is given back when the ticket write that records it fails,
/// rather than left to lapse at its lease.
#[cfg(unix)]
#[test]
fn hs2_vpzgjk_a_failed_write_gives_the_fresh_grant_back() {
    use std::os::unix::fs::PermissionsExt;
    let p = pair(1, Some(BackendKind::External));
    let t = p.tickets[0];
    let shard = p.a.ticket_path(&t).parent().unwrap().to_path_buf();
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = p.run(|| claim(&p.a, &t, "worker-a"));
    std::fs::set_permissions(&shard, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err(), "{result:?}");
    assert_eq!(p.backend.holder(&t), None, "the grant was released");
    p.run(|| claim(&p.a, &t, "worker-a")).unwrap();
    assert_eq!(p.backend.holder(&t).as_deref(), Some("worker-a"));
}
