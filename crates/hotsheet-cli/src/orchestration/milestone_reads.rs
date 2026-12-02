//! HS2-2CR7H3 (docs/38 §38.8): milestones as orchestration prerequisites.
//!
//! The hosted half answers one milestone of a hosted checkout's registry with its members
//! across the checkout's Git sources, as the milestone routes count them (docs/38 §38.4):
//! no `moved` tombstones and no dropped tickets, at most
//! [`MAX_MILESTONE_MEMBERS`] listed. The orchestrating half reads it through the gate as
//! `tickets_read` and stores the reading as an observation of the plan, so readiness is
//! computed from this machine's records like every other prerequisite.
use std::path::Path;

use hotsheet_ticketing::actor::MutationActor;
use hotsheet_ticketing::milestone_project::{self as project, ProjectMembers};
use hotsheet_ticketing::milestone_rollup::counts_as_member;
use hotsheet_ticketing::milestones::{Milestone, MilestoneError, MilestoneRegistry};
use hotsheet_ticketing::orchestration::{
    MAX_MILESTONE_MEMBERS, MilestoneKey, MilestoneMemberSeen, MilestoneSeen, MilestoneUpdate,
    RunUnreachable, TargetAction, TargetFailure, TargetOpError,
};
use serde::{Deserialize, Serialize};

use super::tickets::encode;
use super::*;

/// One milestone of a hosted checkout, as the hosted half answers it. Codes and
/// identifiers only, besides the title and due date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// HS2-T2KS8G: an answer read from a peer accepts fields a newer peer adds.
pub struct HostedMilestone {
    /// The registry id the request resolved to.
    pub milestone_id: String,
    /// Whether the registry names it; `false` for an id only tickets name.
    pub named: bool,
    /// `open`, `closed`, `conflicted` or `unknown`.
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    /// How many members it has, however many are listed.
    pub member_count: u32,
    /// Its members sorted by source and id, at most [`MAX_MILESTONE_MEMBERS`].
    #[serde(default)]
    pub members: Vec<MilestoneMemberSeen>,
    /// Git sources of the checkout that could not be read.
    #[serde(default)]
    pub unavailable: Vec<String>,
}

impl HostedMilestone {
    /// Validate the peer's reading before it becomes an observation.
    fn into_observation(self, now_ms: u64) -> Result<(String, MilestoneSeen), OrchestrationError> {
        let seen = MilestoneSeen {
            at_ms: now_ms,
            state: self.state,
            closed_reason: self.closed_reason,
            title: self.title,
            due_on: self.due_on,
            member_count: self.member_count,
            members: self.members,
            unavailable: self.unavailable,
        };
        seen.validate()
            .map_err(|_| OrchestrationError::Observation(TargetFailure::InvalidResponse))?;
        Ok((self.milestone_id, seen))
    }
}

fn code_of<T: Serialize>(value: &T) -> Option<String> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
}

/// The answer for `milestone` among `members` read from a checkout's sources.
pub(super) fn hosted_answer(
    registry: &MilestoneRegistry,
    members: &ProjectMembers,
    input: &str,
) -> Result<HostedMilestone, OrchestrationError> {
    let input = input.trim();
    let milestone = match project::find(Some(registry), members, input) {
        Ok(milestone) => milestone,
        // An id the registry does not name (deleted, or not pulled yet) is answered as
        // unknown, so a stored prerequisite reads as unavailable rather than failing.
        Err(MilestoneError::NotFound(_)) if hotsheet_model::is_milestone_id(input) => {
            Milestone::unknown(input)
        }
        Err(MilestoneError::NotFound(_)) => {
            return Err(OrchestrationError::TargetOperation(TargetOpError::NotFound));
        }
        Err(MilestoneError::Ambiguous(_)) => {
            return Err(OrchestrationError::TargetOperation(TargetOpError::Conflict));
        }
        Err(_) => return Err(OrchestrationError::TargetOperation(TargetOpError::Failed)),
    };
    let mut rows: Vec<MilestoneMemberSeen> = members
        .of(&milestone.id)
        .iter()
        .filter(|row| counts_as_member(row))
        .map(|row| MilestoneMemberSeen {
            connection_id: row.connection_id.clone(),
            native_id: row.native_id.clone(),
            status: row.status.clone().unwrap_or_else(|| "unknown".into()),
            slug: Some(row.slug.clone()).filter(|slug| !slug.is_empty()),
        })
        .collect();
    rows.sort();
    rows.dedup_by(|a, b| (&a.connection_id, &a.native_id) == (&b.connection_id, &b.native_id));
    let member_count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    rows.truncate(MAX_MILESTONE_MEMBERS);
    let mut unavailable = members.unavailable.clone();
    unavailable.sort();
    unavailable.dedup();
    Ok(HostedMilestone {
        milestone_id: milestone.id.clone(),
        named: milestone.named,
        state: code_of(&milestone.state).unwrap_or_else(|| "unknown".into()),
        closed_reason: milestone.closed_reason.as_ref().and_then(code_of),
        title: milestone.named.then(|| milestone.title.clone()),
        due_on: milestone.due_on.clone(),
        member_count,
        members: rows,
        unavailable,
    })
}

impl OrchestrationRuntime {
    /// HS2-2CR7H3 hosted half: one milestone of a checkout this machine hosts, by id or
    /// title, with its members across the checkout's Git sources.
    pub fn hosted_milestone(
        &self,
        checkout_id: &str,
        milestone: &str,
    ) -> Result<HostedMilestone, OrchestrationError> {
        if milestone.trim().is_empty() || milestone.len() > 256 {
            return Err(OrchestrationError::Invalid(
                "milestone id or title required",
            ));
        }
        let checkout = self.owner(checkout_id)?;
        let registry = MilestoneRegistry::for_checkout(Path::new(&checkout.root));
        let mut members = ProjectMembers::default();
        for source in checkout
            .sources
            .iter()
            .filter(|source| source.provider == "git")
        {
            match checkout
                .verified_git_source(&source.connection_id)
                .ok()
                .map(|store| store.list_tickets())
            {
                Some(Ok(tickets)) => members.add_tickets(&source.connection_id, &tickets),
                _ => members.unavailable.push(source.connection_id.clone()),
            }
        }
        hosted_answer(&registry, &members, milestone)
    }

    /// Read one milestone of a target through an authorized gate pass.
    pub(super) fn read_milestone_authorized(
        &self,
        authorized: &Authorized,
        milestone: &str,
        tx: &mut Transaction<'_>,
    ) -> Result<(String, MilestoneSeen), OrchestrationError> {
        let reply = self.hosted_call_at(
            Self::destination(authorized)?,
            "/target-milestones",
            "GET",
            &format!("?milestone={}", encode(milestone)),
            None,
            tx,
        )?;
        serde_json::from_value::<HostedMilestone>(reply)
            .map_err(|_| OrchestrationError::Observation(TargetFailure::InvalidResponse))?
            .into_observation(tx.clock.now_ms())
    }

    /// HS2-2CR7H3: read these milestones again through the gate, one gate pass per
    /// target, and store what each says. With `mark_unverified` one that cannot be read
    /// is recorded as unreachable (an explicit refresh). A malformed reply also
    /// invalidates the previous observation during a follower read. Returns the
    /// milestones that could not be confirmed.
    /// Publishing the levels this changes is the caller's.
    pub(super) fn refresh_milestones(
        &self,
        owner_id: &str,
        milestones: Vec<MilestoneKey>,
        actor: Option<&MutationActor>,
        mark_unverified: bool,
        tx: &mut Transaction<'_>,
    ) -> Result<Vec<MilestoneKey>, OrchestrationError> {
        let mut by_target: std::collections::BTreeMap<String, Vec<String>> =
            std::collections::BTreeMap::new();
        for (target_id, milestone_id) in milestones {
            let ids = by_target.entry(target_id).or_default();
            if !ids.contains(&milestone_id) {
                ids.push(milestone_id);
            }
        }
        let mut unverified = Vec::new();
        for (target_id, ids) in by_target {
            let reference = Self::target_ref(owner_id, &target_id)?;
            let authorized = self.authorize(
                &reference,
                actor,
                ActionRequest::new(TargetAction::TicketsRead),
                tx,
            );
            let mut failed = None;
            for milestone_id in ids {
                let key = (target_id.clone(), milestone_id.clone());
                let read =
                    authorized
                        .as_ref()
                        .map_err(|error| error.code())
                        .and_then(|authorized| {
                            match self.read_milestone_authorized(authorized, &milestone_id, tx) {
                                Ok((resolved, observed)) if resolved == milestone_id => {
                                    Ok(observed)
                                }
                                // HS2-2P66T9: this key was already canonicalized when defined.
                                Ok(_) => Err(TargetFailure::InvalidResponse.code()),
                                Err(error) => Err(error.code()),
                            }
                        });
                let update = match read {
                    Ok(observed) => MilestoneUpdate {
                        observed: Some(observed),
                        unreachable: Some(None),
                    },
                    Err(code) => {
                        failed = Some(code);
                        unverified.push(key.clone());
                        if !mark_unverified && code != TargetFailure::InvalidResponse.code() {
                            continue;
                        }
                        MilestoneUpdate {
                            observed: None,
                            unreachable: Some(Some(RunUnreachable {
                                since_ms: tx.clock.now_ms(),
                                reason: code.into(),
                            })),
                        }
                    }
                };
                self.plan().observe_milestone(owner_id, &key, update)?;
            }
            if let Ok(authorized) = &authorized {
                self.record_outcome(&reference, authorized, failed.is_none(), failed, tx)?;
            }
        }
        Ok(unverified)
    }
}

#[cfg(test)]
#[path = "milestone_reads_tests.rs"]
mod tests;
