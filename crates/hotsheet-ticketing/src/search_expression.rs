//! A Boolean ticket search a ticket source evaluates itself (HS2-27QCGC).
//!
//! The web search used to page through every candidate ticket to evaluate an `AND`/`OR`/
//! `NOT` expression in the browser. [`SearchExpression`] is the store-evaluable form of the
//! same language (`saved_views.rs` parses it): the SQLite index compiles it to SQL, and the
//! file scan and provider pages call [`SearchExpression::matches`]. The checkout supplies
//! milestone dates, the project zone, and commit evidence for terms that need them.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::TicketLifecycle;
use crate::project_time_zone::ProjectTimeZone;
use hotsheet_model::{Status, Timestamp};
use time::OffsetDateTime;

/// A parsed, store-evaluable Boolean search.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchExpression {
    Term(SearchTerm),
    Not(Box<SearchExpression>),
    And(Box<SearchExpression>, Box<SearchExpression>),
    Or(Box<SearchExpression>, Box<SearchExpression>),
}

/// The ticket timestamp a date term compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchDateField {
    Created,
    Updated,
    Completed,
    Verified,
}

/// One store-evaluable term.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchTerm {
    /// `tag:name`, compared without regard to ASCII case.
    Tag(String),
    /// `group:name`: the normalized group key, plus the registry ids the reading checkout
    /// resolves it to (HS2-9KZSD4).
    Group {
        key: String,
        ids: Vec<String>,
    },
    HasGroup,
    /// `milestone:<id or title>` (HS2-958JQ1): the ids the reading checkout's registry gives
    /// the input, which always include the input itself as an id.
    Milestone {
        input: String,
        ids: Vec<String>,
    },
    HasMilestone,
    /// `created-by:<actor id or role>` (HS2-F3WJ5Z): see [`hotsheet_model::NoteActor::matches_creator`].
    CreatedBy(String),
    /// `priority:` (HS2-QZQQAD): see [`crate::saved_views::search_priority`].
    Priority(hotsheet_model::Priority),
    Due(SearchDueBound),
    Overdue {
        at_ms: i64,
    },
    HasCommit,
    /// A named Git branch whose locally observed history mentions the ticket.
    Branch(String),
    /// `type:` / `category:`, the normalized category id (HS2-Q5RDD1).
    Type(String),
    Is(TicketLifecycle),
    /// `is:waiting-on-you`: Started with unanswered feedback (HS2-15TCAN).
    WaitingOnYou,
    HasAttachment,
    HasMediaAnnotation,
    /// `attachment:` filename glob.
    Attachment(String),
    /// `created-after:` and friends; `started-`/`archived-` also require that status.
    Date {
        field: SearchDateField,
        status: Option<Status>,
        after: bool,
        at: OffsetDateTime,
    },
    /// A plain word or phrase.
    Text(String),
}

/// A due date bound in the calendar or as a deadline instant in the project zone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchDueBound {
    Date(DueComparison, String),
    Deadline(DueComparison, i64),
}

/// An inclusive or exclusive upper or lower bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueComparison {
    Before,
    OnOrBefore,
    After,
    OnOrAfter,
}

impl DueComparison {
    fn matches(self, order: Ordering) -> bool {
        match self {
            Self::Before => order.is_lt(),
            Self::OnOrBefore => order.is_le(),
            Self::After => order.is_gt(),
            Self::OnOrAfter => order.is_ge(),
        }
    }
}

impl SearchDueBound {
    /// Compare a validated effective due date with the requested bound.
    pub fn matches(&self, due: &str, zone: &jiff::tz::TimeZone) -> bool {
        match self {
            Self::Date(op, date) => op.matches(due.cmp(date)),
            Self::Deadline(op, limit) => crate::milestone_rollup::due_deadline_ms(Some(due), zone)
                .is_some_and(|deadline| op.matches(deadline.cmp(limit))),
        }
    }
}

/// Read-only checkout facts shared by the index and every source for one search request.
#[derive(Debug)]
pub struct CheckoutSearchContext {
    pub milestone_dates: BTreeMap<String, String>,
    pub time_zone: ProjectTimeZone,
    pub commit_references: CommitReferences,
    pub branch_references: BTreeMap<String, CommitReferences>,
}

impl CheckoutSearchContext {
    fn effective_due<'a>(&'a self, ticket: &SearchSubject<'a>) -> Option<&'a str> {
        crate::milestone_rollup::earlier_due_on(
            ticket.due_on,
            ticket
                .milestone
                .and_then(|id| self.milestone_dates.get(id))
                .map(String::as_str),
        )
    }
}

/// Ticket references taken from commit subjects and explicit Refs trailers.
#[derive(Debug, Default)]
pub struct CommitReferences {
    texts: Vec<String>,
    words: HashSet<String>,
}

impl CommitReferences {
    pub fn new(texts: Vec<String>) -> Self {
        let texts: Vec<_> = texts
            .into_iter()
            .map(|text| text.to_ascii_lowercase())
            .collect();
        let words = texts
            .iter()
            .flat_map(|text| text.split(|character| !is_ticket_reference_char(character)))
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
        Self { texts, words }
    }

    pub fn texts(&self) -> &[String] {
        &self.texts
    }

    pub fn contains(&self, slug: &str) -> bool {
        let slug = slug.to_ascii_lowercase();
        if slug.chars().all(is_ticket_reference_char) {
            return self.words.contains(&slug);
        }
        // External slugs can contain punctuation (for example owner/repo#123).
        self.texts
            .iter()
            .any(|text| contains_reference(text, &slug))
    }
}

/// Whether a commit subject or trailer mentions the complete ticket reference.
pub fn mentions_ticket_reference(text: &str, slug: &str) -> bool {
    contains_reference(&text.to_ascii_lowercase(), &slug.to_ascii_lowercase())
}

fn contains_reference(text: &str, slug: &str) -> bool {
    text.match_indices(slug).any(|(start, _)| {
        let before = text[..start].chars().next_back();
        let after = text[start + slug.len()..].chars().next();
        before.is_none_or(|value| !is_ticket_reference_char(value))
            && after.is_none_or(|value| !is_ticket_reference_char(value))
    })
}

fn is_ticket_reference_char(value: char) -> bool {
    value.is_ascii_alphanumeric() || value == '_' || value == '-'
}

/// What a term reads from one ticket, from either a stored ticket or a provider row.
pub struct SearchSubject<'a> {
    pub lifecycle: crate::LifecycleFacts<'a>,
    pub feedback_needed: bool,
    pub tags: &'a [String],
    /// The stored group value: an id, or a legacy name.
    pub group: Option<&'a str>,
    /// The linked milestone id.
    pub milestone: Option<&'a str>,
    pub due_on: Option<&'a str>,
    pub slug: &'a str,
    pub category: &'a str,
    /// Who created the ticket, when recorded (HS2-F3WJ5Z).
    pub created_by: Option<&'a hotsheet_model::NoteActor>,
    /// The ticket's priority (HS2-QZQQAD).
    pub priority: hotsheet_model::Priority,
    pub attachment_names: Vec<&'a str>,
    pub has_media_annotation: bool,
    pub created_at: Option<&'a str>,
    pub updated_at: Option<&'a str>,
    pub completed_at: Option<&'a str>,
    pub verified_at: Option<&'a str>,
    /// Case-insensitive substring search across the ticket's text, given a lowercase needle.
    pub contains_text: &'a dyn Fn(&str) -> bool,
}

impl SearchExpression {
    /// Every milestone term, so a reading checkout can resolve titles to registry ids.
    pub fn milestone_terms_mut(&mut self) -> Vec<(&String, &mut Vec<String>)> {
        let mut out = Vec::new();
        fn walk<'a>(
            expr: &'a mut SearchExpression,
            out: &mut Vec<(&'a String, &'a mut Vec<String>)>,
        ) {
            match expr {
                SearchExpression::Term(SearchTerm::Milestone { input, ids }) => {
                    out.push((input, ids))
                }
                SearchExpression::Term(_) => {}
                SearchExpression::Not(inner) => walk(inner, out),
                SearchExpression::And(left, right) | SearchExpression::Or(left, right) => {
                    walk(left, out);
                    walk(right, out);
                }
            }
        }
        walk(self, &mut out);
        out
    }

    /// Every group term, so a reading checkout can resolve its registry ids.
    pub fn group_terms_mut(&mut self) -> Vec<(&String, &mut Vec<String>)> {
        let mut out = Vec::new();
        fn walk<'a>(
            expr: &'a mut SearchExpression,
            out: &mut Vec<(&'a String, &'a mut Vec<String>)>,
        ) {
            match expr {
                SearchExpression::Term(SearchTerm::Group { key, ids }) => out.push((key, ids)),
                SearchExpression::Term(_) => {}
                SearchExpression::Not(inner) => walk(inner, out),
                SearchExpression::And(left, right) | SearchExpression::Or(left, right) => {
                    walk(left, out);
                    walk(right, out);
                }
            }
        }
        walk(self, &mut out);
        out
    }

    /// Whether the expression uses a term matching the predicate.
    pub fn contains_term(&self, predicate: fn(&SearchTerm) -> bool) -> bool {
        match self {
            Self::Term(term) => predicate(term),
            Self::Not(inner) => inner.contains_term(predicate),
            Self::And(left, right) | Self::Or(left, right) => {
                left.contains_term(predicate) || right.contains_term(predicate)
            }
        }
    }

    /// Distinct observed branch names the checkout needs to read.
    pub fn branch_terms(&self) -> Vec<String> {
        fn walk(expression: &SearchExpression, names: &mut BTreeSet<String>) {
            match expression {
                SearchExpression::Term(SearchTerm::Branch(name)) => {
                    names.insert(name.clone());
                }
                SearchExpression::Term(_) => {}
                SearchExpression::Not(inner) => walk(inner, names),
                SearchExpression::And(left, right) | SearchExpression::Or(left, right) => {
                    walk(left, names);
                    walk(right, names);
                }
            }
        }
        let mut names = BTreeSet::new();
        walk(self, &mut names);
        names.into_iter().collect()
    }

    /// Whether a ticket matches, using the reading checkout for its due and commit terms.
    pub fn matches(
        &self,
        subject: &SearchSubject<'_>,
        context: Option<&CheckoutSearchContext>,
    ) -> bool {
        match self {
            Self::Term(term) => term.matches(subject, context),
            Self::Not(inner) => !inner.matches(subject, context),
            Self::And(left, right) => {
                left.matches(subject, context) && right.matches(subject, context)
            }
            Self::Or(left, right) => {
                left.matches(subject, context) || right.matches(subject, context)
            }
        }
    }
}

impl SearchTerm {
    fn matches(
        &self,
        subject: &SearchSubject<'_>,
        context: Option<&CheckoutSearchContext>,
    ) -> bool {
        match self {
            Self::Tag(name) => subject
                .tags
                .iter()
                .any(|tag| tag.eq_ignore_ascii_case(name)),
            Self::Group { key, ids } => subject.group.is_some_and(|value| {
                ids.iter().any(|id| id == value) || hotsheet_model::group_value_key(value) == *key
            }),
            Self::HasGroup => subject.group.is_some(),
            Self::Milestone { ids, .. } => subject
                .milestone
                .is_some_and(|milestone| ids.iter().any(|id| id == milestone)),
            Self::HasMilestone => subject.milestone.is_some(),
            Self::CreatedBy(value) => subject
                .created_by
                .is_some_and(|actor| actor.matches_creator(value)),
            Self::Priority(priority) => subject.priority == *priority,
            Self::Due(bound) => context.is_some_and(|context| {
                context
                    .effective_due(subject)
                    .is_some_and(|due| bound.matches(due, &context.time_zone.zone))
            }),
            Self::Overdue { at_ms } => context.is_some_and(|context| {
                matches!(
                    subject.lifecycle.status,
                    Status::NotStarted | Status::Started | Status::Backlog
                ) && subject.lifecycle.close_reason.is_none()
                    && crate::milestone_rollup::due_deadline_ms(
                        context.effective_due(subject),
                        &context.time_zone.zone,
                    )
                    .is_some_and(|deadline| crate::project_time_zone::is_overdue(deadline, *at_ms))
            }),
            Self::HasCommit => {
                context.is_some_and(|context| context.commit_references.contains(subject.slug))
            }
            Self::Branch(branch) => context
                .and_then(|context| context.branch_references.get(branch))
                .is_some_and(|references| references.contains(subject.slug)),
            Self::Type(key) => crate::saved_views::category_key(subject.category) == *key,
            Self::Is(state) => state.matches(&subject.lifecycle),
            Self::WaitingOnYou => {
                subject.lifecycle.status == Status::Started && subject.feedback_needed
            }
            Self::HasAttachment => !subject.attachment_names.is_empty(),
            Self::HasMediaAnnotation => subject.has_media_annotation,
            Self::Attachment(pattern) => subject
                .attachment_names
                .iter()
                .any(|name| crate::ops::filename_glob_matches(pattern, name)),
            Self::Date {
                field,
                status,
                after,
                at,
            } => {
                let stamp = match field {
                    SearchDateField::Created => subject.created_at,
                    SearchDateField::Updated => subject.updated_at,
                    SearchDateField::Completed => subject.completed_at,
                    SearchDateField::Verified => subject.verified_at,
                };
                // HS2-CC8MBX: the index's `hotsheet_compare_timestamp_bound` rule (docs/03): by
                // instant when the stored value parses, else by text, against the same bound.
                let bound = Timestamp::new(
                    at.format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default(),
                );
                status.is_none_or(|status| subject.lifecycle.status == status)
                    && stamp.is_some_and(|raw| {
                        let order = Timestamp::new(raw).compare_bound(&bound);
                        if *after { order.is_ge() } else { order.is_le() }
                    })
            }
            Self::Text(text) => {
                let needle = text.to_lowercase();
                !needle.trim().is_empty() && (subject.contains_text)(&needle)
            }
        }
    }
}

/// Commit subjects and explicit Refs trailers are ticket association evidence.
pub fn commit_reference_texts<'a>(
    subject: &'a str,
    body: &'a str,
) -> impl Iterator<Item = &'a str> {
    std::iter::once(subject).chain(body.lines().filter_map(refs_line_text))
}

fn refs_line_text(line: &str) -> Option<&str> {
    let line = line.trim();
    let (key, suffix) = (line.get(..4)?, &line[4..]);
    if !key.eq_ignore_ascii_case("refs")
        || (!suffix.starts_with(':') && !suffix.starts_with(char::is_whitespace))
    {
        return None;
    }
    let references = suffix.trim_start_matches(|value: char| value == ':' || value.is_whitespace());
    (!references.is_empty()).then_some(references)
}
