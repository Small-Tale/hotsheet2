//! HS2-9WRDGP: a sync replay rewrites each changed ticket file by removing it and writing
//! it again, under the store's Git transaction lock. A read that misses the ticket in
//! between is not proof the ticket is gone: the git provider asks again once that
//! transaction has ended. The interleaving runs deterministically through the provider's
//! before-settle test hook; nothing waits on time.

use super::*;
use crate::StoreMetadata;
use std::sync::mpsc;

/// A store in a Git work tree, whose Git transaction lock a sync replay holds.
fn git_store() -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    let status = crate::git::command_in(dir.path())
        .args(["init", "--quiet"])
        .status()
        .unwrap();
    assert!(status.success());
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    (dir, store)
}

fn create(provider: &GitProvider) -> ApiTicket {
    provider
        .create(
            MutationContext {
                now: Timestamp::new("2026-12-10T00:00:00Z"),
                generated_id: Ulid::new(),
            },
            ProviderDraft {
                group: None,
                title: "Synthetic ticket".into(),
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
        .unwrap()
}

/// What the reading thread reports, in order.
enum Seen {
    /// The read missed and is about to wait for the store's Git transaction.
    Missed,
    Read(Box<Result<ApiTicket, ProviderError>>),
}

#[test]
fn hs2_9wrdgp_a_read_that_misses_during_a_git_transaction_asks_again_after_it() {
    let (_dir, store) = git_store();
    let provider = GitProvider::new("local", store.clone());
    let created = create(&provider);
    let id = Ulid::from_string(&created.native_id).unwrap();
    let path = store.ticket_path(&id);
    let aside = path.with_extension("replaying");

    // A replay is under way: it holds the transaction and has removed the ticket's file.
    let transaction = crate::store::lock_git_transaction(store.root()).unwrap();
    std::fs::rename(&path, &aside).unwrap();

    let (seen, events) = mpsc::channel();
    let missed = seen.clone();
    provider.before_next_settle(move || missed.send(Seen::Missed).unwrap());
    let reader = provider.clone();
    let native_id = created.native_id.clone();
    let handle = std::thread::spawn(move || {
        seen.send(Seen::Read(Box::new(reader.get(&native_id))))
            .unwrap();
    });

    // The read misses first; it does not report the ticket gone.
    match events.recv().unwrap() {
        Seen::Missed => {}
        Seen::Read(read) => panic!("the read ended during the transaction: {read:?}"),
    }
    // The replay writes the file again and ends; only then does the read finish.
    std::fs::rename(&aside, &path).unwrap();
    drop(transaction);
    match events.recv().unwrap() {
        Seen::Read(read) => assert_eq!((*read).unwrap().native_id, created.native_id),
        Seen::Missed => panic!("the read missed twice"),
    }
    handle.join().unwrap();
}

#[test]
fn hs2_9wrdgp_a_ticket_that_is_gone_is_still_not_found() {
    let (_dir, store) = git_store();
    let provider = GitProvider::new("local", store.clone());
    let created = create(&provider);
    let id = Ulid::from_string(&created.native_id).unwrap();
    std::fs::remove_file(store.ticket_path(&id)).unwrap();
    // No transaction is running: the second read answers at once, and still misses.
    let error = provider.get(&created.native_id).unwrap_err();
    assert!(matches!(error, ProviderError::NotFound { .. }), "{error:?}");
    // A store outside a Git work tree has no transaction to wait for: a plain miss.
    let plain = tempfile::tempdir().unwrap();
    let bare = GitProvider::new(
        "plain",
        FsStore::init(plain.path(), &StoreMetadata::new("HS")).unwrap(),
    );
    assert!(!bare.store().settle_git_transaction());
    let error = bare.get(&Ulid::new().to_string()).unwrap_err();
    assert!(matches!(error, ProviderError::NotFound { .. }), "{error:?}");
}
