//! A Boolean ticket search a ticket source evaluates itself (HS2-27QCGC).
//!
//! The web search used to page through every candidate ticket to evaluate an `AND`/`OR`/
//! `NOT` expression in the browser. [`SearchExpression`] is the store-evaluable form of the
//! same language (`saved_views.rs` parses it): the SQLite index compiles it to SQL, and the
//! file scan and provider pages call [`SearchExpression::matches`]. Terms that need state a
//! source cannot read (`has:commit`, milestones and due dates) make the expression
//! unsupported, and the client keeps its page walk for those.

use crate::TicketLifecycle;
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

/// What a term reads from one ticket, from either a stored ticket or a provider row.
pub struct SearchSubject<'a> {
    pub lifecycle: crate::LifecycleFacts<'a>,
    pub feedback_needed: bool,
    pub tags: &'a [String],
    /// The stored group value: an id, or a legacy name.
    pub group: Option<&'a str>,
    /// The linked milestone id.
    pub milestone: Option<&'a str>,
    pub category: &'a str,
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

    /// Whether a ticket matches, with `is:active` read at `now`.
    pub fn matches(&self, subject: &SearchSubject<'_>) -> bool {
        match self {
            Self::Term(term) => term.matches(subject),
            Self::Not(inner) => !inner.matches(subject),
            Self::And(left, right) => left.matches(subject) && right.matches(subject),
            Self::Or(left, right) => left.matches(subject) || right.matches(subject),
        }
    }
}

impl SearchTerm {
    fn matches(&self, subject: &SearchSubject<'_>) -> bool {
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
                status.is_none_or(|status| subject.lifecycle.status == status)
                    && stamp
                        .and_then(|raw| Timestamp::new(raw).instant())
                        .is_some_and(|value| if *after { value >= *at } else { value <= *at })
            }
            Self::Text(text) => {
                let needle = text.to_lowercase();
                !needle.trim().is_empty() && (subject.contains_text)(&needle)
            }
        }
    }
}
