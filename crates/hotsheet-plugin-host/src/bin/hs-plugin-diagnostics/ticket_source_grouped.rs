//! HS2-9953F3 probe state for grouped and atomic ticket-source mutations.
//!
//! A connection whose id or locator starts with [`GROUPED_PREFIX`] advertises `groups`
//! and `not_working_report`. Every connection answers the methods anyway, so a host test
//! can prove that the adapter refuses an unadvertised call before reaching the plugin:
//! the [`CALLS_ID`] ticket's title counts the grouped calls this process received.
//!
//! Members use provider-shaped native ids (`42`, `PROJ-7`), never ULIDs. Writes compute
//! every change first and apply only after all checks pass, as the protocol requires.

use std::collections::{BTreeMap, HashMap, HashSet};

use hotsheet_model::group_value_key;
use hotsheet_plugin_protocol::{PluginError, code, v1};

/// Connection id or locator prefix that advertises grouped writes and atomic reports.
pub const GROUPED_PREFIX: &str = "synthetic-grouped";
/// The native id whose title reports how many grouped calls reached this process.
pub const CALLS_ID: &str = "grouped-calls";
/// A rewrite message that makes the reply name a ticket outside the group.
const OUTSIDE_MEMBER: &str = "synthetic-outside-member";
/// A rewrite message that makes the reply name a ticket of another connection.
const OTHER_CONNECTION: &str = "synthetic-other-connection";
/// A rewrite message that fails on the second member, after the first was checked.
const PARTIAL_FAILURE: &str = "synthetic-partial-failure";
/// An evidence filename the report refuses after every upload was checked.
pub const REJECTED_EVIDENCE: &str = "synthetic-rejected.png";
/// An evidence filename whose first chunk makes the process exit mid-staging.
pub const CRASH_EVIDENCE: &str = "synthetic-crash.png";

pub const GROUP_A: &str = "7K3M9P2QXA";
pub const GROUP_B: &str = "8R4N0S3TYB";

#[derive(Default)]
pub struct GroupedState {
    calls: usize,
    /// Per connection: native id -> (stored group value, live).
    members: HashMap<String, BTreeMap<String, (String, bool)>>,
}

impl GroupedState {
    pub fn record_call(&mut self) {
        self.calls += 1;
    }

    pub fn calls(&self) -> usize {
        self.calls
    }

    fn seeded(&mut self, connection_id: &str) -> &mut BTreeMap<String, (String, bool)> {
        self.members
            .entry(connection_id.to_owned())
            .or_insert_with(|| {
                BTreeMap::from([
                    ("42".into(), (GROUP_A.into(), true)),
                    ("PROJ-7".into(), (GROUP_A.into(), true)),
                    ("43".into(), (GROUP_A.into(), false)),
                    ("44".into(), (GROUP_B.into(), true)),
                ])
            })
    }

    /// The group value the probe stores for one ticket, if any.
    pub fn group_of(&mut self, reference: &v1::TicketSourceRef) -> Option<String> {
        self.seeded(&reference.connection_id)
            .get(&reference.native_id)
            .map(|(value, _)| value.clone())
    }

    pub fn directory(&mut self, connection_id: &str) -> v1::TicketSourceGroupDirectory {
        v1::TicketSourceGroupDirectory {
            members: self
                .seeded(connection_id)
                .iter()
                .map(|(native_id, (value, live))| v1::TicketSourceGroupMember {
                    native_id: native_id.clone(),
                    value: value.clone(),
                    live: *live,
                })
                .collect(),
        }
    }

    /// Rewrite every directory member of `from_key` that still holds it. Returns the
    /// rewritten native ids and the live members matched.
    pub fn set_group_of_members(
        &mut self,
        request: &v1::TicketSourceSetGroupOfMembersRequest,
    ) -> Result<(Vec<String>, u64), PluginError> {
        let directory = request
            .directory
            .as_ref()
            .ok_or_else(|| PluginError::invalid_argument("missing directory"))?;
        let candidates: HashSet<&str> = directory
            .members
            .iter()
            .filter(|member| group_value_key(&member.value) == request.from_key)
            .map(|member| member.native_id.as_str())
            .collect();
        let members = self.seeded(&request.connection_id);
        let mut changes = Vec::new();
        let mut updated = 0;
        for (native_id, (value, live)) in members.iter() {
            if !candidates.contains(native_id.as_str())
                || group_value_key(value) != request.from_key
            {
                continue;
            }
            if request.message == PARTIAL_FAILURE && !changes.is_empty() {
                return Err(PluginError::new(
                    code::CONFLICT,
                    "synthetic member write failed after another was checked",
                ));
            }
            updated += u64::from(*live);
            changes.push(native_id.clone());
        }
        // Malformed replies are answered without applying, so later checks see the seed.
        if request.message == OUTSIDE_MEMBER {
            return Ok((vec!["999".into()], updated));
        }
        if request.message == OTHER_CONNECTION {
            return Ok((changes, updated));
        }
        for native_id in &changes {
            match &request.to {
                Some(to) => members.get_mut(native_id).expect("checked member").0 = to.clone(),
                None => {
                    members.remove(native_id);
                }
            }
        }
        Ok((changes, updated))
    }

    pub fn reply_connection(request: &v1::TicketSourceSetGroupOfMembersRequest) -> String {
        if request.message == OTHER_CONNECTION {
            "another-source".into()
        } else {
            request.connection_id.clone()
        }
    }
}

/// Whether a configured connection advertises the grouped features.
pub fn advertises(connection_id: &str, locator: Option<&str>) -> bool {
    connection_id.starts_with(GROUPED_PREFIX)
        || locator.is_some_and(|locator| locator.starts_with(GROUPED_PREFIX))
}
