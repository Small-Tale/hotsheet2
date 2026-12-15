//! Offline CLI coverage of checkout registry diagnosis and proposed registration writes.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};

// Give the registry matrix initialized plain stores, including their managed ignore files.
fn initialize_store(path: &Path) -> [(std::path::PathBuf, Vec<u8>); 2] {
    FsStore::init(path, &StoreMetadata::new("FIX")).unwrap();
    ["hotsheet-store.json", ".gitignore"].map(|name| {
        let file = path.join(name);
        let bytes = std::fs::read(&file).unwrap();
        (file, bytes)
    })
}

fn registry_for(project: &Path, store: &Path) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schemaVersion": 4,
        "checkouts": [{
            "id": "fixture-checkout",
            "root": project,
            "stores": [store],
            "sources": [{"provider": "git", "locator": store, "connection_id": "fixture-git"}]
        }]
    }))
    .unwrap()
}

fn diagnose_command(home: &Path, store: &Path, project: &Path, empty_path: &Path) -> Command {
    // Keep the coverage runtime's output out of the checkout we are proving read-only.
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .arg("-C")
        .arg(store)
        .args(["--actor-role", "ai", "--actor-id", "setup-diagnose-fixture"])
        .args(["setup", "--diagnose", "--json", "--project"])
        .arg(project)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(home.join("setup-diagnose-%p.profraw")),
        )
        .env("PATH", empty_path)
        .current_dir(project)
        .stdin(Stdio::null());
    command
}

fn diagnose(home: &Path, store: &Path, project: &Path, empty_path: &Path) -> Value {
    let output = diagnose_command(home, store, project, empty_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn hs2_7y771q_profile_patterns_are_resolved_in_the_test_runner() {
    let fixture = tempfile::tempdir().unwrap();
    let fallback = fixture.path().join("child-%p-%m.profraw");
    let absolute = fixture.path().join("configured-%p-%m.profraw");
    assert_eq!(
        coverage_profile::resolve_path(Some(absolute.clone().into_os_string()), fallback.clone()),
        absolute,
    );
    let relative = Path::new("coverage").join("configured-%p-%m.profraw");
    assert_eq!(
        coverage_profile::resolve_path(Some(relative.clone().into_os_string()), fallback.clone()),
        std::env::current_dir().unwrap().join(relative),
    );
    for missing in [None, Some(std::ffi::OsString::new())] {
        assert_eq!(
            coverage_profile::resolve_path(missing, fallback.clone()),
            fallback,
        );
    }
}

#[test]
fn hs2_84wvzp_setup_diagnosis_resolves_the_linked_worktree_common_exclude() {
    let fixture = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(fixture.path()).unwrap();
    let home = root.join("home");
    let store = root.join("store");
    let repo = root.join("repo");
    let project = root.join("linked");
    let empty_path = root.join("no-tools");
    for path in [&home, &repo, &empty_path] {
        std::fs::create_dir(path).unwrap();
    }
    let store_files = initialize_store(&store);
    let git = |args: &[&str]| {
        let mut command = hotsheet_ticketing::git::command();
        command
            .env_clear()
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", home.join("gitconfig"))
            .env("GIT_ALLOW_PROTOCOL", "file")
            .current_dir(&repo)
            .args(args);
        for name in ["PATH", "SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "--quiet"]);
    git(&[
        "-c",
        "user.name=Synthetic fixture",
        "-c",
        "user.email=fixture@example.invalid",
        "commit",
        "--quiet",
        "--allow-empty",
        "-m",
        "Seed private worktree",
    ]);
    git(&[
        "worktree",
        "add",
        "--quiet",
        "--detach",
        "../linked",
        "HEAD",
    ]);

    let registry = home.join("checkouts.json");
    std::fs::write(&registry, registry_for(&project, &store)).unwrap();
    let common_pointer = repo.join(".git/worktrees/linked/commondir");
    assert!(!Path::new(std::fs::read_to_string(&common_pointer).unwrap().trim()).is_absolute());
    let protected = [project.join(".git"), common_pointer, registry].map(|path| {
        let bytes = std::fs::read(&path).unwrap();
        (path, bytes)
    });
    let exclude = repo.join(".git/info/exclude");
    std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
    let original = "fixture-other-entry\n";
    std::fs::write(&exclude, original).unwrap();
    let physical_exclude = hotsheet_sync::paths::canonicalize(&exclude).unwrap();
    let worklist = hotsheet_ticketing::worklist::CHECKOUT_WORKLIST;
    let check_read_only = |excluded: &str| {
        let report = diagnose(&home, &store, &project, &empty_path);
        assert_eq!(report["registry"]["status"], "registered");
        for (path, bytes) in protected.iter().chain(&store_files) {
            assert_eq!(std::fs::read(path).unwrap().as_slice(), bytes, "{path:?}");
        }
        assert_eq!(std::fs::read_to_string(&exclude).unwrap(), excluded);
        let entries = std::fs::read_dir(&project)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(entries, [".git"]);
        report["would_change"].as_array().unwrap().clone()
    };

    let planned = check_read_only(original);
    let exclude_writes = planned
        .iter()
        .filter(|change| {
            let path = Path::new(change["path"].as_str().unwrap());
            hotsheet_sync::paths::canonicalize(project.join(path))
                .ok()
                .as_ref()
                == Some(&physical_exclude)
        })
        .collect::<Vec<_>>();
    let [exclude_write] = exclude_writes.as_slice() else {
        panic!("expected one planned write to the physical Git common exclude: {planned:?}");
    };
    assert_eq!(exclude_write["action"], "write");
    let worklist_write = json!({"path": worklist, "action": "write"});
    assert_eq!(
        planned
            .iter()
            .filter(|change| **change == worklist_write)
            .count(),
        1
    );
    let after_exclude = format!("{original}{worklist}\n");
    std::fs::write(&exclude, &after_exclude).unwrap();
    let expected = planned
        .iter()
        .filter(|change| *change != *exclude_write)
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(check_read_only(&after_exclude), expected);
}

#[test]
fn hs2_a119jd_setup_diagnosis_keeps_registry_state_and_write_plan_distinct() {
    let root = tempfile::tempdir().unwrap();
    let root_path = hotsheet_sync::paths::canonicalize(root.path()).unwrap();
    let home = root_path.join("home");
    let store = root_path.join("store");
    let other_store = root_path.join("other-store");
    let project = root_path.join("project");
    let other_project = root_path.join("other-project");
    let empty_path = root_path.join("empty-path");
    for path in [&home, &project, &other_project, &empty_path] {
        std::fs::create_dir(path).unwrap();
    }
    let store_files = [initialize_store(&store), initialize_store(&other_store)].concat();
    let guidance = b"Synthetic checkout guidance\n";
    std::fs::write(project.join("AGENTS.md"), guidance).unwrap();
    let registry = home.join("checkouts.json");

    let check = |status: &str, proposed_writes: usize| {
        let report = diagnose(&home, &store, &project, &empty_path);
        assert_eq!(report["registry"]["status"], status, "{report}");
        assert_eq!(report["registry"]["path"], json!(registry));
        assert_eq!(report["live"]["server"], "not_configured");
        assert_eq!(report["tools"], json!([]));
        let registry_write = json!({"path": registry, "action": "write"});
        let registry_writes = report["would_change"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|change| **change == registry_write)
            .count();
        assert_eq!(registry_writes, proposed_writes, "{report}");
        let project_entries = std::fs::read_dir(&project)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(
            project_entries.len(),
            1,
            "unexpected project entries: {project_entries:?}"
        );
        assert_eq!(
            std::fs::read(project.join("AGENTS.md")).unwrap().as_slice(),
            guidance
        );
        assert_eq!(std::fs::read_dir(&other_project).unwrap().count(), 0);
        for (file, bytes) in &store_files {
            assert_eq!(&std::fs::read(file).unwrap(), bytes);
        }
        for path in [&store, &other_store] {
            assert_eq!(std::fs::read_dir(path).unwrap().count(), 3);
            assert_eq!(std::fs::read_dir(path.join("tickets")).unwrap().count(), 0);
        }
        report
    };

    std::fs::create_dir(&registry).unwrap();
    let unreadable = check("unreadable", 1);
    assert!(
        !unreadable["registry"]["detail"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    assert_eq!(std::fs::read_dir(&registry).unwrap().count(), 0);
    std::fs::remove_dir(&registry).unwrap();

    for (status, count, registered_project, registered_store) in [
        ("missing_link", 1, &other_project, &store),
        ("missing_link", 1, &project, &other_store),
        ("registered", 0, &project, &store),
    ] {
        let bytes = registry_for(registered_project, registered_store);
        std::fs::write(&registry, &bytes).unwrap();
        check(status, count);
        assert_eq!(std::fs::read(&registry).unwrap(), bytes);
    }
}

#[test]
fn hs2_6wqs0h_setup_diagnosis_refuses_an_unknown_selected_tool_without_changes() {
    fn snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        fn walk(root: &Path, directory: &Path, entries: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(root).unwrap().to_path_buf();
                if path.is_dir() {
                    entries.insert(relative, None);
                    walk(root, &path, entries);
                } else {
                    entries.insert(relative, Some(std::fs::read(path).unwrap()));
                }
            }
        }

        let mut entries = BTreeMap::new();
        walk(root, root, &mut entries);
        entries
    }

    let fixture = tempfile::tempdir().unwrap();
    let root = hotsheet_sync::paths::canonicalize(fixture.path()).unwrap();
    let home = root.join("home");
    let store = root.join("store");
    let project = root.join("project");
    let empty_path = root.join("no-tools");
    for path in [&home, &project, &empty_path] {
        std::fs::create_dir(path).unwrap();
    }
    initialize_store(&store);
    std::fs::write(home.join("checkouts.json"), registry_for(&project, &store)).unwrap();
    std::fs::write(project.join("AGENTS.md"), "Synthetic checkout guidance\n").unwrap();
    let before = snapshot(&root);

    let run = |tool| {
        diagnose_command(&home, &store, &project, &empty_path)
            .args(["--tool", tool])
            .output()
            .unwrap()
    };

    let unknown = run("fixture-unregistered-ai");
    assert_eq!(unknown.status.code(), Some(1));
    assert!(unknown.stdout.is_empty());
    let reason = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        reason.contains("unknown tool 'fixture-unregistered-ai' (no such plugin)"),
        "{reason}"
    );
    assert_eq!(snapshot(&root), before);

    let recognized = run("codex");
    assert!(
        recognized.status.success(),
        "{}",
        String::from_utf8_lossy(&recognized.stderr)
    );
    let report: Value = serde_json::from_slice(&recognized.stdout).unwrap();
    assert_eq!(report["registry"]["status"], "registered");
    assert_eq!(report["tools"].as_array().unwrap().len(), 1);
    assert_eq!(report["tools"][0]["tool"], "codex");
}
