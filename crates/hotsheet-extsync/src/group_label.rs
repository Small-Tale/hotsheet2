//! Ticket groups on GitHub, GitLab, and Jira through an `hs-group:<id>` label (HS2-PQ4A2C).
//!
//! None of the three trackers has a field that means "Hot Sheet group", so an issue names
//! its group with one label, `hs-group:<id>`, whose id is the project group registry's
//! (HS2-9KZSD4). The display name lives only in the registry, so renaming a group touches
//! no tracker. The mapping is a per-connection setting, `settings.group_labels`, off by
//! default (the maintainer decisions recorded on HS2-PQ4A2C, 2026-11-12):
//!
//! - **Off** (the default) keeps the label an ordinary tag and the connection reports
//!   `groups: false`, exactly as before the mapping existed.
//! - **On** reports `groups: true`. Reading: the first `hs-group:` label whose suffix is a
//!   group id names the ticket's group (best effort when someone added several by hand),
//!   and no `hs-group:` label is ever a tag. Writing: an edit that leaves the group alone
//!   keeps every `hs-group:` label exactly as the issue has it; a group change removes
//!   every one of them and adds the new label in the same write, so Hot Sheet never adds a
//!   second one. Repository or site label definitions left unused are never deleted.

use hotsheet_model::{Status, Timestamp, group_value_key, is_group_id};
use hotsheet_ticketing::groups::{self, GroupDirectory, GroupMember, GroupWrite};
use hotsheet_ticketing::{ApiTicket, ProviderError, ProviderPatch, TicketProvider};
use serde_json::Value;

/// The label prefix that names a ticket's group.
pub const GROUP_LABEL_PREFIX: &str = "hs-group:";

/// The connection setting that turns the label mapping on (`true`); absent or `false`
/// leaves it off.
pub const GROUP_LABELS_SETTING: &str = "group_labels";

/// Whether `settings` turn the label mapping on. Anything but a boolean (or `null`) is a
/// configuration conflict, reported before anything is written.
pub fn enabled(connection_id: &str, settings: &Value) -> Result<bool, ProviderError> {
    match settings.get(GROUP_LABELS_SETTING) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(on)) => Ok(*on),
        Some(_) => Err(ProviderError::Conflict {
            ticket: connection_id.into(),
            message: format!("settings.{GROUP_LABELS_SETTING} must be true or false"),
        }),
    }
}

/// Whether `label` is one of the provider-owned group labels.
pub fn is_group_label(label: &str) -> bool {
    label.starts_with(GROUP_LABEL_PREFIX)
}

/// The label for group `id`.
pub fn label_for(id: &str) -> String {
    format!("{GROUP_LABEL_PREFIX}{id}")
}

/// The group an issue's labels name: the first `hs-group:` label, in the issue's own
/// order, whose suffix is a group id. A malformed suffix names nothing.
pub fn group_of<'a>(labels: impl IntoIterator<Item = &'a String>) -> Option<String> {
    labels.into_iter().find_map(|label| {
        label
            .strip_prefix(GROUP_LABEL_PREFIX)
            .filter(|id| is_group_id(id))
            .map(str::to_owned)
    })
}

/// The group labels to write: the issue's current ones unchanged when `change` is `None`,
/// none for a clear, or exactly the new group's label.
pub fn written(current: &[String], change: Option<&Option<String>>) -> Vec<String> {
    match change {
        None => current
            .iter()
            .filter(|label| is_group_label(label))
            .cloned()
            .collect(),
        Some(None) => Vec::new(),
        Some(Some(id)) => vec![label_for(id)],
    }
}

/// `labels` (the provider's computed write, which may still carry group labels from tags)
/// with the group labels replaced by [`written`].
pub fn apply(
    mut labels: Vec<String>,
    current: &[String],
    change: Option<&Option<String>>,
) -> Vec<String> {
    labels.retain(|label| !is_group_label(label));
    labels.extend(written(current, change));
    labels
}

/// Refuse a group write on a connection with the mapping off, and accept only group ids:
/// a connection has no project registry, so a checkout route resolves names first
/// (HS2-9KZSD4). The same validation as the Markdown/Git provider, so a name fails with
/// `group_registry_required` and an invalid value with the same name error. Returns the
/// normalized change.
pub fn check_change(
    connection_id: &str,
    on: bool,
    change: Option<Option<String>>,
) -> Result<Option<Option<String>>, ProviderError> {
    if change.is_none() {
        return Ok(None);
    }
    if !on {
        return Err(ProviderError::Unsupported {
            connection_id: connection_id.into(),
            capability: "groups",
        });
    }
    Ok(
        groups::resolve_group_change(None, change, groups::unchecked_id)
            .map_err(groups::GroupError::into_store_error)?,
    )
}

/// The directory over every ticket a connection lists. Trash counts as a member that does
/// not keep its group alive; moved tombstones are never members.
pub fn directory(tickets: impl IntoIterator<Item = ApiTicket>) -> GroupDirectory {
    GroupDirectory::new(tickets.into_iter().filter_map(|ticket| {
        let value = ticket.group?;
        (ticket.status != Status::Moved).then(|| GroupMember {
            id: ticket.native_id,
            value,
            live: ticket.status != Status::Deleted,
        })
    }))
}

/// Move every member of the group with value key `from_key` to `to` (`None` ungroups), one
/// issue update at a time. The trackers have no batch write, so this is not atomic: a
/// failure stops the walk and a rerun finishes it, because a member already moved no longer
/// matches `from_key`. `current` re-reads one issue's group and concurrency token, so a
/// stale directory never regroups a ticket that already left the group, and the update
/// carries that token so an edit in between is refused rather than overwritten.
pub fn set_group_of_members(
    provider: &dyn TicketProvider,
    directory: &GroupDirectory,
    from_key: &str,
    to: Option<&str>,
    current: impl Fn(&str) -> Result<(Option<String>, Option<String>, Status), ProviderError>,
) -> Result<GroupWrite, ProviderError> {
    let mut write = GroupWrite::default();
    for native_id in directory.member_native_ids(from_key) {
        let (group, token, status) = match current(native_id) {
            Ok(state) => state,
            // The directory may be a moment stale.
            Err(ProviderError::NotFound { .. }) => continue,
            Err(error) => return Err(error),
        };
        if group.as_deref().map(group_value_key).as_deref() != Some(from_key) {
            continue;
        }
        write.updated += usize::from(status != Status::Deleted);
        if group.as_deref() == to {
            continue;
        }
        let ticket = provider.update(
            native_id,
            Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            ProviderPatch {
                expected_token: token,
                group: Some(to.map(str::to_owned)),
                ..ProviderPatch::default()
            },
        )?;
        write.provider_tickets.push(ticket);
    }
    write
        .provider_tickets
        .sort_by(|a, b| a.native_id.cmp(&b.native_id));
    Ok(write)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ID: &str = "0123456789";
    const OTHER: &str = "ABCDEFGHJK";

    fn labels(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    #[test]
    fn hs2_pq4a2c_setting_is_off_unless_true_and_rejects_other_values() {
        assert!(!enabled("c", &json!({})).unwrap());
        assert!(!enabled("c", &json!({"group_labels": null})).unwrap());
        assert!(!enabled("c", &json!({"group_labels": false})).unwrap());
        assert!(enabled("c", &json!({"group_labels": true})).unwrap());
        for bad in [json!("true"), json!(1), json!({})] {
            assert!(matches!(
                enabled("c", &json!({"group_labels": bad})),
                Err(ProviderError::Conflict { .. })
            ));
        }
    }

    #[test]
    fn hs2_pq4a2c_reads_the_first_label_with_a_group_id() {
        assert_eq!(group_of(&labels(&["customer"])), None);
        assert_eq!(group_of(&labels(&["hs-group:not an id"])), None);
        assert_eq!(
            group_of(&labels(&[
                "hs-group:bad",
                &label_for(OTHER),
                &label_for(ID)
            ]))
            .as_deref(),
            Some(OTHER)
        );
    }

    #[test]
    fn hs2_pq4a2c_writes_keep_change_or_clear_group_labels() {
        let current = labels(&["customer", "hs-group:0123456789", "hs-group:ABCDEFGHJK"]);
        // Leaving the group alone keeps every group label exactly, even several.
        assert_eq!(
            apply(labels(&["customer"]), &current, None),
            labels(&["customer", "hs-group:0123456789", "hs-group:ABCDEFGHJK"])
        );
        // A change removes every group label, including one that arrived through tags.
        assert_eq!(
            apply(
                labels(&["customer", "hs-group:ABCDEFGHJK"]),
                &current,
                Some(&Some(OTHER.into()))
            ),
            labels(&["customer", "hs-group:ABCDEFGHJK"])
        );
        assert_eq!(
            apply(labels(&["customer"]), &current, Some(&None)),
            labels(&["customer"])
        );
        // Empty, then refilled.
        let cleared = apply(labels(&[]), &current, Some(&None));
        assert_eq!(
            apply(cleared.clone(), &cleared, Some(&Some(ID.into()))),
            labels(&["hs-group:0123456789"])
        );
    }

    #[test]
    fn hs2_pq4a2c_group_changes_need_the_setting_and_an_id() {
        assert_eq!(check_change("c", false, None).unwrap(), None);
        assert_eq!(check_change("c", true, Some(None)).unwrap(), Some(None));
        assert_eq!(
            check_change("c", true, Some(Some(format!(" {ID} ")))).unwrap(),
            Some(Some(ID.into()))
        );
        for change in [Some(ID.to_owned()), None] {
            assert!(matches!(
                check_change("c", false, Some(change)),
                Err(ProviderError::Unsupported {
                    capability: "groups",
                    ..
                })
            ));
        }
        assert!(matches!(
            check_change("c", true, Some(Some("Sprint".into()))),
            Err(ProviderError::Store(
                hotsheet_ticketing::store::StoreError::GroupRegistryRequired(_)
            ))
        ));
    }
}
