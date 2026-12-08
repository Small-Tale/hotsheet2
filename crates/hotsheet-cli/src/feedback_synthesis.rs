//! Private, review-gated AI feedback synthesis. No source text is sent to a model
//! and this module never publishes repository guidance.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use hotsheet_model::AiFeedbackRating;
use hotsheet_ticketing::AiFeedbackRecord;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Default, Serialize, Deserialize)]
struct ReviewState {
    #[serde(default)]
    reviewed: BTreeMap<String, String>,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct PendingReview {
    cursor: String,
    sources: BTreeMap<String, String>,
    providers: Vec<String>,
    errors: Vec<String>,
}

pub fn state_dir(store_root: &Path) -> Result<PathBuf> {
    let canonical = hotsheet_sync::paths::canonicalize(store_root)?;
    let hash = Sha256::digest(canonical.to_string_lossy().as_bytes());
    Ok(hotsheet_plugins::hotsheet_home()
        .join("feedback-synthesis")
        .join(hex(&hash[..12])))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn source_key(row: &AiFeedbackRecord) -> String {
    format!("{}\0{}\0{}", row.connection_id, row.ticket_id, row.note_id)
}

fn fingerprint(row: &AiFeedbackRecord) -> Result<String> {
    let bytes = serde_json::to_vec(&(
        &row.target,
        row.rating,
        &row.explanation,
        &row.rater,
        &row.edited_at,
        row.legacy,
    ))?;
    Ok(hex(&Sha256::digest(bytes)))
}

fn cursor(sources: &BTreeMap<String, String>) -> Result<String> {
    Ok(format!(
        "sha256:{}",
        hex(&Sha256::digest(serde_json::to_vec(sources)?))
    ))
}

fn private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

fn private_write(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let temp = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    hotsheet_sync::files::replace(&temp, path)?;
    Ok(())
}

fn read_state(path: &Path) -> Result<ReviewState> {
    match fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).context("invalid feedback review state")?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ReviewState::default()),
        Err(error) => Err(error.into()),
    }
}

/// Conservative, bounded patterns for private values in a locally reviewed draft.
/// Labeled names are removed; unlabeled title-case UI terms remain useful context.
static REDACTIONS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*", "[redacted]"),
        (r"(?i)\b[A-Z][A-Z0-9+.-]*://\S+", "[redacted]"),
        (r"(?i)(?:\b[A-Z0-9._%+-]+)?@[A-Z0-9._-]+\b", "[redacted]"),
        (
            r#"(^|[\s(\[{"'])(?:/[^\s)\]}"']+|~/[^\s)\]}"']+|[A-Za-z]:\\[^\s)\]}"']+)"#,
            "${1}[redacted]",
        ),
        (
            r"(?i)(\bauthorization\b\s*[:=]\s*)(?:bearer|basic)\s+[^\s,;]+",
            "${1}[redacted]",
        ),
        (
            r"(?i)(\b(?:token|access[_-]?token|refresh[_-]?token|api[_-]?key|client[_-]?secret|secret|secret access key|password|passwd|authorization|session[_-]?id)\b\s*[:=]\s*)[^\s,;]+",
            "${1}[redacted]",
        ),
        (r"(?i)(\b(?:token|secret|password|bearer)\b\s+)[^\s,;]+", "${1}[redacted]"),
        (r"(?i)(\bbearer\s+)[A-Za-z0-9._~+/-]{12,}", "${1}[redacted]"),
        (
            r"(?i)\b(?:gh[pousr]_[A-Za-z0-9_]+|github_pat_[A-Za-z0-9_]+|glpat-[A-Za-z0-9_-]+|xox[abprs]-[A-Za-z0-9-]+|sk[_-](?:live[_-])?[A-Za-z0-9_-]+|rk_live_[A-Za-z0-9_-]+|AKIA[A-Z0-9]{16}|ASIA[A-Z0-9]{16}|AIza[A-Za-z0-9_-]{20,})\b",
            "[redacted]",
        ),
        (r"\b[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b", "[redacted]"),
        (r"(?i)\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b", "[redacted]"),
        (r"\b\d{3}-\d{2}-\d{4}\b", "[redacted]"),
        (r"\b(?:\d{1,3}\.){3}\d{1,3}\b", "[redacted]"),
        (
            r"(?i)(\b(?:phone|mobile|tel|account[_ -]?id|customer[_ -]?id|credit[_ -]?card|card)\b\s*[:=]\s*)\+?[\d(). -]{7,}\d",
            "${1}[redacted]",
        ),
        (
            r"(?i:\b(?:name|contact|customer|client|user|reviewer|author|patient|person)\s*[:=]\s*)(?:[A-Z][a-z]+(?:[-'][A-Z][a-z]+)?)(?:\s+[A-Z][a-z]+(?:[-'][A-Z][a-z]+)?){0,2}",
            "[redacted]",
        ),
    ]
    .into_iter()
    .map(|(pattern, replacement)| (Regex::new(pattern).expect("valid redaction pattern"), replacement))
    .collect()
});

/// Remove common private values before text enters a local draft. Patterns cannot
/// recognize every name or secret, so human review remains mandatory.
fn redact(input: &str) -> String {
    let mut text = input
        .split_whitespace()
        .take(80)
        .collect::<Vec<_>>()
        .join(" ");
    for (pattern, replacement) in REDACTIONS.iter() {
        text = pattern.replace_all(&text, *replacement).into_owned();
    }
    text
}

fn reference(row: &AiFeedbackRecord) -> String {
    format!("{}/{}#{}", row.connection_id, row.slug, row.note_id)
}

fn semantic_terms(phrase: &str) -> BTreeSet<String> {
    let normalized = phrase
        .to_ascii_lowercase()
        .replace("don't", "not")
        .replace("doesn't", "not")
        .replace("shouldn't", "not");
    normalized
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| {
            !word.is_empty()
                && !matches!(
                    *word,
                    "a" | "an"
                        | "and"
                        | "are"
                        | "at"
                        | "be"
                        | "by"
                        | "for"
                        | "from"
                        | "i"
                        | "in"
                        | "is"
                        | "it"
                        | "my"
                        | "of"
                        | "on"
                        | "or"
                        | "our"
                        | "please"
                        | "redacted"
                        | "should"
                        | "that"
                        | "the"
                        | "this"
                        | "to"
                        | "we"
                        | "when"
                        | "with"
                )
        })
        .map(|word| {
            match word {
                "popup" | "popover" | "dropdown" => "menu",
                "stay" | "stays" | "keep" | "keeps" | "remain" | "remains" | "preserve" => "retain",
                "anchor" | "anchored" | "position" | "positioned" => "anchor",
                "badge" | "button" => "trigger",
                "beside" | "next" | "adjacent" => "near",
                "jump" | "jumps" | "move" | "moves" | "shift" | "shifts" => "move",
                "reload" | "rerender" | "morph" => "refresh",
                "reply" | "answer" => "response",
                "fails" | "failed" | "broken" | "error" => "failure",
                "lag" | "delay" => "slow",
                "never" | "without" => "not",
                _ => word,
            }
            .to_owned()
        })
        .collect()
}

fn related_phrases(left: &str, right: &str) -> bool {
    if left.eq_ignore_ascii_case(right) {
        return true;
    }
    let left = semantic_terms(left);
    let right = semantic_terms(right);
    if left.contains("not") != right.contains("not") {
        return false;
    }
    let shared = left.intersection(&right).count();
    shared >= 3 && shared * 4 >= left.union(&right).count() * 3
}

struct Theme<'a> {
    phrase: String,
    variants: Vec<String>,
    scope: String,
    evidence: Vec<&'a AiFeedbackRecord>,
}

fn group_themes<'a>(
    groups: BTreeMap<(String, String), Vec<&'a AiFeedbackRecord>>,
) -> Vec<Theme<'a>> {
    let mut themes: Vec<Theme<'a>> = Vec::new();
    for ((scope, phrase), evidence) in groups {
        if let Some(theme) = themes.iter_mut().find(|theme| {
            theme.scope == scope
                && theme
                    .variants
                    .iter()
                    .all(|variant| related_phrases(variant, &phrase))
        }) {
            theme.variants.push(phrase);
            theme.evidence.extend(evidence);
        } else {
            themes.push(Theme {
                phrase: phrase.clone(),
                variants: vec![phrase],
                scope,
                evidence,
            });
        }
    }
    themes
}

fn render_draft(
    rows: &[AiFeedbackRecord],
    providers: &[String],
    errors: &[(String, String)],
    removed: &[String],
    proposed_cursor: &str,
) -> String {
    let mut out = String::from("# AI feedback synthesis — review draft\n\n");
    out.push_str("Private local draft. Edit or reject every candidate before adding accepted guidance to repository docs. No guidance is published by this command.\n\n");
    out.push_str(&format!(
        "Review window: {} through {} (source creation and last edit).\n\n",
        rows.iter()
            .map(|r| r.created_at.as_str())
            .min()
            .unwrap_or("none"),
        rows.iter()
            .map(|r| r.edited_at.as_str())
            .max()
            .unwrap_or("none")
    ));
    out.push_str(&format!(
        "Selected providers: {}.\n\n",
        providers.join(", ")
    ));
    if !errors.is_empty() {
        out.push_str("## Coverage gaps\n\n");
        for (provider, error) in errors {
            out.push_str(&format!("- `{provider}`: {}\n", redact(error)));
        }
        out.push('\n');
    }

    let mut groups: BTreeMap<(String, String), Vec<&AiFeedbackRecord>> = BTreeMap::new();
    let mut uncertain = Vec::new();
    for row in rows {
        let Some(rating) = row.rating else {
            uncertain.push(format!(
                "- {}: rating withdrawn; check prior guidance.",
                reference(row)
            ));
            continue;
        };
        let Some(explanation) = row.explanation.as_deref() else {
            uncertain.push(format!(
                "- {}: {rating:?} without an explanation.",
                reference(row)
            ));
            continue;
        };
        let phrase = redact(explanation);
        if row.legacy || phrase.is_empty() || phrase == "[redacted]" {
            uncertain.push(format!(
                "- {}: legacy or redacted evidence needs triage.",
                reference(row)
            ));
            continue;
        }
        groups
            .entry((
                row.target.split(':').next().unwrap_or("unknown").to_owned(),
                phrase.to_ascii_lowercase(),
            ))
            .or_default()
            .push(row);
    }

    let mut recurring = Vec::new();
    for theme in group_themes(groups) {
        let evidence = &theme.evidence;
        let independent = evidence
            .iter()
            .filter_map(|row| row.rater.as_ref()?.id.as_deref())
            .collect::<BTreeSet<_>>();
        if independent.len() >= 2 {
            recurring.push(theme);
        } else {
            uncertain.push(format!(
                "- Candidate `{}` with {} source(s), below the independent-example threshold: {}.",
                theme.phrase,
                evidence.len(),
                evidence
                    .iter()
                    .map(|row| reference(row))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    recurring.sort_by(|a, b| {
        b.evidence
            .len()
            .cmp(&a.evidence.len())
            .then(a.phrase.cmp(&b.phrase))
    });
    out.push_str("## Candidate themes\n\n");
    if recurring.is_empty() {
        out.push_str("No recurring theme meets the two-independent-rater threshold.\n\n");
    }
    for theme in recurring.iter().take(5) {
        let evidence = &theme.evidence;
        let positive = evidence
            .iter()
            .filter(|r| r.rating == Some(AiFeedbackRating::Helpful))
            .count();
        let negative = evidence.len() - positive;
        out.push_str(&format!("### {}\n\n", theme.phrase));
        if positive > 0 && negative > 0 {
            out.push_str(&format!(
                "Proposed action: investigate conflicting ratings before adopting guidance. Scope: {} feedback in the selected providers. Human review and editing required.\n\n",
                theme.scope
            ));
        } else {
            out.push_str(&format!(
                "Proposed action: consider `{}`. Scope: {} feedback in the selected providers. Human review and editing required.\n\n",
                theme.phrase, theme.scope
            ));
        }
        if theme.variants.len() > 1 {
            out.push_str(&format!(
                "Related formulations: {}.\n\n",
                theme
                    .variants
                    .iter()
                    .map(|variant| format!("`{variant}`"))
                    .collect::<Vec<_>>()
                    .join("; ")
            ));
        }
        out.push_str(&format!(
            "Evidence: {} distinct notes ({} helpful, {} not helpful).\n\n",
            evidence.len(),
            positive,
            negative
        ));
        if positive > 0 && negative > 0 {
            out.push_str("Conflicting ratings: identify the context where each applies before accepting guidance.\n\n");
        }
        out.push_str("Sources: ");
        out.push_str(
            &evidence
                .iter()
                .map(|row| format!("`{}`", reference(row)))
                .collect::<Vec<_>>()
                .join(", "),
        );
        out.push_str(".\n\n");
    }
    for theme in recurring.iter().skip(5) {
        uncertain.push(format!(
            "- Additional recurring candidate for review: {}.",
            theme
                .evidence
                .iter()
                .map(|row| reference(row))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out.push_str("## Conflicting or uncertain evidence\n\n");
    for item in uncertain {
        out.push_str(&item);
        out.push('\n');
    }
    for key in removed {
        let mut parts = key.split('\0');
        let connection = parts.next().unwrap_or("unknown");
        let ticket = parts.next().unwrap_or("unknown");
        let note = parts.next().unwrap_or("unknown");
        out.push_str(&format!(
            "- Removed source `{connection}/{ticket}#{note}`: check whether prior guidance needs revision.\n"
        ));
    }
    if rows.is_empty() && removed.is_empty() {
        out.push_str("No readable new source records.\n");
    }
    out.push_str("\n## Proposed tickets\n\nReview these source tickets for concrete repairs; open a new ticket only after human triage:\n\n");
    let tickets = rows
        .iter()
        .map(|row| format!("{}/{}", row.connection_id, row.slug))
        .collect::<BTreeSet<_>>();
    for ticket in tickets.iter().take(10) {
        out.push_str(&format!(
            "- [ ] `{ticket}` — proposed action: [human review required]\n"
        ));
    }
    if tickets.len() > 10 {
        out.push_str(&format!(
            "- {} additional source tickets omitted from this concise draft.\n",
            tickets.len() - 10
        ));
    }
    out.push('\n');
    out.push_str(&format!(
        "Proposed last-reviewed cursor: `{proposed_cursor}`.\n"
    ));
    out
}

/// Prepare or reuse a private draft. The review state advances only through
/// `accept_review`, so a repeated prepare is idempotent and preserves human edits.
pub fn prepare(
    dir: &Path,
    providers: &[String],
    rows: Vec<AiFeedbackRecord>,
    errors: &[(String, String)],
) -> Result<Option<PathBuf>> {
    if providers.is_empty() {
        bail!("select at least one provider connection");
    }
    private_dir(dir)?;
    let reviewed = read_state(&dir.join("reviewed.json"))?;
    let mut current = BTreeMap::new();
    let mut unique = BTreeMap::new();
    for row in rows {
        let key = source_key(&row);
        current.insert(key.clone(), fingerprint(&row)?);
        unique.insert(key, row);
    }
    let new_rows = unique
        .into_iter()
        .filter_map(|(key, row)| (reviewed.reviewed.get(&key) != current.get(&key)).then_some(row))
        .collect::<Vec<_>>();
    let failed = errors
        .iter()
        .map(|(provider, _)| provider.as_str())
        .collect::<BTreeSet<_>>();
    let removed = reviewed
        .reviewed
        .keys()
        .filter(|key| {
            let provider = key.split('\0').next().unwrap_or_default();
            providers.iter().any(|selected| selected == provider)
                && !failed.contains(provider)
                && !current.contains_key(*key)
        })
        .cloned()
        .collect::<Vec<_>>();
    let mut proposed = reviewed.reviewed.clone();
    proposed.extend(current);
    for key in &removed {
        proposed.remove(key);
    }
    let proposed_cursor = cursor(&proposed)?;
    let draft_path = dir.join("draft.md");
    let pending_path = dir.join("pending.json");
    let error_keys = errors
        .iter()
        .map(|(provider, error)| format!("{provider}:{}", hex(&Sha256::digest(error.as_bytes()))))
        .collect::<Vec<_>>();
    if let Ok(bytes) = fs::read(&pending_path) {
        let pending: PendingReview = serde_json::from_slice(&bytes)?;
        if pending.cursor == proposed_cursor
            && pending.providers == providers
            && pending.errors == error_keys
            && draft_path.is_file()
        {
            return Ok(Some(draft_path));
        }
        bail!(
            "a review draft is pending; accept or archive it before preparing a changed source set"
        );
    }
    if new_rows.is_empty() && removed.is_empty() {
        return Ok(None);
    }
    let pending = PendingReview {
        cursor: proposed_cursor.clone(),
        sources: proposed,
        providers: providers.to_vec(),
        errors: error_keys,
    };
    private_write(
        &draft_path,
        render_draft(&new_rows, providers, errors, &removed, &proposed_cursor).as_bytes(),
    )?;
    private_write(&pending_path, &serde_json::to_vec_pretty(&pending)?)?;
    Ok(Some(draft_path))
}

/// Explicit human acknowledgement only advances the local cursor. A maintainer must
/// separately edit and commit accepted repository guidance.
pub fn accept_review(dir: &Path) -> Result<String> {
    let pending_path = dir.join("pending.json");
    let pending: PendingReview =
        serde_json::from_slice(&fs::read(&pending_path).context("no prepared review draft")?)?;
    if !dir.join("draft.md").is_file() {
        bail!("the review draft is missing");
    }
    let reviewed = ReviewState {
        reviewed: pending.sources,
        cursor: Some(pending.cursor.clone()),
    };
    private_write(
        &dir.join("reviewed.json"),
        &serde_json::to_vec_pretty(&reviewed)?,
    )?;
    fs::remove_file(pending_path)?;
    Ok(pending.cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_model::{AttachmentActorRole, NoteActor};

    fn row(
        note: &str,
        rater: &str,
        rating: Option<AiFeedbackRating>,
        explanation: Option<&str>,
    ) -> AiFeedbackRecord {
        AiFeedbackRecord {
            connection_id: "local".into(),
            ticket_id: "ticket-1".into(),
            slug: "HS-ONE".into(),
            note_id: note.into(),
            target: "activity:run".into(),
            rating,
            explanation: explanation.map(str::to_owned),
            rater: Some(NoteActor {
                role: AttachmentActorRole::Human,
                id: Some(rater.into()),
                on_behalf_of: None,
            }),
            created_at: "2026-10-01T00:00:00Z".into(),
            edited_at: "2026-10-02T00:00:00Z".into(),
            legacy: false,
        }
    }

    #[test]
    fn drafts_deduplicate_correct_withdraw_and_wait_for_human_acceptance() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let providers = vec!["local".to_owned()];
        let first = row(
            "a",
            "rater-1",
            Some(AiFeedbackRating::NotHelpful),
            Some("Give shorter answers"),
        );
        let second = row(
            "b",
            "rater-2",
            Some(AiFeedbackRating::Helpful),
            Some("Give shorter answers"),
        );
        let draft = prepare(
            dir,
            &providers,
            vec![first.clone(), second.clone(), first.clone()],
            &[],
        )
        .unwrap()
        .unwrap();
        let text = fs::read_to_string(&draft).unwrap();
        assert!(text.contains("give shorter answers"));
        assert!(text.contains("Proposed action: investigate conflicting ratings"));
        assert!(text.contains("Scope: activity feedback"));
        assert!(text.contains("Conflicting ratings"));
        assert!(text.contains("2 distinct notes (1 helpful, 1 not helpful)"));
        assert!(text.contains("local/HS-ONE#a"));
        fs::write(&draft, "human edited draft").unwrap();
        assert_eq!(
            prepare(dir, &providers, vec![first.clone(), second.clone()], &[]).unwrap(),
            Some(draft.clone())
        );
        assert_eq!(fs::read_to_string(&draft).unwrap(), "human edited draft");
        let accepted = accept_review(dir).unwrap();
        assert!(accepted.starts_with("sha256:"));
        assert!(
            prepare(dir, &providers, vec![first.clone(), second.clone()], &[])
                .unwrap()
                .is_none()
        );

        let mut corrected = first;
        corrected.rating = Some(AiFeedbackRating::Helpful);
        corrected.edited_at = "2026-10-03T00:00:00Z".into();
        let draft = prepare(
            dir,
            &providers,
            vec![corrected.clone(), second.clone()],
            &[],
        )
        .unwrap()
        .unwrap();
        let changed = fs::read_to_string(&draft).unwrap();
        assert!(changed.contains("below the independent-example threshold"));
        assert!(changed.contains("local/HS-ONE#a"));
        assert!(!changed.contains("local/HS-ONE#b"));
        assert!(
            prepare(dir, &providers, vec![second.clone()], &[]).is_err(),
            "pending edits must not be overwritten"
        );
        accept_review(dir).unwrap();

        corrected.rating = None;
        corrected.explanation = None;
        corrected.edited_at = "2026-10-04T00:00:00Z".into();
        let withdrawn = prepare(dir, &providers, vec![corrected, second.clone()], &[])
            .unwrap()
            .unwrap();
        assert!(
            fs::read_to_string(withdrawn)
                .unwrap()
                .contains("rating withdrawn")
        );
        accept_review(dir).unwrap();
        let removed = prepare(dir, &providers, vec![second], &[])
            .unwrap()
            .unwrap();
        assert!(
            fs::read_to_string(removed)
                .unwrap()
                .contains("Removed source")
        );
    }

    #[test]
    fn paraphrased_feedback_groups_locally_without_merging_distinct_behaviors_or_scopes() {
        assert!(related_phrases(
            "Keep status popup anchored beside trigger",
            "Status menu should stay anchored next to badge"
        ));
        assert!(!related_phrases(
            "Keep status popup anchored beside trigger",
            "Keep status menu open beside trigger"
        ));
        assert!(!related_phrases(
            "Keep status popup anchored beside trigger",
            "Do not keep status popup anchored beside trigger"
        ));
        let first = row(
            "a",
            "rater-1",
            Some(AiFeedbackRating::NotHelpful),
            Some("Keep status popup anchored beside trigger"),
        );
        let second = row(
            "b",
            "rater-2",
            Some(AiFeedbackRating::NotHelpful),
            Some("Status menu should stay anchored next to badge"),
        );
        let unrelated = row(
            "c",
            "rater-3",
            Some(AiFeedbackRating::Helpful),
            Some("Keep status menu open beside trigger"),
        );
        let mut other_scope = row(
            "d",
            "rater-4",
            Some(AiFeedbackRating::Helpful),
            Some("Status menu should stay anchored next to badge"),
        );
        other_scope.target = "note:another".into();
        let draft = render_draft(
            &[first, second, unrelated, other_scope],
            &["local".into()],
            &[],
            &[],
            "cursor",
        );
        assert!(draft.contains("Related formulations:"));
        assert!(draft.contains("2 distinct notes (0 helpful, 2 not helpful)"));
        assert!(draft.contains("below the independent-example threshold"));
        assert!(draft.contains("local/HS-ONE#c"));
        assert!(draft.contains("local/HS-ONE#d"));
    }

    #[test]
    fn redacts_sensitive_text_and_marks_legacy_or_unreadable_sources_uncertain() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let providers = vec!["local".to_owned(), "github".to_owned()];
        let mut legacy = row(
            "old",
            "legacy",
            Some(AiFeedbackRating::Helpful),
            Some("contact me@example.com at /Users/alice/private with ghp_secret"),
        );
        legacy.legacy = true;
        let draft = prepare(
            dir,
            &providers,
            vec![legacy],
            &[(
                "github".into(),
                "ai_feedback unsupported at https://api.example.com?token=private".into(),
            )],
        )
        .unwrap()
        .unwrap();
        let text = fs::read_to_string(draft).unwrap();
        assert!(text.contains("Coverage gaps"));
        assert!(text.contains("legacy or redacted evidence needs triage"));
        assert!(!text.contains("me@example.com"));
        assert!(!text.contains("/Users/alice"));
        assert!(!text.contains("ghp_secret"));
        assert!(!text.contains("api.example.com"));
        assert!(
            !fs::read_to_string(dir.join("pending.json"))
                .unwrap()
                .contains("api.example.com")
        );
        assert_eq!(
            redact("email me@example.com token ghp_secret path /Users/alice"),
            "email [redacted] token [redacted] path [redacted]"
        );
    }

    #[test]
    fn redacts_labeled_people_identifiers_and_uncommon_secrets_without_erasing_feedback() {
        let input = "For name: Alice Smith, improve Save Draft after phone: +1-415-555-0199 failed. \
            The request 550e8400-e29b-41d4-a716-446655440000 used api_key: private-key-987 \
            and Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signature123. \
            The same issue appears with AKIAABCDEFGHIJKLMNOP and 192.168.1.25.";
        let result = redact(input);
        for secret in [
            "Alice",
            "Smith",
            "415",
            "550e8400",
            "private-key-987",
            "eyJhbGci",
            "AKIAABCDEFGHIJKLMNOP",
            "192.168.1.25",
        ] {
            assert!(!result.contains(secret), "leaked {secret}: {result}");
        }
        assert!(result.contains("improve Save Draft"));
        assert!(result.contains("The same issue appears"));
        let variants = redact(
            "Keep the loading state after token=opaque123 and password hunter2. \
             Authorization: Bearer opaque456 @private-user alice@internal \
             card: 4111 1111 1111 1111 app://private/session",
        );
        for secret in [
            "opaque123",
            "hunter2",
            "opaque456",
            "@private-user",
            "alice@internal",
            "4111",
            "app://private",
        ] {
            assert!(!variants.contains(secret), "leaked {secret}: {variants}");
        }
        assert!(variants.contains("Keep the loading state"));
        assert_eq!(
            redact("Open (/Users/alice/private) again"),
            "Open ([redacted]) again"
        );
    }

    #[test]
    fn private_review_draft_redacts_structured_values_before_writing() {
        let temp = tempfile::tempdir().unwrap();
        let source = row(
            "private",
            "rater-1",
            Some(AiFeedbackRating::NotHelpful),
            Some(
                "contact: Jane Doe asked to retain selection after client_secret=shh-123456 and SSN 123-45-6789",
            ),
        );
        let draft = prepare(temp.path(), &["local".into()], vec![source], &[])
            .unwrap()
            .unwrap();
        let content = fs::read_to_string(draft).unwrap();
        assert!(content.contains("retain selection"));
        assert!(!content.contains("Jane Doe"));
        assert!(!content.contains("shh-123456"));
        assert!(!content.contains("123-45-6789"));
    }

    #[test]
    fn a_provider_error_does_not_retract_reviewed_sources() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let providers = vec!["local".to_owned()];
        let source = row(
            "a",
            "rater-1",
            Some(AiFeedbackRating::Helpful),
            Some("Keep the context"),
        );
        prepare(dir, &providers, vec![source.clone()], &[]).unwrap();
        accept_review(dir).unwrap();
        assert!(
            prepare(
                dir,
                &providers,
                vec![],
                &[("local".into(), "offline".into())]
            )
            .unwrap()
            .is_none()
        );
        assert!(
            prepare(dir, &providers, vec![source], &[])
                .unwrap()
                .is_none()
        );
        let removed = prepare(dir, &providers, vec![], &[]).unwrap().unwrap();
        assert!(
            fs::read_to_string(removed)
                .unwrap()
                .contains("Removed source")
        );
    }
}
