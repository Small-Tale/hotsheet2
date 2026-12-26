//! HS2-WJF0D8: two clones of one bare store remote, bound to a `git_ref` configuration,
//! claim through the remote's compare-and-swap. Synthetic names only; every repository is
//! a temporary directory and nothing touches a credential store.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Barrier};

use crate::claim_backends::{BackendConfiguration, BackendKind, Scope, git_store_sources};
use crate::ops::{self, NewTicket, OpError};
use crate::{FsStore, ManagedCompletionMode, STORE_METADATA_FILE, StoreError, StoreMetadata};

use hotsheet_model::{CloseReason, Status};

use super::*;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = crate::git::command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

struct Fleet {
    _dir: tempfile::TempDir,
    bare: PathBuf,
    a: FsStore,
    b: FsStore,
    tickets: Vec<Ulid>,
}

fn now() -> Timestamp {
    Timestamp::from_datetime(time::OffsetDateTime::now_utc())
}

fn lease(minutes: i64) -> Timestamp {
    now().plus_minutes(minutes)
}

/// A bare store remote with `count` tickets, a project binding of the store identity to
/// a `git_ref` configuration with `offline`, and two clones.
fn fleet(count: usize, offline: OfflinePolicy) -> Fleet {
    fleet_with(count, offline, "shared", false)
}

/// [`fleet`] with an explicit configuration id, optionally naming a credential-store key
/// (HS2-EWGPTZ). A keyed configuration id is unique per test, because the key account is
/// derived from it and the machine home is shared by the test process.
fn fleet_with(count: usize, offline: OfflinePolicy, id: &str, credential: bool) -> Fleet {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("store.git");
    let (a_path, b_path) = (dir.path().join("a"), dir.path().join("b"));
    git(
        dir.path(),
        &[
            "init",
            "--quiet",
            "--bare",
            "-b",
            "main",
            bare.to_str().unwrap(),
        ],
    );
    git(
        dir.path(),
        &["init", "--quiet", "-b", "main", a_path.to_str().unwrap()],
    );
    for repo in [&bare, &a_path] {
        git(repo, &["config", "maintenance.auto", "false"]);
    }
    git(
        &a_path,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    let a = FsStore::init(&a_path, &StoreMetadata::new("CL"))
        .unwrap()
        .with_deferred_push();
    let mut tickets = Vec::new();
    for n in 0..count {
        let id = Ulid::new();
        ops::create(
            &a,
            id,
            "CL",
            now(),
            NewTicket {
                title: format!("synthetic ticket {n}"),
                ..NewTicket::default()
            },
        )
        .unwrap();
        tickets.push(id);
    }
    let source = git_store_sources(&a).remove(0);
    Scope::Project {
        root: a_path.clone(),
    }
    .update(|r| {
        let mut config = BackendConfiguration::new(id, BackendKind::GitRef)?;
        config.offline = offline;
        if credential {
            config.credential = Some(BackendConfiguration::default_credential(id));
        }
        r.upsert_configuration(config)?;
        r.bind_source(&source, id);
        Ok(())
    })
    .unwrap();
    git(&a_path, &["add", "-A"]);
    git(
        &a_path,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "seed",
        ],
    );
    git(&a_path, &["push", "-q", "-u", "origin", "main"]);
    git(
        dir.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            b_path.to_str().unwrap(),
        ],
    );
    git(&b_path, &["config", "maintenance.auto", "false"]);
    let b = FsStore::open(&b_path).unwrap().with_deferred_push();
    Fleet {
        _dir: dir,
        bare,
        a,
        b,
        tickets,
    }
}

fn marker(fleet: &Fleet, id: &Ulid) -> Option<RefMarker> {
    GitRefCas::new(fleet.a.root(), "origin")
        .read(&GitRefCas::ticket_ref(id))
        .unwrap()
        .map(|(_, marker)| marker)
}

fn claim(store: &FsStore, id: &Ulid, worker: &str) -> Result<Ticket, OpError> {
    ops::claim(store, id, &now(), lease(30), worker, None)
}

fn go_offline(store: &FsStore) {
    let gone = store.root().with_file_name("gone.git");
    git(
        store.root(),
        &["remote", "set-url", "origin", gone.to_str().unwrap()],
    );
}

fn go_online(fleet: &Fleet, store: &FsStore) {
    git(
        store.root(),
        &["remote", "set-url", "origin", fleet.bare.to_str().unwrap()],
    );
}

#[test]
fn hs2_wjf0d8_both_clones_resolve_the_shared_binding() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    for store in [&f.a, &f.b] {
        let gate = ticket_gate(store).unwrap().expect("bound");
        assert_eq!(gate.configuration, "shared");
        assert_eq!(gate.offline, OfflinePolicy::FailClosed);
    }
}

#[test]
fn hs2_rz7db9_ordinary_completion_preserves_the_shared_claim_and_ticket() {
    let f = fleet(4, OfflinePolicy::FailClosed);
    let [started, not_started, backlog, unmanaged] = f.tickets.as_slice() else {
        panic!("expected four synthetic tickets");
    };
    let terminal_patch = |status| ops::TicketPatch {
        status: Some(status),
        title: Some("should only change in unmanaged mode".into()),
        ..Default::default()
    };
    let ordinary = ops::update(&f.a, unmanaged, now(), terminal_patch(Status::Completed)).unwrap();
    assert_eq!(ordinary.status, Status::Completed);

    let mut metadata = f.a.metadata().unwrap();
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    FsStore::init(f.a.root(), &metadata).unwrap();
    FsStore::init(f.a.root(), &StoreMetadata::new("CL")).unwrap();
    assert_eq!(f.a.metadata().unwrap(), metadata, "re-init retains policy");
    assert!(
        f.a.autocommit_paths(
            "Record synthetic policy",
            &[f.a.root().join(STORE_METADATA_FILE)]
        )
        .unwrap()
    );
    git(f.a.root(), &["push", "-q", "origin", "main"]);
    git(f.b.root(), &["pull", "-q", "--ff-only"]);
    assert_eq!(f.b.metadata().unwrap(), metadata);

    claim(&f.a, started, "worker-a").unwrap();
    ops::update(
        &f.b,
        backlog,
        now(),
        ops::TicketPatch {
            status: Some(Status::Backlog),
            ..Default::default()
        },
    )
    .unwrap();

    let shared_claim_ref = GitRefCas::ticket_ref(started);
    let before_claim = git(&f.bare, &["rev-parse", &shared_claim_ref]);
    let before_remote = git(&f.bare, &["rev-parse", "refs/heads/main"]);
    for (store, id, status) in [
        (&f.a, started, Status::Started),
        (&f.b, not_started, Status::NotStarted),
        (&f.b, backlog, Status::Backlog),
    ] {
        let before = store.read_ticket(id).unwrap();
        assert_eq!(before.status, status);
        let path = store.ticket_path(id);
        let bytes = std::fs::read(&path).unwrap();
        let head = git(store.root(), &["rev-parse", "HEAD"]);
        for next in [Status::Completed, Status::Verified] {
            let result = ops::update(store, id, now(), terminal_patch(next));
            assert!(
                matches!(result, Err(StoreError::ManagedCompletionRequired { slug }) if slug == before.slug)
            );
        }
        for reason in [
            CloseReason::Completed,
            CloseReason::NotPlanned,
            CloseReason::Duplicate,
            CloseReason::Obsolete,
            CloseReason::WorksAsDesigned,
        ] {
            let duplicate_of = (reason == CloseReason::Duplicate).then(|| unmanaged.to_string());
            let result = ops::close(store, id, now(), reason, duplicate_of);
            assert!(
                matches!(result, Err(OpError::Store(StoreError::ManagedCompletionRequired { slug })) if slug == before.slug)
            );
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(store.read_ticket(id).unwrap(), before);
        assert_eq!(git(store.root(), &["rev-parse", "HEAD"]), head);
    }
    assert_eq!(
        git(&f.bare, &["rev-parse", &shared_claim_ref]),
        before_claim
    );
    assert_eq!(
        git(&f.bare, &["rev-parse", "refs/heads/main"]),
        before_remote
    );

    go_offline(&f.a);
    let terminal = ops::update(&f.a, started, now(), terminal_patch(Status::Verified));
    assert!(matches!(
        terminal,
        Err(StoreError::ManagedCompletionRequired { .. })
    ));
    let prepared = ops::update(
        &f.a,
        started,
        now(),
        ops::TicketPatch {
            title: Some("offline preparation".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(prepared.title, "offline preparation");
    assert_eq!(prepared.claimed_by.as_deref(), Some("worker-a"));
    assert_eq!(
        git(&f.bare, &["rev-parse", &shared_claim_ref]),
        before_claim
    );
}

#[test]
fn hs2_mrcxpx_refused_lifecycle_changes_preserve_store_refs_and_the_shared_claim() {
    use crate::{GitProvider, ProviderRegistry, TicketRef, copy_between, move_between};

    let f = fleet(3, OfflinePolicy::FailClosed);
    let [claimed, completed_trash, open_trash] = f.tickets.as_slice() else {
        panic!("expected three synthetic tickets");
    };
    let update_status = |id, status| {
        ops::update(
            &f.a,
            id,
            now(),
            ops::TicketPatch {
                status: Some(status),
                ..Default::default()
            },
        )
    };
    update_status(completed_trash, Status::Completed).unwrap();
    update_status(completed_trash, Status::Deleted).unwrap();
    update_status(open_trash, Status::Deleted).unwrap();
    let mut metadata = f.a.metadata().unwrap();
    metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
    FsStore::init(f.a.root(), &metadata).unwrap();
    f.a.autocommit_paths(
        "Record synthetic managed mode",
        &[f.a.root().join(STORE_METADATA_FILE)],
    )
    .unwrap();
    git(f.a.root(), &["push", "-q", "origin", "main"]);
    claim(&f.a, claimed, "worker-a").unwrap();

    let other = tempfile::tempdir().unwrap();
    let destination = FsStore::init(other.path(), &StoreMetadata::new("DST")).unwrap();
    let before_ticket = std::fs::read(f.a.ticket_path(claimed)).unwrap();
    let before_head = git(f.a.root(), &["rev-parse", "HEAD"]);
    let refs_before = git(
        &f.bare,
        &["for-each-ref", "--format=%(refname) %(objectname)"],
    );
    for next in [Status::Deleted, Status::Archive, Status::Moved] {
        assert!(matches!(
            update_status(claimed, next),
            Err(StoreError::ManagedLifecycleUnsupported { .. })
        ));
    }
    assert!(matches!(
        ops::restore(&f.a, completed_trash, now()),
        Err(OpError::Store(StoreError::ManagedCompletionRequired { .. }))
    ));
    assert!(matches!(
        ops::purge_trash(&f.a, &now().plus_minutes(1), 0),
        Err(OpError::Store(
            StoreError::ManagedLifecycleUnsupported { .. }
        ))
    ));
    assert_eq!(
        f.a.read_ticket(completed_trash).unwrap().status,
        Status::Deleted
    );
    assert_eq!(f.a.read_ticket(open_trash).unwrap().status, Status::Deleted);
    assert!(matches!(
        ops::move_ticket(&f.a, &destination, claimed, now()),
        Err(OpError::Store(
            StoreError::ManagedLifecycleUnsupported { .. }
        ))
    ));
    let registry = ProviderRegistry::default();
    registry
        .register(Arc::new(GitProvider::new("managed", f.a.clone())))
        .unwrap();
    registry
        .register(Arc::new(GitProvider::new(
            "destination",
            destination.clone(),
        )))
        .unwrap();
    let source = TicketRef {
        connection_id: "managed".into(),
        native_id: claimed.to_string(),
    };
    let refusal = move_between(
        &registry,
        source.clone(),
        "destination",
        "synthetic-move",
        now(),
    )
    .unwrap_err();
    assert_eq!(
        refusal.managed_lifecycle_code(),
        Some("managed_lifecycle_unsupported")
    );
    assert!(destination.list_tickets().unwrap().is_empty());
    assert_eq!(
        std::fs::read(f.a.ticket_path(claimed)).unwrap(),
        before_ticket
    );
    assert_eq!(git(f.a.root(), &["rev-parse", "HEAD"]), before_head);
    assert_eq!(
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"]
        ),
        refs_before
    );

    let copied = ops::copy_ticket(&f.a, &destination, claimed, Ulid::new(), now()).unwrap();
    assert_eq!(copied.status, Status::NotStarted);
    assert_eq!(copied.copied_from, Some(*claimed));
    assert!(copied.claimed_by.is_none());
    assert!(matches!(
        ops::move_ticket(&destination, &f.a, &copied.id, now()),
        Err(OpError::Store(
            StoreError::ManagedLifecycleUnsupported { .. }
        ))
    ));
    assert!(!f.a.ticket_path(&copied.id).exists());
    assert_eq!(destination.read_ticket(&copied.id).unwrap(), copied);
    let provider_copy =
        copy_between(&registry, source, "destination", "synthetic-copy", now()).unwrap();
    assert!(!provider_copy.moved);
    assert_eq!(destination.list_tickets().unwrap().len(), 2);
    assert_eq!(
        ops::restore(&f.a, open_trash, now()).unwrap().status,
        Status::NotStarted
    );
    assert_eq!(
        f.a.read_ticket(claimed).unwrap().claimed_by.as_deref(),
        Some("worker-a")
    );
}

#[test]
fn hs2_wjf0d8_concurrent_claims_from_two_clones_have_exactly_one_winner() {
    let f = fleet(4, OfflinePolicy::FailClosed);
    for id in &f.tickets {
        let barrier = Arc::new(Barrier::new(2));
        let results: Vec<(String, Result<Ticket, OpError>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = [(&f.a, "worker-a"), (&f.b, "worker-b")]
                .into_iter()
                .map(|(store, worker)| {
                    let barrier = Arc::clone(&barrier);
                    scope.spawn(move || {
                        barrier.wait();
                        (worker.to_owned(), claim(store, id, worker))
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let winners: Vec<&str> = results
            .iter()
            .filter(|(_, r)| r.is_ok())
            .map(|(w, _)| w.as_str())
            .collect();
        assert_eq!(winners.len(), 1, "exactly one clone wins: {results:?}");
        let winner = winners[0];
        let (loser, refused) = results.iter().find(|(w, _)| w != winner).unwrap();
        match refused {
            Err(OpError::WrongWorker { holder, .. }) => assert_eq!(holder, winner),
            other => panic!("{loser} should be refused naming {winner}: {other:?}"),
        }
        // The backend names the winner, and the loser's own ticket now does too.
        assert_eq!(marker(&f, id).unwrap().worker, winner);
        let loser_store = if loser == "worker-a" { &f.a } else { &f.b };
        assert_eq!(
            loser_store.read_ticket(id).unwrap().claimed_by.as_deref(),
            Some(winner)
        );
    }
}

#[test]
fn hs2_wjf0d8_renew_and_release_mirror_the_marker_and_terminal_states_release_it() {
    let f = fleet(2, OfflinePolicy::FailClosed);
    let (first, second) = (f.tickets[0], f.tickets[1]);
    let claimed = claim(&f.a, &first, "worker-a").unwrap();
    let attempt = attempt_id(&claimed, "worker-a").unwrap().to_string();
    let held = marker(&f, &first).unwrap();
    assert_eq!(
        (held.worker.as_str(), held.claim_id.as_str()),
        ("worker-a", attempt.as_str())
    );

    // An idempotent retry by the holder keeps the same marker identity.
    claim(&f.a, &first, "worker-a").unwrap();
    assert_eq!(marker(&f, &first).unwrap().claim_id, attempt);

    let later = lease(90);
    ops::renew(&f.a, &first, now(), later.clone(), "worker-a").unwrap();
    assert_eq!(marker(&f, &first).unwrap().expiry_ms(), millis(&later));

    ops::release(&f.a, &first, now(), "worker-a", false).unwrap();
    assert!(marker(&f, &first).is_none(), "release deletes the marker");
    claim(&f.b, &first, "worker-b").unwrap();

    // Completing a claimed ticket releases its marker too.
    claim(&f.a, &second, "worker-a").unwrap();
    assert!(marker(&f, &second).is_some());
    ops::close(
        &f.a,
        &second,
        now(),
        hotsheet_model::CloseReason::Completed,
        None,
    )
    .unwrap();
    assert!(
        marker(&f, &second).is_none(),
        "a terminal state releases the marker"
    );
}

/// HS2-32EZ8T: a receiver that applies the push and then fails, or fails without applying.
#[cfg(unix)]
fn lose_push_reply(f: &Fleet, store: &FsStore, publish: bool) {
    use std::os::unix::fs::PermissionsExt;

    let wrapper = f._dir.path().join("unreliable-receive-pack");
    let receive = if publish {
        "git receive-pack \"$@\" || exit $?\n"
    } else {
        ""
    };
    std::fs::write(&wrapper, format!("#!/bin/sh\n{receive}exit 42\n")).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    git(
        store.root(),
        &[
            "config",
            "remote.origin.receivepack",
            wrapper.to_str().unwrap(),
        ],
    );
}

#[cfg(unix)]
fn restore_push(store: &FsStore) {
    git(
        store.root(),
        &["config", "--unset", "remote.origin.receivepack"],
    );
}

/// HS2-32EZ8T: a store whose metadata predates the instance id takes the single-ref claim
/// path (no paired attempt record). Bind it by its Git connection id instead.
#[cfg(unix)]
fn legacy_single_ref(f: &Fleet, offline: OfflinePolicy) {
    let path = f.a.root().join(STORE_METADATA_FILE);
    let mut meta: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    meta.as_object_mut().unwrap().remove("instanceId");
    std::fs::write(&path, serde_json::to_string_pretty(&meta).unwrap()).unwrap();
    assert!(f.a.metadata().unwrap().instance_id.is_none());
    let source = crate::provider::git_connection_id(&f.a);
    Scope::Project {
        root: f.a.root().to_path_buf(),
    }
    .update(|r| {
        let mut config = BackendConfiguration::new("legacy", BackendKind::GitRef)?;
        config.offline = offline;
        r.upsert_configuration(config)?;
        r.bind_source(&source, "legacy");
        Ok(())
    })
    .unwrap();
    assert!(ticket_gate(&f.a).unwrap().is_some());
}

/// HS2-32EZ8T: a ticket claim push that the receiver applied, or did not, but whose answer
/// was a failure. The single-ref path (a store without an instance id) withdraws its own
/// marker and takes no provisional claim; the paired path reads both refs back, so an
/// applied push is the claim and an unapplied one leaves nothing.
#[cfg(unix)]
#[test]
fn hs2_32ez8t_an_unconfirmed_claim_push_leaves_no_orphaned_marker() {
    for legacy in [true, false] {
        for (publish, offline) in [
            (true, OfflinePolicy::FailClosed),
            (true, OfflinePolicy::Provisional),
            (false, OfflinePolicy::FailClosed),
            (false, OfflinePolicy::Provisional),
        ] {
            let case = format!("legacy={legacy} publish={publish} {offline:?}");
            let f = fleet(1, offline);
            if legacy {
                legacy_single_ref(&f, offline);
            }
            let id = f.tickets[0];
            lose_push_reply(&f, &f.a, publish);
            let result = claim(&f.a, &id, "worker-a");
            restore_push(&f.a);
            let local = f.a.read_ticket(&id).unwrap();
            assert!(
                provisional_claims(&f.a).is_empty(),
                "{case}: no provisional claim"
            );
            if !legacy && publish {
                // The paired update applied: read back, it is this claim.
                let claimed = result.unwrap();
                let attempt = attempt_id(&claimed, "worker-a").unwrap().to_string();
                assert_eq!(marker(&f, &id).unwrap().claim_id, attempt, "{case}");
                continue;
            }
            assert!(
                matches!(
                    result,
                    Err(OpError::Store(StoreError::ClaimBackendUnreachable(_)))
                ),
                "{case}: {result:?}"
            );
            assert!(
                marker(&f, &id).is_none(),
                "{case}: the remote keeps no marker of the failed claim"
            );
            assert!(local.claimed_by.is_none(), "{case}: nothing was claimed");
            // The ticket can be claimed at once rather than after the lease.
            let claimed = claim(&f.a, &id, "worker-a").unwrap();
            let attempt = attempt_id(&claimed, "worker-a").unwrap().to_string();
            assert_eq!(marker(&f, &id).unwrap().claim_id, attempt, "{case}");
        }
    }
}

#[test]
fn hs2_0jg1s0_moving_a_claimed_ticket_between_bound_stores_ends_the_claim_on_both_sides() {
    let source = fleet(1, OfflinePolicy::FailClosed);
    let destination = fleet(0, OfflinePolicy::FailClosed);
    let id = source.tickets[0];
    let claimed = claim(&source.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&claimed, "worker-a").unwrap();
    assert!(marker(&source, &id).is_some());

    let outcome = ops::move_ticket(&source.a, &destination.a, &id, now()).unwrap();

    // The source write ended the claim with a Release, so its marker is gone.
    assert!(
        marker(&source, &id).is_none(),
        "the move deletes the source marker"
    );
    let tombstone = source.a.read_ticket(&id).unwrap();
    assert_eq!(tombstone.status, Status::Moved);
    assert!(tombstone.claimed_by.is_none());
    let last = tombstone.claim_history.last().unwrap();
    assert_eq!(
        (last.kind, last.worker.as_str()),
        (ClaimEventKind::Release, "worker-a")
    );

    // The destination starts unclaimed, so no frontmatter claim lacks a marker.
    let moved = destination.a.read_ticket(&id).unwrap();
    assert_eq!(moved, outcome.moved);
    assert!(moved.claimed_by.is_none());
    assert!(moved.claim_lease_expires_at.is_none());
    assert_eq!(
        moved.claim_history.last().map(|e| e.kind),
        Some(ClaimEventKind::Release)
    );
    assert!(marker(&destination, &id).is_none());

    // The old attempt is over: renewing it is refused as not claimed, not as a lost
    // shared claim, and the holder claims again through the destination's backend.
    let refused = ops::renew(&destination.a, &id, now(), lease(30), "worker-a").unwrap_err();
    assert!(
        !matches!(refused, OpError::ClaimUnavailable { .. }),
        "{refused:?}"
    );
    let reclaimed = claim(&destination.a, &id, "worker-a").unwrap();
    let new_attempt = attempt_id(&reclaimed, "worker-a").unwrap();
    assert_ne!(new_attempt, attempt);
    assert_eq!(
        marker(&destination, &id).unwrap().claim_id,
        new_attempt.to_string()
    );
    ops::renew(&destination.a, &id, now(), lease(60), "worker-a").unwrap();
    assert!(
        claim(&destination.b, &id, "worker-b").is_err(),
        "the destination's other clone cannot claim the moved ticket"
    );
}

#[test]
fn hs2_wjf0d8_offline_fail_closed_claims_nothing() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    let id = f.tickets[0];
    go_offline(&f.a);
    match claim(&f.a, &id, "worker-a") {
        Err(OpError::Store(StoreError::ClaimBackendUnreachable(message))) => {
            assert!(message.contains("'shared' is unreachable"), "{message}");
        }
        other => panic!("expected claim_backend_unreachable: {other:?}"),
    }
    let ticket = f.a.read_ticket(&id).unwrap();
    assert_eq!(ticket.claimed_by, None);
    assert!(ticket.claim_history.is_empty());
    let next = ops::claim_next(&f.a, &now(), lease(30), "worker-a", None);
    assert!(
        matches!(next, Err(StoreError::ClaimBackendUnreachable(_))),
        "{next:?}"
    );
}

#[test]
fn hs2_wjf0d8_provisional_claims_reconcile_and_flag_the_loser_on_renew() {
    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    go_offline(&f.a);
    claim(&f.a, &id, "worker-a").unwrap();
    assert!(
        provisional_claims(&f.a).contains_key(&id),
        "recorded as provisional"
    );

    // Meanwhile the other machine takes the ticket through the backend.
    claim(&f.b, &id, "worker-b").unwrap();
    go_online(&f, &f.a);
    match ops::renew(&f.a, &id, now(), lease(60), "worker-a") {
        Err(OpError::WrongWorker { holder, .. }) => assert_eq!(holder, "worker-b"),
        other => panic!("the provisional claim lost: {other:?}"),
    }
    assert_eq!(
        f.a.read_ticket(&id).unwrap().claimed_by.as_deref(),
        Some("worker-b")
    );
    assert!(provisional_claims(&f.a).is_empty());
}

#[test]
fn hs2_wjf0d8_a_provisional_claim_nobody_contested_is_confirmed() {
    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    go_offline(&f.a);
    let first = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&first, "worker-a").unwrap();
    assert!(provisional_claims(&f.a)[&id].allows_rebind(&attempt, "worker-a"));
    ops::renew(&f.a, &id, now(), lease(50), "worker-a").unwrap();
    assert!(provisional_claims(&f.a)[&id].allows_rebind(&attempt, "worker-a"));
    go_online(&f, &f.a);
    let confirmed = ops::renew(&f.a, &id, now(), lease(60), "worker-a").unwrap();
    assert_eq!(attempt_id(&confirmed, "worker-a"), Some(attempt));
    assert!(provisional_claims(&f.a).is_empty());
    assert_eq!(marker(&f, &id).unwrap().worker, "worker-a");
    // Now exclusive: the other clone is refused.
    assert!(matches!(
        claim(&f.b, &id, "worker-b"),
        Err(OpError::WrongWorker { .. })
    ));
}

#[test]
fn hs2_wjf0d8_reconcile_reports_a_claim_lost_to_another_machine() {
    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    go_offline(&f.a);
    claim(&f.a, &id, "worker-a").unwrap();
    claim(&f.b, &id, "worker-b").unwrap();
    go_online(&f, &f.a);
    let conflicts = reconcile(&f.a, &now()).unwrap().conflicts;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(
        (conflicts[0].worker.as_str(), conflicts[0].holder.as_str()),
        ("worker-a", "worker-b")
    );
    assert_eq!(take_conflicts(&f.a), conflicts);
    assert!(take_conflicts(&f.a).is_empty());
    assert_eq!(
        f.a.read_ticket(&id).unwrap().claimed_by.as_deref(),
        Some("worker-b")
    );
}

/// HS2-ZR8B4N: the wire standing of one ticket's claim through every transition: none,
/// provisional while offline, lost once another machine wins, none once the loser was told,
/// provisional again on a new offline claim, and none once that claim is confirmed or
/// released. An exclusive claim never reads as provisional.
#[test]
fn hs2_zr8b4n_claim_standing_follows_provisional_lost_and_confirmed_claims() {
    let f = fleet(2, OfflinePolicy::Provisional);
    let (id, other) = (f.tickets[0], f.tickets[1]);
    let standing = |store: &FsStore, id: &Ulid| {
        let ticket = store.read_ticket(id).unwrap();
        let live = ticket
            .claim_lease_expires_at
            .as_ref()
            .is_some_and(|at| at.chronological_cmp(&now()) == Some(std::cmp::Ordering::Greater));
        ClaimStandings::read(store).of(&id.to_string(), ticket.claimed_by.as_deref(), live)
    };
    assert_eq!(standing(&f.a, &id), None);
    // Online: an exclusive claim has no standing.
    claim(&f.a, &other, "worker-a").unwrap();
    assert_eq!(standing(&f.a, &other), None);

    go_offline(&f.a);
    claim(&f.a, &id, "worker-a").unwrap();
    assert_eq!(standing(&f.a, &id), Some(ClaimStanding::Provisional));
    assert_eq!(
        standing(&f.a, &other),
        None,
        "only the offline claim is provisional"
    );

    claim(&f.b, &id, "worker-b").unwrap();
    go_online(&f, &f.a);
    reconcile(&f.a, &now()).unwrap();
    match standing(&f.a, &id) {
        Some(ClaimStanding::Lost { worker, holder, .. }) => {
            assert_eq!((worker.as_str(), holder.as_str()), ("worker-a", "worker-b"));
        }
        other => panic!("expected a lost claim: {other:?}"),
    }
    // Reading again changes nothing: the loss stays until the session is told.
    assert!(matches!(
        standing(&f.a, &id),
        Some(ClaimStanding::Lost { .. })
    ));
    acknowledge_conflicts(&f.a, &[id]);
    assert_eq!(
        standing(&f.a, &id),
        None,
        "the holder's claim reads as theirs"
    );

    // A new offline claim on the other ticket, then confirmed: provisional, then none.
    ops::release(&f.a, &other, now(), "worker-a", false).unwrap();
    go_offline(&f.a);
    claim(&f.a, &other, "worker-a").unwrap();
    assert_eq!(standing(&f.a, &other), Some(ClaimStanding::Provisional));
    go_online(&f, &f.a);
    ops::renew(&f.a, &other, now(), lease(60), "worker-a").unwrap();
    assert_eq!(standing(&f.a, &other), None);

    // A provisional record whose claim is no longer the ticket's live claim is ignored.
    let records = ClaimStandings {
        provisional: BTreeMap::from([(
            other,
            ProvisionalClaim {
                claim_id: "x".into(),
                worker: "worker-gone".into(),
                began_offline: false,
            },
        )]),
        lost: BTreeMap::new(),
        now: now(),
    };
    assert_eq!(records.of(&other.to_string(), Some("worker-a"), true), None);
    assert_eq!(
        records.of(&other.to_string(), Some("worker-gone"), false),
        None
    );
    assert_eq!(
        records.of(&other.to_string(), Some("worker-gone"), true),
        Some(ClaimStanding::Provisional)
    );
    assert_eq!(records.of("not-a-ulid", Some("worker-gone"), true), None);
    // The wire shape.
    assert_eq!(
        serde_json::to_value(ClaimStanding::Provisional).unwrap(),
        serde_json::json!({"kind": "provisional"})
    );
}

#[test]
fn hs2_wjf0d8_claim_next_skips_a_ticket_another_machine_holds() {
    let f = fleet(2, OfflinePolicy::FailClosed);
    let first = f.tickets[0];
    claim(&f.b, &first, "worker-b").unwrap();
    // Clone A has not synced, so its own queue still offers the first ticket.
    let next = ops::claim_next(&f.a, &now(), lease(30), "worker-a", None)
        .unwrap()
        .unwrap();
    assert_eq!(next.id, f.tickets[1]);
    assert_eq!(
        f.a.read_ticket(&first).unwrap().claimed_by.as_deref(),
        Some("worker-b")
    );
}

#[test]
fn hs2_wjf0d8_an_unbound_store_never_touches_the_remote() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    std::fs::remove_file(
        f.a.root()
            .join(crate::claim_backends::PROJECT_REGISTRY_FILE),
    )
    .unwrap();
    assert!(ticket_gate(&f.a).unwrap().is_none());
    go_offline(&f.a);
    claim(&f.a, &f.tickets[0], "worker-a").unwrap();
    go_online(&f, &f.a);
    assert!(marker(&f, &f.tickets[0]).is_none());
}

#[test]
fn hs2_wjf0d8_a_sync_that_pulls_flags_a_claim_lost_to_another_machine() {
    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    go_offline(&f.a);
    claim(&f.a, &id, "worker-a").unwrap();
    // Another machine takes the ticket through the backend; then any change reaches
    // the remote, so this clone's next sync pulls.
    claim(&f.b, &id, "worker-b").unwrap();
    let other = f.bare.with_file_name("c");
    git(
        f.bare.parent().unwrap(),
        &[
            "clone",
            "-q",
            f.bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    std::fs::write(other.join("README.md"), "synthetic\n").unwrap();
    git(&other, &["add", "README.md"]);
    git(
        &other,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "-m",
            "other",
        ],
    );
    git(&other, &["push", "-q", "origin", "main"]);
    go_online(&f, &f.a);
    crate::flush_background_commits();
    let report = crate::sync_once(f.a.root());
    assert!(
        matches!(report, crate::SyncReport::Synced { pulled: true, .. }),
        "{report:?}"
    );
    let conflicts = take_conflicts(&f.a);
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(
        (conflicts[0].worker.as_str(), conflicts[0].holder.as_str()),
        ("worker-a", "worker-b")
    );
    assert_eq!(
        f.a.read_ticket(&id).unwrap().claimed_by.as_deref(),
        Some("worker-b")
    );
    assert!(matches!(
        ops::renew(&f.a, &id, now(), lease(60), "worker-a"),
        Err(OpError::WrongWorker { holder, .. }) if holder == "worker-b"
    ));
}

// ---- HS2-EWGPTZ: holder fields never reach the backend in plain ----

fn unique_id(prefix: &str) -> String {
    format!("{prefix}-{}", Ulid::new().to_string().to_lowercase())
}

/// An in-memory credential store for this test's thread: `ticket_gate_at` reads it
/// instead of the native adapter (HS2-SFVWN5 forbids native credentials in unit tests).
#[derive(Default)]
struct MemorySecrets(std::sync::Mutex<std::collections::BTreeMap<String, String>>);

impl crate::secrets::SecretStore for MemorySecrets {
    fn set(&self, account: &str, secret: &str) -> Result<(), crate::secrets::SecretError> {
        self.0
            .lock()
            .unwrap()
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Option<String>, crate::secrets::SecretError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn delete(&self, account: &str) -> Result<bool, crate::secrets::SecretError> {
        Ok(self.0.lock().unwrap().remove(account).is_some())
    }
}

thread_local! {
    static SECRETS: Arc<MemorySecrets> = Arc::new(MemorySecrets::default());
    static INJECTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The gate's credential store when a keyed test is running on this thread.
pub(super) fn injected_secrets() -> Option<Arc<dyn crate::secrets::SecretStore>> {
    INJECTED
        .with(std::cell::Cell::get)
        .then(|| SECRETS.with(|s| Arc::clone(s) as Arc<dyn crate::secrets::SecretStore>))
}

fn account(id: &str) -> String {
    BackendConfiguration::default_credential(id)
}

fn put_key(id: &str, byte: u8) {
    use crate::secrets::SecretStore;
    use base64::Engine;
    INJECTED.with(|flag| flag.set(true));
    SECRETS
        .with(|s| {
            s.set(
                &account(id),
                &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([byte; 32]),
            )
        })
        .unwrap();
}

fn drop_key(id: &str) {
    use crate::secrets::SecretStore;
    SECRETS.with(|s| s.delete(&account(id))).unwrap();
}

/// Every byte a backend holds for `id`, as the remote would show it.
fn stored_marker_text(f: &Fleet, id: &Ulid) -> String {
    let refname = GitRefCas::ticket_ref(id);
    let tree = git(&f.bare, &["ls-tree", "-r", &refname]);
    let mut text = tree.clone();
    for line in tree.lines() {
        if let Some(blob) = line.split_whitespace().nth(2) {
            text.push_str(&git(&f.bare, &["cat-file", "-p", blob]));
        }
    }
    text.push_str(&git(&f.bare, &["cat-file", "-p", &refname]));
    text
}

#[test]
fn hs2_ewgptz_no_plain_worker_id_reaches_the_backend_write() {
    let id = unique_id("keyed");
    put_key(&id, 7);
    let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
    let ticket = f.tickets[0];
    ops::claim(
        &f.a,
        &ticket,
        &now(),
        lease(30),
        "worker-a-secret",
        Some("Build agent".into()),
    )
    .unwrap();
    let held = marker(&f, &ticket).unwrap();
    assert!(held.worker.starts_with("hmac-sha256:"), "{}", held.worker);
    assert!(held.metadata["label"].starts_with("enc:v1:"));
    let stored = stored_marker_text(&f, &ticket);
    assert!(stored.contains("hmac-sha256:"), "{stored}");
    assert!(
        !stored.contains("worker-a-secret"),
        "plain worker id leaked: {stored}"
    );
    assert!(
        !stored.contains("Build agent"),
        "plain label leaked: {stored}"
    );
    drop_key(&id);
}

#[test]
fn hs2_ewgptz_the_holder_renews_and_releases_its_own_keyed_claim() {
    let id = unique_id("keyed");
    put_key(&id, 7);
    let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
    let ticket = f.tickets[0];
    claim(&f.a, &ticket, "worker-a").unwrap();
    // A retry and a renewal by the holder keep the same marker (ownership compares by digest).
    let attempt = marker(&f, &ticket).unwrap().claim_id;
    claim(&f.a, &ticket, "worker-a").unwrap();
    ops::renew(&f.a, &ticket, now(), lease(90), "worker-a").unwrap();
    assert_eq!(marker(&f, &ticket).unwrap().claim_id, attempt);
    ops::release(&f.a, &ticket, now(), "worker-a", false).unwrap();
    assert!(marker(&f, &ticket).is_none());
    drop_key(&id);
}

#[test]
fn hs2_ewgptz_the_loser_reads_the_winners_decrypted_label_and_hashing_still_compares() {
    let id = unique_id("keyed");
    put_key(&id, 7);
    let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
    let ticket = f.tickets[0];
    ops::claim(
        &f.a,
        &ticket,
        &now(),
        lease(30),
        "worker-a",
        Some("Build agent".into()),
    )
    .unwrap();
    match claim(&f.b, &ticket, "worker-b") {
        Err(OpError::WrongWorker { holder, .. }) => assert_eq!(holder, "Build agent"),
        other => panic!("refused naming the label: {other:?}"),
    }
    let adopted = f.b.read_ticket(&ticket).unwrap();
    assert_eq!(adopted.worker_label.as_deref(), Some("Build agent"));
    let gate = ticket_gate(&f.b).unwrap().unwrap();
    let held = marker(&f, &ticket).unwrap();
    assert!(gate.owns(&held.worker, "worker-a"));
    assert!(!gate.owns(&held.worker, "worker-b"));
    drop_key(&id);
}

#[test]
fn hs2_ewgptz_a_machine_without_the_key_reads_the_holder_as_unreadable_and_writes_nothing() {
    let id = unique_id("keyed");
    put_key(&id, 7);
    let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
    let ticket = f.tickets[0];
    ops::claim(
        &f.a,
        &ticket,
        &now(),
        lease(30),
        "worker-a",
        Some("Build agent".into()),
    )
    .unwrap();
    drop_key(&id);
    let gate = ticket_gate(&f.b).unwrap().unwrap();
    assert!(matches!(gate.holder, HolderKey::Missing { .. }));
    assert_eq!(
        gate.holder_name(&marker(&f, &ticket).unwrap()),
        UNREADABLE_HOLDER
    );
    // Claiming is refused before anything reaches the backend, naming the next step.
    let before = marker(&f, &ticket).unwrap();
    match claim(&f.b, &ticket, "worker-b") {
        Err(OpError::Store(StoreError::Io(error))) => {
            assert!(error.to_string().contains("--import"), "{error}");
        }
        other => panic!("a keyless claim must be refused: {other:?}"),
    }
    assert_eq!(
        marker(&f, &ticket).unwrap(),
        before,
        "the backend's marker is untouched"
    );
    assert_eq!(
        f.b.read_ticket(&ticket).unwrap().claimed_by,
        None,
        "nothing was written locally either"
    );
}

#[test]
fn hs2_ewgptz_importing_the_key_on_another_machine_restores_names_and_ownership() {
    let id = unique_id("keyed");
    put_key(&id, 7);
    let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
    let ticket = f.tickets[0];
    ops::claim(
        &f.a,
        &ticket,
        &now(),
        lease(30),
        "worker-a",
        Some("Build agent".into()),
    )
    .unwrap();
    drop_key(&id);
    assert_eq!(
        ticket_gate(&f.b)
            .unwrap()
            .unwrap()
            .holder_name(&marker(&f, &ticket).unwrap()),
        UNREADABLE_HOLDER
    );
    put_key(&id, 7);
    let gate = ticket_gate(&f.b).unwrap().unwrap();
    assert_eq!(
        gate.holder_name(&marker(&f, &ticket).unwrap()),
        "Build agent"
    );
    drop_key(&id);
}

#[test]
fn hs2_ewgptz_a_rotated_key_makes_old_holders_unreadable_and_foreign_until_they_lapse() {
    let id = unique_id("keyed");
    put_key(&id, 7);
    let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
    let ticket = f.tickets[0];
    ops::claim(
        &f.a,
        &ticket,
        &now(),
        lease(30),
        "worker-a",
        Some("Build agent".into()),
    )
    .unwrap();
    put_key(&id, 8);
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let held = marker(&f, &ticket).unwrap();
    assert_eq!(
        gate.holder_name(&held),
        UNREADABLE_HOLDER,
        "sealed under the old key"
    );
    assert!(
        !gate.owns(&held.worker, "worker-a"),
        "the old digest no longer compares"
    );
    // The old claim keeps excluding other claimants until its lease lapses.
    assert!(matches!(
        claim(&f.b, &ticket, "worker-b"),
        Err(OpError::WrongWorker { .. })
    ));
    drop_key(&id);
}

#[test]
fn hs2_ewgptz_an_unkeyed_configuration_keeps_plain_holder_fields() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    let ticket = f.tickets[0];
    claim(&f.a, &ticket, "worker-a").unwrap();
    let held = marker(&f, &ticket).unwrap();
    assert_eq!(held.worker, "worker-a");
    assert!(held.metadata.is_empty());
}

#[test]
fn hs2_322zsz_a_store_bound_to_an_external_backend_refuses_to_claim_without_it() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    let source = git_store_sources(&f.a).remove(0);
    Scope::Project {
        root: f.a.root().to_path_buf(),
    }
    .update(|r| {
        let mut config = BackendConfiguration::new("plug", BackendKind::External)?;
        config.settings.insert("plugin".into(), "vault".into());
        r.upsert_configuration(config)?;
        r.bind_source(&source, "plug");
        Ok(())
    })
    .unwrap();
    // HS2-VPZGJK: an external backend serves a Git store through `claim_port`, which this
    // crate alone does not install. Refusing is the only safe answer, because claiming
    // locally would ignore the binding.
    match claim(&f.a, &f.tickets[0], "worker-a") {
        Err(OpError::Store(StoreError::Io(error))) => {
            assert!(
                error
                    .to_string()
                    .contains("need a Hot Sheet program with resource claims"),
                "{error}"
            );
        }
        other => panic!("expected a refusal: {other:?}"),
    }
    assert_eq!(f.a.read_ticket(&f.tickets[0]).unwrap().claimed_by, None);
}

// ---- HS2-68JAY3: the claim records follow the store's Git directory as it changes ----

fn lost_conflict(ticket: Ulid, worker: &str) -> ClaimConflict {
    ClaimConflict {
        ticket,
        slug: "CL-1".into(),
        worker: worker.into(),
        holder: "other-machine".into(),
        holder_confirmed: None,
        detected_at: now(),
    }
}

fn standing(store: &FsStore, ticket: Ulid) -> Option<ClaimStanding> {
    ClaimStandings::read(store).of(&ticket.to_string(), None, false)
}

fn canonical(path: &Path) -> PathBuf {
    hotsheet_sync::paths::canonicalize(path).unwrap()
}

/// A store first read while it is not a Git repository reads as having no records, as
/// often as it is asked; once it gains a `.git` the same process records and reads them
/// at once, with no restart.
#[test]
fn hs2_68jay3_a_store_that_gains_a_git_directory_gets_its_claim_records_without_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("CL")).unwrap();
    let ticket = Ulid::new();
    for _ in 0..3 {
        assert!(ClaimStandings::read(&store).is_empty());
        assert!(pending_conflicts(&store).is_empty());
        assert!(provisional_claims(&store).is_empty());
    }
    // Without a Git directory there is nowhere to record, and nothing is written.
    record_conflict(&store, lost_conflict(ticket, "worker-a"));
    assert!(pending_conflicts(&store).is_empty());
    assert!(record_provisional(&store, ticket, &Ulid::new(), "worker-a", true).is_err());

    git(store.root(), &["init", "--quiet", "-b", "main"]);
    let git_dir = canonical(&store.root().join(".git"));
    assert_eq!(
        git_path(&store, CONFLICTS_FILE).map(|path| canonical(path.parent().unwrap())),
        Some(git_dir.clone())
    );
    record_conflict(&store, lost_conflict(ticket, "worker-a"));
    assert_eq!(pending_conflicts(&store).len(), 1);
    assert!(matches!(
        standing(&store, ticket),
        Some(ClaimStanding::Lost { ref worker, .. }) if worker == "worker-a"
    ));
    let other = Ulid::new();
    record_provisional(&store, other, &Ulid::new(), "worker-b", true).unwrap();
    assert_eq!(provisional_claims(&store)[&other].worker, "worker-b");
    assert!(git_dir.join(PROVISIONAL_FILE).is_file());
}

/// Every transition of the store's Git directory is seen by the next lookup, whichever
/// of reads and writes comes first: removed, re-created, and acknowledged in between.
#[test]
fn hs2_68jay3_claim_records_follow_removed_and_recreated_git_directories() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("CL")).unwrap();
    let (first, second) = (Ulid::new(), Ulid::new());
    git(store.root(), &["init", "--quiet", "-b", "main"]);
    // A write before any read, then the read.
    record_conflict(&store, lost_conflict(first, "worker-a"));
    assert!(standing(&store, first).is_some());

    // The repository goes away: nothing stale is reported, and writes go nowhere.
    std::fs::remove_dir_all(store.root().join(".git")).unwrap();
    assert!(ClaimStandings::read(&store).is_empty());
    assert!(pending_conflicts(&store).is_empty());
    record_conflict(&store, lost_conflict(second, "worker-b"));
    assert!(take_conflicts(&store).is_empty());

    // A new repository starts empty, then records again; a read comes before the write.
    git(store.root(), &["init", "--quiet", "-b", "main"]);
    assert!(ClaimStandings::read(&store).is_empty());
    record_conflict(&store, lost_conflict(second, "worker-b"));
    assert!(standing(&store, first).is_none());
    assert!(standing(&store, second).is_some());

    // Acknowledge (twice: the second is a no-op), refill and take.
    acknowledge_conflicts(&store, &[second]);
    assert!(pending_conflicts(&store).is_empty());
    acknowledge_conflicts(&store, &[second]);
    record_conflict(&store, lost_conflict(first, "worker-a"));
    assert_eq!(take_conflicts(&store).len(), 1);
    assert!(take_conflicts(&store).is_empty());
    assert!(ClaimStandings::read(&store).is_empty());
}

/// In a linked worktree the records live where `git rev-parse --git-path` puts them: the
/// worktree's own Git directory, not the shared one.
#[test]
fn hs2_68jay3_a_linked_worktree_keeps_its_records_in_its_own_git_directory() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "--quiet", "-b", "main"]);
    git(
        &main,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "seed",
        ],
    );
    let linked = dir.path().join("linked");
    git(
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "side",
            linked.to_str().unwrap(),
        ],
    );
    let store = FsStore::init(&linked, &StoreMetadata::new("CL")).unwrap();
    for name in [PROVISIONAL_FILE, CONFLICTS_FILE] {
        let expected = PathBuf::from(git(&linked, &["rev-parse", "--git-path", name]).trim());
        let expected = if expected.is_absolute() {
            expected
        } else {
            linked.join(expected)
        };
        let found = git_path(&store, name).unwrap();
        assert_eq!(found.file_name(), expected.file_name());
        assert_eq!(
            canonical(found.parent().unwrap()),
            canonical(expected.parent().unwrap())
        );
        assert_ne!(
            canonical(found.parent().unwrap()),
            canonical(&main.join(".git"))
        );
    }
    let ticket = Ulid::new();
    record_conflict(&store, lost_conflict(ticket, "worker-a"));
    assert!(standing(&store, ticket).is_some());
}

/// A record that cannot be saved or removed is reported and never panics; removing one
/// already gone is silent.
#[test]
fn hs2_68jay3_record_writes_that_fail_are_reported_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-dir").join(CONFLICTS_FILE);
    save_record(&missing, &Vec::<ClaimConflict>::new());
    assert!(!missing.exists());
    remove_record(&missing);
    let present = dir.path().join(CONFLICTS_FILE);
    save_record(&present, &vec![lost_conflict(Ulid::new(), "worker-a")]);
    assert_eq!(read_json::<Vec<ClaimConflict>>(&present).len(), 1);
    remove_record(&present);
    assert!(!present.exists());
    remove_record(&present);
}

#[test]
fn hs2_xkamkg_replays_automatic_release_after_projection_is_lost() {
    use crate::claim_release::{self, ClaimAttempt, RemoteRelease};

    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    let ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    git(f.a.root(), &["push", "origin", "main"]);
    git(f.b.root(), &["pull", "--ff-only"]);
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let identity = ClaimAttempt::new(&f.a, id, attempt).unwrap().unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // The receiver commits normally, but the local Git push reports failure.
        let receive = f._dir.path().join("receive-then-fail");
        std::fs::write(
            &receive,
            r#"#!/bin/sh
git receive-pack "$@"
exit 1
"#,
        )
        .unwrap();
        std::fs::set_permissions(&receive, std::fs::Permissions::from_mode(0o700)).unwrap();
        git(
            f.a.root(),
            &[
                "config",
                "remote.origin.receivepack",
                receive.to_str().unwrap(),
            ],
        );
    }
    let RemoteRelease::Confirmed(receipt) =
        claim_release::release(&gate.cas, identity, &now(), |worker| worker == "worker-a").unwrap()
    else {
        panic!("remote release was not confirmed");
    };
    #[cfg(unix)]
    git(
        f.a.root(),
        &["config", "--unset", "remote.origin.receivepack"],
    );
    assert!(marker(&f, &id).is_none());
    assert_eq!(
        f.a.read_ticket(&id).unwrap().claimed_by.as_deref(),
        Some("worker-a")
    );

    // The remote half survived a lost local write. A second clone has only
    // the old ticket and converges on the same release event on renewal.
    assert!(matches!(
        ops::renew(&f.b, &id, now(), lease(60), "worker-a"),
        Err(OpError::NotClaimed(_))
    ));
    record_provisional(&f.a, id, &attempt, "worker-a", false).unwrap();
    reconcile(&f.a, &now()).unwrap();
    assert!(provisional_claims(&f.a).is_empty());
    record_provisional(&f.a, id, &attempt, "worker-a", false).unwrap();
    for store in [&f.a, &f.b] {
        let released = store.read_ticket(&id).unwrap();
        assert_eq!(released.claimed_by, None);
        let events: Vec<_> = released
            .claim_history
            .iter()
            .filter(|event| event.kind == ClaimEventKind::Release)
            .collect();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, receipt.event);
        assert!(matches!(
            ops::release_automatic(store, &id, now(), "worker-a", attempt).unwrap(),
            ops::AutomaticRelease::AlreadyClear
        ));
    }
    assert!(marker(&f, &id).is_none());
    assert!(provisional_claims(&f.a).is_empty());

    let successor = claim(&f.b, &id, "worker-b").unwrap();
    assert_ne!(attempt_id(&successor, "worker-b"), Some(attempt));
    assert!(matches!(
        ops::release_automatic(&f.a, &id, now(), "worker-a", attempt).unwrap(),
        ops::AutomaticRelease::Replaced
    ));
    ops::release(&f.b, &id, now(), "worker-b", false).unwrap();
    // Even when the mutable ref is absent again, the old attempt's receipt stands.
    assert!(matches!(
        claim_release::recover(&gate.cas, identity, |worker| worker == "worker-a").unwrap(),
        RemoteRelease::Confirmed(ref proof) if proof == &receipt
    ));
    assert!(marker(&f, &id).is_none());
}

#[test]
fn hs2_2949ej_worker_exit_keeps_reserved_and_unconfirmed_attempts() {
    use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, marker_commit};

    let f = fleet(4, OfflinePolicy::FailClosed);
    let reserved_id = f.tickets[0];
    let unconfirmed_id = f.tickets[1];
    let ordinary_id = f.tickets[2];
    let historyless_id = f.tickets[3];
    for id in &f.tickets {
        claim(&f.a, id, "worker-a").unwrap();
    }

    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let reserved_ref = GitRefCas::ticket_ref(&reserved_id);
    let (observed, mut reserved) = gate.cas.read(&reserved_ref).unwrap().unwrap();
    reserved
        .metadata
        .insert(COMPLETION_RESERVATION_KEY.into(), Ulid::new().to_string());
    let reserved_oid = marker_commit(f.a.root(), &reserved, &[&observed]).unwrap();
    git(
        f.a.root(),
        &[
            "push",
            &format!("--force-with-lease={reserved_ref}:{observed}"),
            "origin",
            &format!("{reserved_oid}:{reserved_ref}"),
        ],
    );
    let missing_ref = GitRefCas::ticket_ref(&unconfirmed_id);
    let (_, last_seen) = gate.cas.read(&missing_ref).unwrap().unwrap();
    assert!(gate.cas.release(&missing_ref, &last_seen.claim_id).unwrap());
    let historyless_ref = GitRefCas::ticket_ref(&historyless_id);
    let (historyless_oid, _) = gate.cas.read(&historyless_ref).unwrap().unwrap();
    let mut historyless = f.a.read_ticket(&historyless_id).unwrap();
    historyless.claim_history.clear();
    f.a.write_ticket(&historyless).unwrap();

    let after_expiry = lease(600);
    assert!(!reserved.is_live(millis(&after_expiry)));
    let released = ops::release_worker_automatically(&f.a, after_expiry, "worker-a").unwrap();
    assert_eq!(
        released.iter().map(|ticket| ticket.id).collect::<Vec<_>>(),
        [ordinary_id]
    );
    assert_eq!(
        gate.cas.read(&reserved_ref).unwrap().unwrap().0,
        reserved_oid
    );
    assert!(marker(&f, &ordinary_id).is_none());
    assert!(marker(&f, &unconfirmed_id).is_none());
    assert_eq!(
        gate.cas.read(&historyless_ref).unwrap().unwrap().0,
        historyless_oid
    );
    for id in [reserved_id, unconfirmed_id, historyless_id] {
        assert_eq!(
            f.a.read_ticket(&id).unwrap().claimed_by.as_deref(),
            Some("worker-a")
        );
    }

    ops::release(&f.a, &reserved_id, now(), "worker-a", false).unwrap();
    assert!(marker(&f, &reserved_id).is_none());
}

#[test]
fn hs2_xkamkg_preserves_an_expired_reservation_and_unverified_missing_claim() {
    use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, marker_commit};

    let f = fleet(1, OfflinePolicy::FailClosed);
    let id = f.tickets[0];
    let ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    git(f.a.root(), &["push", "origin", "main"]);
    git(f.b.root(), &["pull", "--ff-only"]);
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let claim_ref = GitRefCas::ticket_ref(&id);
    let (observed, mut reserved) = gate.cas.read(&claim_ref).unwrap().unwrap();
    reserved
        .metadata
        .insert(COMPLETION_RESERVATION_KEY.into(), Ulid::new().to_string());
    let reserved_oid = marker_commit(f.a.root(), &reserved, &[&observed]).unwrap();
    git(
        f.a.root(),
        &[
            "push",
            &format!("--force-with-lease={claim_ref}:{observed}"),
            "origin",
            &format!("{reserved_oid}:{claim_ref}"),
        ],
    );
    let after_expiry = lease(600);
    assert!(!reserved.is_live(millis(&after_expiry)));
    assert!(matches!(
        ops::release_automatic(&f.b, &id, after_expiry, "worker-a", attempt).unwrap(),
        ops::AutomaticRelease::Reserved
    ));
    assert_eq!(gate.cas.read(&claim_ref).unwrap().unwrap().0, reserved_oid);
    ops::release(&f.a, &id, now(), "worker-a", false).unwrap();
    assert!(marker(&f, &id).is_none());
    assert!(matches!(
        ops::release_automatic(&f.b, &id, now(), "worker-a", attempt).unwrap(),
        ops::AutomaticRelease::Unverified
    ));
    assert!(matches!(
        ops::renew(&f.b, &id, now(), lease(60), "worker-a"),
        Err(OpError::ClaimUnavailable { .. })
    ));
    assert!(marker(&f, &id).is_none());
    go_offline(&f.b);
    assert!(matches!(
        ops::release_automatic(&f.b, &id, now(), "worker-a", attempt).unwrap(),
        ops::AutomaticRelease::Unverified
    ));
    assert_eq!(
        f.b.read_ticket(&id).unwrap().claimed_by.as_deref(),
        Some("worker-a")
    );
}

#[cfg(unix)]
#[test]
fn hs2_xkamkg_a_reservation_that_arrives_during_cleanup_fences_both_refs() {
    use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, marker_commit};
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let f = fleet(1, OfflinePolicy::FailClosed);
    let id = f.tickets[0];
    let ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    let claim_ref = GitRefCas::ticket_ref(&id);
    let receiver = ticket_gate(&f.b).unwrap().unwrap();
    let (observed, mut reserved) = receiver.cas.read(&claim_ref).unwrap().unwrap();
    reserved
        .metadata
        .insert(COMPLETION_RESERVATION_KEY.into(), Ulid::new().to_string());
    let reserved_oid = marker_commit(f.b.root(), &reserved, &[&observed]).unwrap();

    let hook = f.bare.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        r#"#!/bin/sh
while read -r old new ref; do
    case "$ref" in
        refs/hotsheet/ticket-claim-attempts/*) hold=yes ;;
    esac
done
[ "$hold" = yes ] || exit 0
touch receiving-release
tries=0
while [ ! -f continue-release ]; do
    [ "$tries" -lt 1000 ] || exit 1
    tries=$((tries + 1))
    sleep 0.02
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o700)).unwrap();
    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    std::thread::scope(|scope| {
        let cleanup = scope.spawn(|| ops::release_automatic(&f.a, &id, now(), "worker-a", attempt));
        let entered = f.bare.join("receiving-release");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !entered.exists() {
            assert!(
                Instant::now() < deadline,
                "automatic cleanup never reached the receiver"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        git(
            f.b.root(),
            &[
                "push",
                &format!("--force-with-lease={claim_ref}:{observed}"),
                "origin",
                &format!("{reserved_oid}:{claim_ref}"),
            ],
        );
        let reserved_refs = refs();
        std::fs::write(f.bare.join("continue-release"), "").unwrap();
        assert!(matches!(
            cleanup.join().unwrap().unwrap(),
            ops::AutomaticRelease::Reserved
        ));
        assert_eq!(refs(), reserved_refs);
    });
    assert_eq!(f.a.read_ticket(&id).unwrap(), ticket);
}

fn reserve_synthetic_completion(f: &Fleet) -> (crate::managed_completion::CompletionRequest, Ulid) {
    use crate::managed_completion::{CompletionRequest, CompletionStore};

    let id = f.tickets[0];
    let mut ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    let base = git(f.a.root(), &["rev-parse", "HEAD"]).trim().to_owned();
    git(f.a.root(), &["push", "origin", "main"]);
    git(f.b.root(), &["pull", "--ff-only"]);
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let claim_ref = GitRefCas::ticket_ref(&id);
    let (claim, _) = gate.cas.read(&claim_ref).unwrap().unwrap();
    let owner = Ulid::new();
    let store = CompletionStore::new(&gate.cas, "refs/heads/main").unwrap();
    let pending = store.prepare_owner(owner, None).unwrap();
    store.activate_owner(owner, &pending).unwrap();

    ticket.status = hotsheet_model::Status::Completed;
    ticket.completed_at = Some(now());
    ticket.started_phase = None;
    ticket.claimed_by = None;
    ticket.claim_lease_expires_at = None;
    ticket.claim_eta_at = None;
    ticket.claim_host = None;
    ticket.worker_label = None;
    let completed_path = f.a.write_ticket(&ticket).unwrap();
    git(f.a.root(), &["add", "--", completed_path.to_str().unwrap()]);
    git(
        f.a.root(),
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "Complete synthetic ticket",
        ],
    );
    let request = CompletionRequest {
        operation: Ulid::new(),
        ticket: id,
        owner,
        branch_base: base,
        completed_ticket: git(f.a.root(), &["rev-parse", "HEAD"]).trim().to_owned(),
        claim,
        publication: "1234567890123456789012345678901234567890".into(),
    };
    store.reserve(&request, || millis(&now())).unwrap();
    (request, attempt)
}

#[test]
fn hs2_xkamkg_a_canonical_completion_is_recoverable_without_a_release_receipt() {
    use crate::managed_completion::CompletionStore;

    let f = fleet(1, OfflinePolicy::FailClosed);
    let (request, attempt) = reserve_synthetic_completion(&f);
    let id = request.ticket;
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let store = CompletionStore::new(&gate.cas, "refs/heads/main").unwrap();
    let receipt = store.finalize(request.owner, request.operation).unwrap();
    assert!(matches!(
        ops::release_automatic(&f.b, &id, now(), "worker-a", attempt).unwrap(),
        ops::AutomaticRelease::Unverified
    ));
    assert!(matches!(
        ops::renew(&f.b, &id, now(), lease(60), "worker-a"),
        Err(OpError::ClaimUnavailable { .. })
    ));
    let peer = ticket_gate(&f.b).unwrap().unwrap();
    assert_eq!(
        CompletionStore::new(&peer.cas, "refs/heads/main")
            .unwrap()
            .receipt(request.operation)
            .unwrap(),
        Some(receipt)
    );
    assert!(marker(&f, &id).is_none());
}

#[test]
fn hs2_2949ej_automatic_exit_preserves_the_admitted_operation_until_completion() {
    use crate::gitref_cas::timestamp;
    use crate::managed_completion::CompletionStore;

    let f = fleet(1, OfflinePolicy::FailClosed);
    let (request, attempt) = reserve_synthetic_completion(&f);
    let id = request.ticket;
    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let before = refs();
    let local = f.b.read_ticket(&id).unwrap();
    assert_eq!(attempt_id(&local, "worker-a"), Some(attempt));
    let claim = marker(&f, &id).unwrap();
    let expired = claim.expires_at_ms + 1;
    assert!(!claim.is_live(expired));

    assert!(
        ops::release_worker_automatically(&f.b, timestamp(expired), "worker-a")
            .unwrap()
            .is_empty()
    );
    assert_eq!(f.b.read_ticket(&id).unwrap(), local);
    assert_eq!(refs(), before);

    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let store = CompletionStore::new(&gate.cas, "refs/heads/main").unwrap();
    let receipt = store.finalize(request.owner, request.operation).unwrap();
    assert_eq!(receipt.request, request);
    assert!(marker(&f, &id).is_none());

    let settled = refs();
    let peer = ticket_gate(&f.b).unwrap().unwrap();
    let recovered = CompletionStore::new(&peer.cas, "refs/heads/main").unwrap();
    assert_eq!(recovered.receipt(request.operation).unwrap(), Some(receipt));
    assert_eq!(refs(), settled);
}

#[test]
fn hs2_2949ej_deliberate_same_attempt_release_fences_the_pending_finalizer() {
    use crate::managed_completion::{CompletionError, CompletionStore};

    let f = fleet(1, OfflinePolicy::FailClosed);
    let (request, attempt) = reserve_synthetic_completion(&f);
    let id = request.ticket;
    assert_eq!(
        attempt_id(&f.b.read_ticket(&id).unwrap(), "worker-a"),
        Some(attempt)
    );
    let released = ops::release(&f.b, &id, now(), "worker-a", false).unwrap();
    assert!(released.claimed_by.is_none());
    assert!(marker(&f, &id).is_none());
    assert_eq!(
        git(&f.bare, &["rev-parse", "refs/heads/main"]).trim(),
        request.branch_base
    );
    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let before = refs();

    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let store = CompletionStore::new(&gate.cas, "refs/heads/main").unwrap();
    assert!(matches!(
        store.finalize(request.owner, request.operation),
        Err(CompletionError::ClaimChanged)
    ));
    assert!(store.receipt(request.operation).unwrap().is_none());
    assert_eq!(refs(), before);
}

#[test]
fn hs2_xkamkg_old_advisory_record_cannot_readmit_a_legacy_claim() {
    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    let ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    let store = f.a.metadata().unwrap().instance_id.unwrap();
    // Model a claim admitted by an earlier client with no attempt ref.
    git(
        &f.bare,
        &[
            "update-ref",
            "-d",
            &format!("refs/hotsheet/ticket-claim-attempts/{store}/{id}/{attempt}"),
        ],
    );
    let old_record = BTreeMap::from([(
        id,
        serde_json::json!({ "claim_id": attempt, "worker": "worker-a" }),
    )]);
    let path = git_path(&f.a, PROVISIONAL_FILE).unwrap();
    std::fs::write(&path, serde_json::to_vec(&old_record).unwrap()).unwrap();
    assert!(!provisional_claims(&f.a)[&id].allows_rebind(&attempt, "worker-a"));
    let peer = ticket_gate(&f.b).unwrap().unwrap();
    assert!(
        peer.cas
            .release(&GitRefCas::ticket_ref(&id), &attempt.to_string())
            .unwrap()
    );

    assert!(matches!(
        ops::renew(&f.a, &id, now(), lease(45), "worker-a"),
        Err(OpError::ClaimUnavailable { .. })
    ));
    go_offline(&f.a);
    ops::renew(&f.a, &id, now(), lease(50), "worker-a").unwrap();
    assert!(!provisional_claims(&f.a)[&id].allows_rebind(&attempt, "worker-a"));
    go_online(&f, &f.a);
    assert!(matches!(
        ops::renew(&f.a, &id, now(), lease(60), "worker-a"),
        Err(OpError::ClaimUnavailable { .. })
    ));
    assert!(marker(&f, &id).is_none());
    assert_eq!(
        attempt_id(&f.a.read_ticket(&id).unwrap(), "worker-a"),
        Some(attempt)
    );

    ops::release(&f.a, &id, now(), "worker-a", false).unwrap();
    let replacement = claim(&f.a, &id, "worker-a").unwrap();
    let replacement_attempt = attempt_id(&replacement, "worker-a").unwrap();
    assert_ne!(replacement_attempt, attempt);
    assert_eq!(
        marker(&f, &id).unwrap().claim_id,
        replacement_attempt.to_string()
    );
}

fn assert_ordinary_claim_without_paired_cleanup(f: &Fleet) {
    let id = f.tickets[0];
    let ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    assert_eq!(marker(f, &id).unwrap().claim_id, attempt.to_string());
    let renewed = ops::renew(&f.a, &id, now(), lease(60), "worker-a").unwrap();
    assert_eq!(attempt_id(&renewed, "worker-a"), Some(attempt));
    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let before = refs();
    assert!(!before.contains("refs/hotsheet/ticket-claim-attempts/"));
    assert!(matches!(
        ops::release_automatic(&f.a, &id, now(), "worker-a", attempt).unwrap(),
        ops::AutomaticRelease::Unverified
    ));
    assert_eq!(refs(), before);
    assert_eq!(f.a.read_ticket(&id).unwrap(), renewed);
    ops::release(&f.a, &id, now(), "worker-a", false).unwrap();
    assert!(marker(f, &id).is_none());
}

#[test]
fn hs2_xkamkg_split_fetch_and_push_keep_ordinary_claims() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    let push = url::Url::from_file_path(canonical(&f.bare)).unwrap();
    git(
        f.a.root(),
        &["config", "remote.origin.pushurl", push.as_str()],
    );
    assert_ne!(
        git(f.a.root(), &["remote", "get-url", "origin"]),
        git(f.a.root(), &["remote", "get-url", "--push", "origin"]),
    );
    assert_ordinary_claim_without_paired_cleanup(&f);
}

#[test]
fn hs2_xkamkg_receiver_without_atomic_push_keeps_ordinary_claims() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    git(&f.bare, &["config", "receive.advertiseAtomic", "false"]);
    assert_ordinary_claim_without_paired_cleanup(&f);
}

#[cfg(unix)]
#[test]
fn hs2_xkamkg_rejected_atomic_claim_cannot_downgrade_to_ordinary_push() {
    use std::os::unix::fs::PermissionsExt;

    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    let hook = f.bare.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        r#"#!/bin/sh
while read -r old new ref; do
    case "$ref" in
        refs/hotsheet/ticket-claim-attempts/*)
            printf '%s\n' 'fatal: the receiving end does not support --atomic push' \
                'fatal: the remote end hung up unexpectedly' >&2
            exit 1
            ;;
    esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o700)).unwrap();
    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let before = refs();
    let ticket = f.a.read_ticket(&id).unwrap();
    assert!(matches!(
        claim(&f.a, &id, "worker-a"),
        Err(OpError::Store(StoreError::ClaimBackendUnreachable(_)))
    ));
    assert_eq!(refs(), before);
    assert_eq!(f.a.read_ticket(&id).unwrap(), ticket);
    assert!(provisional_claims(&f.a).is_empty());
}

#[cfg(unix)]
#[test]
fn hs2_xkamkg_lost_reobservation_cannot_create_a_provisional_claim() {
    use std::os::unix::fs::PermissionsExt;

    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    let ticket = f.a.read_ticket(&id).unwrap();
    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let before = refs();
    let upload_pack = f._dir.path().join("upload-pack");
    std::fs::write(
        &upload_pack,
        r#"#!/bin/sh
[ ! -f "$1/hide-reobservation" ] || exit 1
exec git upload-pack "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&upload_pack, std::fs::Permissions::from_mode(0o700)).unwrap();
    git(
        f.a.root(),
        &[
            "config",
            "remote.origin.uploadpack",
            upload_pack.to_str().unwrap(),
        ],
    );
    let hook = f.bare.join("hooks/pre-receive");
    std::fs::write(
        &hook,
        r#"#!/bin/sh
while read -r old new ref; do
    case "$ref" in
        refs/hotsheet/ticket-claim-attempts/*) touch hide-reobservation; exit 1 ;;
    esac
done
"#,
    )
    .unwrap();
    std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(matches!(
        claim(&f.a, &id, "worker-a"),
        Err(OpError::Store(StoreError::ClaimBackendUnreachable(_)))
    ));
    assert!(f.bare.join("hide-reobservation").is_file());
    assert_eq!(refs(), before);
    assert_eq!(f.a.read_ticket(&id).unwrap(), ticket);
    assert!(provisional_claims(&f.a).is_empty());
}

#[test]
fn hs2_xkamkg_local_projection_leaves_republished_claim_and_replacement_advisory() {
    use crate::claim_release::{self, ClaimAttempt, RemoteRelease};
    use crate::gitref_cas::{COMPLETION_RESERVATION_KEY, marker_commit};

    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    let ticket = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&ticket, "worker-a").unwrap();
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let peer = ticket_gate(&f.b).unwrap().unwrap();
    let identity = ClaimAttempt::new(&f.a, id, attempt).unwrap().unwrap();
    let claim_ref = GitRefCas::ticket_ref(&id);
    let (old, mut intervening) = peer.cas.read(&claim_ref).unwrap().unwrap();
    let RemoteRelease::Confirmed(receipt) =
        claim_release::release(&gate.cas, identity, &now(), |worker| worker == "worker-a").unwrap()
    else {
        panic!("remote release was not confirmed");
    };

    // An older writer can still reach this raw ref. Model an intervening
    // write after receipt verification and before local projection.
    intervening
        .metadata
        .insert(COMPLETION_RESERVATION_KEY.into(), Ulid::new().to_string());
    let reserved = marker_commit(f.b.root(), &intervening, &[&old]).unwrap();
    git(
        f.b.root(),
        &["push", "origin", &format!("{reserved}:{claim_ref}")],
    );
    let replacement = Ulid::new();
    record_provisional(&f.a, id, &replacement, "worker-a", true).unwrap();

    let refs = || {
        git(
            &f.bare,
            &["for-each-ref", "--format=%(refname) %(objectname)"],
        )
    };
    let before = refs();
    let projected =
        f.a.with_ticket_transaction(|| {
            ops::project_automatic_release(&f.a, &id, "worker-a", attempt, &receipt)
        })
        .unwrap()
        .unwrap();
    assert!(projected.claimed_by.is_none());
    assert_eq!(projected.claim_history.last().unwrap().id, receipt.event);
    assert_eq!(f.a.read_ticket(&id).unwrap(), projected);
    assert_eq!(refs(), before);
    assert!(provisional_claims(&f.a)[&id].allows_rebind(&replacement, "worker-a"));
}

// ---- HS2-JKMV7Q: contention on a store without a bound claim backend ----

const OTHER_HOST: &str = "SYNTHETICOTHERHOST";

/// Another machine's claim of `base` by `worker`, written after this host's.
fn other_machine_claim(base: &Ticket, worker: &str) -> Ticket {
    let mut theirs = base.clone();
    let at = now().plus_minutes(1);
    theirs.claimed_by = Some(worker.into());
    theirs.claim_lease_expires_at = Some(at.plus_minutes(30));
    theirs.claim_host = Some(OTHER_HOST.into());
    theirs.claim_count += 1;
    theirs.claim_history.push(ClaimEvent {
        id: Ulid::new(),
        kind: ClaimEventKind::Claim,
        worker: worker.into(),
        at: at.clone(),
        lease_expires_at: theirs.claim_lease_expires_at.clone(),
        eta_at: None,
        worker_label: None,
        host: Some(OTHER_HOST.into()),
        reason: None,
        holder: None,
    });
    theirs.updated_at = at;
    theirs
}

/// HS2-JKMV7Q: on a store without a bound claim backend, a pull that merges another
/// machine's newer claim over this host's is recorded, surfaced and reported once. The
/// merge is the semantic driver's own (`merge_tickets`), applied as a pull would.
#[test]
fn hs2_jkmv7q_a_merged_claim_lost_on_an_unbound_store_is_recorded_once() {
    let f = fleet(1, OfflinePolicy::FailClosed);
    std::fs::remove_file(
        f.a.root()
            .join(crate::claim_backends::PROJECT_REGISTRY_FILE),
    )
    .unwrap();
    assert!(ticket_gate(&f.a).unwrap().is_none());
    let id = f.tickets[0];
    let base = f.a.read_ticket(&id).unwrap();
    // Uncontested: this host's own claim is never reported.
    let ours = claim(&f.a, &id, "worker-a").unwrap();
    assert!(reconcile(&f.a, &now()).unwrap().conflicts.is_empty());

    let theirs = other_machine_claim(&base, "worker-b");
    let merged = crate::merge::merge_tickets(&base, &ours, &theirs).ticket;
    assert_eq!(merged.claimed_by.as_deref(), Some("worker-b"));
    f.a.write_ticket_committing(&merged).unwrap();

    let conflicts = reconcile(&f.a, &now()).unwrap().conflicts;
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(
        (
            conflicts[0].slug.as_str(),
            conflicts[0].worker.as_str(),
            conflicts[0].holder.as_str()
        ),
        (base.slug.as_str(), "worker-a", "worker-b")
    );
    assert_eq!(pending_conflicts(&f.a), conflicts);
    let ticket = f.a.read_ticket(&id).unwrap();
    assert_eq!(ticket.claimed_by.as_deref(), Some("worker-b"));
    assert_eq!(ticket.claim_host.as_deref(), Some(OTHER_HOST));
    let last = ticket.claim_history.last().unwrap();
    assert_eq!(
        (last.kind, last.worker.as_str()),
        (ClaimEventKind::Release, "worker-a"),
        "the lost attempt is closed in the history"
    );
    assert!(matches!(
        standing(&f.a, id),
        Some(ClaimStanding::Lost { worker, holder, .. })
            if worker == "worker-a" && holder == "worker-b"
    ));
    assert!(matches!(
        ops::renew(&f.a, &id, now(), lease(60), "worker-a"),
        Err(OpError::WrongWorker { holder, .. }) if holder == "worker-b"
    ));

    // A later pass records nothing more, before or after the session was told.
    assert!(reconcile(&f.a, &now()).unwrap().conflicts.is_empty());
    assert_eq!(pending_conflicts(&f.a).len(), 1);
    acknowledge_conflicts(&f.a, &[id]);
    assert!(reconcile(&f.a, &now()).unwrap().conflicts.is_empty());
    assert!(pending_conflicts(&f.a).is_empty());
    assert_eq!(standing(&f.a, id), None);
}

#[test]
fn hs2_jkmv7q_only_a_live_unreleased_local_claim_overridden_elsewhere_is_lost() {
    let host = "SYNTHETICLOCALHOST";
    let at = now();
    let event = |kind, worker: &str, host: &str, lease: Option<Timestamp>| ClaimEvent {
        id: Ulid::new(),
        kind,
        worker: worker.into(),
        at: at.clone(),
        lease_expires_at: lease,
        eta_at: None,
        worker_label: None,
        host: Some(host.into()),
        reason: None,
        holder: None,
    };
    let ticket = |holder: Option<&str>, holder_host: &str, history: Vec<ClaimEvent>| {
        let mut t = Ticket::new(
            Ulid::new(),
            "CL-1",
            "synthetic",
            "task",
            at.clone(),
            at.clone(),
        );
        t.claimed_by = holder.map(str::to_owned);
        t.claim_host = Some(holder_host.into());
        t.claim_history = history;
        t
    };
    let live = Some(lease(30));
    let ours = event(ClaimEventKind::Claim, "worker-a", host, live.clone());
    let theirs = event(ClaimEventKind::Claim, "worker-b", OTHER_HOST, live.clone());

    // Lost: another machine's worker holds it.
    let mut lost = ticket(
        Some("worker-b"),
        OTHER_HOST,
        vec![ours.clone(), theirs.clone()],
    );
    assert_eq!(
        lost_local_claim(&lost, host, &at),
        Some(("worker-a".into(), "worker-b".into()))
    );
    lost.worker_label = Some("Synthetic B".into());
    assert_eq!(
        lost_local_claim(&lost, host, &at).map(|(_, holder)| holder),
        Some("Synthetic B".into()),
        "the readable label names the holder"
    );
    // Lost: the same worker id now claims from another host.
    let same_worker = ticket(Some("worker-a"), OTHER_HOST, vec![ours.clone()]);
    assert!(lost_local_claim(&same_worker, host, &at).is_some());
    // Still ours.
    let held = ticket(Some("worker-a"), host, vec![ours.clone()]);
    assert_eq!(lost_local_claim(&held, host, &at), None);
    // Released by its worker (anywhere), or no holder at all.
    let released = event(ClaimEventKind::Release, "worker-a", OTHER_HOST, None);
    let after_release = ticket(
        Some("worker-b"),
        OTHER_HOST,
        vec![ours.clone(), released, theirs.clone()],
    );
    assert_eq!(lost_local_claim(&after_release, host, &at), None);
    let unheld = ticket(None, host, vec![ours.clone()]);
    assert_eq!(lost_local_claim(&unheld, host, &at), None);
    // An expired lease is not a live loss; this host's later renewal keeps it live.
    let expired = event(
        ClaimEventKind::Claim,
        "worker-a",
        host,
        Some(now().plus_minutes(-5)),
    );
    let stale = ticket(
        Some("worker-b"),
        OTHER_HOST,
        vec![expired.clone(), theirs.clone()],
    );
    assert_eq!(lost_local_claim(&stale, host, &at), None);
    let renewed = event(ClaimEventKind::Renew, "worker-a", host, live.clone());
    let kept_live = ticket(
        Some("worker-b"),
        OTHER_HOST,
        vec![expired, renewed, theirs.clone()],
    );
    assert!(lost_local_claim(&kept_live, host, &at).is_some());
    // A newer claim from this host (a local reassignment) is the one that counts.
    let local_b = event(ClaimEventKind::Claim, "worker-b", host, live);
    let reassigned = ticket(Some("worker-b"), host, vec![ours, local_b]);
    assert_eq!(lost_local_claim(&reassigned, host, &at), None);
    // Claims this host never wrote are never its losses.
    let foreign = ticket(Some("worker-a"), OTHER_HOST, vec![theirs]);
    assert_eq!(lost_local_claim(&foreign, host, &at), None);
}

/// HS2-H80D6P: break a ticket file so it no longer parses, keeping its frontmatter.
/// Returns the original text.
fn corrupt_body(store: &FsStore, id: &Ulid) -> String {
    let path = store.ticket_path(id);
    let text = std::fs::read_to_string(&path).unwrap();
    let broken = text.replace("<!-- hotsheet:body:end -->", "");
    assert_ne!(broken, text);
    std::fs::write(&path, &broken).unwrap();
    assert!(store.read_ticket(id).is_err(), "the file must not parse");
    text
}

fn file_bytes(store: &FsStore, id: &Ulid) -> Vec<u8> {
    std::fs::read(store.ticket_path(id)).unwrap()
}

/// HS2-H80D6P: the bound pre-filter rules a ticket out only from proof, across the
/// holder, host and lease states `reconcile` acts on. Escapes and non-plain values keep it.
#[test]
fn hs2_h80d6p_bound_prefilter_rules_out_only_proven_non_claims() {
    let host = "SYNTHETICLOCALHOST";
    let at = Timestamp::new("2026-08-19T01:00:00Z");
    let live = "2026-08-19T01:30:00Z";
    let expired = "2026-08-19T00:30:00Z";
    let fm = |claimed: Option<&str>, claim_host: Option<&str>, lease: Option<&str>| {
        let mut text = String::from("id: 01ARZ3NDEKTSV4RRFFQ69G5FC9\nstatus: started\n");
        for (key, value) in [
            ("claimed_by", claimed),
            ("claim_lease_expires_at", lease),
            ("claim_host", claim_host),
        ] {
            if let Some(value) = value {
                text.push_str(&format!("{key}: {value}\n"));
            }
        }
        text
    };
    let may = |text: &str, host: Option<&str>| bound_claim_may_be_live(text, host, &at);
    // A live claim of this host is kept.
    assert!(may(&fm(Some("w"), Some(host), Some(live)), Some(host)));
    // No holder, another host, no host recorded, no lease, an expired lease.
    assert!(!may(&fm(None, Some(host), Some(live)), Some(host)));
    assert!(!may(
        &fm(Some("w"), Some(OTHER_HOST), Some(live)),
        Some(host)
    ));
    assert!(!may(&fm(Some("w"), None, Some(live)), Some(host)));
    assert!(!may(&fm(Some("w"), Some(host), None), Some(host)));
    assert!(!may(&fm(Some("w"), Some(host), Some(expired)), Some(host)));
    assert!(!may(
        &fm(Some("w"), Some(host), Some(at.as_str())),
        Some(host)
    ));
    // An unknown local host matches only a claim without a recorded host.
    assert!(may(&fm(Some("w"), None, Some(live)), None));
    assert!(!may(&fm(Some("w"), Some(host), Some(live)), None));
    // Values the line scan cannot read exactly are kept for the parser.
    let quoted_host = format!("'{host}'");
    assert!(may(
        &fm(Some("w"), Some(&quoted_host), Some(live)),
        Some(host)
    ));
    assert!(may(&fm(Some("w"), Some("null"), Some(live)), None));
    assert!(may(&fm(Some("w"), Some("~"), Some(live)), None));
    let quoted_lease = format!("'{expired}'");
    assert!(may(
        &fm(Some("w"), Some(host), Some(&quoted_lease)),
        Some(host)
    ));
    assert!(may(&fm(Some("'w x'"), Some(host), Some(live)), Some(host)));
    let repeated = format!(
        "{}claim_host: {OTHER_HOST}\n",
        fm(Some("w"), Some(host), Some(live))
    );
    assert!(may(&repeated, Some(host)));
    let commented = fm(Some("w"), Some(&format!("{OTHER_HOST} # note")), Some(live));
    assert!(may(&commented, Some(host)));
    // Any escape sequence could spell a key or value, so it is parsed.
    assert!(may("claimed\\x5fby: w\n", Some(host)));
    // A history entry's indented `host:` or `lease_expires_at:` is not the claim's.
    let history = format!(
        "claimed_by: w\nclaim_host: {OTHER_HOST}\nclaim_lease_expires_at: {live}\n\
         claim_history:\n- kind: claim\n  host: {host}\n  lease_expires_at: {live}\n"
    );
    assert!(!may(&history, Some(host)));
}

/// HS2-H80D6P: the unbound pre-filter keeps every ticket with a holder whose frontmatter
/// mentions this host anywhere (its Claim events live in `claim_history`).
#[test]
fn hs2_h80d6p_unbound_prefilter_needs_a_holder_and_this_host() {
    let host = "SYNTHETICLOCALHOST";
    let history = format!("claim_history:\n- kind: claim\n  worker: a\n  host: {host}\n");
    assert!(unbound_claim_may_be_lost(
        &format!("claimed_by: b\nclaim_host: {OTHER_HOST}\n{history}"),
        host
    ));
    assert!(!unbound_claim_may_be_lost(&history, host), "no holder");
    assert!(!unbound_claim_may_be_lost(
        &format!("claimed_by: b\nclaim_host: {OTHER_HOST}\n"),
        host
    ));
    assert!(unbound_claim_may_be_lost("claimed_by: \"\\u0041\"\n", host));
}

/// HS2-H80D6P: the frontmatter handed to the pre-filter is exactly what the parser reads,
/// and a block that cannot be isolated is never judged.
#[test]
fn hs2_h80d6p_frontmatter_block_matches_the_parser_split() {
    use crate::store::frontmatter_block;
    assert_eq!(frontmatter_block("---\na: 1\n---\nbody"), Some("a: 1"));
    assert_eq!(frontmatter_block("\u{feff}---\na: 1\n---\n"), Some("a: 1"));
    assert_eq!(frontmatter_block("---\na: 1\n---"), Some("a: 1"));
    assert_eq!(frontmatter_block("---\na: 1\n"), None, "unterminated");
    assert_eq!(frontmatter_block("a: 1\n---\n"), None, "no opening fence");
    assert_eq!(frontmatter_block("---\r\na: 1\r\n---\r\n"), None);
}

/// HS2-H80D6P: a frontmatter longer than the bounded head (a long claim history) is read
/// whole before the pre-filter judges it, so a Claim event past the head is never missed.
#[test]
fn hs2_h80d6p_prefiltered_listing_reads_a_frontmatter_past_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("CL")).unwrap();
    let local = "SYNTHETICLOCALHOST";
    let event = |host: &str| ClaimEvent {
        id: Ulid::new(),
        kind: ClaimEventKind::Renew,
        worker: "worker-a".into(),
        at: now(),
        lease_expires_at: Some(lease(30)),
        eta_at: None,
        worker_label: None,
        host: Some(host.into()),
        reason: None,
        holder: None,
    };
    let mut ticket = Ticket::new(Ulid::new(), "CL-1", "synthetic", "task", now(), now());
    ticket.claimed_by = Some("worker-b".into());
    ticket.claim_history = (0..80).map(|_| event(OTHER_HOST)).collect();
    ticket.claim_history.push(event(local));
    let path = store.write_ticket(&ticket).unwrap();
    let text = std::fs::read_to_string(path).unwrap();
    let fm = crate::store::frontmatter_block(&text).unwrap();
    assert!(
        fm.rfind(local).unwrap() > 4096,
        "the host must sit past the head"
    );

    let found = store
        .list_tickets_prefiltered(|fm| unbound_claim_may_be_lost(fm, local))
        .unwrap();
    assert_eq!(
        found.tickets.iter().map(|t| t.id).collect::<Vec<_>>(),
        vec![ticket.id]
    );
    let none = store
        .list_tickets_prefiltered(|fm| unbound_claim_may_be_lost(fm, "ABSENTHOST"))
        .unwrap();
    assert!(none.tickets.is_empty() && none.corrupt.is_empty());
}

/// HS2-H80D6P: a bound reconcile parses only possible live claims of this host. A lost
/// claim is still repaired and reported when another possible claim is corrupt: that file
/// is skipped and reported; released, expired and unclaimed tickets are never parsed or
/// rewritten; an uncontested claim is left as it is; and a repaired file is reconciled on
/// the next pass.
#[test]
fn hs2_h80d6p_bound_reconcile_skips_a_corrupt_claim_and_reads_only_live_ones() {
    let f = fleet(6, OfflinePolicy::Provisional);
    let [lost, released, expired, broken, held, idle] = f.tickets.as_slice() else {
        panic!("expected six synthetic tickets");
    };
    // Online: an exclusive claim, a released claim, and a claim whose lease lapsed.
    claim(&f.a, held, "worker-a").unwrap();
    claim(&f.a, released, "worker-a").unwrap();
    ops::release(&f.a, released, now(), "worker-a", false).unwrap();
    claim(&f.a, expired, "worker-a").unwrap();
    let mut lapsed = f.a.read_ticket(expired).unwrap();
    lapsed.claim_lease_expires_at = Some(now().plus_minutes(-5));
    f.a.write_ticket_committing(&lapsed).unwrap();
    // Offline: two provisional claims; the other machine wins one of them.
    go_offline(&f.a);
    claim(&f.a, lost, "worker-a").unwrap();
    claim(&f.a, broken, "worker-a").unwrap();
    claim(&f.b, lost, "worker-b").unwrap();
    go_online(&f, &f.a);

    let broken_text = corrupt_body(&f.a, broken);
    let released_text = corrupt_body(&f.a, released);
    corrupt_body(&f.a, expired);
    corrupt_body(&f.a, idle);
    let untouched = [released, expired, idle, held];
    let before: Vec<_> = untouched.iter().map(|id| file_bytes(&f.a, id)).collect();

    let pass = reconcile(&f.a, &now()).unwrap();
    assert_eq!(pass.conflicts.len(), 1, "{:?}", pass.conflicts);
    assert_eq!(pass.conflicts[0].ticket, *lost);
    assert_eq!(
        f.a.read_ticket(lost).unwrap().claimed_by.as_deref(),
        Some("worker-b")
    );
    let skipped: std::collections::BTreeSet<_> = pass.skipped.iter().map(|c| c.id).collect();
    assert_eq!(
        skipped,
        [Some(*broken), Some(*released)].into_iter().collect(),
        "HS2-92BV6R: missing holders with local history are candidates until parsed"
    );
    let after: Vec<_> = untouched.iter().map(|id| file_bytes(&f.a, id)).collect();
    assert_eq!(
        before, after,
        "tickets without a contested claim are untouched"
    );
    assert!(provisional_claims(&f.a).contains_key(broken));

    // Once repaired, the next pass confirms the skipped provisional claim.
    std::fs::write(f.a.ticket_path(broken), &broken_text).unwrap();
    std::fs::write(f.a.ticket_path(released), &released_text).unwrap();
    let pass = reconcile(&f.a, &now()).unwrap();
    assert!(
        pass.conflicts.is_empty() && pass.skipped.is_empty(),
        "{pass:?}"
    );
    assert!(!provisional_claims(&f.a).contains_key(broken));
    assert_eq!(marker(&f, broken).unwrap().worker, "worker-a");
}

/// HS2-H80D6P: an unbound reconcile reports a corrupt possible claim instead of giving up,
/// still records the claim another machine won. HS2-92BV6R also examines a missing
/// holder's local history; a corrupt candidate cannot prove that its attempt was released.
#[test]
fn hs2_h80d6p_unbound_reconcile_skips_a_corrupt_claim_and_reports_it() {
    let f = fleet(3, OfflinePolicy::FailClosed);
    std::fs::remove_file(
        f.a.root()
            .join(crate::claim_backends::PROJECT_REGISTRY_FILE),
    )
    .unwrap();
    assert!(ticket_gate(&f.a).unwrap().is_none());
    let [lost, broken, released] = f.tickets.as_slice() else {
        panic!("expected three synthetic tickets");
    };
    let base = f.a.read_ticket(lost).unwrap();
    let ours = claim(&f.a, lost, "worker-a").unwrap();
    let theirs = other_machine_claim(&base, "worker-b");
    let merged = crate::merge::merge_tickets(&base, &ours, &theirs).ticket;
    f.a.write_ticket_committing(&merged).unwrap();
    claim(&f.a, broken, "worker-a").unwrap();
    claim(&f.a, released, "worker-a").unwrap();
    ops::release(&f.a, released, now(), "worker-a", false).unwrap();
    corrupt_body(&f.a, broken);
    corrupt_body(&f.a, released);
    let released_bytes = file_bytes(&f.a, released);

    let pass = reconcile(&f.a, &now()).unwrap();
    assert_eq!(
        pass.conflicts
            .iter()
            .map(|c| (c.ticket, c.holder.as_str()))
            .collect::<Vec<_>>(),
        vec![(*lost, "worker-b")]
    );
    let skipped: std::collections::BTreeSet<_> = pass.skipped.iter().map(|c| c.id).collect();
    assert_eq!(
        skipped,
        [Some(*broken), Some(*released)].into_iter().collect()
    );
    assert_eq!(file_bytes(&f.a, released), released_bytes);
    // A later pass reports the same corrupt candidates again and no new conflict.
    let again = reconcile(&f.a, &now()).unwrap();
    assert!(again.conflicts.is_empty());
    assert_eq!(again.skipped.len(), 2);
}

/// HS2-KKPWYQ: on a keyed configuration a losing clone repairs the ticket to name the
/// holder by its `hmac-sha256:` digest, and that newer write merges back to the holder.
/// The holder's own Claim event survives the merge, the holder's next renewal restores its
/// worker id (nothing is recorded as released), a reconcile likewise restores it with no
/// conflict, and the holder's release still deletes its marker. A plain configuration was
/// never affected; the digest of another machine's worker stays foreign.
#[test]
fn hs2_kkpwyq_a_keyed_repair_merged_back_restores_the_holder() {
    for restore_by in ["renew", "reconcile"] {
        let id = unique_id("kkpwyq");
        put_key(&id, 9);
        let f = fleet_with(1, OfflinePolicy::FailClosed, &id, true);
        let ticket = f.tickets[0];
        let base = f.a.read_ticket(&ticket).unwrap();
        let ours = claim(&f.a, &ticket, "worker-a").unwrap();
        let attempt = attempt_id(&ours, "worker-a").unwrap();
        assert!(matches!(
            claim(&f.b, &ticket, "worker-b"),
            Err(OpError::WrongWorker { .. })
        ));
        // The loser's repair names the holder by digest: foreign there, and not resolvable.
        let theirs = f.b.read_ticket(&ticket).unwrap();
        let digest = theirs.claimed_by.clone().unwrap();
        assert!(
            digest.starts_with(crate::claim_codec::HMAC_PREFIX),
            "{digest}"
        );
        assert!(matches!(
            ops::renew(&f.b, &ticket, now(), lease(60), "worker-b"),
            Err(OpError::WrongWorker { .. })
        ));
        // The newer repair merges back over the holder's frontmatter; its own event stays.
        let merged = crate::merge::merge_tickets(&base, &ours, &theirs).ticket;
        assert_eq!(merged.claimed_by.as_deref(), Some(digest.as_str()));
        let event = merged
            .claim_history
            .iter()
            .find(|event| event.id == attempt)
            .unwrap();
        assert_eq!(event.worker, "worker-a", "{restore_by}");
        f.a.write_ticket_committing(&merged).unwrap();

        if restore_by == "renew" {
            let renewed = ops::renew(&f.a, &ticket, now(), lease(60), "worker-a").unwrap();
            assert_eq!(renewed.claimed_by.as_deref(), Some("worker-a"));
        } else {
            assert!(reconcile(&f.a, &now()).unwrap().conflicts.is_empty());
            assert!(take_conflicts(&f.a).is_empty());
            let restored = f.a.read_ticket(&ticket).unwrap();
            assert_eq!(restored.claimed_by.as_deref(), Some("worker-a"));
            ops::renew(&f.a, &ticket, now(), lease(60), "worker-a").unwrap();
        }
        let after = f.a.read_ticket(&ticket).unwrap();
        assert!(
            after
                .claim_history
                .iter()
                .all(|event| !event.worker.starts_with(crate::claim_codec::HMAC_PREFIX)),
            "{restore_by}: {:?}",
            after.claim_history
        );
        assert!(
            !after
                .claim_history
                .iter()
                .any(|event| event.kind == ClaimEventKind::Release),
            "{restore_by}: the digest projection was never a release"
        );
        assert_eq!(marker(&f, &ticket).unwrap().claim_id, attempt.to_string());
        ops::release(&f.a, &ticket, now(), "worker-a", false).unwrap();
        assert!(marker(&f, &ticket).is_none(), "{restore_by}");
        drop_key(&id);
    }
}

/// HS2-KKPWYQ: a keyed claim this host took provisionally and lost to another machine
/// is still recorded as a conflict naming the holder's readable label; the holder's
/// digest stays foreign here and the loser's renewal is refused.
#[test]
fn hs2_kkpwyq_a_keyed_claim_lost_to_another_machine_is_still_a_conflict() {
    let id = unique_id("kkpwyq");
    put_key(&id, 11);
    let f = fleet_with(1, OfflinePolicy::Provisional, &id, true);
    let ticket = f.tickets[0];
    go_offline(&f.a);
    claim(&f.a, &ticket, "worker-a").unwrap();
    claim(&f.b, &ticket, "worker-b").unwrap();
    go_online(&f, &f.a);
    let conflicts = reconcile(&f.a, &now()).unwrap().conflicts;
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");
    assert_eq!(
        (conflicts[0].worker.as_str(), conflicts[0].holder.as_str()),
        ("worker-a", "worker-b")
    );
    let lost = f.a.read_ticket(&ticket).unwrap();
    assert!(
        lost.claimed_by
            .as_deref()
            .is_some_and(|holder| holder.starts_with(crate::claim_codec::HMAC_PREFIX))
    );
    assert!(matches!(
        ops::renew(&f.a, &ticket, now(), lease(60), "worker-a"),
        Err(OpError::WrongWorker { .. })
    ));
    drop_key(&id);
}

/// HS2-JPW9DZ: on a store bound to a `git_ref` configuration, the distributed work loop's
/// marker names the local claim attempt it records, so repeated Continued passes renew
/// through the exact-claim gate as the attempt's own: no error, and no spurious
/// Release/Claim in the claim history. The worker's later renewals and release keep
/// matching the marker, and a Completed pass ends its ticket's claim and marker.
#[test]
fn hs2_jpw9dz_continued_work_loop_passes_renew_their_own_claim_on_a_bound_store() {
    use crate::distwork::{WorkOutcome, work_once};
    let f = fleet(3, OfflinePolicy::FailClosed);
    let mut worked = Vec::new();
    for _ in 0..2 {
        let (id, outcome) = work_once(&f.a, "worker-d", 30, &now(), |_| WorkOutcome::Continued)
            .unwrap()
            .expect("a ticket to work");
        assert_eq!(outcome, WorkOutcome::Continued);
        let ticket = f.a.read_ticket(&id).unwrap();
        let kinds: Vec<_> = ticket
            .claim_history
            .iter()
            .map(|event| (event.kind, event.worker.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (ClaimEventKind::Claim, "worker-d"),
                (ClaimEventKind::Renew, "worker-d")
            ]
        );
        assert_eq!(ticket.claimed_by.as_deref(), Some("worker-d"));
        let attempt = attempt_id(&ticket, "worker-d").unwrap();
        assert_eq!(marker(&f, &id).unwrap().claim_id, attempt.to_string());
        worked.push(id);
    }
    assert_ne!(worked[0], worked[1], "each pass takes the next ticket");
    // The exact-claim path keeps matching the loop's marker.
    let renewed = ops::renew(&f.a, &worked[0], now(), lease(90), "worker-d").unwrap();
    assert_eq!(
        renewed
            .claim_history
            .iter()
            .filter(|event| event.kind == ClaimEventKind::Claim)
            .count(),
        1
    );
    ops::release(&f.a, &worked[0], now(), "worker-d", false).unwrap();
    assert!(marker(&f, &worked[0]).is_none());
    // A Completed pass ends its claim and its marker.
    let (done, outcome) = work_once(&f.a, "worker-d", 30, &now(), |_| WorkOutcome::Completed)
        .unwrap()
        .expect("the remaining ticket");
    assert_eq!(outcome, WorkOutcome::Completed);
    assert!(marker(&f, &done).is_none());
    assert_eq!(f.a.read_ticket(&done).unwrap().claimed_by, None);
}

#[test]
fn hs2_92bv6r_unprojected_local_claim_is_reported_without_releasing_history() {
    for bound in [false, true] {
        for reverse in [false, true] {
            let f = fleet(1, OfflinePolicy::FailClosed);
            if !bound {
                std::fs::remove_file(
                    f.a.root()
                        .join(crate::claim_backends::PROJECT_REGISTRY_FILE),
                )
                .unwrap();
            }
            let id = f.tickets[0];
            let original = f.a.read_ticket(&id).unwrap();
            let mut ours = claim(&f.a, &id, "worker-a").unwrap();
            let mut base = other_machine_claim(&original, "worker-b");
            base.updated_at = now().plus_minutes(-2);
            base.claim_history[0].at = base.updated_at.clone();
            ours.claim_history.insert(0, base.claim_history[0].clone());
            let mut peer = base.clone();
            let at = now().plus_minutes(2);
            peer.claim_history.push(ClaimEvent {
                id: Ulid::new(),
                kind: ClaimEventKind::Release,
                worker: "worker-b".into(),
                at: at.clone(),
                lease_expires_at: None,
                eta_at: None,
                worker_label: None,
                host: Some(OTHER_HOST.into()),
                reason: None,
                holder: None,
            });
            peer.claimed_by = None;
            peer.claim_host = None;
            peer.claim_lease_expires_at = None;
            peer.updated_at = at.clone();
            let merged = if reverse {
                crate::merge::merge_tickets(&base, &peer, &ours).ticket
            } else {
                crate::merge::merge_tickets(&base, &ours, &peer).ticket
            };
            assert!(merged.claimed_by.is_none());
            f.a.write_ticket_committing(&merged).unwrap();
            let conflicts = reconcile(&f.a, &at).unwrap().conflicts;
            assert_eq!(conflicts.len(), 1, "bound={bound}, reverse={reverse}");
            assert_eq!(conflicts[0].worker, "worker-a");
            assert_eq!(
                f.a.read_ticket(&id).unwrap(),
                merged,
                "notification preserves the provenance fence"
            );
            assert!(ops::renew(&f.a, &id, at.clone(), at.plus_minutes(30), "worker-a").is_err());
            assert!(claim(&f.a, &id, "worker-c").is_err());
            assert!(reconcile(&f.a, &at).unwrap().conflicts.is_empty());
            assert_eq!(pending_conflicts(&f.a), conflicts);
            acknowledge_conflicts(&f.a, &[id]);
            let reopened = FsStore::open(f.a.root()).unwrap();
            assert!(pending_conflicts(&reopened).is_empty());
            assert!(reconcile(&reopened, &at).unwrap().conflicts.is_empty());
            let after = reopened.read_ticket(&id).unwrap();
            assert_eq!(after.claim_history, merged.claim_history);
            if !bound {
                assert!(ops::release(&reopened, &id, at.clone(), "worker-a", false).is_err());
                assert_eq!(after, merged);
            }
            // A bound fresh-claim refusal may restore the existing authoritative backend
            // holder. That pre-existing repair is separate from this notification path.
        }
    }
}

/// HS2-24GVA4: a claim whose paired update meets another update still holding the remote ref
/// lock (a second clone's claim of the same ticket, mid-push) changed nothing. It observes
/// again and claims once that update is gone, instead of failing as "could not be verified".
/// A receive-pack wrapper releases the lock right after the first, refused push.
#[cfg(unix)]
#[test]
fn hs2_24gva4_a_claim_refused_by_an_update_in_flight_observes_again() {
    use std::os::unix::fs::PermissionsExt;

    let f = fleet(1, OfflinePolicy::FailClosed);
    let id = f.tickets[0];
    let lock = f.bare.join(format!("refs/hotsheet/claims/{id}.lock"));
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, "").unwrap();
    let pushes = f._dir.path().join("pushes");
    let wrapper = f._dir.path().join("release-after-first-push");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nprintf 'push\\n' >> '{pushes}'\ngit receive-pack \"$@\"\nstatus=$?\nrm -f '{lock}'\nexit $status\n",
            pushes = pushes.display(),
            lock = lock.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    git(
        f.a.root(),
        &[
            "config",
            "remote.origin.receivepack",
            wrapper.to_str().unwrap(),
        ],
    );
    let claimed = claim(&f.a, &id, "worker-a").unwrap();
    let attempt = attempt_id(&claimed, "worker-a").unwrap().to_string();
    assert_eq!(marker(&f, &id).unwrap().claim_id, attempt);
    let pushes = std::fs::read_to_string(&pushes).unwrap();
    assert_eq!(
        pushes.lines().count(),
        2,
        "one refused push, then the claim"
    );
    // A lock that never goes away still ends in a refusal, after the bounded attempts.
    git(
        f.a.root(),
        &["config", "--unset", "remote.origin.receivepack"],
    );
    let other = fleet(1, OfflinePolicy::FailClosed);
    let stuck = other
        .bare
        .join(format!("refs/hotsheet/claims/{}.lock", other.tickets[0]));
    std::fs::create_dir_all(stuck.parent().unwrap()).unwrap();
    std::fs::write(&stuck, "").unwrap();
    assert!(claim(&other.a, &other.tickets[0], "worker-a").is_err());
    assert!(marker(&other, &other.tickets[0]).is_none());
}

/// HS2-0M383C: a store with no bound claim backend.
fn unbound_fleet() -> Fleet {
    let f = fleet(1, OfflinePolicy::FailClosed);
    std::fs::remove_file(
        f.a.root()
            .join(crate::claim_backends::PROJECT_REGISTRY_FILE),
    )
    .unwrap();
    assert!(ticket_gate(&f.a).unwrap().is_none());
    f
}

/// HS2-0M383C: at `at`, `loser` claims on this host, and a pull merges `winner`'s claim from
/// another machine a minute later over it, as the semantic driver does.
fn lose_after_sync_at(store: &FsStore, id: &Ulid, loser: &str, winner: &str, at: &Timestamp) {
    let base = store.read_ticket(id).unwrap();
    let ours = ops::claim(store, id, at, at.plus_minutes(30), loser, None).unwrap();
    let mut theirs = base.clone();
    let later = at.plus_minutes(1);
    theirs.claimed_by = Some(winner.into());
    theirs.claim_lease_expires_at = Some(later.plus_minutes(30));
    theirs.claim_host = Some(OTHER_HOST.into());
    theirs.claim_count += 1;
    theirs.claim_history.push(ClaimEvent {
        id: Ulid::new(),
        kind: ClaimEventKind::Claim,
        worker: winner.into(),
        at: later.clone(),
        lease_expires_at: theirs.claim_lease_expires_at.clone(),
        eta_at: None,
        worker_label: None,
        host: Some(OTHER_HOST.into()),
        reason: None,
        holder: None,
    });
    theirs.updated_at = later;
    let merged = crate::merge::merge_tickets(&base, &ours, &theirs).ticket;
    assert_eq!(merged.claimed_by.as_deref(), Some(winner));
    store.write_ticket_committing(&merged).unwrap();
}

fn lose_after_sync(store: &FsStore, id: &Ulid, loser: &str, winner: &str) {
    lose_after_sync_at(store, id, loser, winner, &now());
}

fn refusal(result: Result<Ticket, OpError>) -> String {
    match result {
        Err(error @ OpError::WrongWorker { .. }) => error.to_string(),
        other => panic!("expected a wrong-worker refusal, got {other:?}"),
    }
}

/// HS2-0M383C: the Release `reconcile_unbound` writes for a lost claim says so; the loser is
/// told once through its own name; a refused renew, release or claim names the loss every
/// time; and a fresh claim that is lost again is recorded and told again (empty, then refill).
#[test]
fn hs2_0m383c_a_claim_lost_after_sync_is_marked_and_told_once() {
    let f = unbound_fleet();
    let id = f.tickets[0];
    lose_after_sync(&f.a, &id, "worker-a", "worker-b");
    let conflicts = reconcile(&f.a, &now()).unwrap().conflicts;
    assert_eq!(conflicts.len(), 1, "{conflicts:?}");

    let ticket = f.a.read_ticket(&id).unwrap();
    let last = ticket.claim_history.last().unwrap();
    assert_eq!(
        (
            last.kind,
            last.worker.as_str(),
            last.reason,
            last.holder.as_deref()
        ),
        (
            ClaimEventKind::Release,
            "worker-a",
            Some(ClaimEventReason::LostAfterSync),
            Some("worker-b")
        )
    );
    assert!(lost_after_sync(&ticket, "worker-a").is_some());
    assert!(lost_after_sync(&ticket, "worker-b").is_none());

    for refused in [
        refusal(ops::renew(&f.a, &id, now(), lease(60), "worker-a")),
        refusal(ops::release(&f.a, &id, now(), "worker-a", false)),
        refusal(claim(&f.a, &id, "worker-a")),
    ] {
        assert!(
            refused.contains("lost to 'worker-b' on another machine after a sync"),
            "{refused}"
        );
    }

    // Another worker's call never consumes the loser's notice.
    assert!(take_worker_conflicts(&f.a, &["worker-z"]).is_empty());
    assert!(take_worker_conflicts(&f.a, &[]).is_empty());
    assert_eq!(pending_conflicts(&f.a).len(), 1);
    let told = take_worker_notices(&f.a, &["worker-z", "worker-a"]);
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].conflict, conflicts[0]);
    assert!(
        told[0].message.contains(&ticket.slug) && told[0].message.contains("worker-b"),
        "{}",
        told[0].message
    );
    // Told once: nothing again, nothing re-recorded, and the standing clears.
    assert!(take_worker_conflicts(&f.a, &["worker-a"]).is_empty());
    assert!(reconcile(&f.a, &now()).unwrap().conflicts.is_empty());
    assert!(pending_conflicts(&f.a).is_empty());
    assert_eq!(standing(&f.a, id), None);
    // The refusal still names the loss after the notice was read: it comes from history.
    assert!(refusal(ops::renew(&f.a, &id, now(), lease(60), "worker-a")).contains("after a sync"));

    // Refill: the winner lets go and, once the old leases are over, the loser claims afresh
    // and loses again to a third machine's worker.
    ops::release(&f.a, &id, now(), "worker-b", true).unwrap();
    let later = now().plus_minutes(120);
    lose_after_sync_at(&f.a, &id, "worker-a", "worker-c", &later);
    let again = reconcile(&f.a, &later.plus_minutes(2)).unwrap().conflicts;
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(again[0].holder, "worker-c");
    let told = take_worker_conflicts(&f.a, &["worker-a"]);
    assert_eq!(told, again, "only the new loss is told");
    let renew = ops::renew(
        &f.a,
        &id,
        later.plus_minutes(3),
        later.plus_minutes(60),
        "worker-a",
    );
    assert!(refusal(renew).contains("'worker-c'"));
    let ticket = f.a.read_ticket(&id).unwrap();
    let lost = ticket
        .claim_history
        .iter()
        .filter(|event| event.reason == Some(ClaimEventReason::LostAfterSync))
        .count();
    assert_eq!(lost, 2, "each lost attempt has its own marked release");
}

/// HS2-0M383C: a fresh claim by the losing worker clears the loss, so its renewals and
/// refusals read as ordinary claims again.
#[test]
fn hs2_0m383c_a_later_claim_clears_the_lost_detail() {
    let f = unbound_fleet();
    let id = f.tickets[0];
    lose_after_sync(&f.a, &id, "worker-a", "worker-b");
    reconcile(&f.a, &now()).unwrap();
    ops::release(&f.a, &id, now(), "worker-b", true).unwrap();
    let later = now().plus_minutes(120);
    ops::claim(&f.a, &id, &later, later.plus_minutes(30), "worker-a", None).unwrap();
    let ticket = f.a.read_ticket(&id).unwrap();
    assert!(lost_after_sync(&ticket, "worker-a").is_none());
    assert_eq!(lost_detail(&ticket, "worker-a"), "");
    let at = later.plus_minutes(1);
    ops::renew(&f.a, &id, at.clone(), at.plus_minutes(60), "worker-a").unwrap();
    let refused = refusal(ops::renew(
        &f.a,
        &id,
        at.clone(),
        at.plus_minutes(60),
        "worker-d",
    ));
    assert!(!refused.contains("after a sync"), "{refused}");
}

/// HS2-0M383C: taking one worker's notices leaves every other worker's pending, in any
/// interleaving, and a worker told of everything is told again only of a newer loss.
#[test]
fn hs2_0m383c_taking_a_workers_notices_keeps_the_others() {
    let f = unbound_fleet();
    let (one, two) = (Ulid::new(), Ulid::new());
    record_conflict(&f.a, lost_conflict(one, "w1"));
    record_conflict(&f.a, lost_conflict(one, "w2"));
    record_conflict(&f.a, lost_conflict(two, "w1"));
    let w1 = take_worker_conflicts(&f.a, &["w1"]);
    assert_eq!(w1.iter().map(|c| c.ticket).collect::<Vec<_>>(), [one, two]);
    let left = pending_conflicts(&f.a);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].worker, "w2");
    assert!(take_worker_conflicts(&f.a, &["w1"]).is_empty());
    record_conflict(&f.a, lost_conflict(two, "w1"));
    assert_eq!(take_worker_conflicts(&f.a, &["w1"]).len(), 1);
    assert_eq!(take_worker_conflicts(&f.a, &["w2"]).len(), 1);
    assert!(pending_conflicts(&f.a).is_empty());
    assert!(take_worker_conflicts(&f.a, &["w1", "w2"]).is_empty());
}

/// HS2-0M383C: on a bound store, the repair that names the backend's holder marks the local
/// worker's release as lost too, and its renew names the loss.
#[test]
fn hs2_0m383c_a_bound_claim_lost_to_another_machine_is_marked() {
    let f = fleet(1, OfflinePolicy::Provisional);
    let id = f.tickets[0];
    go_offline(&f.a);
    claim(&f.a, &id, "worker-a").unwrap();
    claim(&f.b, &id, "worker-b").unwrap();
    go_online(&f, &f.a);
    assert_eq!(reconcile(&f.a, &now()).unwrap().conflicts.len(), 1);
    let ticket = f.a.read_ticket(&id).unwrap();
    let release = ticket
        .claim_history
        .iter()
        .rfind(|event| event.worker == "worker-a")
        .unwrap();
    assert_eq!(
        (release.kind, release.reason, release.holder.as_deref()),
        (
            ClaimEventKind::Release,
            Some(ClaimEventReason::LostAfterSync),
            Some("worker-b")
        )
    );
    assert!(refusal(ops::renew(&f.a, &id, now(), lease(60), "worker-a")).contains("'worker-b'"));
}

/// HS2-H1CBM8: a batch worker admits its completion and then releases deliberately. The
/// admitted marker survives that release for the integrator, while the same release of a
/// serial reservation still fences it (HS2-2949EJ above).
#[test]
fn hs2_h1cbm8_deliberate_release_keeps_an_admitted_batch_marker() {
    use crate::managed_completion::{AdmissionRequest, CompletionStore};

    let f = fleet(1, OfflinePolicy::FailClosed);
    let id = f.tickets[0];
    claim(&f.a, &id, "worker-a").unwrap();
    git(f.a.root(), &["push", "origin", "main"]);
    let gate = ticket_gate(&f.a).unwrap().unwrap();
    let claim_ref = GitRefCas::ticket_ref(&id);
    let (claim_oid, _) = gate.cas.read(&claim_ref).unwrap().unwrap();
    let store = CompletionStore::new(&gate.cas, "refs/heads/main").unwrap();
    let operation = Ulid::new();
    let admission = store
        .admit(
            &AdmissionRequest {
                operation,
                ticket: id,
                claim: claim_oid,
            },
            || millis(&now()),
        )
        .unwrap();
    let released = ops::release(&f.a, &id, now(), "worker-a", false).unwrap();
    assert!(released.claimed_by.is_none());
    let (kept, marker) = gate.cas.read(&claim_ref).unwrap().unwrap();
    assert_eq!(kept, admission.admitted_claim);
    assert_eq!(
        marker
            .metadata
            .get(crate::gitref_cas::COMPLETION_RESERVATION_KEY),
        Some(&operation.to_string())
    );
}
