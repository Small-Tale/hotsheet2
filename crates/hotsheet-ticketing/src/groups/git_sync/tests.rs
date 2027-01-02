//! HS2-9EGWC4: registry publication against temporary repositories and local bare remotes
//! only. Each test builds its own checkout; nothing touches the developer's repository.

use super::*;
use crate::groups::GroupRegistry;

#[path = "tests/jv4n4m_tests.rs"]
mod jv4n4m;

fn git_in(root: &Path, args: &[&str]) -> String {
    let output = crate::git::command()
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A bare remote and one clone of it with a first commit on `main`, tracking
/// `origin/main`.
///
/// HS2-Y43EB5: Git for Windows sets `core.autocrlf=true` system-wide, so a checkout there
/// writes CRLF copies of the LF blobs these tests commit and compare byte for byte. The
/// seed and every clone opt out, so the assertions read committed content on every OS;
/// `hs2_y43eb5_*` in `tests/jv4n4m_tests.rs` turns the Windows default back on deliberately.
struct World {
    dir: tempfile::TempDir,
    remote: PathBuf,
}

impl World {
    fn new() -> (Self, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let remote = dir.path().join("remote.git");
        git_in(
            dir.path(),
            &["init", "-q", "--bare", "-b", "main", "remote.git"],
        );
        let world = Self { dir, remote };
        let seed = world.dir.path().join("seed");
        git_in(world.dir.path(), &["init", "-q", "-b", "main", "seed"]);
        git_in(&seed, &["config", "core.autocrlf", "false"]);
        write(&seed, ".gitignore", "/.hotsheet2/*\n!/.hotsheet2/groups/\n");
        write(&seed, "README.md", "code\n");
        git_in(&seed, &["add", "."]);
        git_in(&seed, &["commit", "-q", "-m", "Seed"]);
        git_in(
            &seed,
            &["remote", "add", "origin", world.remote.to_str().unwrap()],
        );
        git_in(&seed, &["push", "-q", "-u", "origin", "main"]);
        let clone = world.clone("one");
        (world, clone)
    }

    fn clone(&self, name: &str) -> PathBuf {
        git_in(
            self.dir.path(),
            &[
                "clone",
                "-q",
                "-c",
                "core.autocrlf=false",
                self.remote.to_str().unwrap(),
                name,
            ],
        );
        self.dir.path().join(name)
    }

    fn remote_head(&self) -> String {
        git_in(&self.remote, &["rev-parse", "refs/heads/main"])
    }

    fn remote_log(&self) -> Vec<String> {
        git_in(&self.remote, &["log", "--format=%s", "refs/heads/main"])
            .lines()
            .map(str::to_string)
            .collect()
    }
}

fn subjects(root: &Path) -> Vec<String> {
    git_in(root, &["log", "--format=%s"])
        .lines()
        .map(str::to_string)
        .collect()
}

fn ahead(root: &Path) -> usize {
    git_in(root, &["rev-list", "--count", "origin/main..HEAD"])
        .parse()
        .unwrap()
}

#[test]
fn hs2_9egwc4_a_write_commits_only_registry_paths_and_leaves_other_work_alone() {
    let (_world, root) = World::new();
    // Unrelated work: a staged edit, a different unstaged edit to the same file, an
    // unstaged edit, and an untracked file.
    write(&root, "README.md", "staged\n");
    git_in(&root, &["add", "README.md"]);
    write(&root, "README.md", "staged then edited\n");
    write(&root, "src.rs", "untracked\n");
    let status_before = git_in(&root, &["status", "--porcelain"]);
    let staged_before = git_in(&root, &["diff", "--cached"]);

    let (id, _, created) = GroupRegistry::for_checkout(&root)
        .find_or_create("Sprint")
        .unwrap();
    assert!(created);

    assert_eq!(subjects(&root)[0], "Create group Sprint");
    assert_eq!(
        git_in(&root, &["show", "--name-only", "--format=", "HEAD"]),
        format!(".hotsheet2/groups/{id}.json")
    );
    assert_eq!(git_in(&root, &["status", "--porcelain"]), status_before);
    assert_eq!(git_in(&root, &["diff", "--cached"]), staged_before);
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "staged then edited\n"
    );
    // The lock and status files stay machine-local.
    assert!(git_in(&root, &["ls-files", ".hotsheet2"]).ends_with(&format!("{id}.json")));
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(status.committed);
}

#[test]
fn hs2_9egwc4_write_commit_push_then_rename_then_noop_across_the_sequence() {
    let (world, root) = World::new();
    let registry = GroupRegistry::for_checkout(&root);
    let (id, _, _) = registry.find_or_create("Sprint").unwrap();
    // Pushed as a fast-forward of main.
    assert_eq!(world.remote_log()[0], "Create group Sprint");
    assert_eq!(ahead(&root), 0);
    // A rename is a second commit and push.
    registry.set_name(&id, "Release train").unwrap();
    assert_eq!(
        world.remote_log()[0],
        format!("Rename group {id} to Release train")
    );
    // Reusing an existing name and renaming to the same name commit nothing.
    let head = world.remote_head();
    assert!(!registry.find_or_create("release TRAIN").unwrap().2);
    registry.set_name(&id, "Release train").unwrap();
    assert_eq!(world.remote_head(), head);
    let status = read_status(&root).unwrap();
    assert_eq!(
        (status.state, status.committed),
        (RegistrySyncState::Synced, false)
    );
    // A migration commits once however many entries it creates.
    let spellings = [("a", "Alpha"), ("b", "Beta")]
        .into_iter()
        .map(|(key, name)| (key.to_string(), name.to_string()))
        .collect();
    registry.assign_ids(&spellings).unwrap();
    assert_eq!(
        world.remote_log()[0],
        "Migrate 2 group names to the group registry"
    );
    // Seed, create, rename, migrate.
    assert_eq!(subjects(&root).len(), 4);
}

#[test]
fn hs2_9egwc4_no_upstream_keeps_the_commit_local() {
    let (_world, root) = World::new();
    git_in(&root, &["checkout", "-q", "-b", "feature"]);
    GroupRegistry::for_checkout(&root)
        .find_or_create("Feature work")
        .unwrap();
    assert_eq!(subjects(&root)[0], "Create group Feature work");
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::LocalOnly, "{status:?}");
    assert!(status.committed);
}

#[test]
fn hs2_hpp3gv_publishes_only_groups_without_touching_head_index_or_worktree() {
    let (world, root) = World::new();
    write(&root, "README.md", "my unpublished work\n");
    git_in(&root, &["commit", "-q", "-am", "Work in progress"]);
    write(&root, "README.md", "staged change\n");
    git_in(&root, &["add", "README.md"]);
    write(&root, "README.md", "staged then edited\n");
    write(&root, "untracked.txt", "untracked edit\n");
    #[cfg(unix)]
    install_scope_checking_pre_commit_hook(&root);
    let remote_before = world.remote_head();
    let head_before = git_in(&root, &["rev-parse", "HEAD"]);
    let index = root.join(".git").join("index");
    let index_before = fs::read(&index).unwrap();
    let (id, _, _) = GroupRegistry::for_checkout(&root)
        .find_or_create("Sprint")
        .unwrap();
    let path = format!(".hotsheet2/groups/{id}.json");
    let remote_after = world.remote_head();
    assert_ne!(remote_before, remote_after);
    assert_eq!(
        git_in(&world.remote, &["rev-parse", &format!("{remote_after}^")]),
        remote_before
    );
    assert_eq!(
        git_in(
            &world.remote,
            &["show", "--format=", "--name-only", &remote_after]
        ),
        path
    );
    assert!(!world.remote_log().contains(&"Work in progress".to_owned()));
    assert_eq!(git_in(&root, &["rev-parse", "HEAD"]), head_before);
    assert_eq!(fs::read(&index).unwrap(), index_before);
    assert_eq!(
        fs::read_to_string(root.join("README.md")).unwrap(),
        "staged then edited\n"
    );
    assert_eq!(
        fs::read_to_string(root.join("untracked.txt")).unwrap(),
        "untracked edit\n"
    );
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    let repeated = sync_checkout(&root);
    assert_eq!(repeated.state, RegistrySyncState::Synced);
    assert!(!repeated.committed);
    assert_eq!(world.remote_head(), remote_after);
}

/// Git consumes the shebang itself. Git for Windows resolves it with its bundled
/// POSIX interpreter (HS2-CRYZFF); the tests never launch the absolute path.
fn write_git_hook(hooks: &Path, name: &str, body: &str) {
    write(hooks, name, &format!("#!/bin/sh\n{body}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(hooks.join(name), fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// This hook checks Git's executable shell-hook behavior on Unix. The transaction
/// and index assertions in the calling test run on every supported platform.
#[cfg(unix)]
fn install_scope_checking_pre_commit_hook(root: &Path) {
    let hooks = root.join(".git").join("hooks");
    git_in(root, &["config", "core.hooksPath", hooks.to_str().unwrap()]);
    write_git_hook(
        &hooks,
        "pre-commit",
        "paths=$(git diff --cached --name-only)\ncase \"$paths\" in .hotsheet2/groups/*.json) ;; *) echo \"unexpected hook scope\" >&2; exit 1 ;; esac\n",
    );
}

#[test]
fn hs2_hpp3gv_does_not_push_an_unpublished_merge_commit() {
    let (world, root) = World::new();
    git_in(&root, &["checkout", "-q", "-b", "side"]);
    let registry = GroupRegistry::for_checkout(&root);
    let (side, _, _) = registry.find_or_create("Side").unwrap();
    git_in(&root, &["checkout", "-q", "main"]);
    registry.find_or_create("Main").unwrap();
    let before = world.remote_head();
    // Pushed already; now merge the registry-only side branch.
    git_in(
        &root,
        &["merge", "-q", "--no-ff", "-m", "Merge side", "side"],
    );
    let local_merge = git_in(&root, &["rev-parse", "HEAD"]);
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Synced);
    assert_eq!(git_in(&root, &["rev-parse", "HEAD"]), local_merge);
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/main^"]),
        before
    );
    assert_eq!(
        git_in(
            &world.remote,
            &["show", "--format=", "--name-only", "refs/heads/main"]
        ),
        format!(".hotsheet2/groups/{side}.json")
    );
    assert!(!world.remote_log().contains(&"Merge side".to_owned()));
}

#[test]
fn hs2_hpp3gv_fast_forward_sends_only_the_inspected_oid_and_no_tags() {
    let (world, root) = World::new();
    let path = ".hotsheet2/groups/0123456789.json";
    write(&root, path, "{\"name\":\"Reviewed group\"}\n");
    git_in(&root, &["add", path]);
    git_in(&root, &["commit", "-q", "-m", "Reviewed group"]);
    let reviewed = git_in(&root, &["rev-parse", "HEAD"]);
    let checkout = Checkout::open(RegistryKind::Groups, &root).unwrap();
    let upstream = checkout.upstream().unwrap();

    git_in(&root, &["config", "push.followTags", "true"]);
    git_in(&root, &["tag", "-a", "fixture-tag", "-m", "fixture"]);
    write(&root, "README.md", "unpublished local edit\n");
    git_in(&root, &["commit", "-q", "-am", "Leave this code local"]);
    let newer = git_in(&root, &["rev-parse", "HEAD"]);
    let initial_remote = world.remote_head();
    git_in(&root, &["checkout", "-q", "-b", "unrelated"]);
    assert_eq!(
        checkout.push_verified(&upstream, &reviewed, 1).state,
        RegistrySyncState::Waiting
    );
    assert_eq!(world.remote_head(), initial_remote);
    git_in(&root, &["checkout", "-q", "main"]);
    assert_eq!(
        checkout.push_verified(&upstream, &reviewed, 1).state,
        RegistrySyncState::Synced
    );
    assert_eq!(world.remote_head(), reviewed);
    assert_eq!(git_in(&world.remote, &["tag", "--list"]), "");
    assert_eq!(git_in(&root, &["rev-parse", "HEAD"]), newer);
}

#[test]
fn hs2_hpp3gv_retries_a_stranded_group_commit_against_the_new_upstream() {
    let (world, root) = World::new();
    let other = world.clone("two");
    write(&other, "lib.rs", "theirs\n");
    git_in(&other, &["add", "lib.rs"]);
    git_in(&other, &["commit", "-q", "-m", "Their code"]);
    git_in(&other, &["push", "-q"]);
    let theirs = world.remote_head();

    // A previous write made a local commit while the remote was unreachable.
    let missing = world.dir.path().join("offline.git");
    git_in(
        &root,
        &["remote", "set-url", "origin", missing.to_str().unwrap()],
    );
    GroupRegistry::for_checkout(&root)
        .find_or_create("Sprint")
        .unwrap();
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Failed, "{status:?}");
    assert!(status.committed);
    assert_eq!(world.remote_head(), theirs);
    git_in(
        &root,
        &[
            "remote",
            "set-url",
            "origin",
            world.remote.to_str().unwrap(),
        ],
    );
    // The automatic pass independently publishes the registry change over their code,
    // then drops the local duplicate (HS2-JV4N4M, tests/jv4n4m_tests.rs).
    let local = git_in(&root, &["rev-parse", "HEAD"]);
    let status = sync_checkout(&root);
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert_ne!(git_in(&root, &["rev-parse", "HEAD"]), local);
    assert_eq!(git_in(&root, &["rev-parse", "HEAD"]), world.remote_head());
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/main^"]),
        theirs
    );
    assert_eq!(
        git_in(&world.remote, &["show", "refs/heads/main:lib.rs"]),
        "theirs"
    );
    let latest = world.remote_head();
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Synced);
    assert_eq!(world.remote_head(), latest);
}

#[test]
fn hs2_hpp3gv_recovers_the_first_write_after_a_remote_advance() {
    let (world, root) = World::new();
    let peer = world.clone("peer");
    write(&peer, "README.md", "further upstream work\n");
    git_in(&peer, &["commit", "-q", "-am", "Remote code"]);
    git_in(&peer, &["push", "-q"]);
    let parent = world.remote_head();
    assert_ne!(git_in(&root, &["rev-parse", "origin/main"]), parent);
    GroupRegistry::for_checkout(&root)
        .find_or_create("Sprint")
        .unwrap();
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(status.committed);
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/main^"]),
        parent
    );
    assert_eq!(
        git_in(&world.remote, &["show", "refs/heads/main:README.md"]),
        "further upstream work"
    );
}

#[test]
fn hs2_hpp3gv_offline_group_write_publishes_once_after_reconnect() {
    let (world, root) = World::new();
    write(&root, "README.md", "private code\n");
    git_in(&root, &["commit", "-q", "-am", "Private code"]);
    let head = git_in(&root, &["rev-parse", "HEAD"]);
    let before = world.remote_head();
    let missing = world.dir.path().join("offline.git");
    git_in(
        &root,
        &["remote", "set-url", "origin", missing.to_str().unwrap()],
    );
    let registry = GroupRegistry::for_checkout(&root);
    let (id, _, _) = registry.find_or_create("Offline group").unwrap();
    assert_eq!(
        registry.name(&id).unwrap().as_deref(),
        Some("Offline group")
    );
    assert_eq!(read_status(&root).unwrap().state, RegistrySyncState::Failed);
    assert_eq!(world.remote_head(), before);
    git_in(
        &root,
        &[
            "remote",
            "set-url",
            "origin",
            world.remote.to_str().unwrap(),
        ],
    );
    let status = sync_checkout(&root);
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(status.committed);
    let pushed = world.remote_head();
    assert_ne!(pushed, before);
    assert_eq!(git_in(&root, &["rev-parse", "HEAD"]), head);
    assert!(!sync_checkout(&root).committed);
    assert_eq!(world.remote_head(), pushed);
    git_in(
        &root,
        &["remote", "set-url", "origin", missing.to_str().unwrap()],
    );
    let offline_with_no_pending_change = sync_checkout(&root);
    assert_eq!(
        offline_with_no_pending_change.state,
        RegistrySyncState::Synced,
        "{offline_with_no_pending_change:?}"
    );
    assert!(!offline_with_no_pending_change.committed);
}

#[cfg(unix)]
#[test]
fn hs2_hpp3gv_rebuilds_after_another_group_wins_the_remote_ref_race() {
    let (world, mine) = World::new();
    let peer = world.clone("peer");
    let peer_path = ".hotsheet2/groups/0123456789.json";
    write(&peer, peer_path, "{\"name\":\"Peer group\"}\n");
    git_in(&peer, &["add", peer_path]);
    git_in(&peer, &["commit", "-q", "-m", "Peer group before race"]);
    let peer_commit = git_in(&peer, &["rev-parse", "HEAD"]);
    write(&mine, "README.md", "unpublished code\n");
    git_in(&mine, &["commit", "-q", "-am", "Local code"]);
    let local = git_in(&mine, &["rev-parse", "HEAD"]);
    let hooks = mine.join(".git").join("hooks");
    git_in(
        &mine,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    // The peer pushes after the first push has negotiated with the remote.
    // In the retry the sentinel prevents the hook from moving the ref twice.
    write_git_hook(
        &hooks,
        "pre-push",
        &format!(
            "set -eu\nif [ ! -f \"$0.once\" ]; then\n  touch \"$0.once\"\n  unset GIT_DIR GIT_COMMON_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX\n  git -C '{}' push --quiet\nfi\n",
            peer.display()
        ),
    );
    let registry = GroupRegistry::for_checkout(&mine);
    let (id, _, _) = registry.find_or_create("Local group").unwrap();
    let status = read_status(&mine).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(hooks.join("pre-push.once").exists());
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/main^"]),
        peer_commit
    );
    assert_eq!(git_in(&mine, &["rev-parse", "HEAD"]), local);
    let published = git_in(
        &world.remote,
        &[
            "ls-tree",
            "-r",
            "--name-only",
            "refs/heads/main",
            ".hotsheet2/groups",
        ],
    );
    assert!(published.lines().any(|path| path == peer_path));
    assert!(
        published
            .lines()
            .any(|path| path == format!(".hotsheet2/groups/{id}.json"))
    );
}

#[test]
fn hs2_9egwc4_a_failing_hook_leaves_the_commit_local_and_never_skips_hooks() {
    let (world, root) = World::new();
    let hooks = root.join(".git/hooks");
    write_git_hook(
        &hooks,
        "pre-push",
        "echo 'gate refused this push' >&2\nexit 1\n",
    );
    let before = world.remote_head();
    GroupRegistry::for_checkout(&root)
        .find_or_create("Sprint")
        .unwrap();
    assert_eq!(subjects(&root)[0], "Create group Sprint");
    assert_eq!(world.remote_head(), before);
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Failed, "{status:?}");
    assert!(
        status.detail.contains("gate refused this push"),
        "{status:?}"
    );
    // The next pass retries; once the hook passes, the commit is published.
    fs::remove_file(hooks.join("pre-push")).unwrap();
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Synced);
    assert_eq!(world.remote_log()[0], "Create group Sprint");
}

#[test]
fn hs2_9egwc4_a_failing_commit_hook_keeps_the_entry_and_retries() {
    let (world, root) = World::new();
    let other = world.clone("two");
    let hooks = root.join(".git/hooks");
    write_git_hook(
        &hooks,
        "pre-commit",
        "echo 'format check failed' >&2\nexit 1\n",
    );
    let registry = GroupRegistry::for_checkout(&root);
    let (id, _, _) = registry.find_or_create("Sprint").unwrap();
    assert_eq!(registry.name(&id).unwrap().as_deref(), Some("Sprint"));
    assert_eq!(subjects(&root), ["Seed"]);
    let status = read_status(&root).unwrap();
    assert_eq!(status.state, RegistrySyncState::Failed, "{status:?}");
    assert!(status.detail.contains("format check failed"), "{status:?}");
    // A pass while the hook still refuses still shows groups other clones published.
    let (theirs, _, _) = GroupRegistry::for_checkout(&other)
        .find_or_create("Elsewhere")
        .unwrap();
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Failed);
    assert_eq!(
        registry.name(&theirs).unwrap().as_deref(),
        Some("Elsewhere")
    );
    // Hook fixed and the user pulled: the retry commits and publishes.
    fs::remove_file(hooks.join("pre-commit")).unwrap();
    git_in(&root, &["pull", "-q", "--ff-only"]);
    let status = sync_checkout(&root);
    assert_eq!(
        (status.state, status.committed),
        (RegistrySyncState::Synced, true)
    );
    assert_eq!(subjects(&root)[0], PENDING_COMMIT_MESSAGE);
}

#[test]
fn hs2_9egwc4_busy_git_states_wait_and_the_next_pass_commits() {
    let (world, root) = World::new();
    let registry = GroupRegistry::for_checkout(&root);
    let git_dir = PathBuf::from(git_in(&root, &["rev-parse", "--absolute-git-dir"]));
    for (marker, what) in [
        ("MERGE_HEAD", "merge"),
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ] {
        let path = git_dir.join(marker);
        if marker.starts_with("rebase") {
            fs::create_dir(&path).unwrap();
        } else {
            fs::write(&path, format!("{}\n", world.remote_head())).unwrap();
        }
        registry
            .find_or_create(&format!("During {marker}"))
            .unwrap();
        let status = read_status(&root).unwrap();
        assert_eq!(status.state, RegistrySyncState::Waiting, "{marker}");
        assert!(status.detail.contains(what), "{status:?}");
        assert_eq!(subjects(&root), ["Seed"], "{marker}");
        if path.is_dir() {
            fs::remove_dir(&path).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
    }
    // Detached HEAD waits too.
    git_in(&root, &["checkout", "-q", "--detach"]);
    registry.find_or_create("Detached").unwrap();
    assert_eq!(
        read_status(&root).unwrap().state,
        RegistrySyncState::Waiting
    );
    git_in(&root, &["checkout", "-q", "main"]);
    // Every write made while busy goes out in one retry commit.
    let status = sync_checkout(&root);
    assert_eq!(
        (status.state, status.committed),
        (RegistrySyncState::Synced, true)
    );
    assert_eq!(
        git_in(&root, &["show", "--name-only", "--format=", "HEAD"])
            .lines()
            .count(),
        6
    );
    assert_eq!(world.remote_log()[0], PENDING_COMMIT_MESSAGE);
}

#[test]
fn hs2_9egwc4_non_git_and_ignored_checkouts_are_untracked() {
    let dir = tempfile::tempdir().unwrap();
    let registry = GroupRegistry::for_checkout(dir.path());
    registry.find_or_create("Loose").unwrap();
    assert_eq!(
        read_status(dir.path()),
        None,
        "no status for an unpublished registry"
    );
    assert_eq!(
        publish(dir.path(), None).state,
        RegistrySyncState::Untracked
    );
    assert!(!RegistrySyncState::Untracked.needs_attention());

    let (_world, root) = World::new();
    // A status left from when the registry was published is dropped once it is ignored.
    GroupRegistry::for_checkout(&root)
        .find_or_create("Published")
        .unwrap();
    assert!(read_status(&root).is_some());
    write(&root, ".gitignore", "/.hotsheet2/\n");
    git_in(
        &root,
        &["commit", "-q", "-am", "Ignore everything Hot Sheet"],
    );
    GroupRegistry::for_checkout(&root)
        .find_or_create("Hidden")
        .unwrap();
    assert_eq!(read_status(&root), None);
    let status = sync_checkout(&root);
    assert_eq!(status.state, RegistrySyncState::Untracked, "{status:?}");
    assert!(status.detail.contains("ignores"), "{status:?}");
    assert_eq!(subjects(&root)[0], "Ignore everything Hot Sheet");
}

/// HS2-1CWD0H: a listener hears each change of recorded state once, from a write and from
/// sync passes, and never a repeat of the same state; dropping its guard stops it.
#[test]
fn hs2_1cwd0h_listeners_hear_each_state_change_once_and_not_repeats() {
    let (_world, root) = World::new();
    let heard: Arc<Mutex<Vec<Option<RegistrySyncState>>>> = Arc::default();
    let listener = {
        let heard = Arc::clone(&heard);
        let root = root.clone();
        // Other tests record statuses concurrently in this process; keep this checkout's.
        on_status_change(move |changed, state| {
            if changed == root {
                heard.lock().unwrap().push(state);
            }
        })
    };
    let take = || std::mem::take(&mut *heard.lock().unwrap());

    let hooks = root.join(".git/hooks");
    write_git_hook(
        &hooks,
        "pre-push",
        "echo 'gate refused this push' >&2\nexit 1\n",
    );
    let registry = GroupRegistry::for_checkout(&root);
    registry.find_or_create("Sprint").unwrap();
    assert_eq!(take(), [Some(RegistrySyncState::Failed)]);
    // Failing again, on a pass and on another write, is no change.
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Failed);
    registry.find_or_create("Later").unwrap();
    assert_eq!(take(), []);
    // A recovery by a sync pass is a change; a further synced pass is not.
    fs::remove_file(hooks.join("pre-push")).unwrap();
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Synced);
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Synced);
    assert_eq!(take(), [Some(RegistrySyncState::Synced)]);
    // Once the registry is ignored its status disappears, which is a change too.
    write(&root, ".gitignore", "/.hotsheet2/\n");
    git_in(&root, &["commit", "-q", "-am", "Ignore Hot Sheet"]);
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Untracked);
    assert_eq!(sync_checkout(&root).state, RegistrySyncState::Untracked);
    assert_eq!(take(), [None]);

    // After the guard drops, a change is not heard.
    drop(listener);
    write(&root, ".gitignore", "/.hotsheet2/*\n!/.hotsheet2/groups/\n");
    git_in(&root, &["commit", "-q", "-am", "Publish groups again"]);
    assert_ne!(sync_checkout(&root).state, RegistrySyncState::Untracked);
    assert!(read_status(&root).is_some());
    assert_eq!(take(), []);
}

#[test]
fn hs2_1cwd0h_state_names_match_their_serialized_form() {
    use RegistrySyncState::{Blocked, Failed, LocalOnly, Synced, Untracked, Waiting};
    for state in [Synced, LocalOnly, Waiting, Blocked, Failed, Untracked] {
        assert_eq!(
            serde_json::to_value(state).unwrap(),
            serde_json::Value::String(state.as_str().into())
        );
    }
}

#[test]
fn hs2_9egwc4_a_burst_of_background_writes_is_one_commit() {
    assert_eq!(
        coalesced_message(RegistryKind::Groups, &[]),
        PENDING_COMMIT_MESSAGE
    );
    assert_eq!(
        coalesced_message(RegistryKind::Groups, &["one".into()]),
        "one"
    );
    assert_eq!(
        coalesced_message(
            RegistryKind::Groups,
            &["one".into(), "two".into(), "three".into()]
        ),
        "one (+2 more)"
    );
    let (world, root) = World::new();
    // A private committer, so the process-wide mode of other tests is untouched.
    let background: &'static Background = Box::leak(Box::new(Background {
        state: Mutex::new(BackgroundState::default()),
        changed: Condvar::new(),
    }));
    std::thread::spawn(move || background.work());
    // Write three entries directly, announcing each like the registry does.
    for name in ["Alpha", "Beta", "Gamma"] {
        let id = hotsheet_model::new_group_id();
        write(
            &root,
            &format!(".hotsheet2/groups/{id}.json"),
            &format!("{{\n  \"name\": \"{name}\"\n}}\n"),
        );
        background.submit(RegistryKind::Groups, &root, &format!("Create group {name}"));
    }
    background.flush();
    assert_eq!(subjects(&root)[0], "Create group Alpha (+2 more)");
    assert_eq!(subjects(&root).len(), 2);
    assert_eq!(world.remote_log()[0], "Create group Alpha (+2 more)");
    // An empty flush returns at once, and a later burst is its own commit.
    background.flush();
    let id = hotsheet_model::new_group_id();
    write(
        &root,
        &format!(".hotsheet2/groups/{id}.json"),
        "{\"name\":\"Delta\"}\n",
    );
    background.submit(RegistryKind::Groups, &root, "Create group Delta");
    background.flush();
    assert_eq!(subjects(&root)[0], "Create group Delta");
}

#[test]
fn hs2_9egwc4_upstream_changes_arrive_through_the_overlay_and_local_edits_win() {
    let (world, mine) = World::new();
    let theirs = world.clone("two");
    let shared = GroupRegistry::for_checkout(&mine)
        .find_or_create("Shared")
        .unwrap()
        .0;
    git_in(&theirs, &["pull", "-q"]);
    // Elsewhere: a new group, and a rename of the shared one.
    let their_registry = GroupRegistry::for_checkout(&theirs);
    let (created, _, _) = their_registry.find_or_create("From elsewhere").unwrap();
    their_registry.set_name(&shared, "Shared renamed").unwrap();
    assert_eq!(
        world.remote_log()[0],
        format!("Rename group {shared} to Shared renamed")
    );

    // Before a sync pass this checkout knows neither change.
    let registry = GroupRegistry::for_checkout(&mine);
    assert_eq!(registry.name(&created).unwrap(), None);
    // A pass fetches and shows both, without moving the branch or the working tree.
    let head = git_in(&mine, &["rev-parse", "HEAD"]);
    assert_eq!(sync_checkout(&mine).state, RegistrySyncState::Synced);
    assert_eq!(git_in(&mine, &["rev-parse", "HEAD"]), head);
    assert_eq!(git_in(&mine, &["status", "--porcelain"]), "");
    let names = registry.names().unwrap();
    assert_eq!(names[&created], "From elsewhere");
    assert_eq!(names[&shared], "Shared renamed");
    assert_eq!(
        registry.name(&created).unwrap().as_deref(),
        Some("From elsewhere")
    );
    // Find-or-create sees the upstream group instead of making a duplicate.
    assert_eq!(
        registry.find_or_create("from ELSEWHERE").unwrap(),
        (created.clone(), "From elsewhere".into(), false)
    );

    // A conflicting local rename wins for this checkout, while publication preserves
    // the upstream version and leaves the local branch and file available for resolution.
    let remote_before = world.remote_head();
    registry.set_name(&shared, "Ours").unwrap();
    assert_eq!(registry.names().unwrap()[&shared], "Ours");
    assert_eq!(
        read_status(&mine).unwrap().state,
        RegistrySyncState::Blocked
    );
    let retry = sync_checkout(&mine);
    assert_eq!(retry.state, RegistrySyncState::Blocked);
    assert!(retry.detail.contains("also changed upstream"), "{retry:?}");
    assert_eq!(registry.names().unwrap()[&shared], "Ours");
    assert_eq!(registry.names().unwrap()[&created], "From elsewhere");
    assert_eq!(git_in(&mine, &["rev-parse", "HEAD"]), head);
    assert_eq!(world.remote_head(), remote_before);
}

#[test]
fn hs2_hpp3gv_preserves_independent_remote_groups_and_shows_later_edits() {
    let (world, mine) = World::new();
    let theirs = world.clone("two");
    write(&mine, "README.md", "unpublished code\n");
    git_in(&mine, &["commit", "-q", "-am", "Local code"]);
    let local = GroupRegistry::for_checkout(&mine);
    let remote = GroupRegistry::for_checkout(&theirs);
    let (remote_id, _, _) = remote.find_or_create("Elsewhere").unwrap();
    let remote_before = world.remote_head();
    let (local_id, _, _) = local.find_or_create("Mine").unwrap();
    assert_eq!(read_status(&mine).unwrap().state, RegistrySyncState::Synced);
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/main^"]),
        remote_before
    );
    assert_eq!(local.names().unwrap()[&remote_id], "Elsewhere");

    git_in(&theirs, &["pull", "-q", "--ff-only"]);
    remote.set_name(&local_id, "Renamed elsewhere").unwrap();
    let renamed = world.remote_head();
    assert_eq!(sync_checkout(&mine).state, RegistrySyncState::Synced);
    assert_eq!(
        local.name(&local_id).unwrap().as_deref(),
        Some("Renamed elsewhere")
    );
    assert_eq!(world.remote_head(), renamed);
    remote.remove(&local_id).unwrap();
    let removed = world.remote_head();
    assert_eq!(sync_checkout(&mine).state, RegistrySyncState::Synced);
    assert_eq!(local.name(&local_id).unwrap(), None);
    assert!(!local.names().unwrap().contains_key(&local_id));
    assert!(
        entry_path(&mine, &local_id).exists(),
        "the local worktree was untouched"
    );
    assert_eq!(world.remote_head(), removed);
}

#[test]
fn hs2_9egwc4_a_fresh_clone_sees_upstream_groups_and_then_its_own_pull_clears_the_overlay() {
    let (world, origin) = World::new();
    let fresh = world.clone("fresh");
    let (id, _, _) = GroupRegistry::for_checkout(&origin)
        .find_or_create("Arrived")
        .unwrap();
    // The fresh clone has no registry directory at all yet.
    fs::create_dir_all(fresh.join(".hotsheet2")).unwrap();
    let registry = GroupRegistry::for_checkout(&fresh);
    assert!(registry.names().unwrap().is_empty());
    sync_checkout(&fresh);
    assert_eq!(registry.names().unwrap()[&id], "Arrived");
    git_in(&fresh, &["pull", "-q", "--ff-only"]);
    assert_eq!(sync_checkout(&fresh).state, RegistrySyncState::Synced);
    assert!(!fresh.join(GROUP_REMOTE_OVERLAY_FILE).exists());
    assert_eq!(registry.names().unwrap()[&id], "Arrived");
    // An overlay entry for an id with a hand-made local file does not apply once the file
    // differs from what the overlay recorded.
    write(
        &fresh,
        GROUP_REMOTE_OVERLAY_FILE,
        &format!("{{\"entries\":{{\"{id}\":{{\"name\":\"Stale\",\"local\":null}}}}}}"),
    );
    assert_eq!(registry.names().unwrap()[&id], "Arrived");
    // A corrupt overlay is ignored.
    write(&fresh, GROUP_REMOTE_OVERLAY_FILE, "{ not json");
    assert_eq!(registry.names().unwrap()[&id], "Arrived");
}

// ---- HS2-2WFGAS: deleting a group this checkout knows only from upstream -----------------

/// Another clone creates a group and publishes it; this checkout, now behind, sees it only
/// through the overlay.
fn upstream_only_group(world: &World, mine: &Path, name: &str) -> (PathBuf, String) {
    let theirs = world.clone(&format!("theirs-{}", name.len()));
    let (id, _, _) = GroupRegistry::for_checkout(&theirs)
        .find_or_create(name)
        .unwrap();
    assert_eq!(world.remote_log()[0], format!("Create group {name}"));
    sync_checkout(mine);
    assert_eq!(
        GroupRegistry::for_checkout(mine).names().unwrap()[&id],
        name
    );
    assert!(
        !mine
            .join(".hotsheet2/groups")
            .join(format!("{id}.json"))
            .exists()
    );
    (theirs, id)
}

#[test]
fn hs2_hpp3gv_an_upstream_only_group_deletes_without_pulling() {
    let (world, mine) = World::new();
    let (theirs, id) = upstream_only_group(&world, &mine, "Duplicate");
    let registry = GroupRegistry::for_checkout(&mine);

    // Deleting it reports the name it had and hides it at once.
    assert_eq!(registry.remove(&id).unwrap().as_deref(), Some("Duplicate"));
    assert!(!registry.names().unwrap().contains_key(&id));
    assert_eq!(registry.name(&id).unwrap(), None);
    let status = read_status(&mine).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(status.committed);
    assert!(removed_entries(&mine).is_empty());
    // Deleting again is a no-op, and a later pass, still behind, does not bring it back.
    assert_eq!(registry.remove(&id).unwrap(), None);
    sync_checkout(&mine);
    assert!(!registry.names().unwrap().contains_key(&id));
    // Find-or-create by the same name makes a new group rather than reviving it.
    let (fresh, _, created) = registry.find_or_create("Duplicate").unwrap();
    assert!(created);
    assert_ne!(fresh, id);
    registry.remove(&fresh).unwrap();

    git_in(&mine, &["pull", "-q", "--ff-only"]);
    let entry = mine.join(".hotsheet2/groups").join(format!("{id}.json"));
    assert!(!entry.exists());
    assert!(!mine.join(GROUP_REMOVED_FILE).exists());
    assert_eq!(git_in(&mine, &["status", "--porcelain"]), "");
    let tracked = git_in(&mine, &["ls-files", ".hotsheet2/groups"]);
    assert!(
        !tracked.contains(&id),
        "the deletion is committed: {tracked}"
    );

    // Once published, the other clone loses the group too.
    git_in(&theirs, &["pull", "-q", "--ff-only"]);
    assert!(
        !GroupRegistry::for_checkout(&theirs)
            .names()
            .unwrap()
            .contains_key(&id)
    );
}

#[test]
fn hs2_hpp3gv_pending_upstream_removal_never_crosses_a_branch_switch() {
    let (world, mine) = World::new();
    let (theirs, id) = upstream_only_group(&world, &mine, "Two branches");
    git_in(
        &theirs,
        &["push", "-q", "origin", "HEAD:refs/heads/peer-branch"],
    );
    git_in(&mine, &["fetch", "-q", "origin"]);
    let offline = world.dir.path().join("offline.git");
    fs::rename(&world.remote, &offline).unwrap();
    let registry = GroupRegistry::for_checkout(&mine);
    assert_eq!(
        registry.remove(&id).unwrap().as_deref(),
        Some("Two branches")
    );
    assert!(removed_entries(&mine).contains_key(&id));
    assert_eq!(read_status(&mine).unwrap().state, RegistrySyncState::Failed);

    git_in(&mine, &["checkout", "-q", "-b", "peer-branch"]);
    git_in(
        &mine,
        &["branch", "--set-upstream-to", "origin/peer-branch"],
    );
    assert!(!removed_entries(&mine).contains_key(&id));
    assert_eq!(
        registry.name(&id).unwrap(),
        None,
        "cached main names stay on main"
    );
    fs::rename(offline, &world.remote).unwrap();
    let peer = git_in(&world.remote, &["rev-parse", "refs/heads/peer-branch"]);
    assert_eq!(sync_checkout(&mine).state, RegistrySyncState::Synced);
    assert_eq!(registry.name(&id).unwrap().as_deref(), Some("Two branches"));
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/peer-branch"]),
        peer
    );

    git_in(&mine, &["checkout", "-q", "main"]);
    assert!(removed_entries(&mine).contains_key(&id));
    let status = sync_checkout(&mine);
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(status.committed);
    assert!(removed_entries(&mine).is_empty());
    assert_eq!(registry.name(&id).unwrap(), None);
    assert_eq!(
        git_in(&world.remote, &["rev-parse", "refs/heads/peer-branch"]),
        peer
    );
}

#[test]
fn hs2_hpp3gv_pending_upstream_removal_refuses_a_same_name_entry_edit() {
    let (world, mine) = World::new();
    let (theirs, id) = upstream_only_group(&world, &mine, "Settled name");
    let offline = world.dir.path().join("offline.git");
    fs::rename(&world.remote, &offline).unwrap();
    let registry = GroupRegistry::for_checkout(&mine);
    assert_eq!(
        registry.remove(&id).unwrap().as_deref(),
        Some("Settled name")
    );
    fs::rename(offline, &world.remote).unwrap();

    let path = format!(".hotsheet2/groups/{id}.json");
    write(
        &theirs,
        &path,
        "{\"name\":\"Settled name\",\"future_field\":true}\n",
    );
    git_in(&theirs, &["commit", "-q", "-am", "Edit the same group"]);
    git_in(&theirs, &["push", "-q"]);
    let peer = world.remote_head();
    let result = sync_checkout(&mine);
    assert_eq!(result.state, RegistrySyncState::Blocked, "{result:?}");
    assert!(
        result.detail.contains("also changed upstream"),
        "{result:?}"
    );
    assert!(removed_entries(&mine).contains_key(&id));
    assert_eq!(world.remote_head(), peer);
}

#[test]
fn hs2_hpp3gv_pending_removal_preserves_an_identical_blob_restored_upstream() {
    let (world, mine) = World::new();
    let (theirs, id) = upstream_only_group(&world, &mine, "Restored group");
    let offline = world.dir.path().join("offline.git");
    fs::rename(&world.remote, &offline).unwrap();
    let registry = GroupRegistry::for_checkout(&mine);
    assert_eq!(
        registry.remove(&id).unwrap().as_deref(),
        Some("Restored group")
    );
    fs::rename(offline, &world.remote).unwrap();

    let path = format!(".hotsheet2/groups/{id}.json");
    let original = fs::read(theirs.join(&path)).unwrap();
    GroupRegistry::for_checkout(&theirs).remove(&id).unwrap();
    fs::write(theirs.join(&path), original).unwrap();
    git_in(&theirs, &["add", &path]);
    git_in(
        &theirs,
        &["commit", "-q", "-m", "Restore the same group entry"],
    );
    git_in(&theirs, &["push", "-q"]);
    let restored = world.remote_head();
    assert_eq!(sync_checkout(&mine).state, RegistrySyncState::Blocked);
    assert!(removed_entries(&mine).contains_key(&id));
    assert_eq!(world.remote_head(), restored);
}

#[test]
fn hs2_hpp3gv_restored_group_can_be_explicitly_deleted_again() {
    let (world, mine) = World::new();
    let registry = GroupRegistry::for_checkout(&mine);
    let (id, _, _) = registry.find_or_create("Restorable group").unwrap();
    let path = format!(".hotsheet2/groups/{id}.json");
    let original = fs::read(mine.join(&path)).unwrap();
    let peer = world.clone("peer");
    write(&mine, "README.md", "unpublished change\n");
    git_in(&mine, &["commit", "-q", "-am", "Leave this local"]);
    assert_eq!(
        registry.remove(&id).unwrap().as_deref(),
        Some("Restorable group")
    );
    assert_eq!(read_status(&mine).unwrap().state, RegistrySyncState::Synced);
    git_in(&peer, &["pull", "-q", "--ff-only"]);
    fs::create_dir_all(peer.join(GROUP_REGISTRY_DIR)).unwrap();
    fs::write(peer.join(&path), original).unwrap();
    git_in(&peer, &["add", &path]);
    git_in(&peer, &["commit", "-q", "-m", "Restore the group"]);
    git_in(&peer, &["push", "-q"]);
    assert_eq!(sync_checkout(&mine).state, RegistrySyncState::Synced);
    assert_eq!(
        registry.name(&id).unwrap().as_deref(),
        Some("Restorable group")
    );

    assert_eq!(
        registry.remove(&id).unwrap().as_deref(),
        Some("Restorable group")
    );
    let status = read_status(&mine).unwrap();
    assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    assert!(status.committed);
    assert_eq!(
        git_in(&world.remote, &["ls-tree", "refs/heads/main", "--", &path]),
        ""
    );
}

#[test]
fn hs2_hpp3gv_legacy_deletion_is_held_until_an_explicit_retry() {
    let (world, mine) = World::new();
    let (_theirs, id) = upstream_only_group(&world, &mine, "Legacy held");
    write(
        &mine,
        GROUP_REMOVED_FILE,
        &format!("{{\"{id}\":\"Legacy held\"}}\n"),
    );
    let original = world.remote_head();
    let registry = GroupRegistry::for_checkout(&mine);
    let held = sync_checkout(&mine);
    assert_eq!(held.state, RegistrySyncState::Blocked, "{held:?}");
    assert!(held.detail.contains("no recorded branch"));
    assert_eq!(registry.name(&id).unwrap().as_deref(), Some("Legacy held"));
    assert_eq!(world.remote_head(), original);

    assert_eq!(
        registry.remove(&id).unwrap().as_deref(),
        Some("Legacy held")
    );
    assert_eq!(read_status(&mine).unwrap().state, RegistrySyncState::Synced);
    assert_ne!(world.remote_head(), original);
    assert!(!mine.join(GROUP_REMOVED_FILE).exists());
}

#[test]
fn hs2_2wfgas_a_removal_is_forgotten_when_upstream_drops_the_entry_or_it_is_named_again() {
    let (world, mine) = World::new();
    let (theirs, id) = upstream_only_group(&world, &mine, "Dropped");
    let registry = GroupRegistry::for_checkout(&mine);
    registry.remove(&id).unwrap();
    // The other clone deletes it as well; the next fetch forgets this removal.
    GroupRegistry::for_checkout(&theirs).remove(&id).unwrap();
    sync_checkout(&mine);
    assert!(removed_entries(&mine).is_empty());
    assert!(!mine.join(GROUP_REMOVED_FILE).exists());
    assert!(!registry.names().unwrap().contains_key(&id));

    // Naming a removed id again keeps it.
    let (_, other) = upstream_only_group(&world, &mine, "Named again");
    registry.remove(&other).unwrap();
    assert!(!registry.names().unwrap().contains_key(&other));
    registry.set_name(&other, "Named again").unwrap();
    assert!(removed_entries(&mine).is_empty());
    assert_eq!(registry.names().unwrap()[&other], "Named again");
}

// ---- HS2-NM6E27: concurrent Git work in one repository ----------------------------------

/// Write a new registry entry file directly, as the registry does before it publishes.
fn write_entry(root: &Path, name: &str) {
    let id = hotsheet_model::new_group_id();
    write(
        root,
        &format!(".hotsheet2/groups/{id}.json"),
        &format!("{{\n  \"name\": \"{name}\"\n}}\n"),
    );
}

/// A pre-commit hook that counts its runs in `counter` and refuses every commit.
fn refusing_hook(root: &Path, counter: &Path) {
    write_git_hook(
        &root.join(".git/hooks"),
        "pre-commit",
        &format!(
            "echo ran >> '{}'\necho 'synthetic hook refused the commit' >&2\nexit 1\n",
            counter.display()
        ),
    );
}

/// Publishes, sync passes, and Hot Sheet's own status and diff reads overlap in one
/// checkout; every publication succeeds and the remote ends with every entry.
#[test]
fn hs2_nm6e27_overlapping_publish_sync_and_status_reads_all_succeed() {
    use std::sync::atomic::AtomicBool;
    let (world, root) = World::new();
    let done = Arc::new(AtomicBool::new(false));
    let syncer = {
        let (root, done) = (root.clone(), Arc::clone(&done));
        std::thread::spawn(move || {
            let mut statuses = Vec::new();
            while !done.load(Ordering::Relaxed) {
                statuses.push(sync_checkout(&root));
            }
            statuses
        })
    };
    let reader = {
        let (root, done) = (root.clone(), Arc::clone(&done));
        std::thread::spawn(move || {
            let mut reads = 0_u32;
            while !done.load(Ordering::Relaxed) {
                crate::repository_status::snapshot(&root).unwrap();
                let diff = crate::git::command()
                    .arg("-C")
                    .arg(&root)
                    .args(["diff", "--stat"])
                    .output()
                    .unwrap();
                assert!(diff.status.success());
                reads += 1;
            }
            reads
        })
    };
    let mut published = Vec::new();
    for round in 0..12 {
        write_entry(&root, &format!("Group {round}"));
        published.push(publish(&root, Some(&format!("Create group {round}"))));
    }
    done.store(true, Ordering::Relaxed);
    let synced = syncer.join().unwrap();
    assert!(reader.join().unwrap() > 0);
    for status in published.iter().chain(&synced) {
        assert_eq!(status.state, RegistrySyncState::Synced, "{status:?}");
    }
    // A sync pass may commit an entry before its own publish does; together they commit
    // every entry, each once.
    let commits = published
        .iter()
        .chain(&synced)
        .filter(|s| s.committed)
        .count();
    assert_eq!(commits, 12);
    let last = sync_checkout(&root);
    assert_eq!(last.state, RegistrySyncState::Synced, "{last:?}");
    assert_eq!(ahead(&root), 0);
    assert_eq!(world.remote_log().len(), 13);
    assert_eq!(git_in(&root, &["status", "--porcelain", ".hotsheet2"]), "");
}

/// A fresh `index.lock` another program holds is waited out, and the commit lands once it
/// is released.
#[test]
fn hs2_nm6e27_a_live_index_lock_is_waited_out() {
    let (world, root) = World::new();
    let lock = root.join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    let releaser = {
        let lock = lock.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            fs::remove_file(lock).unwrap();
        })
    };
    write_entry(&root, "Sprint");
    let status = publish(&root, Some("Create group Sprint"));
    releaser.join().unwrap();
    assert_eq!(
        (status.state, status.committed),
        (RegistrySyncState::Synced, true),
        "{status:?}"
    );
    assert_eq!(world.remote_log()[0], "Create group Sprint");
}

/// A stale `index.lock` (a crashed Git) is reported at once with its age and never
/// removed; once the user removes it, the next pass commits.
#[test]
fn hs2_nm6e27_a_stale_index_lock_is_reported_at_once_and_kept() {
    let (_world, root) = World::new();
    let lock = root.join(".git/index.lock");
    fs::File::create(&lock)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(2 * 60 * 60))
        .unwrap();
    write_entry(&root, "Sprint");
    let started = Instant::now();
    let status = publish(&root, Some("Create group Sprint"));
    assert!(started.elapsed() < Duration::from_secs(2), "no retries");
    assert_eq!(status.state, RegistrySyncState::Failed, "{status:?}");
    assert!(status.detail.contains("index.lock"), "{status:?}");
    assert!(status.detail.contains("120 minutes old"), "{status:?}");
    assert!(lock.exists(), "a lock is never removed");
    assert_eq!(subjects(&root), ["Seed"]);
    fs::remove_file(&lock).unwrap();
    let status = sync_checkout(&root);
    assert_eq!(
        (status.state, status.committed),
        (RegistrySyncState::Synced, true)
    );
}

/// A refusing hook is reported with its own message after one attempt, even while a
/// concurrent reader runs, and is never retried as if it were lock contention.
#[test]
fn hs2_nm6e27_a_refusing_hook_reports_its_message_without_retrying() {
    let (_world, root) = World::new();
    let counter = root.join(".git/hook-runs");
    refusing_hook(&root, &counter);
    write_entry(&root, "Sprint");
    let reader = {
        let root = root.clone();
        std::thread::spawn(move || {
            for _ in 0..20 {
                crate::repository_status::snapshot(&root).unwrap();
            }
        })
    };
    let status = publish(&root, Some("Create group Sprint"));
    reader.join().unwrap();
    assert_eq!(status.state, RegistrySyncState::Failed, "{status:?}");
    assert!(
        status
            .detail
            .starts_with("could not commit the group registry: "),
        "{status:?}"
    );
    assert!(
        status.detail.contains("synthetic hook refused the commit"),
        "{status:?}"
    );
    assert!(!status.detail.contains("index.lock"), "{status:?}");
    assert_eq!(fs::read_to_string(&counter).unwrap().lines().count(), 1);
}

/// The retry policy across its transitions: a released lock is retried with doubling,
/// bounded waits; a lock still held after every retry, a failure without a lock, and a
/// stale lock each return without further attempts.
#[test]
fn hs2_nm6e27_retry_policy_transitions() {
    let failure = |locks: Vec<PathBuf>| CommitFailure {
        status: RegistrySyncStatus::new(RegistrySyncState::Failed, "could not commit"),
        locks,
    };
    let gone = PathBuf::from("/nonexistent/hs2-nm6e27/index.lock");
    // Contended twice, then committed.
    let mut attempts = 0;
    let mut waits = Vec::new();
    let result = retry_live_lock(
        || {
            attempts += 1;
            if attempts < 3 {
                Err(failure(vec![gone.clone()]))
            } else {
                Ok(true)
            }
        },
        |delay| waits.push(delay),
        SystemTime::now,
    );
    assert!(result.unwrap());
    assert_eq!(
        waits,
        [Duration::from_millis(25), Duration::from_millis(50)]
    );
    // Held through every retry: bounded, capped waits, then the last failure.
    let mut attempts = 0;
    let mut waits = Vec::new();
    let result = retry_live_lock(
        || {
            attempts += 1;
            Err(failure(vec![gone.clone()]))
        },
        |delay| waits.push(delay),
        SystemTime::now,
    );
    assert_eq!(result.unwrap_err().detail, "could not commit");
    assert_eq!(attempts, LOCK_RETRIES + 1);
    assert_eq!(waits.len(), LOCK_RETRIES);
    assert!(waits.iter().all(|delay| *delay <= LOCK_RETRY_MAX_DELAY));
    assert_eq!(waits.last(), Some(&LOCK_RETRY_MAX_DELAY));
    // No lock named (a hook refusal): one attempt, no wait.
    let mut attempts = 0;
    let result = retry_live_lock(
        || {
            attempts += 1;
            Err(failure(Vec::new()))
        },
        |_| panic!("a refusal is never retried"),
        SystemTime::now,
    );
    assert!(result.is_err());
    assert_eq!(attempts, 1);
    // A stale lock: one attempt, no wait, and its age in the detail.
    let dir = tempfile::tempdir().unwrap();
    let stale = dir.path().join("index.lock");
    fs::write(&stale, "").unwrap();
    let later = SystemTime::now() + STALE_LOCK_AGE + Duration::from_secs(5 * 60);
    let mut attempts = 0;
    let result = retry_live_lock(
        || {
            attempts += 1;
            Err(failure(vec![stale.clone()]))
        },
        |_| panic!("a stale lock is never retried"),
        move || later,
    );
    let detail = result.unwrap_err().detail;
    assert_eq!(attempts, 1);
    assert!(detail.contains("6 minutes old"), "{detail}");
    // The same file while it is still young is retried.
    let mut attempts = 0;
    let result = retry_live_lock(
        || {
            attempts += 1;
            if attempts == 1 {
                Err(failure(vec![stale.clone()]))
            } else {
                Ok(false)
            }
        },
        |_| {},
        SystemTime::now,
    );
    assert!(!result.unwrap());
    assert_eq!(attempts, 2);
}

/// A push that lost the remote's ref lock to a concurrent push is a race worth retrying;
/// a rejection, an offline remote, or a hook refusal is not (HS2-NM6E27).
#[test]
fn hs2_nm6e27_only_a_lost_ref_race_is_retried() {
    for raced in [
        "remote: error: cannot lock ref 'refs/heads/main': is at 1f04c46 but expected 541bde8",
        "error: failed to update ref 'refs/remotes/origin/main'",
        "remote: error: incorrect old value provided",
    ] {
        assert!(lost_ref_race(raced), "{raced}");
    }
    for other in [
        "! refs/heads/main:refs/heads/main [rejected] (non-fast-forward)",
        "fatal: unable to access 'https://example.invalid/': Could not resolve host",
        "remote: pre-receive hook declined",
        "",
    ] {
        assert!(!lost_ref_race(other), "{other}");
    }
}

#[test]
fn hs2_9pyncn_background_bursts_coalesce_per_registry() {
    assert_eq!(
        coalesced_message(RegistryKind::Milestones, &[]),
        MILESTONE_PENDING_COMMIT_MESSAGE
    );
    let (world, root) = World::new();
    write(
        &root,
        ".gitignore",
        "/.hotsheet2/*\n!/.hotsheet2/groups/\n!/.hotsheet2/milestones/\n",
    );
    git_in(&root, &["commit", "-q", "-am", "Track milestones"]);
    git_in(&root, &["push", "-q"]);
    let background: &'static Background = Box::leak(Box::new(Background {
        state: Mutex::new(BackgroundState::default()),
        changed: Condvar::new(),
    }));
    std::thread::spawn(move || background.work());
    // Interleaved writes to both registries of one checkout: one commit per registry,
    // each holding only its own files.
    for name in ["Alpha", "Beta"] {
        let id = hotsheet_model::new_group_id();
        write(
            &root,
            &format!(".hotsheet2/milestones/{id}.json"),
            &format!("{{\n  \"title\": \"{name}\",\n  \"state\": \"open\"\n}}\n"),
        );
        background.submit(
            RegistryKind::Milestones,
            &root,
            &format!("Create milestone {name}"),
        );
        let group = hotsheet_model::new_group_id();
        write(
            &root,
            &format!(".hotsheet2/groups/{group}.json"),
            &format!("{{\n  \"name\": \"{name}\"\n}}\n"),
        );
        background.submit(RegistryKind::Groups, &root, &format!("Create group {name}"));
    }
    background.flush();
    let mut recent: Vec<String> = subjects(&root).into_iter().take(2).collect();
    recent.sort();
    assert_eq!(
        recent,
        vec![
            "Create group Alpha (+1 more)",
            "Create milestone Alpha (+1 more)"
        ]
    );
    for subject in ["HEAD", "HEAD~1"] {
        let files = git_in(&root, &["show", "--name-only", "--format=", subject]);
        let dirs: std::collections::BTreeSet<&str> = files
            .lines()
            .map(|path| path.rsplit_once('/').unwrap().0)
            .collect();
        assert_eq!(dirs.len(), 1, "{subject}: {files}");
    }
    assert_eq!(ahead(&root), 0);
    assert_eq!(world.remote_log().len(), 4);
    assert_eq!(
        read_status_of(RegistryKind::Milestones, &root)
            .unwrap()
            .state,
        RegistrySyncState::Synced
    );
}

#[test]
fn hs2_bxkwb4_milestone_publication_observes_only_its_own_state_changes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join(".hotsheet2")).unwrap();
    let heard: Arc<Mutex<Vec<Option<RegistrySyncState>>>> = Arc::default();
    let listener = {
        let heard = Arc::clone(&heard);
        let working_root = root.to_path_buf();
        on_registry_status_change(RegistryKind::Milestones, move |changed, state| {
            if changed == working_root {
                heard.lock().unwrap().push(state);
            }
        })
    };
    let record = |kind, state| {
        record_status(
            kind,
            root,
            &mut RegistrySyncStatus::new(state, "synthetic outcome"),
        );
    };
    record(RegistryKind::Groups, RegistrySyncState::Failed);
    record(RegistryKind::Milestones, RegistrySyncState::Failed);
    record(RegistryKind::Milestones, RegistrySyncState::Failed);
    record(RegistryKind::Milestones, RegistrySyncState::Synced);
    record(RegistryKind::Milestones, RegistrySyncState::Untracked);
    record(RegistryKind::Milestones, RegistrySyncState::Untracked);
    drop(listener);
    record(RegistryKind::Milestones, RegistrySyncState::Failed);

    assert_eq!(
        *heard.lock().unwrap(),
        [
            Some(RegistrySyncState::Failed),
            Some(RegistrySyncState::Synced),
            None
        ]
    );
}
