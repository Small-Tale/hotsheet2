//! HS2-F27PB6: a reported checkout is shown only when it is the pool's own repository or a
//! linked worktree of it; anything else reads `unknown` and never exposes its path.

use std::fs;
use std::path::{Path, PathBuf};

use super::checkout_location::{WorkerLocation, discover_root, resolve};
use super::tests::{NOW, fixture, register};
use super::{Coordinator, ReturnRoute, Role, worker_view::WorkerView};

fn git(cwd: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::launch("git")
        .arg("-C")
        .arg(cwd)
        .args([
            "-c",
            "user.name=Synthetic",
            "-c",
            "user.email=synthetic@example.invalid",
        ])
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repository with one commit on `main`, and its canonical common directory.
fn repository(parent: &Path, name: &str) -> (PathBuf, PathBuf) {
    let root = parent.join(name);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(
        &root,
        &["commit", "-q", "--allow-empty", "-m", "Synthetic base"],
    );
    let root = hotsheet_sync::paths::canonicalize(&root).unwrap();
    let common = root.join(".git");
    (root, common)
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[test]
fn hs2_f27pb6_the_project_checkout_resolves_with_its_branch() {
    let temp = tempfile::tempdir().unwrap();
    let (root, common) = repository(temp.path(), "project");
    let (location, validated) = resolve(&common, &text(&root));
    assert_eq!(
        location,
        WorkerLocation::Checkout {
            folder: "project".into(),
            path: ".".into(),
            linked: false,
            branch: Some("main".into()),
            detached_at: None,
        }
    );
    assert_eq!(validated, Some(root));
}

#[test]
fn hs2_f27pb6_a_linked_worktree_resolves_relative_to_the_project() {
    let temp = tempfile::tempdir().unwrap();
    let (root, common) = repository(temp.path(), "project");
    let inside = root.join(".worktrees").join("agent-a");
    git(
        &root,
        &["worktree", "add", "-q", "-b", "feature/a", &text(&inside)],
    );
    let beside = temp.path().join("project-b");
    git(
        &root,
        &["worktree", "add", "-q", "--detach", &text(&beside)],
    );
    let (location, validated) = resolve(&common, &text(&inside));
    assert_eq!(
        location,
        WorkerLocation::Checkout {
            folder: "agent-a".into(),
            path: ".worktrees/agent-a".into(),
            linked: true,
            branch: Some("feature/a".into()),
            detached_at: None,
        }
    );
    assert!(validated.is_some());
    let WorkerLocation::Checkout {
        path,
        branch,
        detached_at,
        ..
    } = resolve(&common, &text(&beside)).0
    else {
        panic!("a sibling worktree validates");
    };
    assert_eq!(path, "../project-b");
    assert_eq!(branch, None);
    assert_eq!(detached_at.map(|sha| sha.len()), Some(7));
}

#[test]
fn hs2_f27pb6_a_foreign_repository_and_its_worktrees_read_unknown() {
    let temp = tempfile::tempdir().unwrap();
    let (_, common) = repository(temp.path(), "project");
    let (foreign, _) = repository(temp.path(), "foreign");
    let foreign_worktree = temp.path().join("foreign-wt");
    git(
        &foreign,
        &["worktree", "add", "-q", "-b", "x", &text(&foreign_worktree)],
    );
    let plain = temp.path().join("plain");
    fs::create_dir(&plain).unwrap();
    for reported in [
        text(&foreign),
        text(&foreign_worktree),
        text(&plain),
        "relative/path".to_owned(),
    ] {
        assert_eq!(
            resolve(&common, &reported),
            (WorkerLocation::Unknown, None),
            "{reported}"
        );
    }
}

#[test]
fn hs2_f27pb6_a_forged_gitdir_link_without_the_back_link_is_refused() {
    let temp = tempfile::tempdir().unwrap();
    let (root, common) = repository(temp.path(), "project");
    let real = temp.path().join("real-wt");
    git(
        &root,
        &["worktree", "add", "-q", "-b", "real", &text(&real)],
    );
    // A foreign folder whose `.git` file names the real worktree's private directory: the
    // common directory's back-link still names `real-wt`, so the forgery is refused.
    let forged = temp.path().join("forged");
    fs::create_dir(&forged).unwrap();
    let real_link = fs::read_to_string(real.join(".git")).unwrap();
    fs::write(forged.join(".git"), real_link).unwrap();
    assert_eq!(
        resolve(&common, &text(&forged)),
        (WorkerLocation::Unknown, None)
    );
    // A `.git` directory that is not the common directory is another repository.
    let copy = temp.path().join("copy");
    fs::create_dir_all(copy.join(".git")).unwrap();
    assert_eq!(
        resolve(&common, &text(&copy)),
        (WorkerLocation::Unknown, None)
    );
}

#[test]
fn hs2_f27pb6_a_deleted_worktree_reads_missing_and_names_only_recorded_worktrees() {
    let temp = tempfile::tempdir().unwrap();
    let (root, common) = repository(temp.path(), "project");
    let worktree = hotsheet_sync::paths::canonicalize(temp.path())
        .unwrap()
        .join("gone-wt");
    git(
        &root,
        &["worktree", "add", "-q", "-b", "gone", &text(&worktree)],
    );
    fs::remove_dir_all(&worktree).unwrap();
    assert_eq!(
        resolve(&common, &text(&worktree)).0,
        WorkerLocation::Missing {
            folder: Some("gone-wt".into())
        }
    );
    // A missing folder the repository never recorded is missing, but unnamed.
    let never = temp.path().join("never-existed");
    assert_eq!(
        resolve(&common, &text(&never)),
        (WorkerLocation::Missing { folder: None }, None)
    );
    // Once pruned, the record is gone and so is the name.
    git(&root, &["worktree", "prune"]);
    assert_eq!(
        resolve(&common, &text(&worktree)).0,
        WorkerLocation::Missing { folder: None }
    );
}

#[cfg(unix)]
#[test]
fn hs2_f27pb6_a_symlinked_report_resolves_to_the_real_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let (root, common) = repository(temp.path(), "project");
    let worktree = temp.path().join("real-wt");
    git(
        &root,
        &["worktree", "add", "-q", "-b", "linked", &text(&worktree)],
    );
    let alias = temp.path().join("alias");
    std::os::unix::fs::symlink(&worktree, &alias).unwrap();
    let (location, validated) = resolve(&common, &text(&alias));
    assert!(
        matches!(&location, WorkerLocation::Checkout { folder, linked: true, .. } if folder == "real-wt"),
        "{location:?}"
    );
    assert_eq!(
        validated,
        Some(hotsheet_sync::paths::canonicalize(&worktree).unwrap())
    );
    // A symlink to a foreign repository is still foreign.
    let (foreign, _) = repository(temp.path(), "foreign");
    let foreign_alias = root.join("foreign-alias");
    std::os::unix::fs::symlink(&foreign, &foreign_alias).unwrap();
    assert_eq!(
        resolve(&common, &text(&foreign_alias)),
        (WorkerLocation::Unknown, None)
    );
}

#[test]
fn hs2_f27pb6_discover_root_walks_up_to_the_nearest_checkout() {
    let temp = tempfile::tempdir().unwrap();
    let (root, _) = repository(temp.path(), "project");
    let nested = root.join("a").join("b");
    fs::create_dir_all(&nested).unwrap();
    assert_eq!(discover_root(&nested), Some(root.clone()));
    let worktree = temp.path().join("wt");
    git(
        &root,
        &["worktree", "add", "-q", "-b", "wt", &text(&worktree)],
    );
    assert_eq!(
        discover_root(&worktree.join(".")),
        Some(hotsheet_sync::paths::canonicalize(&worktree).unwrap())
    );
}

/// The registration records the coordinator's reported root; a renewal without one keeps it,
/// a new report replaces it, and the Workers projection shows only validated locations.
#[test]
fn hs2_f27pb6_registration_records_the_reported_checkout_and_the_view_validates_it() {
    let (temp, coordinator) = fixture();
    let project = temp.path().join("project");
    git(
        &project,
        &["commit", "-q", "--allow-empty", "-m", "Synthetic base"],
    );
    let worktree = temp.path().join("worker-wt");
    git(
        &project,
        &["worktree", "add", "-q", "-b", "work", &text(&worktree)],
    );
    let store = temp.path().join("store");
    let home = temp.path().join("home");
    let reporting = |root: &Path| {
        Coordinator::open_with_registry_home(&project, &store, home.clone())
            .unwrap()
            .with_session_checkout(discover_root(root).as_deref())
    };
    reporting(&worktree)
        .register(Role::Worker, "w1", "g1", NOW, 120, ReturnRoute::HumanRelay)
        .unwrap();
    // A renewal that reports nothing keeps the recorded root.
    register(&coordinator, Role::Worker, "w1", "g1", NOW + 1);
    let recorded = coordinator.state().unwrap().workers["w1"].checkout.clone();
    assert_eq!(
        recorded,
        Some(text(
            &hotsheet_sync::paths::canonicalize(&worktree).unwrap()
        ))
    );
    // A foreign repository's report is recorded but never shown.
    let (foreign, _) = repository(temp.path(), "foreign");
    reporting(&foreign)
        .register(Role::Worker, "w2", "g2", NOW, 120, ReturnRoute::HumanRelay)
        .unwrap();
    register(&coordinator, Role::Integrator, "i1", "gi", NOW);
    let snapshot = coordinator.snapshot(NOW).unwrap();
    let mut view =
        WorkerView::from_snapshot(&snapshot, NOW, &std::collections::BTreeMap::new(), true);
    let cursor = view.cursor.clone();
    view.locate(&snapshot, coordinator.git_common_dir());
    assert_eq!(view.cursor, cursor, "locating never moves the cursor");
    let location = |id: &str| {
        view.workers
            .iter()
            .find(|row| row.id == id)
            .unwrap()
            .location
            .clone()
    };
    assert!(
        matches!(location("w1"), Some(WorkerLocation::Checkout { branch: Some(ref b), linked: true, .. }) if b == "work"),
        "{:?}",
        location("w1")
    );
    assert_eq!(location("w2"), Some(WorkerLocation::Unknown));
    assert_eq!(location("i1"), None, "a session that reported nothing");
    let json = serde_json::to_string(&view).unwrap();
    assert!(
        !json.contains(&text(&foreign)),
        "a foreign path never leaves"
    );
    assert!(
        !json.contains(&text(temp.path())),
        "no absolute path is shown"
    );
    // A later report replaces the recorded root.
    reporting(&project)
        .register(
            Role::Worker,
            "w1",
            "g1",
            NOW + 2,
            120,
            ReturnRoute::HumanRelay,
        )
        .unwrap();
    let snapshot = coordinator.snapshot(NOW).unwrap();
    let mut view =
        WorkerView::from_snapshot(&snapshot, NOW, &std::collections::BTreeMap::new(), true);
    view.locate(&snapshot, coordinator.git_common_dir());
    let row = view.workers.iter().find(|row| row.id == "w1").unwrap();
    assert!(
        matches!(&row.location, Some(WorkerLocation::Checkout { path, linked: false, .. }) if path == "."),
        "{:?}",
        row.location
    );
}
