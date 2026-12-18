//! Jira Up Next through a per-source label (HS2-W95F5Z).
//!
//! Jira has no Up Next field, so each Jira source names one label that marks an issue as
//! Up Next. The label lives in the connection's `settings.up_next_label` and defaults to
//! [`DEFAULT_UP_NEXT_LABEL`], `up-next`, the same name GitHub sources use (the maintainer's
//! choice on HS2-W95F5Z). It is set when the source is connected, in a client or with
//! `hotsheet-cli provider-connect jira … --up-next-label <label>`.
//!
//! - Reading: an issue counts as Up Next when it carries the label and its Hot Sheet status
//!   is active (not done, not in Trash). The label never appears among the ticket's tags.
//!   An Up Next query pushes `labels = "<label>"` into the bounded JQL read.
//! - Writing: queueing a ticket adds the label; clearing it removes every spelling of it.
//!   A done issue is never queued, matching GitHub, where Up Next applies only to open
//!   issues. Trash keeps the label so Restore returns the ticket exactly as it was.
//! - Jira compares labels in JQL without regard to case, so the projection does too, and an
//!   edit that leaves Up Next alone keeps the label exactly as it is spelled on the issue.

use hotsheet_ticketing::{ProviderConnection, ProviderError};
use serde_json::Value;

use super::trash;

/// The connection setting that names a Jira source's Up Next label.
pub const UP_NEXT_LABEL_SETTING: &str = "up_next_label";

/// The Up Next label a Jira source uses unless its connection names another.
pub const DEFAULT_UP_NEXT_LABEL: &str = "up-next";

/// Jira's limit on the length of one label.
const MAX_LABEL_CHARS: usize = 255;

/// The Up Next label configured on `connection`, or the default when it names none. An
/// invalid label is a configuration conflict, reported before anything is written.
pub fn configured_label(connection: &ProviderConnection) -> Result<String, ProviderError> {
    let invalid = |message: String| ProviderError::Conflict {
        ticket: connection.id.clone(),
        message,
    };
    match connection.settings.get(UP_NEXT_LABEL_SETTING) {
        None | Some(Value::Null) => Ok(DEFAULT_UP_NEXT_LABEL.into()),
        Some(Value::String(label)) => {
            validate_label(label).map_err(invalid)?;
            Ok(label.clone())
        }
        Some(_) => Err(invalid(format!(
            "settings.{UP_NEXT_LABEL_SETTING} must be a Jira label"
        ))),
    }
}

/// Jira labels cannot be empty or contain whitespace, and hold at most 255 characters. The
/// Trash label cannot double as the Up Next label.
pub fn validate_label(label: &str) -> Result<(), String> {
    if label.is_empty() {
        return Err("the Jira Up Next label cannot be empty".into());
    }
    if label.chars().any(char::is_whitespace) {
        return Err(format!(
            "the Jira Up Next label '{label}' cannot contain spaces"
        ));
    }
    if label.chars().count() > MAX_LABEL_CHARS {
        return Err(format!(
            "the Jira Up Next label cannot be longer than {MAX_LABEL_CHARS} characters"
        ));
    }
    if label.eq_ignore_ascii_case(trash::TRASH_LABEL) {
        return Err(format!(
            "the Jira Up Next label cannot be the Trash label '{}'",
            trash::TRASH_LABEL
        ));
    }
    Ok(())
}

/// Whether `label` is a spelling of the source's Up Next label.
pub(super) fn is_up_next_label(label: &str, up_next_label: &str) -> bool {
    label.eq_ignore_ascii_case(up_next_label)
}

/// Whether an issue's labels carry the Up Next label.
pub(super) fn has_label(labels: &[String], up_next_label: &str) -> bool {
    labels
        .iter()
        .any(|label| is_up_next_label(label, up_next_label))
}

/// The ticket's tags: the issue's labels without the provider-owned Trash and Up Next labels.
pub(super) fn tags(labels: Vec<String>, up_next_label: &str) -> Vec<String> {
    trash::labels_with_trash(labels, false)
        .into_iter()
        .filter(|label| !is_up_next_label(label, up_next_label))
        .collect()
}

/// The labels to write for an issue. `tags` are the ticket's tags (any provider-owned label
/// among them is ignored); `current` are the issue's labels before the write. `up_next`
/// `None` keeps the Up Next label exactly as the issue spells it, `Some(true)` adds the
/// configured label unless one is already there, and `Some(false)` removes every spelling.
/// A done issue is never newly queued.
pub(super) fn write_labels(
    tags: Vec<String>,
    current: &[String],
    trashed: bool,
    up_next: Option<bool>,
    done: bool,
    up_next_label: &str,
) -> Vec<String> {
    let existing = current
        .iter()
        .filter(|label| is_up_next_label(label, up_next_label))
        .cloned()
        .collect::<Vec<_>>();
    let mut labels = tags
        .into_iter()
        .filter(|label| !is_up_next_label(label, up_next_label))
        .collect::<Vec<_>>();
    match up_next {
        None => labels.extend(existing),
        Some(true) if !existing.is_empty() => labels.extend(existing),
        Some(true) if !done => labels.push(up_next_label.into()),
        Some(_) => {}
    }
    trash::labels_with_trash(labels, trashed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connection(settings: Value) -> ProviderConnection {
        ProviderConnection {
            id: "jira-eng".into(),
            provider: "jira".into(),
            locator: "ENG".into(),
            name: None,
            default: false,
            settings,
            disabled: false,
        }
    }

    fn strings(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn hs2_w95f5z_label_defaults_to_up_next_and_can_be_overridden() {
        let base = serde_json::json!({"base_url":"https://jira.test","email":"a@example.test"});
        assert_eq!(
            configured_label(&connection(base.clone())).unwrap(),
            "up-next"
        );
        let mut null = base.clone();
        null[UP_NEXT_LABEL_SETTING] = Value::Null;
        assert_eq!(configured_label(&connection(null)).unwrap(), "up-next");
        let mut custom = base.clone();
        custom[UP_NEXT_LABEL_SETTING] = "ready-for-ai".into();
        assert_eq!(
            configured_label(&connection(custom)).unwrap(),
            "ready-for-ai"
        );
        for bad in [
            serde_json::json!(""),
            serde_json::json!("up next"),
            serde_json::json!("tab\there"),
            serde_json::json!("hotsheet-trash"),
            serde_json::json!("HotSheet-Trash"),
            serde_json::json!("x".repeat(256)),
            serde_json::json!(42),
            serde_json::json!(["up-next"]),
        ] {
            let mut settings = base.clone();
            settings[UP_NEXT_LABEL_SETTING] = bad.clone();
            assert!(
                matches!(
                    configured_label(&connection(settings)),
                    Err(ProviderError::Conflict { .. })
                ),
                "{bad} should be refused"
            );
        }
        assert!(validate_label(&"x".repeat(255)).is_ok());
    }

    #[test]
    fn hs2_w95f5z_tags_hide_every_spelling_of_the_label_and_trash() {
        assert_eq!(
            tags(
                strings(&["customer", "Up-Next", "hotsheet-trash", "up-next-later"]),
                "up-next"
            ),
            strings(&["customer", "up-next-later"])
        );
    }

    #[test]
    fn hs2_w95f5z_write_labels_covers_every_transition() {
        let label = "up-next";
        // Queue an unqueued open issue: the configured spelling is added.
        assert_eq!(
            write_labels(
                strings(&["a"]),
                &strings(&["a"]),
                false,
                Some(true),
                false,
                label
            ),
            strings(&["a", "up-next"])
        );
        // Queue again: idempotent, the existing spelling is kept.
        assert_eq!(
            write_labels(
                strings(&["a"]),
                &strings(&["a", "Up-Next"]),
                false,
                Some(true),
                false,
                label
            ),
            strings(&["a", "Up-Next"])
        );
        // Clear: every spelling goes, even one a client sent back as a tag.
        assert_eq!(
            write_labels(
                strings(&["a", "UP-NEXT"]),
                &strings(&["a", "up-next", "Up-Next"]),
                false,
                Some(false),
                false,
                label
            ),
            strings(&["a"])
        );
        // Clear an unqueued issue: nothing changes.
        assert_eq!(
            write_labels(
                strings(&["a"]),
                &strings(&["a"]),
                false,
                Some(false),
                false,
                label
            ),
            strings(&["a"])
        );
        // A tag edit leaves Up Next as it was, in both directions.
        assert_eq!(
            write_labels(
                strings(&["b"]),
                &strings(&["a", "Up-Next"]),
                false,
                None,
                false,
                label
            ),
            strings(&["b", "Up-Next"])
        );
        assert_eq!(
            write_labels(
                strings(&["b", "up-next"]),
                &strings(&["a"]),
                false,
                None,
                false,
                label
            ),
            strings(&["b"])
        );
        // A done issue is never newly queued, but keeps a label it already has.
        assert_eq!(
            write_labels(
                strings(&["a"]),
                &strings(&["a"]),
                false,
                Some(true),
                true,
                label
            ),
            strings(&["a"])
        );
        assert_eq!(
            write_labels(
                strings(&["a"]),
                &strings(&["a", "up-next"]),
                false,
                None,
                true,
                label
            ),
            strings(&["a", "up-next"])
        );
        // Trash keeps the label for an exact Restore and adds exactly one Trash label.
        assert_eq!(
            write_labels(
                strings(&["a", "hotsheet-trash"]),
                &strings(&["a", "up-next"]),
                true,
                None,
                false,
                label
            ),
            strings(&["a", "up-next", "hotsheet-trash"])
        );
        // A custom label is written exactly; the default name is then an ordinary tag.
        assert_eq!(
            write_labels(
                strings(&["up-next"]),
                &[],
                false,
                Some(true),
                false,
                "ready"
            ),
            strings(&["up-next", "ready"])
        );
    }
}
