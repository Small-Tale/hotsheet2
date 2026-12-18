//! HS2-762WT3: transitions of a customized managed guidance section through refresh/apply
//! and the headless review and resolve path. Synthetic text only.

use std::path::Path;

use super::*;
use crate::guidance_sources::{GuidanceConfig, GuidanceSource, SourceRule};

const SECTION: &str = "sandbox-recovery";
const V1: &str = include_str!("../../../../plugins/shared/legacy-sandbox-recovery-v1.md");
const HEADING: &str = "## Launched-session sandbox recovery";
/// A line v2 rewrote, so a local edit of it conflicts.
const CHANGED_UPSTREAM: &str =
    "When a Hot Sheet-launched session's `hotsheet-cli` command fails while";

fn current() -> &'static str {
    GUIDANCE_SECTIONS
        .iter()
        .find(|section| section.name == SECTION)
        .unwrap()
        .current
        .trim()
}

/// A project whose AGENTS.md already carries every other bundled section, with `section`
/// in place of the sandbox-recovery one.
fn project_with(section: &str) -> tempfile::TempDir {
    let project = tempfile::tempdir().unwrap();
    write_agents(project.path(), current());
    let settled = apply(project.path());
    std::fs::write(
        project.path().join("AGENTS.md"),
        settled.replace(current(), section),
    )
    .unwrap();
    project
}

fn write_agents(project: &Path, section: &str) {
    std::fs::write(
        project.join("AGENTS.md"),
        format!("User preface.\n\n{section}\n\nUser footer.\n"),
    )
    .unwrap();
}

fn agents(project: &Path) -> String {
    std::fs::read_to_string(project.join("AGENTS.md")).unwrap()
}

fn notices(project: &Path) -> Vec<SetupNotice> {
    let config = crate::guidance_sources::load(project).unwrap();
    guidance_upgrade_notices(
        &agents(project),
        "AGENTS.md",
        &config,
        Some(&PushPolicy::PerTicket),
    )
    .into_iter()
    .filter(|notice| match notice {
        SetupNotice::GuidanceMerged { section, .. }
        | SetupNotice::GuidanceMergeConflict { section, .. }
        | SetupNotice::BundledGuidanceBlocked { section, .. } => section == SECTION,
        _ => true,
    })
    .collect()
}

fn apply(project: &Path) -> String {
    apply_selected_guidance_in(project).unwrap();
    agents(project)
}

fn review(project: &Path) -> GuidanceSectionReview {
    review_guidance_section_in(project, "AGENTS.md", SECTION).unwrap()
}

#[test]
fn hs2_762wt3_unedited_section_upgrades_without_a_notice() {
    let project = project_with(V1.trim());
    assert_eq!(review(project.path()).status, SectionStatus::Upgrade);
    assert!(notices(project.path()).is_empty());
    assert!(apply(project.path()).contains(current()));
    assert_eq!(review(project.path()).status, SectionStatus::Current);
}

#[test]
fn hs2_762wt3_clean_edit_merges_automatically_and_stays_stable() {
    let edited = V1
        .trim()
        .replace(HEADING, "## Sandbox recovery for this repo");
    let project = project_with(&edited);
    let before = review(project.path());
    assert_eq!(before.status, SectionStatus::Clean);
    assert_eq!(before.base.as_deref(), Some(V1.trim()));
    assert_eq!(
        notices(project.path()),
        [SetupNotice::GuidanceMerged {
            path: "AGENTS.md".into(),
            section: SECTION.into(),
            installed_version: 1,
            new_version: 2,
        }]
    );
    let merged = current().replace(HEADING, "## Sandbox recovery for this repo");
    let applied = apply(project.path());
    assert!(applied.contains(&merged), "{applied}");
    assert!(applied.starts_with("User preface.\n") && applied.contains("User footer.\n"));
    assert_eq!(review(project.path()).status, SectionStatus::Customized);

    // Repeated refresh: nothing more to merge or report.
    assert!(notices(project.path()).is_empty());
    assert_eq!(apply(project.path()), applied);

    // Edits after the merge are a local choice at the new version.
    let edited_again = applied.replace("affected terminal", "affected terminal tab");
    std::fs::write(project.path().join("AGENTS.md"), &edited_again).unwrap();
    assert_eq!(apply(project.path()), edited_again);
    assert_eq!(review(project.path()).status, SectionStatus::Customized);
}

#[test]
fn hs2_762wt3_clean_merge_keeps_project_specifics() {
    let specifics = format!(
        "<!-- hotsheet:begin specifics={SECTION} v=1 -->\nLocal policy.\n<!-- hotsheet:end specifics={SECTION} -->"
    );
    let edited = V1.trim().replace(HEADING, "## Local recovery");
    let project = project_with(&guidance_with_specifics(&edited, SECTION, Some(&specifics)));
    let merged = current().replace(HEADING, "## Local recovery");
    assert!(apply(project.path()).contains(&guidance_with_specifics(
        &merged,
        SECTION,
        Some(&specifics)
    )));
}

#[test]
fn hs2_762wt3_conflict_writes_nothing_then_resolves() {
    let edited = V1
        .trim()
        .replace(CHANGED_UPSTREAM, "Local wording for the store fallback,");
    let project = project_with(&edited);
    let original = agents(project.path());
    assert_eq!(
        notices(project.path()),
        [SetupNotice::GuidanceMergeConflict {
            path: "AGENTS.md".into(),
            section: SECTION.into(),
            installed_version: 1,
            new_version: 2,
        }]
    );
    assert_eq!(apply(project.path()), original, "a conflict writes nothing");
    assert_eq!(
        apply(project.path()),
        original,
        "a repeated refresh writes nothing"
    );

    let conflicted = review(project.path());
    assert_eq!(conflicted.status, SectionStatus::Conflict);
    assert!(conflicted.conflicts >= 1);
    assert_eq!(conflicted.yours, edited);
    assert_eq!(conflicted.new, current());
    let proposed = conflicted.proposed.clone().unwrap();
    assert!(proposed.contains(crate::guidance_merge::CONFLICT_YOURS));

    // An unresolved proposal, a missing marker or a stale read is refused.
    for refused in [
        SectionResolution::Merged(proposed.clone()),
        SectionResolution::Merged("No markers at all".into()),
    ] {
        let error = resolve_guidance_section_in(
            project.path(),
            "AGENTS.md",
            SECTION,
            &refused,
            Some(&conflicted.yours_sha256),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains(SECTION), "{error}");
        assert_eq!(agents(project.path()), original);
    }
    let resolved_text = current().replace(
        "For FSEvents, DNS or Mach-port trouble",
        "Local wording for the store fallback. For FSEvents, DNS or Mach-port trouble",
    );
    let stale = resolve_guidance_section_in(
        project.path(),
        "AGENTS.md",
        SECTION,
        &SectionResolution::Merged(resolved_text.clone()),
        Some(&"0".repeat(64)),
    );
    assert!(stale.unwrap_err().to_string().contains("changed since"));
    assert_eq!(agents(project.path()), original);

    // The saved result is at the new version, so later refreshes keep it.
    let after = resolve_guidance_section_in(
        project.path(),
        "AGENTS.md",
        SECTION,
        &SectionResolution::Merged(resolved_text.clone()),
        Some(&conflicted.yours_sha256),
    )
    .unwrap();
    assert_eq!(after.status, SectionStatus::Customized);
    assert_eq!(after.installed_version, Some(2));
    let saved = agents(project.path());
    assert!(saved.contains(&resolved_text));
    assert!(notices(project.path()).is_empty());
    assert_eq!(apply(project.path()), saved);
}

#[test]
fn hs2_762wt3_keep_mine_and_reset_to_managed() {
    let edited = V1
        .trim()
        .replace(CHANGED_UPSTREAM, "Local wording for the store fallback,");
    let project = project_with(&edited);
    let kept = resolve_guidance_section_in(
        project.path(),
        "AGENTS.md",
        SECTION,
        &SectionResolution::KeepMine,
        None,
    )
    .unwrap();
    assert_eq!(kept.status, SectionStatus::Customized);
    let mine_at_v2 = edited.replace(" v=1 -->", " v=2 -->");
    assert_eq!(kept.yours, mine_at_v2);
    let saved = agents(project.path());
    assert_eq!(apply(project.path()), saved, "a kept version stops asking");
    assert!(notices(project.path()).is_empty());

    let reset = resolve_guidance_section_in(
        project.path(),
        "AGENTS.md",
        SECTION,
        &SectionResolution::UseNew,
        Some(&kept.yours_sha256),
    )
    .unwrap();
    assert_eq!(reset.status, SectionStatus::Current);
    assert!(agents(project.path()).contains(current()));
    assert!(agents(project.path()).starts_with("User preface.\n"));
}

#[test]
fn hs2_762wt3_unknown_base_stays_protected() {
    let section = &GUIDANCE_SECTIONS[0];
    let unknown = format!(
        "<!-- hotsheet:begin section={0} v=1 -->\n\nLocal wording\n\n<!-- hotsheet:end section={0} -->",
        section.name
    );
    let project = tempfile::tempdir().unwrap();
    write_agents(project.path(), &unknown);
    assert!(apply(project.path()).contains(&unknown));
    let review = review_guidance_section_in(project.path(), "AGENTS.md", section.name).unwrap();
    assert_eq!(review.status, SectionStatus::UnknownBase);
    assert!(review.base.is_none() && review.proposed.is_none());
}

#[test]
fn hs2_762wt3_selected_source_rule_merges_against_its_known_body() {
    let old = "<!-- hotsheet:begin section=example-rule v=1 -->\nIntro\nOld rule\nMiddle\nOutro\n<!-- hotsheet:end section=example-rule -->";
    let pinned = "<!-- hotsheet:begin section=example-rule v=2 -->\nIntro\nNew rule\nMiddle\nOutro\n<!-- hotsheet:end section=example-rule -->";
    let rule = SourceRule {
        name: "example-rule".into(),
        version: 2,
        sha256: format!("{:x}", Sha256::digest(pinned.as_bytes())),
        description: "Synthetic rule".into(),
        owner: None,
        tags: Vec::new(),
        body: pinned.into(),
        known_bodies: vec![old.into()],
        minimum_hotsheet_version: None,
        historical_versions: Vec::new(),
        selected_sha256: None,
    };
    let project = tempfile::tempdir().unwrap();
    crate::guidance_sources::save(
        project.path(),
        &GuidanceConfig {
            disabled_sections: Vec::new(),
            schema_version: 1,
            explicit_selection: true,
            sources: vec![GuidanceSource {
                id: "fixture".into(),
                group_id: None,
                repository: "https://example.test/rules".into(),
                requested_ref: "main".into(),
                commit: "a".repeat(40),
                rules: vec![rule],
                skills: vec![],
                selected_rules: vec!["example-rule".into()],
                selected_skills: vec![],
            }],
        },
    )
    .unwrap();
    std::fs::write(
        project.path().join("AGENTS.md"),
        old.replace("Outro", "Local outro"),
    )
    .unwrap();
    let before = review_guidance_section_in(project.path(), "AGENTS.md", "example-rule").unwrap();
    assert_eq!(before.status, SectionStatus::Clean);
    let config = crate::guidance_sources::load(project.path()).unwrap();
    assert!(
        guidance_upgrade_notices(
            &agents(project.path()),
            "AGENTS.md",
            &config,
            Some(&PushPolicy::PerTicket)
        )
        .contains(&SetupNotice::GuidanceMerged {
            path: "AGENTS.md".into(),
            section: "example-rule".into(),
            installed_version: 1,
            new_version: 2,
        })
    );
    let merged = pinned.replace("Outro", "Local outro");
    assert!(apply(project.path()).contains(&merged));
    assert_eq!(apply(project.path()).matches(&merged).count(), 1);

    std::fs::write(
        project.path().join("AGENTS.md"),
        old.replace("Old rule", "Local rule"),
    )
    .unwrap();
    let conflict = review_guidance_section_in(project.path(), "AGENTS.md", "example-rule").unwrap();
    assert_eq!(conflict.status, SectionStatus::Conflict);
    assert!(apply(project.path()).contains("Local rule"));
}

#[test]
fn hs2_762wt3_review_refuses_unmanaged_inputs() {
    let project = project_with(V1.trim());
    for (path, section) in [("README.md", SECTION), ("AGENTS.md", "no-such-section")] {
        assert!(review_guidance_section_in(project.path(), path, section).is_err());
    }
    std::fs::create_dir_all(project.path().join(".hotsheet2")).unwrap();
    std::fs::write(
        project.path().join(GUIDANCE_OWNER_PATH),
        r#"{"schema_version":1,"owner":"rulesync"}"#,
    )
    .unwrap();
    let error = review_guidance_section_in(project.path(), "AGENTS.md", SECTION)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Rulesync"), "{error}");
}
