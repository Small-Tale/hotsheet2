//! A project's periodic activity digest (HS2-D33WPH): what happened in a time window,
//! what is at risk, and which decisions were recorded, built deterministically from the
//! index and the touched tickets' notes. No AI turn, no network, no writes.
//!
//! The same digest backs `hotsheet-cli digest` and the scheduled delivery (HS2-0JTWR2), so a
//! person can always pull exactly what would have been sent.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use hotsheet_model::Ulid;
use hotsheet_ticketing::TicketRow;
use hotsheet_ticketing::ops::TicketQuery;
use hotsheet_ticketing::{FsStore, StoreError};

use crate::{Index, IndexError};

/// A digest could not be read: the index query or a listed ticket file failed.
#[derive(Debug, thiserror::Error)]
pub enum DigestError {
    #[error(transparent)]
    Index(#[from] IndexError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// A ticket named in a digest section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestItem {
    pub slug: String,
    pub title: String,
    pub status: Option<String>,
}

/// One answered question of a decision: its question, when the answer names one, and every
/// chosen option's label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestAnswer {
    pub question: Option<String>,
    pub options: Vec<String>,
}

/// A decision answered in the window: a note recording selected choices on a ticket.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestDecision {
    pub slug: String,
    pub title: String,
    pub note_id: String,
    /// The first chosen option's label. Kept for digests recorded before HS2-JK134R.
    pub choice: String,
    /// HS2-JK134R: every answered question with every chosen option, in note order.
    #[serde(default)]
    pub answers: Vec<DigestAnswer>,
}

/// HS2-JK134R: a finished main CI run in the window, read from the machine-local CI status
/// cache (`docs/32-notifier-plugins.md` §32.8.5). Never fetched from a provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DigestCiRun {
    pub workflow: Option<String>,
    pub branch: String,
    pub sha: Option<String>,
    /// `success`, `failure`, or `cancelled`.
    pub status: String,
    pub finished_at: String,
    pub run_url: Option<String>,
}

/// One run as the server keeps it in `<machine home>/ci-status.json`: only the members the
/// digest reads. Times are Unix milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedCiRun {
    pub status: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub sha: Option<String>,
    #[serde(default)]
    pub run_url: Option<String>,
    #[serde(default)]
    pub workflow: Option<String>,
    #[serde(default)]
    pub finished_at_ms: Option<i64>,
    pub reported_at_ms: i64,
}

/// Cached runs by checkout id.
pub type CachedCiRuns = BTreeMap<String, Vec<CachedCiRun>>;

/// One window of a store's activity, sections in reading order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Digest {
    pub since: String,
    pub until: String,
    pub created_count: usize,
    pub completed: Vec<DigestItem>,
    pub verified: Vec<DigestItem>,
    pub new_bugs: Vec<DigestItem>,
    /// Open tickets waiting on a person now (feedback needed).
    pub waiting_on_you: Vec<DigestItem>,
    /// Started work under a live claim whose ETA has passed by the end of the window.
    pub overdue: Vec<DigestItem>,
    pub decisions: Vec<DigestDecision>,
    /// HS2-JK134R: finished main CI runs in the window, green or red. Context only: they never
    /// make a digest worth sending by themselves.
    #[serde(default)]
    pub main_ci: Vec<DigestCiRun>,
}

impl Digest {
    /// Nothing happened in the window, so a scheduled digest is not sent (HS2-D33WPH: "unless
    /// there was no activity during the time window"). Live state (waiting on you, overdue)
    /// is shown when a digest goes out, but never makes one go out by itself; neither do main
    /// CI runs (HS2-JK134R).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.created_count == 0
            && self.completed.is_empty()
            && self.verified.is_empty()
            && self.new_bugs.is_empty()
            && self.decisions.is_empty()
    }
}

/// The headers of an answer: one option chosen, or several.
const SELECTED_CHOICE_HEADERS: [&str; 2] = ["Selected choice:", "Selected choices:"];

/// The branches whose CI runs are "main CI".
const MAIN_BRANCHES: [&str; 2] = ["main", "master"];

fn rfc3339(instant: OffsetDateTime) -> String {
    instant
        .to_offset(time::UtcOffset::UTC)
        .format(&Rfc3339)
        .unwrap_or_default()
}

fn item(row: &TicketRow) -> DigestItem {
    DigestItem {
        slug: row.slug.clone(),
        title: row.title.clone(),
        status: row.status.clone(),
    }
}

fn parse(raw: Option<&str>) -> Option<OffsetDateTime> {
    raw.and_then(|value| OffsetDateTime::parse(value, &Rfc3339).ok())
}

/// The window `[since, until)` of one store. `until` is also "now" for the state sections
/// (waiting on you, overdue), so a digest built for a past window still reads current state.
pub fn build(
    index: &Index,
    store: &FsStore,
    since: OffsetDateTime,
    until: OffsetDateTime,
) -> Result<Digest, DigestError> {
    let (from, to) = (rfc3339(since), rfc3339(until));
    let in_window = |raw: Option<&str>| parse(raw).is_some_and(|at| at >= since && at < until);
    let query = |q: TicketQuery| index.query(&q);

    let created = query(TicketQuery {
        created_after: Some(from.clone()),
        created_before: Some(to.clone()),
        ..Default::default()
    })?
    .into_iter()
    .filter(|row| in_window(row.created_at.as_deref()))
    .collect::<Vec<_>>();
    let new_bugs = created
        .iter()
        .filter(|row| row.category.as_deref() == Some("bug"))
        .map(item)
        .collect();
    let completed = query(TicketQuery {
        completed_after: Some(from.clone()),
        completed_before: Some(to.clone()),
        ..Default::default()
    })?
    .iter()
    .filter(|row| in_window(row.completed_at.as_deref()))
    .map(item)
    .collect();
    let verified = query(TicketQuery {
        verified_after: Some(from.clone()),
        verified_before: Some(to.clone()),
        ..Default::default()
    })?
    .iter()
    .filter(|row| in_window(row.verified_at.as_deref()))
    .map(item)
    .collect();
    let open = query(TicketQuery {
        open_only: true,
        ..Default::default()
    })?;
    let waiting_on_you = open
        .iter()
        .filter(|row| row.feedback_needed)
        .map(item)
        .collect();
    let overdue = open
        .iter()
        .filter(|row| {
            // A live claim (lease not yet expired) whose ETA has passed: someone holds the
            // work but it is late. An expired lease is no one's work, so it is not "overdue".
            row.status.as_deref() == Some("started")
                && row.claimed_by.is_some()
                && parse(row.claim_lease_expires_at.as_deref()).is_some_and(|lease| lease > until)
                && parse(row.claim_eta_at.as_deref()).is_some_and(|eta| eta < until)
        })
        .map(item)
        .collect();

    // Decisions: only tickets touched in the window can hold a note created in it.
    let touched = query(TicketQuery {
        updated_after: Some(from.clone()),
        ..Default::default()
    })?;
    let ids = touched
        .iter()
        .filter_map(|row| Ulid::from_string(&row.id).ok())
        .collect::<Vec<_>>();
    let mut decisions = Vec::new();
    for ticket in crate::read_listed_tickets(store, &ids)? {
        for note in &ticket.notes {
            if !note
                .created_at
                .instant()
                .is_some_and(|at| at >= since && at < until)
            {
                continue;
            }
            let answers = selected_answers(&note.text, note.response_to.is_some());
            if let Some(choice) = answers.first().and_then(|answer| answer.options.first()) {
                decisions.push(DigestDecision {
                    slug: ticket.slug.clone(),
                    title: ticket.title.clone(),
                    note_id: note.id.to_string(),
                    choice: choice.clone(),
                    answers,
                });
            }
        }
    }
    decisions.sort_by(|a, b| (&a.slug, &a.note_id).cmp(&(&b.slug, &b.note_id)));

    Ok(Digest {
        since: from,
        until: to,
        created_count: created.len(),
        completed,
        verified,
        new_bugs,
        waiting_on_you,
        overdue,
        decisions,
        main_ci: Vec::new(),
    })
}

/// A list item's label without list or bold markup: `- **Keep the drafts (recommended).**`
/// reads `Keep the drafts (recommended).` An option that opens with a bold label followed by
/// its explanation reads as the bold label alone.
fn option_label(line: &str) -> Option<String> {
    let item = line.strip_prefix(['-', '*']).map_or(line, str::trim_start);
    let label = item
        .strip_prefix("**")
        .and_then(|rest| rest.split_once("**"))
        .map_or(item, |(bold, _)| bold)
        .trim()
        .trim_matches('*')
        .trim();
    (!label.is_empty()).then(|| label.to_owned())
}

/// A top-level list item (`- ` or `* `), not a bold line or an indented continuation.
fn is_item(line: &str) -> bool {
    line.starts_with("- ") || line.starts_with("* ") || line == "-" || line == "*"
}

/// A whole bold line, `**Question?**`, read as its text.
fn bold_line(line: &str) -> Option<&str> {
    let inner = line.strip_prefix("**")?.strip_suffix("**")?.trim();
    (!inner.is_empty() && !inner.contains("**")).then_some(inner)
}

fn is_header(line: &str) -> bool {
    let line = line.trim_start();
    SELECTED_CHOICE_HEADERS
        .iter()
        .any(|header| line.starts_with(header))
}

/// The labels of the list that follows line `from` (blank lines before it are skipped, and
/// indented lines continue the item above), and the index of the first line after it.
fn items_after(lines: &[&str], mut from: usize) -> (Vec<String>, usize) {
    while lines.get(from).is_some_and(|line| line.trim().is_empty()) {
        from += 1;
    }
    let mut labels = Vec::new();
    let mut listed = false;
    while let Some(line) = lines.get(from) {
        if is_item(line) {
            listed = true;
            labels.extend(option_label(line));
        } else if !(listed && line.starts_with("  ")) {
            break;
        }
        from += 1;
    }
    (labels, from)
}

/// HS2-JK134R: every answered question of a note and every option chosen in it, in the
/// shapes `selected_feedback_choices_markdown` and the web reply composer write:
///
/// - one or more `Selected choice:` / `Selected choices:` blocks, each followed by its
///   options (a reply with inline answers repeats a block per question); a bold question
///   line, possibly quoted, just before a block names it;
/// - a multi-question answer: a reply (`response_to`) that opens with `**Question?**` lines,
///   each followed by the options chosen for it, with no `Selected choice` header.
fn selected_answers(text: &str, is_reply: bool) -> Vec<DigestAnswer> {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let mut answers = Vec::new();
    if lines.iter().any(|line| is_header(line)) {
        let mut at = 0;
        while at < lines.len() {
            if !is_header(lines[at]) {
                at += 1;
                continue;
            }
            let question = lines[..at]
                .iter()
                .rev()
                .map(|line| line.trim_start_matches('>').trim())
                .find(|line| !line.is_empty())
                .and_then(bold_line)
                .map(str::to_owned);
            let (options, next) = items_after(&lines, at + 1);
            if !options.is_empty() {
                answers.push(DigestAnswer { question, options });
            }
            at = next.max(at + 1);
        }
        return answers;
    }
    if !is_reply {
        return answers;
    }
    // A multi-question answer opens with its first question; prose before it is not one.
    let skip_blank = |mut at: usize| {
        while lines.get(at).is_some_and(|line| line.trim().is_empty()) {
            at += 1;
        }
        at
    };
    let mut at = skip_blank(0);
    while let Some(question) = lines.get(at).and_then(|line| bold_line(line.trim())) {
        let (options, next) = items_after(&lines, at + 1);
        if options.is_empty() {
            break;
        }
        answers.push(DigestAnswer {
            question: Some(question.to_owned()),
            options,
        });
        at = skip_blank(next);
    }
    answers
}

/// HS2-JK134R: the finished runs on a main branch among `checkouts` in `cache` whose end
/// (its `finished_at_ms`, or the report of the finished run without one) falls in
/// `[since, until)`, oldest first. A run reported by two linked checkouts is listed once.
#[must_use]
pub fn main_ci_runs(
    cache: &CachedCiRuns,
    checkouts: &[String],
    since: OffsetDateTime,
    until: OffsetDateTime,
) -> Vec<DigestCiRun> {
    let millis = |instant: OffsetDateTime| instant.unix_timestamp_nanos() / 1_000_000;
    let window = millis(since)..millis(until);
    let mut ids: Vec<&String> = checkouts.iter().collect();
    ids.sort();
    ids.dedup();
    let mut found: Vec<(i64, DigestCiRun)> = Vec::new();
    for run in ids.into_iter().filter_map(|id| cache.get(id)).flatten() {
        let Some(branch) = run
            .branch
            .as_deref()
            .filter(|branch| MAIN_BRANCHES.contains(branch))
        else {
            continue;
        };
        if !matches!(run.status.as_str(), "success" | "failure" | "cancelled") {
            continue;
        }
        let finished = run.finished_at_ms.unwrap_or(run.reported_at_ms);
        if !window.contains(&i128::from(finished)) {
            continue;
        }
        let Ok(at) = OffsetDateTime::from_unix_timestamp_nanos(i128::from(finished) * 1_000_000)
        else {
            continue;
        };
        let listed = DigestCiRun {
            workflow: run.workflow.clone(),
            branch: branch.to_owned(),
            sha: run.sha.clone(),
            status: run.status.clone(),
            finished_at: rfc3339(at),
            run_url: run.run_url.clone(),
        };
        let same = |kept: &DigestCiRun| {
            (&kept.workflow, &kept.branch, &kept.sha, &kept.run_url)
                == (
                    &listed.workflow,
                    &listed.branch,
                    &listed.sha,
                    &listed.run_url,
                )
        };
        match found.iter_mut().find(|(_, kept)| same(kept)) {
            // One run reported by two checkouts: keep the later report of its end.
            Some(kept) if kept.0 < finished => *kept = (finished, listed),
            Some(_) => {}
            None => found.push((finished, listed)),
        }
    }
    found.sort_by(|a, b| (a.0, &a.1.workflow, &a.1.sha).cmp(&(b.0, &b.1.workflow, &b.1.sha)));
    found.into_iter().map(|(_, run)| run).collect()
}

/// HS2-JK134R: the runs in the server's `ci-status.json` (version 2: a list per checkout;
/// version 1: one run per checkout). Like the server, an unreadable file or one of another
/// version holds none.
#[must_use]
pub fn parse_ci_cache(bytes: &[u8]) -> CachedCiRuns {
    #[derive(Deserialize)]
    struct Version {
        version: u32,
    }
    #[derive(Deserialize)]
    struct Current {
        checkouts: CachedCiRuns,
    }
    #[derive(Deserialize)]
    struct Legacy {
        checkouts: BTreeMap<String, CachedCiRun>,
    }
    match serde_json::from_slice::<Version>(bytes).map(|file| file.version) {
        Ok(2) => serde_json::from_slice::<Current>(bytes)
            .map(|file| file.checkouts)
            .unwrap_or_default(),
        Ok(1) => serde_json::from_slice::<Legacy>(bytes)
            .map(|file| {
                file.checkouts
                    .into_iter()
                    .map(|(id, run)| (id, vec![run]))
                    .collect()
            })
            .unwrap_or_default(),
        _ => CachedCiRuns::new(),
    }
}

/// The digest as plain text for a terminal or a notification body.
#[must_use]
pub fn render_text(digest: &Digest, project: &str) -> String {
    let mut out = format!(
        "Activity digest for {project}, {} to {}\n",
        digest.since, digest.until
    );
    if digest.is_empty() {
        out.push_str("Nothing happened in this window.\n");
    }
    let section = |out: &mut String, title: &str, items: &[DigestItem]| {
        if items.is_empty() {
            return;
        }
        out.push_str(&format!("\n{title} ({})\n", items.len()));
        for item in items {
            out.push_str(&format!("- {} {}\n", item.slug, item.title));
        }
    };
    if !digest.is_empty() {
        out.push_str(&format!("\nCreated: {}\n", digest.created_count));
    }
    section(&mut out, "Completed", &digest.completed);
    section(&mut out, "Verified", &digest.verified);
    section(&mut out, "New bugs", &digest.new_bugs);
    section(&mut out, "Waiting on you", &digest.waiting_on_you);
    section(&mut out, "Overdue", &digest.overdue);
    if !digest.decisions.is_empty() {
        out.push_str(&format!("\nDecisions ({})\n", digest.decisions.len()));
        for decision in &digest.decisions {
            out.push_str(&format!("- {} {}\n", decision.slug, decision.title));
            for answer in &decision.answers {
                let options = answer.options.join("; ");
                match &answer.question {
                    Some(question) => out.push_str(&format!("  {question} {options}\n")),
                    None => out.push_str(&format!("  {options}\n")),
                }
            }
            if decision.answers.is_empty() {
                // A digest recorded before HS2-JK134R holds only the first option.
                out.push_str(&format!("  {}\n", decision.choice));
            }
        }
    }
    if !digest.main_ci.is_empty() {
        out.push_str(&format!("\nMain CI ({})\n", digest.main_ci.len()));
        for run in &digest.main_ci {
            let outcome = match run.status.as_str() {
                "success" => "passed",
                "failure" => "failed",
                other => other,
            };
            let commit = run
                .sha
                .as_deref()
                .map(|sha| format!(" for {}", sha.chars().take(10).collect::<String>()))
                .unwrap_or_default();
            out.push_str(&format!(
                "- {} on {} {outcome}{commit} at {}\n",
                run.workflow.as_deref().unwrap_or("CI"),
                run.branch,
                run.finished_at,
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        CachedCiRun, CachedCiRuns, DigestAnswer, main_ci_runs, parse_ci_cache, selected_answers,
    };

    fn answer(question: Option<&str>, options: &[&str]) -> DigestAnswer {
        DigestAnswer {
            question: question.map(str::to_owned),
            options: options.iter().map(|&option| option.to_owned()).collect(),
        }
    }

    #[test]
    fn hs2_d33wph_reads_the_first_selected_option_label() {
        assert_eq!(
            selected_answers(
                "Selected choice:\n- **Keep the drafts client-side (recommended).**\n",
                false
            ),
            [answer(
                None,
                &["Keep the drafts client-side (recommended)."]
            )]
        );
        assert_eq!(
            selected_answers(
                "Intro\n\nSelected choice:\n\n* Plain option\n- Second\n",
                false
            ),
            [answer(None, &["Plain option", "Second"])]
        );
        assert!(selected_answers("CHOICE: Which?\n- A\n- B\n", true).is_empty());
        assert!(selected_answers("Selected choice:\nno list here\n", false).is_empty());
        assert!(selected_answers("Selected choice:\n- \n", false).is_empty());
    }

    /// HS2-JK134R: every option of every answered question, in each shape the reply
    /// composer writes. Synthetic text; no store content copied.
    #[test]
    fn hs2_jk134r_reads_every_answered_question_and_option() {
        // Several options of one question; a bold label stands for its option, and a
        // continuation line belongs to the option above.
        assert_eq!(
            selected_answers(
                "Selected choices:\n- **First.** Detail\n  continued here\n- Second\n\nWhy: ok",
                false
            ),
            [answer(None, &["First.", "Second"])]
        );
        // A multi-question reply: bold questions, each with its chosen options.
        let multi = "**Which layout?**\n- **C. Floating (recommended).**\n\n\
                     **Which icon?**\n- **`minus`** (shown in the captures).\n- `layers-2`\n\n\
                     Thanks, go ahead.";
        assert_eq!(
            selected_answers(multi, true),
            [
                answer(Some("Which layout?"), &["C. Floating (recommended)."]),
                answer(Some("Which icon?"), &["`minus`", "`layers-2`"]),
            ]
        );
        // The same text that is not a reply is ordinary bold-and-list prose.
        assert!(selected_answers(multi, false).is_empty());
        // A reply that opens with prose is not a multi-question answer.
        assert!(selected_answers("Looks good.\n\n**Risks**\n- none", true).is_empty());
        // Inline replies: one block per question, each named by its quoted bold question.
        let inline = "> CHOICE: Which layout?\n> - A\n> - B\n\nSelected choice:\n- B\n\n\
                      I prefer B.\n\n> **Which icon?**\n\nSelected choices:\n- minus\n- layers";
        assert_eq!(
            selected_answers(inline, true),
            [
                answer(None, &["B"]),
                answer(Some("Which icon?"), &["minus", "layers"]),
            ]
        );
    }

    fn run(status: &str, branch: &str, sha: &str, finished: Option<i64>) -> CachedCiRun {
        CachedCiRun {
            status: status.into(),
            branch: Some(branch.into()),
            sha: Some(sha.into()),
            run_url: Some(format!("https://ci.example/{sha}")),
            workflow: Some("CI".into()),
            finished_at_ms: finished,
            reported_at_ms: 1_000_000,
        }
    }

    /// HS2-JK134R: only finished runs on a main branch whose end falls in the window, from
    /// the linked checkouts, once each, oldest first.
    #[test]
    fn hs2_jk134r_lists_finished_main_runs_in_the_window() {
        let at = |seconds: i64| time::OffsetDateTime::from_unix_timestamp(seconds).unwrap();
        let mut cache = CachedCiRuns::new();
        cache.insert(
            "a".into(),
            vec![
                run("failure", "main", "bbbb", Some(3_000_000)),
                run("success", "main", "aaaa", Some(2_000_000)),
                run("in_progress", "main", "cccc", None),
                run("success", "feature", "dddd", Some(2_500_000)),
                run("success", "main", "eeee", Some(9_000_000)),
                run("cancelled", "master", "ffff", None),
            ],
        );
        // Another linked checkout reported the same red run's end later.
        cache.insert(
            "b".into(),
            vec![run("failure", "main", "bbbb", Some(3_000_500))],
        );
        cache.insert(
            "unlinked".into(),
            vec![run("failure", "main", "9999", Some(2_000_000))],
        );
        let linked = ["b".to_owned(), "a".to_owned(), "a".to_owned()];
        let runs = main_ci_runs(&cache, &linked, at(1_000), at(5_000));
        let shown: Vec<(&str, &str)> = runs
            .iter()
            .map(|run| (run.sha.as_deref().unwrap(), run.status.as_str()))
            .collect();
        // The cancelled run has no finish time, so its report time (1,000 s) places it.
        assert_eq!(
            shown,
            [
                ("ffff", "cancelled"),
                ("aaaa", "success"),
                ("bbbb", "failure")
            ]
        );
        assert_eq!(runs[2].finished_at, "1970-01-01T00:50:00.5Z");
        assert_eq!(runs[0].branch, "master");
        assert!(main_ci_runs(&cache, &[], at(1_000), at(5_000)).is_empty());
        assert!(main_ci_runs(&cache, &linked, at(5_000), at(6_000)).is_empty());
    }

    /// HS2-JK134R: the cache reads as the server writes it, version 2 or 1; anything else
    /// holds no runs.
    #[test]
    fn hs2_jk134r_parses_the_ci_status_cache() {
        let v2 = br#"{"version":2,"checkouts":{"a":[{"status":"success","branch":"main",
            "sha":"abc1234","run_url":null,"workflow":"CI","started_at_ms":1,
            "finished_at_ms":2,"reported_at_ms":3,"verification":"verified"}]}}"#;
        let parsed = parse_ci_cache(v2);
        assert_eq!(parsed["a"][0].finished_at_ms, Some(2));
        assert_eq!(parsed["a"][0].sha.as_deref(), Some("abc1234"));
        let v1 = br#"{"version":1,"checkouts":{"a":{"status":"failure","reported_at_ms":3}}}"#;
        assert_eq!(parse_ci_cache(v1)["a"][0].status, "failure");
        assert!(parse_ci_cache(br#"{"version":3,"checkouts":{}}"#).is_empty());
        assert!(parse_ci_cache(b"not json").is_empty());
        assert!(parse_ci_cache(br#"{"version":2,"checkouts":{"a":[{}]}}"#).is_empty());
    }
}
