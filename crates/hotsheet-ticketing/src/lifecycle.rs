//! The `is:` search states every ticket source can evaluate from stored fields (HS2-VGPV7R).
//!
//! Search used to push only `tag:` and `group:` down to the index; any `is:` term made
//! the web client walk every page of the store. [`TicketLifecycle`] is the shared,
//! store-evaluable subset: the index translates it to SQL, and the in-memory and
//! provider filters call [`TicketLifecycle::matches`]. `saved_views.rs` uses the same
//! predicate, so a saved view, a search, and a notification view agree.
//!
//! `is:active` reads a live lease against the query's evaluation time (HS2-M9F08J).
//! `is:waiting-on-you` (Git-source membership) is not store-evaluable and stays out.

use hotsheet_model::{CloseReason, Status, Timestamp};
use std::str::FromStr;
use time::OffsetDateTime;

/// One store-evaluable `is:` state. Every listed state must hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TicketLifecycle {
    AiCreated,
    UpNext,
    /// Open with an unexpired claim lease at the query's evaluation time.
    Active,
    NeedsReview,
    Blocked,
    Open,
    Closed,
    Duplicate,
    NotStarted,
    Started,
    Completed,
    Verified,
    Backlog,
    Archived,
}

/// The stored facts a lifecycle state reads, gathered from either ticket shape.
#[derive(Debug, Clone, Copy)]
pub struct LifecycleFacts<'a> {
    pub status: Status,
    pub up_next: bool,
    /// Unanswered feedback or an open review request.
    pub needs_review: bool,
    /// The recorded creator role is AI; missing provenance is not AI (HS2-18QFJ5).
    pub ai_created: bool,
    pub blocked_reason: Option<&'a str>,
    pub close_reason: Option<CloseReason>,
    /// [`lease_active`] at the query's evaluation time.
    pub lease_active: bool,
}

/// An open ticket whose claim lease is a valid instant later than `now` (HS2-M9F08J); the
/// web client's `isTicketActivelyWorkedOn` applies the same rule.
pub fn lease_active(
    status: Status,
    claimed: bool,
    lease_expires_at: Option<&str>,
    now: OffsetDateTime,
) -> bool {
    status.is_active()
        && claimed
        && lease_expires_at
            .and_then(|raw| Timestamp::new(raw).instant())
            .is_some_and(|expiry| expiry > now)
}

/// The index's condition for a ticket an AI created on its own initiative (HS2-18QFJ5,
/// HS2-BZQ5V6): `created_by.role` is `ai` and no `on_behalf_of` principal is recorded, the
/// SQL twin of [`hotsheet_model::NoteActor::ai_initiated`].
pub const AI_INITIATED_SQL: &str = "(COALESCE(json_extract(t.created_by_json, '$.role'), '') = 'ai' \
     AND json_extract(t.created_by_json, '$.on_behalf_of') IS NULL)";

impl TicketLifecycle {
    /// Every state with its `is:` spelling; `backlogged` is an alias of `backlog`.
    pub const ALL: &'static [(&'static str, TicketLifecycle)] = &[
        ("ai-created", Self::AiCreated),
        ("up-next", Self::UpNext),
        ("active", Self::Active),
        ("needs-review", Self::NeedsReview),
        ("blocked", Self::Blocked),
        ("open", Self::Open),
        ("closed", Self::Closed),
        ("duplicate", Self::Duplicate),
        ("not-started", Self::NotStarted),
        ("started", Self::Started),
        ("completed", Self::Completed),
        ("verified", Self::Verified),
        ("backlog", Self::Backlog),
        ("backlogged", Self::Backlog),
        ("archived", Self::Archived),
    ];

    /// Whether a ticket with these facts is in this state. The definitions match
    /// `saved_views.rs` and the web client's `lifecyclePredicates`.
    pub fn matches(self, facts: &LifecycleFacts<'_>) -> bool {
        match self {
            Self::AiCreated => facts.ai_created,
            // Up Next is an active-work queue only; a legacy flag on a closed ticket is ignored.
            Self::UpNext => facts.up_next && facts.status.is_active(),
            Self::Active => facts.lease_active,
            Self::NeedsReview => facts.needs_review,
            // HS2-2GCMY1: a non-empty blocked reason, as claim-next uses.
            Self::Blocked => facts
                .blocked_reason
                .is_some_and(|reason| !reason.trim().is_empty()),
            Self::Open => facts.status.is_active(),
            // HS2-C7917F: a terminal status or a recorded close outcome.
            Self::Closed => {
                facts.close_reason.is_some()
                    || matches!(
                        facts.status,
                        Status::Completed | Status::Verified | Status::Archive
                    )
            }
            Self::Duplicate => facts.close_reason == Some(CloseReason::Duplicate),
            Self::NotStarted => facts.status == Status::NotStarted,
            Self::Started => facts.status == Status::Started,
            Self::Completed => facts.status == Status::Completed,
            Self::Verified => facts.status == Status::Verified,
            Self::Backlog => facts.status == Status::Backlog,
            Self::Archived => facts.status == Status::Archive,
        }
    }

    /// The index's SQL condition over the `tickets t` row. Static text, except that
    /// [`Self::Active`] takes the evaluation time as its one `?` argument and calls the
    /// index's `hotsheet_timestamp_after` function.
    pub fn sql(self) -> &'static str {
        match self {
            Self::Active => {
                "(t.status IN ('not_started','started') AND t.claimed_by IS NOT NULL \
                 AND hotsheet_timestamp_after(t.claim_lease_expires_at, ?) = 1)"
            }
            Self::AiCreated => AI_INITIATED_SQL,
            Self::UpNext => "(t.up_next = 1 AND t.status IN ('not_started','started'))",
            Self::NeedsReview => {
                "(t.feedback_needed = 1 OR EXISTS (SELECT 1 FROM reviews WHERE store_id=t.store_id AND ticket_id=t.id))"
            }
            // HS2-CC8MBX: `ops::is_blocked` (any whitespace trimmed), registered by the index.
            Self::Blocked => "hotsheet_has_text(t.blocked_reason) = 1",
            Self::Open => "t.status IN ('not_started','started')",
            Self::Closed => {
                "(t.close_reason IS NOT NULL OR t.status IN ('completed','verified','archive'))"
            }
            Self::Duplicate => "t.close_reason = 'duplicate'",
            Self::NotStarted => "t.status = 'not_started'",
            Self::Started => "t.status = 'started'",
            Self::Completed => "t.status = 'completed'",
            Self::Verified => "t.status = 'verified'",
            Self::Backlog => "t.status = 'backlog'",
            Self::Archived => "t.status = 'archive'",
        }
    }
}

impl FromStr for TicketLifecycle {
    type Err = String;

    /// Parse an `is:` value without the prefix, ignoring ASCII case.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let wanted = value.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .find(|(name, _)| *name == wanted)
            .map(|(_, state)| *state)
            .ok_or_else(|| {
                format!(
                    "unsupported is value '{}': the store can filter {}",
                    value.trim(),
                    Self::ALL
                        .iter()
                        .map(|(name, _)| *name)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })
    }
}

/// Parse a comma-separated `is=` list; empty entries are skipped.
///
/// # Errors
/// The message for the first value the store cannot evaluate.
pub fn parse_lifecycle_list(list: &str) -> Result<Vec<TicketLifecycle>, String> {
    let mut states = Vec::new();
    for value in list.split(',').filter(|value| !value.trim().is_empty()) {
        let state = value.parse::<TicketLifecycle>()?;
        if !states.contains(&state) {
            states.push(state);
        }
    }
    Ok(states)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(status: Status) -> LifecycleFacts<'static> {
        LifecycleFacts {
            status,
            up_next: false,
            needs_review: false,
            ai_created: false,
            blocked_reason: None,
            close_reason: None,
            lease_active: false,
        }
    }

    #[test]
    fn hs2_m9f08j_active_needs_an_open_status_a_claim_and_a_later_valid_lease() {
        let now = Timestamp::new("2026-12-03T12:00:00Z").instant().unwrap();
        let later = Some("2026-12-03T12:00:01Z");
        assert!(lease_active(Status::Started, true, later, now));
        assert!(lease_active(Status::NotStarted, true, later, now));
        assert!(!lease_active(Status::Completed, true, later, now));
        assert!(!lease_active(Status::Started, false, later, now));
        assert!(!lease_active(
            Status::Started,
            true,
            Some("2026-12-03T12:00:00Z"),
            now
        ));
        assert!(!lease_active(
            Status::Started,
            true,
            Some("not a time"),
            now
        ));
        assert!(!lease_active(Status::Started, true, None, now));
        assert!(TicketLifecycle::Active.matches(&LifecycleFacts {
            lease_active: true,
            ..facts(Status::Started)
        }));
        assert!(!TicketLifecycle::Active.matches(&facts(Status::Started)));
    }

    #[test]
    fn hs2_vgpv7r_parses_every_spelling_and_rejects_unindexable_states() {
        for (name, state) in TicketLifecycle::ALL {
            assert_eq!(
                name.to_ascii_uppercase().parse::<TicketLifecycle>(),
                Ok(*state)
            );
        }
        for unsupported in ["waiting-on-you", "nope"] {
            let error = unsupported.parse::<TicketLifecycle>().unwrap_err();
            assert!(error.contains(unsupported), "{error}");
        }
        assert_eq!(
            parse_lifecycle_list("started, ,backlog,backlogged,started"),
            Ok(vec![TicketLifecycle::Started, TicketLifecycle::Backlog])
        );
        assert!(parse_lifecycle_list("started,waiting-on-you").is_err());
    }

    #[test]
    fn hs2_vgpv7r_status_states_and_open_closed_follow_the_search_definitions() {
        use TicketLifecycle as L;
        let cases = [
            (Status::NotStarted, &[L::Open, L::NotStarted][..]),
            (Status::Started, &[L::Open, L::Started][..]),
            (Status::Completed, &[L::Closed, L::Completed][..]),
            (Status::Verified, &[L::Closed, L::Verified][..]),
            (Status::Backlog, &[L::Backlog][..]),
            (Status::Archive, &[L::Closed, L::Archived][..]),
            (Status::Deleted, &[][..]),
        ];
        let status_states = [
            L::Open,
            L::Closed,
            L::NotStarted,
            L::Started,
            L::Completed,
            L::Verified,
            L::Backlog,
            L::Archived,
        ];
        for (status, expected) in cases {
            for state in status_states {
                assert_eq!(
                    state.matches(&facts(status)),
                    expected.contains(&state),
                    "{state:?} on {status:?}"
                );
            }
        }
        // A closed Backlog ticket keeps its status and records only the outcome.
        let closed_backlog = LifecycleFacts {
            close_reason: Some(CloseReason::Duplicate),
            ..facts(Status::Backlog)
        };
        assert!(L::Closed.matches(&closed_backlog));
        assert!(L::Duplicate.matches(&closed_backlog));
        assert!(!L::Duplicate.matches(&LifecycleFacts {
            close_reason: Some(CloseReason::Obsolete),
            ..facts(Status::Completed)
        }));
    }

    #[test]
    fn hs2_vgpv7r_flag_states_read_their_own_facts() {
        use TicketLifecycle as L;
        let up_next = LifecycleFacts {
            up_next: true,
            ..facts(Status::Started)
        };
        assert!(L::UpNext.matches(&up_next));
        assert!(!L::UpNext.matches(&LifecycleFacts {
            status: Status::Completed,
            ..up_next
        }));
        assert!(L::NeedsReview.matches(&LifecycleFacts {
            needs_review: true,
            ..facts(Status::Started)
        }));
        assert!(L::AiCreated.matches(&LifecycleFacts {
            ai_created: true,
            ..facts(Status::Started)
        }));
        assert!(L::Blocked.matches(&LifecycleFacts {
            blocked_reason: Some("waits on a release"),
            ..facts(Status::Started)
        }));
        assert!(!L::Blocked.matches(&LifecycleFacts {
            blocked_reason: Some("  "),
            ..facts(Status::Started)
        }));
        for state in [L::UpNext, L::NeedsReview, L::AiCreated, L::Blocked] {
            assert!(!state.matches(&facts(Status::Started)), "{state:?}");
        }
    }
}
