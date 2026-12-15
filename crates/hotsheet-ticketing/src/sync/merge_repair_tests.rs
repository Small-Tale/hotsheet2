//! HS2-XJC62Z: real synthetic bare remotes; no customer content.
use super::tests::{clean, commit_file, ok, peer_pushes, remote_with_two_clones};
use super::*;
use crate::sync_health::{MergeRepairOutcome, read_record};

fn head(root: &Path) -> String {
    super::tests::head(root).trim().to_string()
}

#[test]
fn hs2_xjc62z_merge_repair_handles_ahead_behind_and_repeated_passes() {
    let (_dir, store, peer) = remote_with_two_clones();
    commit_file(&store, "local.md", "synthetic local\n");
    assert_eq!(
        repair_sync(&store),
        SyncReport::Synced {
            pulled: false,
            pushed: true
        }
    );
    ok(&peer, &["pull", "--quiet"]);
    peer_pushes(&peer, "incoming.md");
    let incoming = head(&peer);
    assert_eq!(
        repair_sync(&store),
        SyncReport::Synced {
            pulled: true,
            pushed: false
        }
    );
    assert_eq!(head(&store), incoming);
    assert_eq!(repair_sync(&store), SyncReport::UpToDate);
    assert!(clean(&store));
    assert!(read_record(&store).unwrap().merge_repair.is_none());
}

#[test]
fn hs2_xjc62z_large_divergence_preserves_both_parents_and_durable_evidence() {
    let (_dir, store, peer) = remote_with_two_clones();
    for n in 0..=MAX_REPLAY_COMMITS {
        commit_file(&store, "local.md", &format!("synthetic {n}\n"));
    }
    let local = head(&store);
    peer_pushes(&peer, "incoming.md");
    let incoming = head(&peer);
    assert_eq!(
        sync_once(&store),
        SyncReport::Synced {
            pulled: true,
            pushed: true
        }
    );
    let merged = head(&store);
    assert_eq!(
        git_stdout(&store, &["show", "-s", "--format=%P", "HEAD"])
            .unwrap()
            .trim(),
        format!("{local} {incoming}")
    );
    let evidence = read_record(&store).unwrap().merge_repair.unwrap();
    assert_eq!(evidence.outcome, MergeRepairOutcome::Merged);
    assert_eq!(evidence.trigger, MergeRepairTrigger::LargeDivergence);
    assert_eq!(evidence.commit.as_deref(), Some(merged.as_str()));
    assert_eq!(sync_once(&store), SyncReport::UpToDate);
    assert_eq!(read_record(&store).unwrap().merge_repair, Some(evidence));
    ok(&peer, &["pull", "--quiet"]);
    assert_eq!(head(&peer), merged);
    assert!(clean(&store));
}

#[test]
fn hs2_xjc62z_final_tree_merge_resolves_an_intermediate_replay_conflict() {
    let (_dir, store, peer) = remote_with_two_clones();
    commit_file(&store, "shared.txt", "base\n");
    ok(&store, &["push", "--quiet"]);
    ok(&peer, &["pull", "--quiet"]);
    commit_file(&store, "shared.txt", "temporary local change\n");
    commit_file(&store, "shared.txt", "base\n");
    let local = head(&store);
    commit_file(&peer, "shared.txt", "remote change\n");
    ok(&peer, &["push", "--quiet"]);
    assert_eq!(
        sync_once(&store),
        SyncReport::Synced {
            pulled: true,
            pushed: true
        }
    );
    let repair = read_record(&store).unwrap().merge_repair.unwrap();
    assert_eq!(repair.trigger, MergeRepairTrigger::ReplayConflict);
    assert_eq!(repair.outcome, MergeRepairOutcome::Merged);
    assert!(git_ok(
        &store,
        &["merge-base", "--is-ancestor", &local, "HEAD"]
    ));
    assert_eq!(
        std::fs::read_to_string(store.join("shared.txt")).unwrap(),
        "remote change\n"
    );
}

#[test]
fn hs2_xjc62z_true_conflict_keeps_histories_and_does_not_repeat_automatic_merge() {
    let (_dir, store, peer) = remote_with_two_clones();
    commit_file(&store, "shared.txt", "local\n");
    let local = head(&store);
    commit_file(&peer, "shared.txt", "remote\n");
    ok(&peer, &["push", "--quiet"]);
    assert_eq!(repair_sync(&store), SyncReport::Conflict);
    let evidence = read_record(&store).unwrap().merge_repair.unwrap();
    assert_eq!(evidence.outcome, MergeRepairOutcome::Conflict);
    assert_eq!(sync_once(&store), SyncReport::Conflict);
    assert_eq!(read_record(&store).unwrap().merge_repair, Some(evidence));
    assert_eq!(head(&store), local);
    assert!(clean(&store));
    assert!(integration_in_progress(&store).is_none());
    assert_eq!(
        std::fs::read_to_string(store.join("shared.txt")).unwrap(),
        "local\n"
    );
}

#[test]
fn hs2_xjc62z_merge_keeps_a_write_arriving_before_branch_update() {
    use crate::sync_replay::BEFORE_BRANCH_MOVE;
    let (_dir, store, peer) = remote_with_two_clones();
    // HS2-VGAYQH: the peer is another Hot Sheet checkout and keeps published bytes unchanged.
    assert!(crate::line_endings::ensure_pinned(&peer).applies());
    commit_file(&store, "local.md", "local\n");
    peer_pushes(&peer, "incoming.md");
    let root = store.clone();
    BEFORE_BRANCH_MOVE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            std::fs::write(root.join("local.md"), "edited during merge\n").unwrap();
        }))
    });
    let result = repair_sync(&store);
    BEFORE_BRANCH_MOVE.with(|hook| hook.borrow_mut().take());
    assert!(matches!(result, SyncReport::Synced { .. }));
    assert_eq!(
        std::fs::read_to_string(store.join("local.md")).unwrap(),
        "edited during merge\n"
    );
    assert!(integration_in_progress(&store).is_none());
    // The pending write is committed and published by the next ordinary cycle.
    assert!(matches!(sync_once(&store), SyncReport::Synced { .. }));
    ok(&peer, &["pull", "--quiet"]);
    assert_eq!(
        std::fs::read_to_string(peer.join("local.md")).unwrap(),
        "edited during merge\n"
    );
}

#[test]
fn hs2_xjc62z_concurrent_incoming_writes_bound_the_merge_attempts() {
    use crate::sync_replay::BEFORE_BRANCH_MOVE;
    let (_dir, store, peer) = remote_with_two_clones();
    commit_file(&store, "local.md", "local\n");
    peer_pushes(&peer, "incoming.md");
    let attempts = std::rc::Rc::new(std::cell::Cell::new(0));
    let counter = attempts.clone();
    let root = store.clone();
    BEFORE_BRANCH_MOVE.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            counter.set(counter.get() + 1);
            // A foreign writer moves HEAD after the candidate was built; the CAS must refuse.
            commit_file(&root, "writer.txt", &format!("write {}\n", counter.get()));
        }))
    });
    let result = repair_sync(&store);
    BEFORE_BRANCH_MOVE.with(|hook| hook.borrow_mut().take());
    assert_eq!(result, SyncReport::Offline);
    assert_eq!(attempts.get(), MAX_REPLAY_ATTEMPTS);
    assert_eq!(
        read_record(&store).unwrap().merge_repair.unwrap().outcome,
        MergeRepairOutcome::ConcurrentWrite
    );
    assert!(store.join("writer.txt").is_file());
    assert!(!store.join("incoming.md").exists());
    assert!(matches!(repair_sync(&store), SyncReport::Synced { .. }));
    assert!(clean(&store));
}
