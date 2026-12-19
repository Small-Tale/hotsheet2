//! Group workflows over one provider connection (HS2-8CDFKR, HS2-9953F3).
//!
//! A connection has no project registry, so its groups are listed by id and a name is
//! refused. The server's `/providers/{connection}/groups` routes and the headless
//! `hotsheet-cli provider-groups` commands call these functions, so both surfaces refuse
//! and rewrite the same way. A provider without the `groups` capability refuses with
//! [`ProviderError::Unsupported`] before anything is written.

use super::{GroupError, GroupSummary, GroupTarget, GroupWrite, find_group};
use crate::provider::{ProviderError, TicketProvider};

/// Why a provider group workflow was refused.
#[derive(Debug, thiserror::Error)]
pub enum ProviderGroupError {
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Group(#[from] GroupError),
}

/// The groups one connection lists, with live member counts and placeholder names.
pub fn list(provider: &dyn TicketProvider) -> Result<Vec<GroupSummary>, ProviderError> {
    Ok(provider.group_directory()?.summaries(None))
}

/// A connection cannot name groups: a provider without groups refuses first, one with
/// groups refuses the name because no project registry is in scope.
pub fn refuse_rename(
    provider: &dyn TicketProvider,
    group: &str,
) -> Result<std::convert::Infallible, ProviderGroupError> {
    provider.group_directory()?;
    Err(GroupError::RegistryRequired(group.to_owned()).into())
}

/// Remove every member of `group` from it as one provider mutation.
pub fn ungroup(
    provider: &dyn TicketProvider,
    group: &str,
) -> Result<GroupWrite, ProviderGroupError> {
    let directory = provider.group_directory()?;
    let target = find_group(&directory, None, group)?;
    Ok(provider.set_group_of_members(&directory, &target.key, None, "Ungroup tickets")?)
}

/// Move every member of `from` into `into` as one provider mutation. Returns the group
/// the members now belong to.
pub fn merge(
    provider: &dyn TicketProvider,
    from: &str,
    into: &str,
) -> Result<(GroupTarget, GroupWrite), ProviderGroupError> {
    let directory = provider.group_directory()?;
    let from = find_group(&directory, None, from)?;
    let into = find_group(&directory, None, into)?;
    if from.key == into.key {
        return Err(GroupError::InvalidMerge("a group cannot be merged into itself").into());
    }
    if into.summary.legacy {
        return Err(
            GroupError::InvalidMerge("migrate legacy group names before merging into one").into(),
        );
    }
    let write = provider.set_group_of_members(
        &directory,
        &from.key,
        Some(&into.summary.id),
        "Merge ticket groups",
    )?;
    Ok((into, write))
}
