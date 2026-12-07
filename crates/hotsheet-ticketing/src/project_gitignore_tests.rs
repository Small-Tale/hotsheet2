//! HS2-61ZMVA: the managed project `.gitignore` block.

use super::*;

fn block() -> String {
    format!("{BLOCK_BEGIN}\n{}\n{BLOCK_END}\n", BLOCK_RULES.join("\n"))
}

fn git_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let status = crate::git::command()
        .arg("-C")
        .arg(dir.path())
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(status.success());
    dir
}

fn read(dir: &Path) -> String {
    std::fs::read_to_string(gitignore_path(dir)).unwrap()
}

fn write(dir: &Path, text: &str) {
    std::fs::write(gitignore_path(dir), text).unwrap();
}

#[test]
fn a_missing_gitignore_gets_only_the_block() {
    let dir = git_repo();
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(report.changed);
    assert_eq!(read(dir.path()), block());
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
}

#[test]
fn the_block_is_appended_after_user_lines_and_is_idempotent() {
    let dir = git_repo();
    write(dir.path(), "target/\n\n\n");
    assert!(ensure_project_block(dir.path()).unwrap().changed);
    let first = read(dir.path());
    assert_eq!(first, format!("target/\n\n{}", block()));
    let again = ensure_project_block(dir.path()).unwrap();
    assert!(!again.changed);
    assert_eq!(read(dir.path()), first);
    assert_eq!(plan_project_block(dir.path()).unwrap(), None);
}

#[test]
fn a_file_without_a_trailing_newline_keeps_its_last_line() {
    let dir = git_repo();
    write(dir.path(), "node_modules/");
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(read(dir.path()), format!("node_modules/\n\n{}", block()));
}

#[test]
fn legacy_single_file_lines_are_folded_into_the_block() {
    let dir = git_repo();
    write(
        dir.path(),
        "target/\n.hotsheet2/settings.local.json\n*.log\n.hotsheet2/store\n",
    );
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(read(dir.path()), format!("target/\n*.log\n\n{}", block()));
}

#[test]
fn equivalent_hand_written_rules_are_left_alone() {
    let dir = git_repo();
    let hand = format!("# local\n{}\n", BLOCK_RULES.join("\n"));
    let hand = hand.as_str();
    write(dir.path(), hand);
    assert_eq!(plan_project_block(dir.path()).unwrap(), None);
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(!report.changed);
    assert!(report.conflicts.is_empty());
    assert_eq!(read(dir.path()), hand);
}

#[test]
fn partial_hand_written_rules_still_get_the_block() {
    // Only named files are ignored, so a later machine-local file would be untracked.
    let dir = git_repo();
    write(
        dir.path(),
        ".hotsheet2/settings.local.json\n.hotsheet2/store\n",
    );
    assert!(ensure_project_block(dir.path()).unwrap().changed);
    assert_eq!(read(dir.path()), block());
}

#[test]
fn an_edited_block_is_restored_in_place() {
    let dir = git_repo();
    write(
        dir.path(),
        &format!("a\n{BLOCK_BEGIN}\n/.hotsheet2/\n# note\n{BLOCK_END}\nb\n"),
    );
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(read(dir.path()), format!("a\n{}b\n", block()));
}

#[test]
fn duplicate_blocks_collapse_to_the_first() {
    let dir = git_repo();
    write(dir.path(), &format!("a\n{}b\n{}c\n", block(), block()));
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(read(dir.path()), format!("a\n{}b\nc\n", block()));
}

#[test]
fn a_block_missing_its_end_marker_keeps_the_user_lines_after_it() {
    let dir = git_repo();
    write(
        dir.path(),
        &format!("a\n{BLOCK_BEGIN}\n/.hotsheet2/*\n!/.hotsheet2/settings.json\ndist/\n"),
    );
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(read(dir.path()), format!("a\n{}dist/\n", block()));
}

#[test]
fn a_damaged_block_before_a_complete_one_does_not_swallow_user_lines() {
    let dir = git_repo();
    write(
        dir.path(),
        &format!("{BLOCK_BEGIN}\n/.hotsheet2/*\nuser\n{}tail\n", block()),
    );
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(read(dir.path()), format!("{}user\ntail\n", block()));
}

#[test]
fn crlf_files_stay_crlf() {
    let dir = git_repo();
    write(dir.path(), "target/\r\n.hotsheet2/store\r\n");
    ensure_project_block(dir.path()).unwrap();
    assert_eq!(
        read(dir.path()),
        format!("target/\r\n\r\n{}", block().replace('\n', "\r\n"))
    );
}

#[test]
fn a_bare_directory_rule_is_reported_as_hiding_committed_paths() {
    let dir = git_repo();
    write(dir.path(), ".hotsheet2/\n");
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(report.changed, "the block is still written");
    let hidden: Vec<_> = report
        .conflicts
        .iter()
        .filter(|conflict| conflict.expected == Expectation::Committed)
        .collect();
    assert_eq!(
        hidden.len(),
        COMMITTED_PROBES.len(),
        "{:?}",
        report.conflicts
    );
    assert!(
        hidden
            .iter()
            .all(|conflict| conflict.rule.as_deref() == Some(".gitignore:1:.hotsheet2/"))
    );
    assert!(hidden[0].to_string().contains("remove or narrow that rule"));
    assert!(
        hidden[1].to_string().contains("hides .hotsheet2/groups/,"),
        "{}",
        hidden[1]
    );
    assert_eq!(read(dir.path()), format!(".hotsheet2/\n\n{}", block()));
}

#[test]
fn a_later_rule_that_re_includes_a_local_file_is_reported() {
    let dir = git_repo();
    write(dir.path(), &format!("{}!/.hotsheet2/store\n", block()));
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(!report.changed);
    assert_eq!(
        report.conflicts,
        vec![GitignoreConflict {
            path: ".hotsheet2/store".into(),
            expected: Expectation::Ignored,
            // The rule follows the block: its begin line, its rules, and its end line.
            rule: Some(format!(
                ".gitignore:{}:!/.hotsheet2/store",
                BLOCK_RULES.len() + 3
            )),
        }]
    );
    assert!(
        report.conflicts[0]
            .to_string()
            .contains("re-includes .hotsheet2/store")
    );
}

#[test]
fn a_later_broad_rule_that_hides_settings_is_reported() {
    let dir = git_repo();
    write(dir.path(), &format!("{}*.json\n", block()));
    let report = ensure_project_block(dir.path()).unwrap();
    let paths: Vec<_> = report.conflicts.iter().map(|c| c.path.as_str()).collect();
    // Every committed JSON file is hidden, the shared orchestration files included (HS2-GY8C2D).
    assert_eq!(paths, COMMITTED_PROBES);
}

#[test]
fn outside_a_git_work_tree_the_block_is_written_without_conflict_checks() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), ".hotsheet2/\n");
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(report.changed);
    assert!(report.conflicts.is_empty());
    assert_eq!(read(dir.path()), format!(".hotsheet2/\n\n{}", block()));
}

#[test]
fn a_git_subdirectory_project_is_probed_relative_to_itself() {
    let repo = git_repo();
    let project = repo.path().join("app");
    std::fs::create_dir(&project).unwrap();
    let report = ensure_project_block(&project).unwrap();
    assert!(report.changed);
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
}

#[test]
fn ensure_entry_appends_once_and_preserves_lines() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "target/");
    assert!(ensure_entry(dir.path(), "hotsheet-settings.local.json").unwrap());
    assert!(!ensure_entry(dir.path(), "hotsheet-settings.local.json").unwrap());
    assert_eq!(read(dir.path()), "target/\nhotsheet-settings.local.json\n");
}

#[test]
fn rule_patterns_parse_with_colons_in_the_source() {
    assert_eq!(
        pattern_of(".gitignore:3:/.hotsheet2/*"),
        Some("/.hotsheet2/*")
    );
    assert_eq!(pattern_of(r"C:\Users\x\ignore:12:!a:b"), Some("!a:b"));
    assert_eq!(pattern_of("::"), None);
    assert!(rule_ignores(".gitignore:1:x"));
    assert!(!rule_ignores(".gitignore:1:!x"));
}

/// HS2-GY8C2D: the old two-re-include rules hid the shared orchestration files, so a project
/// with them (hand-written or an older managed block) gets the current block.
#[test]
fn hs2_gy8c2d_rules_that_hide_shared_orchestration_files_get_the_block() {
    let dir = git_repo();
    write(
        dir.path(),
        "/.hotsheet2/*\n!/.hotsheet2/settings.json\n!/.hotsheet2/groups/\n",
    );
    assert!(ensure_project_block(dir.path()).unwrap().changed);
    let old_block = format!(
        "{BLOCK_BEGIN}\n/.hotsheet2/*\n!/.hotsheet2/settings.json\n!/.hotsheet2/groups/\n{BLOCK_END}\n"
    );
    let dir = git_repo();
    write(dir.path(), &old_block);
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(report.changed);
    assert_eq!(read(dir.path()), block());
    assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
}

/// HS2-GY8C2D: every shared path is re-included by the block, in order, and the generated block
/// leaves each one committable while machine-local files stay ignored, as Git reports it.
#[test]
fn hs2_gy8c2d_the_block_re_includes_every_shared_path_and_git_agrees() {
    let expected: Vec<String> = std::iter::once("/.hotsheet2/*".to_owned())
        .chain(SHARED_PROJECT_PATHS.iter().map(|path| format!("!/{path}")))
        .collect();
    assert_eq!(BLOCK_RULES, expected.as_slice());
    let dir = git_repo();
    ensure_project_block(dir.path()).unwrap();
    let probe = |path: &str| {
        let status = crate::git::command()
            .arg("-C")
            .arg(dir.path())
            .args(["check-ignore", "-q", "--no-index", "--", path])
            .status()
            .unwrap();
        status.code() == Some(0)
    };
    for path in SHARED_PROJECT_PATHS {
        let file = if path.ends_with('/') {
            format!("{path}0000000000.json")
        } else {
            (*path).to_owned()
        };
        assert!(!probe(&file), "{file} is ignored but shared");
        assert!(
            COMMITTED_PROBES.contains(&file.as_str()),
            "{file} is not probed"
        );
    }
    for path in LOCAL_PROBES {
        assert!(probe(path), "{path} should stay machine-local");
    }
}

/// HS2-GY8C2D: a file written as shared project data must be listed in `SHARED_PROJECT_PATHS`.
/// Scans this crate for `Storage::shared_named(_, ".hotsheet2/…")` literals and the shared-path
/// constants, so a new shared writer cannot silently land in the ignored catch-all.
#[test]
fn hs2_gy8c2d_every_shared_writer_path_is_listed() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = vec![
        crate::orchestration::SHARED_PLAN_PATH.to_owned(),
        crate::claim_backends::PROJECT_REGISTRY_FILE.to_owned(),
    ];
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // This file's own docs and fixtures are not writers.
            if path.ends_with("project_gitignore_tests.rs") {
                continue;
            }
            for (index, _) in text.match_indices("shared_named(") {
                let call = &text[index..text.len().min(index + 200)];
                if let Some(start) = call.find("\".hotsheet2/") {
                    let rest = &call[start + 1..];
                    let end = rest.find('"').unwrap();
                    found.push(rest[..end].to_owned());
                }
            }
        }
    }
    // The five shared orchestration writers known today; a scan that finds fewer is broken.
    assert!(found.len() >= 5, "{found:?}");
    for path in found {
        assert!(
            SHARED_PROJECT_PATHS.contains(&path.as_str()),
            "{path} is written as shared project data but the managed .gitignore block ignores it"
        );
    }
}

/// HS2-9PYNCN: a block written before milestones gains `!/.hotsheet2/milestones/` on the next
/// write, after which milestone files are committable and the milestone lock stays local.
#[test]
fn hs2_9pyncn_a_block_without_the_milestone_registry_is_restored() {
    assert!(
        SHARED_PROJECT_PATHS
            .contains(&format!("{}/", crate::milestones::MILESTONE_REGISTRY_DIR).as_str())
    );
    let before: Vec<&str> = BLOCK_RULES
        .iter()
        .copied()
        .filter(|rule| *rule != "!/.hotsheet2/milestones/")
        .collect();
    assert_eq!(before.len() + 1, BLOCK_RULES.len());
    let dir = git_repo();
    write(
        dir.path(),
        &format!("{BLOCK_BEGIN}\n{}\n{BLOCK_END}\n", before.join("\n")),
    );
    let probe = |path: &str| {
        crate::git::command()
            .arg("-C")
            .arg(dir.path())
            .args(["check-ignore", "-q", "--no-index", "--", path])
            .status()
            .unwrap()
            .code()
            == Some(0)
    };
    assert!(probe(".hotsheet2/milestones/7K3M9P2QXA.json"));
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(report.changed);
    assert_eq!(read(dir.path()), block());
    assert!(!probe(".hotsheet2/milestones/7K3M9P2QXA.json"));
    assert!(probe(".hotsheet2/milestones.lock"));
    assert!(probe(".hotsheet2/milestones-sync.json"));
    // A hand rule that hides the registry is named by its directory.
    write(dir.path(), &format!("{}/.hotsheet2/milestones/\n", block()));
    let report = ensure_project_block(dir.path()).unwrap();
    let hidden: Vec<String> = report.conflicts.iter().map(ToString::to_string).collect();
    assert!(
        hidden
            .iter()
            .any(|line| line.contains("hides .hotsheet2/milestones/,")),
        "{hidden:?}"
    );
}

/// HS2-77HQZ7: a block written before the guidance-writer marker was shared gains
/// `!/.hotsheet2/guidance-owner.json` on the next write, so the marker becomes committable
/// while machine-local files stay ignored.
#[test]
fn hs2_77hqz7_a_block_without_the_guidance_owner_marker_is_restored() {
    const RULE: &str = "!/.hotsheet2/guidance-owner.json";
    assert!(SHARED_PROJECT_PATHS.contains(&".hotsheet2/guidance-owner.json"));
    let before: Vec<&str> = BLOCK_RULES
        .iter()
        .copied()
        .filter(|rule| *rule != RULE)
        .collect();
    assert_eq!(before.len() + 1, BLOCK_RULES.len());
    let dir = git_repo();
    write(
        dir.path(),
        &format!("{BLOCK_BEGIN}\n{}\n{BLOCK_END}\n", before.join("\n")),
    );
    let probe = |path: &str| {
        crate::git::command()
            .arg("-C")
            .arg(dir.path())
            .args(["check-ignore", "-q", "--no-index", "--", path])
            .status()
            .unwrap()
            .code()
            == Some(0)
    };
    assert!(probe(".hotsheet2/guidance-owner.json"));
    let report = ensure_project_block(dir.path()).unwrap();
    assert!(report.changed);
    assert_eq!(read(dir.path()), block());
    assert!(!probe(".hotsheet2/guidance-owner.json"));
    assert!(probe(".hotsheet2/guidance-sources.json"));
    assert!(probe(".hotsheet2/settings.local.json"));
    assert!(!ensure_project_block(dir.path()).unwrap().changed);
}
