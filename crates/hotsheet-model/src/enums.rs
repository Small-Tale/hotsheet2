//! Ticket enumerations. Wire values match `docs/17-ticket-file-format.md`.

use serde::{Deserialize, Serialize};

/// One of five priority levels (highest → lowest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Highest,
    High,
    #[default]
    Default,
    Low,
    Lowest,
}

impl std::str::FromStr for Priority {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

/// Workflow status. HS1's set is kept unchanged, plus the `moved` tombstone
/// (see `docs/02-ticket-storage.md` §2.13 and HS2-24).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    NotStarted,
    Started,
    Completed,
    Verified,
    Backlog,
    Archive,
    Deleted,
    /// A cross-store move tombstone/redirect (§2.13).
    Moved,
}

/// Progress within `started`. This is separate from a live claim: a ticket can
/// remain in final testing while its worker is free to take another ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartedPhase {
    Analyzing,
    Planning,
    Working,
    InitialTesting,
    Integrating,
    FinalTesting,
}

impl std::str::FromStr for StartedPhase {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

impl Status {
    /// Whether the ticket is in an **active** state — the only states where being on the
    /// Up Next queue makes sense (`not_started` / `started`). Moving to any other state
    /// clears `up_next` (HS1 parity: only active work can be queued).
    pub fn is_active(self) -> bool {
        matches!(self, Status::NotStarted | Status::Started)
    }
}

impl std::str::FromStr for Status {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

/// Why a ticket was closed. A **separate optional** field, orthogonal to `Status`
/// (HS2-24): setting it annotates a closure, it does not change the status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseReason {
    Completed,
    NotPlanned,
    Duplicate,
    Obsolete,
    /// The reported behavior is intended; nothing needs to change (HS2-N11T22).
    WorksAsDesigned,
}

impl std::str::FromStr for CloseReason {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

/// The kind of a note (`docs/02` §2.6). `FeedbackDraft` is stored **locally**
/// (per-user overlay), the others are shared in the ticket file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    #[default]
    Regular,
    FeedbackNeeded,
    FeedbackDraft,
    Status,
    Activity,
}

impl std::str::FromStr for NoteKind {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

/// The kind of a human review request (`docs/10` §10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewKind {
    Work,
    Feedback,
    Review,
    Fyi,
}

impl std::str::FromStr for ReviewKind {
    type Err = serde::de::value::Error;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::deserialize(serde::de::value::StrDeserializer::new(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_wire_values_are_lowercase() {
        for (value, priority) in [
            ("highest", Priority::Highest),
            ("high", Priority::High),
            ("default", Priority::Default),
            ("low", Priority::Low),
            ("lowest", Priority::Lowest),
        ] {
            assert_eq!(serde_json::to_value(priority).unwrap(), value);
            assert_eq!(value.parse::<Priority>().unwrap(), priority);
        }
        for invalid in ["High", " high", "high ", "urgent", ""] {
            assert!(invalid.parse::<Priority>().is_err(), "{invalid:?}");
        }
        assert_eq!(Priority::default(), Priority::Default);
    }

    #[test]
    fn hs2_8pwp57_status_parser_matches_wire_names() {
        for (wire, status) in [
            ("not_started", Status::NotStarted),
            ("started", Status::Started),
            ("completed", Status::Completed),
            ("verified", Status::Verified),
            ("backlog", Status::Backlog),
            ("archive", Status::Archive),
            ("deleted", Status::Deleted),
            ("moved", Status::Moved),
        ] {
            assert_eq!(serde_json::to_value(status).unwrap(), wire);
            assert_eq!(wire.parse::<Status>().unwrap(), status);
        }
        for invalid in [
            "Started",
            "not-started",
            " started",
            "started ",
            "working",
            "",
        ] {
            assert!(invalid.parse::<Status>().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn close_reason_round_trips() {
        for (wire, reason) in [
            ("completed", CloseReason::Completed),
            ("not_planned", CloseReason::NotPlanned),
            ("duplicate", CloseReason::Duplicate),
            ("obsolete", CloseReason::Obsolete),
            ("works_as_designed", CloseReason::WorksAsDesigned),
        ] {
            let value = serde_json::to_value(reason).unwrap();
            assert_eq!(value, wire);
            assert_eq!(
                serde_json::from_value::<CloseReason>(value).unwrap(),
                reason
            );
            assert_eq!(wire.parse::<CloseReason>().unwrap(), reason);
        }
        for invalid in [
            "Completed",
            " completed",
            "completed ",
            "not-planned",
            "working",
            "",
        ] {
            assert!(invalid.parse::<CloseReason>().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn hs2_3rx5x4_started_phase_parser_matches_wire_names() {
        for (wire, phase) in [
            ("analyzing", StartedPhase::Analyzing),
            ("planning", StartedPhase::Planning),
            ("working", StartedPhase::Working),
            ("initial_testing", StartedPhase::InitialTesting),
            ("integrating", StartedPhase::Integrating),
            ("final_testing", StartedPhase::FinalTesting),
        ] {
            assert_eq!(serde_json::to_value(phase).unwrap(), wire);
            assert_eq!(wire.parse::<StartedPhase>().unwrap(), phase);
        }
        for invalid in [
            "Working",
            "initial-testing",
            " working",
            "working ",
            "started",
            "",
        ] {
            assert!(invalid.parse::<StartedPhase>().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn hs2_crzdca_note_kind_parser_matches_wire_names() {
        for (wire, kind) in [
            ("regular", NoteKind::Regular),
            ("feedback_needed", NoteKind::FeedbackNeeded),
            ("feedback_draft", NoteKind::FeedbackDraft),
            ("status", NoteKind::Status),
            ("activity", NoteKind::Activity),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), wire);
            assert_eq!(wire.parse::<NoteKind>().unwrap(), kind);
        }
        for invalid in ["FeedbackNeeded", "feedback-needed", " activity", ""] {
            assert!(invalid.parse::<NoteKind>().is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn hs2_q369j5_review_kind_parser_matches_wire_names() {
        for (wire, kind) in [
            ("work", ReviewKind::Work),
            ("feedback", ReviewKind::Feedback),
            ("review", ReviewKind::Review),
            ("fyi", ReviewKind::Fyi),
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), wire);
            assert_eq!(wire.parse::<ReviewKind>().unwrap(), kind);
        }
        for invalid in ["Review", "FYI", " review", "review ", "approve", ""] {
            assert!(invalid.parse::<ReviewKind>().is_err(), "{invalid:?}");
        }
    }
}
