//! Helpers shared by the GitHub, GitLab and Jira adapters (HS2-NFVA5R): page bounds, each
//! provider's priority vocabulary, the cross-provider transfer marker, response decoding and
//! the Jira Basic credential. Provider differences stay explicit in the tables below.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use hotsheet_model::Priority;
use hotsheet_ticketing::ProviderError;
use serde::Deserialize;
use serde_json::Value;

use crate::http_failure::ProviderHttpPolicy;

/// Upper bound on history pages (comments, events, changelog) read for one detail request.
pub(crate) const MAX_HISTORY_PAGES: usize = 50;

/// Native page size for value-keyset walks; fixed so resume hints stay positionally valid.
pub(crate) const NATIVE_KEYSET_PAGE: usize = 100;

/// One provider's priority words. The first word of each row is the name written back;
/// the rest are accepted aliases.
struct PriorityVocabulary {
    rows: [(Priority, &'static [&'static str]); 5],
    case_insensitive: bool,
}

const GITHUB_PRIORITIES: PriorityVocabulary = PriorityVocabulary {
    rows: [
        (Priority::Lowest, &["lowest"]),
        (Priority::Low, &["low"]),
        (Priority::Default, &["default", "normal", "medium"]),
        (Priority::High, &["high"]),
        (Priority::Highest, &["highest", "critical", "urgent"]),
    ],
    case_insensitive: false,
};

const GITLAB_PRIORITIES: PriorityVocabulary = PriorityVocabulary {
    rows: [
        (Priority::Lowest, &["lowest"]),
        (Priority::Low, &["low"]),
        (Priority::Default, &["default", "medium"]),
        (Priority::High, &["high"]),
        (Priority::Highest, &["highest", "critical"]),
    ],
    case_insensitive: false,
};

/// Jira's built-in priority scheme names; matched case-insensitively.
const JIRA_PRIORITIES: PriorityVocabulary = PriorityVocabulary {
    rows: [
        (Priority::Lowest, &["Lowest"]),
        (Priority::Low, &["Low"]),
        (Priority::Default, &["Medium"]),
        (Priority::High, &["High"]),
        (Priority::Highest, &["Highest"]),
    ],
    case_insensitive: true,
};

fn priority_vocabulary(provider: ProviderHttpPolicy) -> &'static PriorityVocabulary {
    match provider {
        ProviderHttpPolicy::GitHub => &GITHUB_PRIORITIES,
        ProviderHttpPolicy::GitLab => &GITLAB_PRIORITIES,
        ProviderHttpPolicy::Jira => &JIRA_PRIORITIES,
    }
}

/// The Hot Sheet priority a provider's priority word (or `priority:` label suffix) names.
pub(crate) fn parse_priority(provider: ProviderHttpPolicy, value: &str) -> Option<Priority> {
    let vocabulary = priority_vocabulary(provider);
    vocabulary.rows.iter().find_map(|(priority, words)| {
        words
            .iter()
            .any(|word| {
                if vocabulary.case_insensitive {
                    word.eq_ignore_ascii_case(value)
                } else {
                    *word == value
                }
            })
            .then_some(*priority)
    })
}

/// The word a provider stores for a Hot Sheet priority.
pub(crate) fn priority_name(provider: ProviderHttpPolicy, priority: Priority) -> &'static str {
    priority_vocabulary(provider)
        .rows
        .iter()
        .find(|(row, _)| *row == priority)
        .map(|(_, words)| words[0])
        .expect("every priority has a row")
}

const TRANSFER_OPEN: &str = "<!-- hotsheet-transfer ";
const TRANSFER_SEPARATOR: &str = "\n\n<!-- hotsheet-transfer ";

/// One string field of the first cross-provider transfer marker in a body.
pub(crate) fn transfer_marker(body: &str, field: &str) -> Option<String> {
    let marker = body.split(TRANSFER_OPEN).nth(1)?.split(" -->").next()?;
    serde_json::from_str::<Value>(marker)
        .ok()?
        .get(field)?
        .as_str()
        .map(str::to_string)
}

/// The transfer marker trailer (from its separating blank line on), to carry across edits.
pub(crate) fn transfer_suffix(body: &str) -> Option<String> {
    let marker = body.split(TRANSFER_SEPARATOR).nth(1)?;
    Some(format!("{TRANSFER_SEPARATOR}{marker}"))
}

/// The body without its transfer marker trailer.
pub(crate) fn strip_transfer_markers(body: &str) -> String {
    body.split(TRANSFER_SEPARATOR)
        .next()
        .unwrap_or(body)
        .to_string()
}

/// Decodes a provider response body; malformed JSON is a connection-level conflict.
pub(crate) fn parse_json<T: for<'de> Deserialize<'de>>(
    provider: ProviderHttpPolicy,
    connection_id: &str,
    body: &str,
) -> Result<T, ProviderError> {
    serde_json::from_str(body).map_err(|error| ProviderError::Conflict {
        ticket: connection_id.to_string(),
        message: format!("invalid {} response: {error}", provider.name()),
    })
}

/// The `user:token` credential for an HTTP Basic `Authorization` header.
pub(crate) fn basic_credentials(user: &str, token: &str) -> String {
    BASE64.encode(format!("{user}:{token}"))
}

#[cfg(test)]
#[path = "common_tests.rs"]
mod tests;
