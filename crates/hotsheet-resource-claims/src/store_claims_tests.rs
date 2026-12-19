//! HS2-VPZGJK: a Git ticket store's claims through `ClaimBackend`, driven by the real
//! ticketing operations. Two copies of one store stand in for two clones on two machines
//! (separate homes, so separate renewal tokens) sharing one local backend on a manual
//! clock far from this machine's. Synthetic names only.

use std::path::Path;
use std::time::Duration;

use hotsheet_model::{Status, Ticket, Timestamp, Ulid};
use hotsheet_ticketing::claim_backends::{
    BackendConfiguration, BackendKind, Registries, Scope, git_store_sources,
};
use hotsheet_ticketing::claim_port::{TicketClaimPort, with_port};
use hotsheet_ticketing::ops::{self, NewTicket, OpError};
use hotsheet_ticketing::{FsStore, StoreError, StoreMetadata};

use crate::backend::ClaimBackend;
use crate::clock::ManualClock;
use crate::codec::{ClaimKey, HMAC_PREFIX, StaticKeyProvider};
use crate::config::OfflinePolicy;
use crate::local::LocalBackend;
use crate::ticket_claims::{HolderKeying, ticket_resource};

use super::*;

const BACKEND_EPOCH_MS: u64 = 1_000_000_000_000;

struct Fleet {
    dir: tempfile::TempDir,
    a: FsStore,
    b: FsStore,
    tickets: Vec<Ulid>,
    clock: Arc<ManualClock>,
    backend: Arc<LocalBackend>,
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

fn bind(store: &FsStore) {
    let source = git_store_sources(store).remove(0);
    Scope::Project {
        root: store.root().to_path_buf(),
    }
    .update(|r| {
        let mut config = BackendConfiguration::new("team", BackendKind::UpstashRedis)?;
        config
            .settings
            .insert("url".into(), "https://example.invalid".into());
        r.upsert_configuration(config)?;
        r.bind_source(&source, "team");
        Ok(())
    })
    .unwrap();
}

fn fleet(count: usize, bound: bool) -> Fleet {
    let dir = tempfile::tempdir().unwrap();
    let a = FsStore::init(dir.path().join("a"), &StoreMetadata::new("SC")).unwrap();
    let tickets = (0..count)
        .map(|n| {
            let id = Ulid::new();
            ops::create(
                &a,
                id,
                "SC",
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
    if bound {
        bind(&a);
    }
    copy_dir(a.root(), &dir.path().join("b"));
    let b = FsStore::open(dir.path().join("b")).unwrap();
    let clock = Arc::new(ManualClock::new(BACKEND_EPOCH_MS));
    let backend = Arc::new(LocalBackend::new(
        dir.path().join("backend"),
        clock.clone(),
        Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([9; 32]))),
    ));
    Fleet {
        dir,
        a,
        b,
        tickets,
        clock,
        backend,
    }
}

impl Fleet {
    /// The port of machine `name`: its own home, the shared backend, the store's binding
    /// read from its registry (an unbound store resolves to nothing).
    fn machine(&self, name: &str) -> Arc<dyn TicketClaimPort> {
        let backend = self.backend.clone();
        Arc::new(StoreClaimPort::with_resolver(
            &self.dir.path().join(name),
            Arc::new(move |home: &Path, project: &Path, sources: &[String]| {
                // The binding comes from the store's registry; the backend it names is
                // the shared local one (no Upstash service or credential is involved).
                let registries =
                    Registries::load(home, Some(project)).map_err(crate::config::registry_error)?;
                let resolved = registries
                    .source(sources)
                    .map_err(crate::config::registry_error)?;
                Ok(resolved.map(|resolved| BoundSource {
                    configuration: resolved.configuration.id,
                    binding_scope: resolved.binding_scope,
                    keying: HolderKeying::Required,
                    offline: OfflinePolicy::FailClosed,
                    backend: backend.clone() as Arc<dyn ClaimBackend>,
                }))
            }),
        ))
    }

    fn on<R>(&self, name: &str, f: impl FnOnce() -> R) -> R {
        with_port(self.machine(name), f)
    }

    fn live(&self, ticket: &Ulid) -> Option<crate::model::Claim> {
        let source = git_store_sources(&self.a).remove(0);
        self.backend
            .get(&ticket_resource(&source, &ticket.to_string()).unwrap())
            .unwrap()
    }
}

fn claim(store: &FsStore, id: &Ulid, worker: &str) -> Result<Ticket, OpError> {
    ops::claim(store, id, &now(), now().plus_minutes(30), worker, None)
}

#[test]
fn hs2_vpzgjk_two_machines_contend_through_the_backend() {
    let f = fleet(1, true);
    let t = f.tickets[0];
    f.on("machine-a", || claim(&f.a, &t, "worker-a")).unwrap();
    match f.on("machine-b", || claim(&f.b, &t, "worker-b")) {
        Err(OpError::WrongWorker { holder, .. }) => assert_eq!(holder, "worker-a"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(f.b.read_ticket(&t).unwrap().claimed_by, None);
    // The backend never sees a plain worker id.
    let live = f.live(&t).unwrap();
    assert!(
        live.metadata["worker"].starts_with(HMAC_PREFIX),
        "{:?}",
        live.metadata
    );
    assert!(!live.metadata.values().any(|v| v.contains("worker-a")));
}

#[test]
fn hs2_vpzgjk_expiry_uses_the_backend_clock() {
    let f = fleet(1, true);
    let t = f.tickets[0];
    f.on("machine-a", || claim(&f.a, &t, "worker-a")).unwrap();
    // The backend's clock passes the lease while this machine's does not.
    f.clock.advance_ms(31 * 60 * 1000);
    assert!(f.live(&t).is_none());
    f.on("machine-b", || claim(&f.b, &t, "worker-b")).unwrap();
    // A's renew is refused: its frontmatter still reads its own live lease.
    match f.on("machine-a", || {
        ops::renew(&f.a, &t, now(), now().plus_minutes(30), "worker-a")
    }) {
        Err(OpError::WrongWorker { holder, .. }) => assert_eq!(holder, "worker-b"),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn hs2_vpzgjk_renew_extends_on_the_backend_clock_and_release_frees() {
    let f = fleet(2, true);
    let (t, done) = (f.tickets[0], f.tickets[1]);
    f.on("machine-a", || {
        claim(&f.a, &t, "worker-a").unwrap();
        claim(&f.a, &done, "worker-a").unwrap();
    });
    let first = f.live(&t).unwrap();
    f.clock.advance_ms(20 * 60 * 1000);
    f.on("machine-a", || {
        ops::renew(&f.a, &t, now(), now().plus_minutes(30), "worker-a")
    })
    .unwrap();
    let renewed = f.live(&t).unwrap();
    assert_eq!(renewed.claim_id, first.claim_id);
    assert!(renewed.expires_at_ms > first.expires_at_ms + 19 * 60 * 1000);
    f.clock.advance_ms(20 * 60 * 1000);
    assert!(f.live(&t).is_some(), "renewed past the first lease");

    f.on("machine-a", || {
        ops::release(&f.a, &t, now(), "worker-a", false).unwrap();
        ops::update(
            &f.a,
            &done,
            now(),
            ops::TicketPatch {
                status: Some(Status::Completed),
                ..Default::default()
            },
        )
        .unwrap();
    });
    assert!(f.live(&t).is_none());
    assert!(f.live(&done).is_none());
    f.on("machine-b", || claim(&f.b, &t, "worker-b")).unwrap();
    // B's renewal token lives under B's home only.
    let tokens = |home: &str| {
        std::fs::read_dir(
            f.dir
                .path()
                .join(home)
                .join("resource-claims/ticket-claims"),
        )
        .map(|entries| entries.flatten().count())
        .unwrap_or(0)
    };
    assert_eq!(tokens("machine-a"), 0, "A released everything it held");
    assert_eq!(tokens("machine-b"), 1);
}

#[test]
fn hs2_vpzgjk_claim_next_on_two_machines_takes_two_tickets() {
    let f = fleet(2, true);
    let first = f
        .on("machine-a", || {
            ops::claim_next(&f.a, &now(), now().plus_minutes(30), "worker-a", None)
        })
        .unwrap()
        .unwrap();
    let second = f
        .on("machine-b", || {
            ops::claim_next(&f.b, &now(), now().plus_minutes(30), "worker-b", None)
        })
        .unwrap()
        .unwrap();
    assert_ne!(first.id, second.id);
}

#[test]
fn hs2_vpzgjk_binding_a_store_with_live_claims_moves_them_at_renew() {
    let f = fleet(1, false);
    let t = f.tickets[0];
    f.on("machine-a", || claim(&f.a, &t, "worker-a")).unwrap();
    assert!(f.live(&t).is_none());
    bind(&f.a);
    f.on("machine-a", || {
        ops::renew(&f.a, &t, now(), now().plus_minutes(30), "worker-a")
    })
    .unwrap();
    assert!(f.live(&t).is_some());
}

#[test]
fn hs2_vpzgjk_a_store_resolves_by_any_of_its_source_keys() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    Scope::Machine { home: home.clone() }
        .update(|r| {
            r.upsert_configuration(BackendConfiguration::new("mine", BackendKind::Local)?)?;
            r.bind_source("0123456789abcdef", "mine");
            Ok(())
        })
        .unwrap();
    let sources = [
        "store:01ARZ3NDEKTSV4RRFFQ69G5FAV".to_owned(),
        "0123456789abcdef".to_owned(),
    ];
    let bound = bound_source_for(&home, None, &sources).unwrap().unwrap();
    assert_eq!(bound.configuration, "mine");
    assert!(
        bound_source_for(&home, None, &sources[..1])
            .unwrap()
            .is_none()
    );
}

#[test]
fn hs2_vpzgjk_refusals_map_to_the_port() {
    assert_eq!(
        refusal(TicketClaimError::Backend(ClaimError::BackendUnreachable(
            "down".into()
        ))),
        PortRefusal::Unreachable("down".into())
    );
    assert!(matches!(
        refusal(TicketClaimError::Unsupported {
            connection: "c".into()
        }),
        PortRefusal::Failed(_)
    ));
    let request_sources: [String; 0] = [];
    let request = PortRequest {
        home: Path::new("/nonexistent"),
        project: Path::new("/nonexistent"),
        sources: &request_sources,
        ticket: "01ARZ3NDEKTSV4RRFFQ69G5FAV",
        worker: "w",
        label: None,
        lease: Duration::from_secs(60),
    };
    assert!(matches!(
        StoreClaimPort::default().acquire(&request),
        Err(PortRefusal::Failed(_))
    ));
}

#[test]
fn hs2_vpzgjk_an_unreachable_backend_fails_closed_through_ops() {
    struct Down;
    impl TicketClaimPort for Down {
        fn acquire(&self, _: &PortRequest<'_>) -> Result<(), PortRefusal> {
            Err(refusal(TicketClaimError::Backend(
                ClaimError::BackendUnreachable("synthetic".into()),
            )))
        }
        fn release(&self, _: &PortRequest<'_>) -> Result<bool, PortRefusal> {
            Ok(false)
        }
    }
    let f = fleet(1, true);
    let result = with_port(Arc::new(Down), || claim(&f.a, &f.tickets[0], "worker-a"));
    assert!(
        matches!(
            result,
            Err(OpError::Store(StoreError::ClaimBackendUnreachable(_)))
        ),
        "{result:?}"
    );
}
