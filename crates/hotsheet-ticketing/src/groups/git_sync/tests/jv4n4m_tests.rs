//! HS2-JV4N4M: a published duplicate registry commit is dropped from the local branch only
//! when every local commit is a registry-only commit the upstream already has and no local
//! edit conflicts. Temporary repositories and local bare remotes only.

use super::*;

/// Another clone pushes code, then `root` creates groups while its remote is unreachable,
/// so each creation is a local registry commit stranded behind the moved upstream.
/// Returns the stranded local `HEAD`.
fn strand(world: &World, root: &Path, groups: &[&str]) -> String {
    let other = world.clone(&format!("peer-{}", groups.len()));
    write(&other, "lib.rs", "theirs\n");
    git_in(&other, &["add", "lib.rs"]);
    git_in(&other, &["commit", "-q", "-m", "Their code"]);
    git_in(&other, &["push", "-q"]);
    let missing = world.dir.path().join("offline.git");
    git_in(
        root,
        &["remote", "set-url", "origin", missing.to_str().unwrap()],
    );
    let registry = GroupRegistry::for_checkout(root);
    for name in groups {
        registry.find_or_create(name).unwrap();
    }
    assert_eq!(read_status(root).unwrap().state, RegistrySyncState::Failed);
    git_in(
        root,
        &[
            "remote",
            "set-url",
            "origin",
            world.remote.to_str().unwrap(),
        ],
    );
    git_in(root, &["rev-parse", "HEAD"])
}

fn head(root: &Path) -> String {
    git_in(root, &["rev-parse", "HEAD"])
}

fn branch(root: &Path) -> String {
    git_in(root, &["rev-parse", "refs/heads/main"])
}

fn assert_dropped(world: &World, root: &Path, status: &RegistrySyncStatus, from: &str) {
    let to = world.remote_head();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(
        status
            .detail
            .contains(&format!("by moving main from {from} to {to}")),
        "{status:?}"
    );
    assert_eq!(head(root), to);
    assert_eq!(branch(root), git_in(root, &["rev-parse", "origin/main"]));
    assert_eq!(ahead(root), 0);
    assert_eq!(
        git_in(root, &["reflog", "-1", "--format=%gs"]),
        "hotsheet: drop published registry duplicate: updating HEAD"
    );
    assert_eq!(read_status(root).as_ref(), Some(status));
}

fn assert_kept(root: &Path, status: &RegistrySyncStatus, local: &str, reason: &str) {
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(
        status.detail.contains(&format!(
            "a published duplicate registry commit stays on this branch because {reason}; \
             `git pull --rebase` drops it"
        )),
        "{status:?}"
    );
    assert_eq!(head(root), local);
    assert_eq!(branch(root), local);
}

#[test]
fn hs2_jv4n4m_drops_a_published_duplicate_and_a_repeat_pass_is_idempotent() {
    let (world, root) = World::new();
    let local = strand(&world, &root, &["Sprint"]);
    let status = sync_checkout(&root);
    assert!(status.committed);
    assert_dropped(&world, &root, &status, &local);
    // The branch now has the upstream code and the published group, and `--ff-only` works.
    assert_eq!(fs::read_to_string(root.join("lib.rs")).unwrap(), "theirs\n");
    assert_eq!(GroupRegistry::for_checkout(&root).names().unwrap().len(), 1);
    git_in(&root, &["merge", "--ff-only", "-q", "origin/main"]);
    let remote = world.remote_head();
    for _ in 0..2 {
        let again = sync_checkout(&root);
        assert_eq!(
            (again.state, again.committed, again.detail.as_str()),
            (
                RegistrySyncState::Synced,
                false,
                "the group registry is published"
            )
        );
        assert_eq!(head(&root), remote);
        assert_eq!(world.remote_head(), remote);
    }
}

/// HS2-Y43EB5: with Git for Windows' default `core.autocrlf=true`, on any OS, the drop
/// still happens. The upstream file is checked out through the clone's own line-ending
/// filter, as `git merge --ff-only` would write it. The CRLF copy is not a local change:
/// the tree is clean and a repeat pass has nothing to do.
#[test]
fn hs2_y43eb5_a_crlf_checkout_still_drops_the_duplicate_and_stays_clean() {
    let (world, root) = World::new();
    git_in(&root, &["config", "core.autocrlf", "true"]);
    let local = strand(&world, &root, &["Sprint"]);
    let status = sync_checkout(&root);
    assert_dropped(&world, &root, &status, &local);
    assert_eq!(
        fs::read_to_string(root.join("lib.rs")).unwrap(),
        "theirs\r\n"
    );
    assert_eq!(git_in(&root, &["show", "HEAD:lib.rs"]), "theirs");
    assert_eq!(git_in(&root, &["status", "--porcelain"]), "");
    assert_eq!(GroupRegistry::for_checkout(&root).names().unwrap().len(), 1);
    let again = sync_checkout(&root);
    assert_eq!(
        (again.state, again.committed),
        (RegistrySyncState::Synced, false),
        "{again:?}"
    );
    assert_eq!(head(&root), world.remote_head());
}

#[test]
fn hs2_jv4n4m_drops_several_stacked_duplicates_published_as_one_commit() {
    let (world, root) = World::new();
    let local = strand(&world, &root, &["Alpha", "Beta", "Gamma"]);
    assert_eq!(ahead(&root), 3);
    let status = sync_checkout(&root);
    // The publisher coalesced three local commits into one, so their patches differ and
    // each is recognized by its entries matching the upstream tree.
    assert_eq!(
        git_in(
            &world.remote,
            &["rev-list", "--count", "refs/heads/main^..refs/heads/main"]
        ),
        "1"
    );
    assert_dropped(&world, &root, &status, &local);
    assert!(
        status
            .detail
            .contains("dropped 3 published duplicate registry commits")
    );
    assert_eq!(GroupRegistry::for_checkout(&root).names().unwrap().len(), 3);
}

#[test]
fn hs2_jv4n4m_keeps_the_branch_when_a_local_commit_is_not_registry_only() {
    let (world, root) = World::new();
    strand(&world, &root, &["Sprint"]);
    // One local commit mixes a registry entry with code.
    write_entry(&root, "Mixed");
    write(&root, "README.md", "my code\n");
    git_in(&root, &["add", "-A", ".hotsheet2/groups", "README.md"]);
    git_in(&root, &["commit", "-q", "-m", "Mixed work"]);
    let local = head(&root);
    let status = sync_checkout(&root);
    assert_kept(
        &root,
        &status,
        &local,
        "other local commits on this branch are not registry-only",
    );
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "my code\n"
    );
    assert!(!root.join("lib.rs").exists());
    // A repeat pass keeps it too.
    assert_kept(
        &root,
        &sync_checkout(&root),
        &local,
        "other local commits on this branch are not registry-only",
    );
}

#[test]
fn hs2_jv4n4m_keeps_the_branch_while_a_registry_commit_is_not_upstream() {
    let (world, root) = World::new();
    // A first registry commit whose patch another clone already pushed, and a second
    // that is still only local.
    write_entry(&root, "Published");
    git_in(&root, &["add", ".hotsheet2/groups"]);
    git_in(&root, &["commit", "-q", "-m", "Published group"]);
    let published = head(&root);
    write_entry(&root, "Local");
    git_in(&root, &["add", ".hotsheet2/groups"]);
    git_in(&root, &["commit", "-q", "-m", "Local group"]);
    let local = head(&root);
    let other = world.clone("peer");
    write(&other, "lib.rs", "theirs\n");
    git_in(&other, &["add", "lib.rs"]);
    git_in(&other, &["commit", "-q", "-m", "Their code"]);
    git_in(&other, &["fetch", "-q", root.to_str().unwrap(), "main"]);
    git_in(&other, &["cherry-pick", "--allow-empty", &published]);
    git_in(&other, &["push", "-q"]);
    git_in(&root, &["fetch", "-q"]);

    let checkout = Checkout::open(RegistryKind::Groups, &root).unwrap();
    assert_eq!(
        advance::drop_published_duplicates(&checkout),
        advance::Advance::Kept("another local registry commit is not published yet".into())
    );
    assert_eq!(head(&root), local);
    // Publication then puts the second entry upstream; its patch matches, so both go.
    let status = sync_checkout(&root);
    assert_dropped(&world, &root, &status, &local);
    assert_eq!(GroupRegistry::for_checkout(&root).names().unwrap().len(), 2);
}

#[test]
fn hs2_jv4n4m_keeps_the_branch_when_a_local_edit_conflicts_with_the_upstream() {
    let (world, root) = World::new();
    let local = strand(&world, &root, &["Sprint"]);
    // An untracked file where the upstream adds one.
    write(&root, "lib.rs", "my untracked draft\n");
    let reason = "1 locally changed file would be changed by the upstream";
    assert_kept(&root, &sync_checkout(&root), &local, reason);
    assert_eq!(
        fs::read_to_string(root.join("lib.rs")).unwrap(),
        "my untracked draft\n"
    );
    // A tracked file the upstream changes, edited and then staged.
    fs::remove_file(root.join("lib.rs")).unwrap();
    let peer = world.clone("peer-readme");
    write(&peer, "README.md", "their readme\n");
    git_in(&peer, &["commit", "-q", "-am", "Their readme"]);
    git_in(&peer, &["push", "-q"]);
    write(&root, "README.md", "my readme\n");
    assert_kept(&root, &sync_checkout(&root), &local, reason);
    git_in(&root, &["add", "README.md"]);
    assert_kept(
        &root,
        &sync_checkout(&root),
        &local,
        "changes are staged in the index",
    );
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "my readme\n"
    );
    assert_eq!(
        git_in(&root, &["diff", "--cached", "--name-only"]),
        "README.md"
    );
    // Once the edit is gone, the next pass drops the duplicate.
    git_in(&root, &["reset", "-q", "--", "README.md"]);
    git_in(&root, &["checkout", "-q", "--", "README.md"]);
    let status = sync_checkout(&root);
    assert_dropped(&world, &root, &status, &local);
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "their readme\n"
    );
}

#[test]
fn hs2_jv4n4m_preserves_unrelated_unstaged_and_untracked_work_and_never_unstages() {
    let (world, root) = World::new();
    let local = strand(&world, &root, &["Sprint"]);
    // Staged work keeps the branch, because `reset --keep` would unstage it.
    write(&root, "README.md", "staged\n");
    git_in(&root, &["add", "README.md"]);
    write(&root, "README.md", "staged then edited\n");
    write(&root, "scratch.txt", "untracked\n");
    let staged = git_in(&root, &["diff", "--cached"]);
    assert_kept(
        &root,
        &sync_checkout(&root),
        &local,
        "changes are staged in the index",
    );
    assert_eq!(git_in(&root, &["diff", "--cached"]), staged);
    // Unstaged and untracked work the upstream does not touch moves with the branch.
    git_in(&root, &["reset", "-q", "--", "README.md"]);
    let unstaged = git_in(&root, &["diff"]);
    let status = sync_checkout(&root);
    assert_dropped(&world, &root, &status, &local);
    assert_eq!(git_in(&root, &["diff", "--cached"]), "");
    assert_eq!(git_in(&root, &["diff"]), unstaged);
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "staged then edited\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("scratch.txt")).unwrap(),
        "untracked\n"
    );
}

#[test]
fn hs2_jv4n4m_waits_during_a_rebase_or_bisect_and_on_a_detached_head() {
    let (world, root) = World::new();
    let local = strand(&world, &root, &["Sprint"]);

    // A rebase stopped at a `break`: HEAD is detached and the rebase is in progress.
    let output = crate::git::command()
        .arg("-C")
        .arg(&root)
        .env("GIT_SEQUENCE_EDITOR", "echo break >")
        .args(["rebase", "-q", "-i", "HEAD"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(root.join(".git").join("rebase-merge").exists());
    let status = sync_checkout(&root);
    assert_eq!(status.state, RegistrySyncState::Waiting, "{status:?}");
    assert_eq!(branch(&root), local);
    git_in(&root, &["rebase", "--abort"]);

    // A detached HEAD.
    git_in(&root, &["checkout", "-q", "--detach"]);
    let status = sync_checkout(&root);
    assert_eq!(status.state, RegistrySyncState::Waiting, "{status:?}");
    assert_eq!(branch(&root), local);
    git_in(&root, &["checkout", "-q", "main"]);

    // A bisect that has not checked out a commit yet leaves the branch attached.
    git_in(&root, &["bisect", "start"]);
    assert_kept(
        &root,
        &sync_checkout(&root),
        &local,
        "a bisect is in progress",
    );
    git_in(&root, &["bisect", "reset"]);

    let status = sync_checkout(&root);
    assert_dropped(&world, &root, &status, &local);
}

#[test]
fn hs2_jv4n4m_a_group_write_through_the_cli_path_drops_the_duplicate_too() {
    let (world, root) = World::new();
    let local = strand(&world, &root, &["Sprint"]);
    // A registry write publishes through the same path as the sync pass.
    GroupRegistry::for_checkout(&root)
        .find_or_create("Second")
        .unwrap();
    let status = read_status(&root).unwrap();
    assert!(status.committed);
    assert_eq!(head(&root), world.remote_head(), "{status:?}");
    assert_ne!(head(&root), local);
    assert_eq!(ahead(&root), 0);
    assert_eq!(GroupRegistry::for_checkout(&root).names().unwrap().len(), 2);
}

#[test]
fn hs2_jv4n4m_a_branch_ahead_only_by_unpublished_code_reports_nothing() {
    let (world, root) = World::new();
    write(&root, "README.md", "work in progress\n");
    git_in(&root, &["commit", "-q", "-am", "Work in progress"]);
    let local = head(&root);
    let (_, _, _) = GroupRegistry::for_checkout(&root)
        .find_or_create("Sprint")
        .unwrap();
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert_eq!(status.detail, "published a group-only commit");
    assert_eq!(head(&root), local);
    assert_ne!(world.remote_head(), local);
}

#[test]
fn hs2_jv4n4m_reports_each_outcome_in_the_status_detail() {
    let base = || RegistrySyncStatus::new(RegistrySyncState::Synced, "published");
    let mut nothing = base();
    advance::report(&mut nothing, advance::Advance::Nothing);
    assert_eq!(nothing, base());
    let mut one = base();
    advance::report(
        &mut one,
        advance::Advance::Dropped {
            branch: "main".into(),
            from: "a".into(),
            to: "b".into(),
            dropped: 1,
        },
    );
    assert_eq!(
        one.detail,
        "published; dropped 1 published duplicate registry commit by moving main from a to b"
    );
    let mut raced = base();
    advance::report(
        &mut raced,
        advance::Advance::Raced {
            previous: "c".into(),
        },
    );
    assert_eq!(raced.state, RegistrySyncState::Failed);
    assert!(raced.detail.ends_with("`git reset --keep c` restores it"));
}
