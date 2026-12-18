//! Review and resolve one customized managed guidance section (HS2-762WT3).
//!
//! Refresh and apply merge a cleanly mergeable edit on their own; this is the headless path
//! for the rest: it shows the base, your version, the new version and a proposal with
//! conflict markers, and saves a resolution (a hand-merged result, your version at the new
//! version, or the new version). `hotsheet-cli guidance merge` is its command line.

use std::path::Path;

use sha2::{Digest, Sha256};

use super::{
    GUIDANCE_SECTIONS, PlanFs, SetupError, bundled_bodies, guidance_bounds, guidance_parts,
    guidance_section_version, guidance_with_specifics, merge_customized_section,
    rulesync_owns_guidance,
};

/// Where one managed section stands against the version Hot Sheet would install now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionStatus {
    /// The installed text is the new version.
    Current,
    /// The installed text is an unedited earlier version; refresh replaces it.
    Upgrade,
    /// Edited at the new version or a later one: a local choice with nothing to merge.
    Customized,
    /// Edited at an earlier version and merges cleanly; refresh applies the proposal.
    Clean,
    /// Edited at an earlier version and conflicts with the new version.
    Conflict,
    /// Edited at an earlier version whose generated text is unknown, so it cannot merge.
    UnknownBase,
}

/// One section's review: the three inputs, the proposal and a revision for the save check.
#[derive(Debug, Clone, serde::Serialize)]
pub struct GuidanceSectionReview {
    pub section: String,
    pub path: String,
    pub status: SectionStatus,
    pub installed_version: Option<u64>,
    pub new_version: u64,
    /// The generated text your edit started from, when known.
    pub base: Option<String>,
    /// The installed section without its project specifics.
    pub yours: String,
    /// The SHA-256 of `yours`; a save with `expected_sha256` is refused once it changed.
    pub yours_sha256: String,
    pub new: String,
    /// The merge result, with conflict markers around each conflicting region.
    pub proposed: Option<String>,
    pub conflicts: usize,
}

/// How to resolve a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SectionResolution {
    /// Keep your text and mark it as the new version, so it stops asking until the next one.
    KeepMine,
    /// Replace your text with the new version (reset to managed); specifics stay.
    UseNew,
    /// Save a hand-merged section; it must keep the begin and end markers and no conflict
    /// marker may remain.
    Merged(String),
}

/// Review `section` in the project-relative instruction file `path`.
pub fn review_guidance_section_in(
    project: &Path,
    path: &str,
    section: &str,
) -> Result<GuidanceSectionReview, SetupError> {
    refuse_rulesync(project)?;
    let contents = read(project, path)?;
    review(project, &contents, path, section)
}

/// Save a resolution of `section` in `path` and return the section's review afterwards.
pub fn resolve_guidance_section_in(
    project: &Path,
    path: &str,
    section: &str,
    resolution: &SectionResolution,
    expected_sha256: Option<&str>,
) -> Result<GuidanceSectionReview, SetupError> {
    refuse_rulesync(project)?;
    let contents = read(project, path)?;
    let review = review(project, &contents, path, section)?;
    if expected_sha256.is_some_and(|expected| expected != review.yours_sha256) {
        return Err(invalid(format!(
            "{section} in {path} changed since it was reviewed; review it again"
        )));
    }
    let new_begin = review.new.lines().next().unwrap_or_default();
    let resolved = match resolution {
        SectionResolution::UseNew => review.new.clone(),
        SectionResolution::KeepMine => with_begin(&review.yours, new_begin),
        SectionResolution::Merged(text) => {
            let text = text.trim();
            if crate::guidance_merge::has_conflict_markers(text) {
                return Err(invalid(format!(
                    "the merged {section} still has conflict markers; resolve each one first"
                )));
            }
            let begin = format!("<!-- hotsheet:begin section={section} v=");
            let end = format!("<!-- hotsheet:end section={section} -->");
            if !text
                .lines()
                .next()
                .is_some_and(|line| line.trim().starts_with(&begin))
                || text.lines().last().map(str::trim) != Some(end.as_str())
                || text.matches(&begin).count() != 1
                || text.matches(&end).count() != 1
            {
                return Err(invalid(format!(
                    "the merged {section} must start with its `{begin}N -->` line and end with `{end}`"
                )));
            }
            with_begin(text, new_begin)
        }
    };
    let (start, finish) = guidance_bounds(&contents, section).expect("reviewed section exists");
    let (_, specifics) = guidance_parts(&contents[start..finish], section).ok_or_else(|| {
        invalid(format!(
            "{section} in {path} has a malformed specifics block"
        ))
    })?;
    let mut updated = contents.clone();
    updated.replace_range(
        start..finish,
        &guidance_with_specifics(&resolved, section, specifics),
    );
    if updated != contents {
        write(project, path, &updated)?;
    }
    self::review(project, &updated, path, section)
}

fn review(
    project: &Path,
    contents: &str,
    path: &str,
    section: &str,
) -> Result<GuidanceSectionReview, SetupError> {
    let (new, known) = managed_versions(project, path, section)?;
    let (start, finish) = guidance_bounds(contents, section)
        .ok_or_else(|| invalid(format!("{path} has no {section} section")))?;
    let (yours, _) = guidance_parts(&contents[start..finish], section).ok_or_else(|| {
        invalid(format!(
            "{section} in {path} has a malformed specifics block"
        ))
    })?;
    let installed_version = guidance_section_version(&yours, section);
    let new_version = guidance_section_version(&new, section).unwrap_or(0);
    let mut review = GuidanceSectionReview {
        section: section.to_owned(),
        path: path.to_owned(),
        status: SectionStatus::Customized,
        installed_version,
        new_version,
        base: None,
        yours_sha256: Sha256::digest(yours.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
        yours,
        new,
        proposed: None,
        conflicts: 0,
    };
    if review.yours == review.new {
        review.status = SectionStatus::Current;
    } else if known.iter().any(|body| body.trim() == review.yours) {
        review.status = SectionStatus::Upgrade;
        review.base = Some(review.yours.clone());
        review.proposed = Some(review.new.clone());
    } else if let Some(merge) = merge_customized_section(
        section,
        &review.yours,
        &review.new,
        known.iter().map(String::as_str),
    ) {
        review.base = merge.base;
        review.status = SectionStatus::UnknownBase;
        if let Some(merge) = merge.merge {
            review.status = if merge.is_clean() {
                SectionStatus::Clean
            } else {
                SectionStatus::Conflict
            };
            review.conflicts = merge.conflicts;
            review.proposed = Some(merge.text);
        }
    }
    Ok(review)
}

/// The version Hot Sheet installs for `section` in `path`, and every generated body it
/// knows for that section. A selected source rule supersedes the bundled copy in AGENTS.md.
fn managed_versions(
    project: &Path,
    path: &str,
    section: &str,
) -> Result<(String, Vec<String>), SetupError> {
    let config = crate::guidance_sources::load(project)?;
    let bundled = GUIDANCE_SECTIONS
        .iter()
        .find(|candidate| candidate.name == section);
    let mut known: Vec<String> = bundled
        .into_iter()
        .flat_map(bundled_bodies)
        .map(str::to_owned)
        .collect();
    let offered = config
        .sources
        .iter()
        .flat_map(|source| source.rules.iter().map(move |rule| (source, rule)))
        .filter(|(_, rule)| {
            rule.name != "hotsheet-workflow"
                && rule.name.strip_prefix("hotsheet-").unwrap_or(&rule.name) == section
        })
        .collect::<Vec<_>>();
    if path == "AGENTS.md" && config.explicit_selection && !offered.is_empty() {
        for (_, rule) in &offered {
            known.push(rule.body.clone());
            known.extend(rule.known_bodies.iter().cloned());
            known.extend(rule.historical_versions.iter().map(|old| old.body.clone()));
        }
        let selected = offered
            .iter()
            .find(|(source, rule)| source.selected_rules.contains(&rule.name))
            .ok_or_else(|| {
                invalid(format!(
                    "{section} is not selected from any guidance source, so Hot Sheet does not manage it"
                ))
            })?;
        let chosen = crate::guidance_sources::chosen_rule(selected.0, selected.1);
        return Ok((chosen.body.trim().to_owned(), known));
    }
    match bundled {
        Some(bundled) if !config.disabled_sections.iter().any(|off| off == section) => {
            Ok((bundled.current.trim().to_owned(), known))
        }
        Some(_) => Err(invalid(format!(
            "the bundled {section} section is turned off for this project"
        ))),
        None => Err(invalid(format!(
            "{section} is not a managed guidance section"
        ))),
    }
}

fn with_begin(text: &str, begin: &str) -> String {
    match text.split_once('\n') {
        Some((_, rest)) => format!("{begin}\n{rest}"),
        None => begin.to_owned(),
    }
}

fn refuse_rulesync(project: &Path) -> Result<(), SetupError> {
    if rulesync_owns_guidance(&PlanFs::default(), project)? {
        return Err(invalid(
            "Rulesync owns this project's instructions; merging its rule inputs is not supported yet (HS2-QCMBN0)"
                .into(),
        ));
    }
    Ok(())
}

fn read(project: &Path, path: &str) -> Result<String, SetupError> {
    if !matches!(path, "AGENTS.md" | "CLAUDE.md") {
        return Err(invalid(format!(
            "{path} is not a managed instruction file; use AGENTS.md or CLAUDE.md"
        )));
    }
    let full = project.join(path);
    std::fs::read_to_string(&full).map_err(|source| SetupError::Io {
        path: path.to_owned(),
        source,
    })
}

fn write(project: &Path, path: &str, contents: &str) -> Result<(), SetupError> {
    let full = project.join(path);
    let io = |source| SetupError::Io {
        path: path.to_owned(),
        source,
    };
    let staged = full.with_file_name(format!(".{path}.hotsheet-{}.tmp", std::process::id()));
    std::fs::write(&staged, contents).map_err(io)?;
    hotsheet_sync::files::replace(&staged, &full).map_err(|error| {
        let _ = std::fs::remove_file(&staged); // best-effort cleanup; the replace error is returned
        io(error)
    })
}

fn invalid(message: String) -> SetupError {
    SetupError::GuidanceSource(crate::guidance_sources::GuidanceSourceError::Invalid(
        message,
    ))
}
