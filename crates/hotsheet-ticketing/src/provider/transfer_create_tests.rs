//! HS2-D8N1AD: a transfer create (an orchestration target create, a cross-provider copy or
//! move) is idempotent by its operation id. The lookup and the create are one store
//! transaction, so two requests with one operation id make one ticket even through separate
//! provider instances. The operation id and origin are written with the ticket, so a process
//! that stops right after the write leaves a ticket the repeat finds. Interleavings run
//! deterministically through the provider's transfer test hooks.

use super::*;
use crate::StoreMetadata;
use std::sync::mpsc;
use std::time::Duration;

fn store() -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    (dir, store)
}

fn source(native_id: &str) -> TicketRef {
    TicketRef {
        connection_id: "orchestration-source".into(),
        native_id: native_id.into(),
    }
}

fn transfer_create(
    provider: &GitProvider,
    operation_id: &str,
    from: TicketRef,
) -> Result<ApiTicket, ProviderError> {
    provider.create(
        MutationContext {
            now: Timestamp::new("2026-12-10T00:00:00Z"),
            generated_id: Ulid::new(),
        },
        ProviderDraft {
            group: None,
            title: "Synthetic target ticket".into(),
            category: "task".into(),
            priority: Priority::Default,
            status: Status::NotStarted,
            details: String::new(),
            tags: vec![],
            up_next: false,
            blocked_by: vec![],
            transfer: Some(TransferProvenance {
                operation_id: operation_id.into(),
                source: from,
            }),
            created_by: None,
            due_on: None,
            milestone: None,
        },
    )
}

/// Every ticket of the store that names `operation_id`.
fn created_for(store: &FsStore, operation_id: &str) -> usize {
    store
        .list_tickets()
        .unwrap()
        .iter()
        .filter(|ticket| ticket.transfer_operation_id.as_deref() == Some(operation_id))
        .count()
}

/// Two requests with one operation id, through two provider instances, race: the first is
/// held between its lookup and its write while the second runs. The second must wait for the
/// first instead of finding nothing, so the store holds one ticket and both answer it.
#[test]
fn hs2_d8n1ad_concurrent_creates_with_one_operation_id_make_one_ticket() {
    let (_dir, store) = store();
    let first = GitProvider::new("target", store.clone());
    let second = GitProvider::new("target", FsStore::open(store.root()).unwrap());
    let (first_inside, wait_first) = mpsc::channel::<()>();
    let (second_inside, wait_second) = mpsc::channel::<()>();
    first.before_next_transfer_write(move || {
        first_inside.send(()).unwrap();
        // Give the second request every chance to get past its own lookup. It cannot while
        // the first holds the store transaction, so this only ever times out.
        assert!(
            wait_second
                .recv_timeout(Duration::from_millis(300))
                .is_err(),
            "the second request reached its write while the first was creating"
        );
    });
    second.before_next_transfer_write(move || {
        let _ = second_inside.send(());
    });
    let racing = std::thread::spawn(move || transfer_create(&first, "op-shared", source("goal-1")));
    wait_first.recv().unwrap();
    let repeat =
        std::thread::spawn(move || transfer_create(&second, "op-shared", source("goal-1")));
    let created = racing.join().unwrap().unwrap();
    let repeated = repeat.join().unwrap().unwrap();
    assert_eq!(repeated.native_id, created.native_id);
    assert_eq!(created_for(&store, "op-shared"), 1);
}

/// The process stops right after the creating write (a panic stands in for the crash). The
/// ticket already carries its operation id and origin, so the repeat returns it.
#[test]
fn hs2_d8n1ad_a_repeat_after_a_crash_following_the_write_returns_the_same_ticket() {
    let (_dir, store) = store();
    let crashing = GitProvider::new("target", store.clone());
    crashing.after_next_transfer_write(|| panic!("simulated crash after the ticket write"));
    let crashed =
        std::thread::spawn(move || transfer_create(&crashing, "op-crash", source("goal-2"))).join();
    assert!(crashed.is_err(), "the simulated crash stopped the create");
    let written = store.list_tickets().unwrap();
    assert_eq!(written.len(), 1);
    assert_eq!(
        written[0].transfer_operation_id.as_deref(),
        Some("op-crash")
    );
    assert_eq!(
        written[0].transferred_from.as_deref(),
        Some(source("goal-2").qualified().as_str())
    );

    let repeat = GitProvider::new("target", FsStore::open(store.root()).unwrap());
    let found = transfer_create(&repeat, "op-crash", source("goal-2")).unwrap();
    assert_eq!(found.native_id, written[0].id.to_string());
    assert_eq!(created_for(&store, "op-crash"), 1);
}

/// The same operation id from another source is refused, before and inside the transaction,
/// and nothing is created.
#[test]
fn hs2_d8n1ad_another_source_with_the_same_operation_id_is_refused() {
    let (_dir, store) = store();
    let provider = GitProvider::new("target", store.clone());
    transfer_create(&provider, "op-owned", source("goal-3")).unwrap();
    let other = GitProvider::new("target", FsStore::open(store.root()).unwrap());
    let refused = transfer_create(&other, "op-owned", source("someone-else")).unwrap_err();
    assert!(
        matches!(refused, ProviderError::Conflict { .. }),
        "{refused:?}"
    );
    assert_eq!(created_for(&store, "op-owned"), 1);
    assert_eq!(store.list_tickets().unwrap().len(), 1);
    // A plain create, with no transfer, is unaffected.
    let plain = provider
        .create(
            MutationContext {
                now: Timestamp::new("2026-12-10T00:00:00Z"),
                generated_id: Ulid::new(),
            },
            ProviderDraft {
                group: None,
                title: "Synthetic plain ticket".into(),
                category: "task".into(),
                priority: Priority::Default,
                status: Status::NotStarted,
                details: String::new(),
                tags: vec![],
                up_next: false,
                blocked_by: vec![],
                transfer: None,
                created_by: None,
                due_on: None,
                milestone: None,
            },
        )
        .unwrap();
    assert!(plain.transferred_from.is_none());
    assert_eq!(store.list_tickets().unwrap().len(), 2);
}
