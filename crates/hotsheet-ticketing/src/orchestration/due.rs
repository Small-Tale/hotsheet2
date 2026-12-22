//! HS2-QY5YRN: a target ticket's due date for the scheduler (docs/38 §38.3, §38.8).
//!
//! The target's own server answers, with the ticket read, what the effective due date
//! needs: the ticket's own `due_on`, its milestone and that milestone's registry date
//! while the milestone lends it, and the target project's shared `time_zone`. The
//! orchestrator keeps that with the read ([`TicketDue`]) and derives the deadline
//! instant the scheduler scores as `WorkItem.due_at_ms`. Because the zone is the
//! target project's shared setting, every machine computes the same instant. Pure.

use serde::{Deserialize, Serialize};

use crate::project_time_zone::{deadline_instant_ms, parse_due_on, resolve_time_zone};

/// What one read of a target ticket said about its due date. Codes, dates and ids only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TicketDue {
    /// The ticket's own `YYYY-MM-DD` date. Absent when it has none, or when its
    /// provider has no `due_dates` capability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due_on: Option<String>,
    /// The ticket's milestone id. Absent when it has none, or when its provider has no
    /// `milestones` capability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// The milestone's registry date while that milestone lends it (open, or a
    /// conflicted file); absent once it is closed or has no date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone_due_on: Option<String>,
    /// The target project's `time_zone` in effect (`UTC` when unset or unknown).
    pub time_zone: String,
}

/// Where an effective due date comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DueSource {
    /// The ticket's own date (also when it equals its milestone's).
    Ticket,
    /// Its milestone's date, earlier than its own or the only one.
    Milestone,
}

/// A ticket's effective due date and its deadline instant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectiveDue {
    /// The effective `YYYY-MM-DD` date.
    pub due_on: String,
    pub source: DueSource,
    /// The milestone whose date it is, when `source` is `milestone`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    /// The zone the instant was computed in.
    pub time_zone: String,
    /// The end of `due_on` in `time_zone`: the start of the next day there minus one
    /// millisecond, in Unix milliseconds.
    pub at_ms: i64,
}

impl EffectiveDue {
    /// The existing score uses an unsigned clock. Pre-epoch dates are already overdue.
    pub fn score_at_ms(&self) -> u64 {
        u64::try_from(self.at_ms).unwrap_or(0)
    }
}

impl TicketDue {
    /// The effective due date (docs/38 §38.3): the earlier of the ticket's own date and
    /// its milestone's lent date. A date that is not `YYYY-MM-DD` is ignored, and a zone
    /// the zone database does not name reads as `UTC`. `None` without a date.
    pub fn effective(&self) -> Option<EffectiveDue> {
        let valid = |date: &Option<String>| date.clone().filter(|text| parse_due_on(text).is_ok());
        let own = valid(&self.due_on);
        let lent = valid(&self.milestone_due_on).filter(|_| self.milestone.is_some());
        let (due_on, source) = match (own, lent) {
            (Some(own), Some(lent)) if lent < own => (lent, DueSource::Milestone),
            (Some(own), _) => (own, DueSource::Ticket),
            (None, Some(lent)) => (lent, DueSource::Milestone),
            (None, None) => return None,
        };
        let (time_zone, zone) = resolve_time_zone(&self.time_zone).unwrap_or_else(|| {
            (
                crate::project_time_zone::DEFAULT_TIME_ZONE.to_owned(),
                jiff::tz::TimeZone::UTC,
            )
        });
        let date = parse_due_on(&due_on).ok()?;
        Some(EffectiveDue {
            at_ms: deadline_instant_ms(date, &zone),
            milestone: match source {
                DueSource::Milestone => self.milestone.clone(),
                DueSource::Ticket => None,
            },
            due_on,
            source,
            time_zone,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn due(own: Option<&str>, milestone: Option<(&str, Option<&str>)>, zone: &str) -> TicketDue {
        TicketDue {
            due_on: own.map(Into::into),
            milestone: milestone.map(|(id, _)| id.into()),
            milestone_due_on: milestone.and_then(|(_, date)| date.map(Into::into)),
            time_zone: zone.into(),
        }
    }

    /// 2026-12-04T23:59:59.999Z.
    const DEC_4_UTC_END: i64 = 1_796_428_799_999;

    #[test]
    fn hs2_qy5yrn_pre_epoch_date_keeps_the_exact_instant_and_scores_as_overdue() {
        let due = due(Some("1969-12-31"), None, "UTC").effective().unwrap();
        assert_eq!(due.at_ms, -1);
        assert_eq!(due.score_at_ms(), 0);
    }

    #[test]
    fn hs2_qy5yrn_no_due_date_is_none() {
        assert_eq!(due(None, None, "UTC").effective(), None);
        // A milestone without a date, or whose date it no longer lends, gives none.
        assert_eq!(due(None, Some(("M1", None)), "UTC").effective(), None);
        // A malformed date is ignored, never guessed.
        assert_eq!(due(Some("12/04/2026"), None, "UTC").effective(), None);
    }

    #[test]
    fn hs2_qy5yrn_effective_due_is_the_earlier_of_ticket_and_milestone() {
        let own = due(Some("2026-12-04"), None, "UTC").effective().unwrap();
        assert_eq!(
            (own.due_on.as_str(), own.source, own.milestone, own.at_ms),
            ("2026-12-04", DueSource::Ticket, None, DEC_4_UTC_END)
        );
        // Milestone only: its date, named.
        let lent = due(None, Some(("M1", Some("2026-12-04"))), "UTC")
            .effective()
            .unwrap();
        assert_eq!(
            (lent.source, lent.milestone.as_deref(), lent.at_ms),
            (DueSource::Milestone, Some("M1"), DEC_4_UTC_END)
        );
        // Both: the earlier wins, whichever it is.
        let earlier_milestone = due(Some("2026-12-10"), Some(("M1", Some("2026-12-04"))), "UTC")
            .effective()
            .unwrap();
        assert_eq!(earlier_milestone.source, DueSource::Milestone);
        assert_eq!(earlier_milestone.due_on, "2026-12-04");
        let earlier_own = due(Some("2026-12-04"), Some(("M1", Some("2026-12-10"))), "UTC")
            .effective()
            .unwrap();
        assert_eq!(earlier_own.source, DueSource::Ticket);
        // The same date counts as the ticket's own.
        let same = due(Some("2026-12-04"), Some(("M1", Some("2026-12-04"))), "UTC")
            .effective()
            .unwrap();
        assert_eq!((same.source, same.milestone), (DueSource::Ticket, None));
        // A lent date without a milestone id is not trusted.
        let stray = TicketDue {
            milestone_due_on: Some("2026-12-01".into()),
            time_zone: "UTC".into(),
            ..TicketDue::default()
        };
        assert_eq!(stray.effective(), None);
    }

    #[test]
    fn hs2_qy5yrn_deadline_is_the_end_of_the_day_in_the_project_zone() {
        let berlin = due(Some("2026-12-04"), None, "Europe/Berlin")
            .effective()
            .unwrap();
        // Berlin is UTC+1 in December: the day ends one hour earlier in UTC.
        assert_eq!(berlin.at_ms, DEC_4_UTC_END - 3_600_000);
        assert_eq!(berlin.time_zone, "Europe/Berlin");
        // A zone change is not retroactive: the next read computes the new instant.
        let tokyo = due(Some("2026-12-04"), None, "Asia/Tokyo")
            .effective()
            .unwrap();
        assert_eq!(tokyo.at_ms, DEC_4_UTC_END - 9 * 3_600_000);
        // An unknown zone reads as UTC, never as the device's zone.
        let unknown = due(Some("2026-12-04"), None, "Mars/Olympus")
            .effective()
            .unwrap();
        assert_eq!(
            (unknown.at_ms, unknown.time_zone.as_str()),
            (DEC_4_UTC_END, "UTC")
        );
    }

    #[test]
    fn hs2_qy5yrn_daylight_saving_days_still_end_at_local_midnight() {
        // 2026-03-29 is 23 hours long in Berlin (CET to CEST): it ends at 22:00 UTC.
        let spring = due(Some("2026-03-29"), None, "Europe/Berlin")
            .effective()
            .unwrap();
        assert_eq!(spring.at_ms, 1_774_821_600_000 - 1);
        // 2026-10-25 is 25 hours long (CEST to CET): it ends at 23:00 UTC.
        let autumn = due(Some("2026-10-25"), None, "Europe/Berlin")
            .effective()
            .unwrap();
        assert_eq!(autumn.at_ms, 1_792_969_200_000 - 1);
        // The day before each change is 24 hours shorter than the change day's end.
        let before_spring = due(Some("2026-03-28"), None, "Europe/Berlin")
            .effective()
            .unwrap();
        assert_eq!(spring.at_ms - before_spring.at_ms, 23 * 3_600_000);
        let before_autumn = due(Some("2026-10-24"), None, "Europe/Berlin")
            .effective()
            .unwrap();
        assert_eq!(autumn.at_ms - before_autumn.at_ms, 25 * 3_600_000);
    }

    #[test]
    fn hs2_qy5yrn_the_record_round_trips_and_refuses_unknown_fields() {
        let read = due(
            Some("2026-12-04"),
            Some(("M1", Some("2026-12-01"))),
            "Europe/Berlin",
        );
        let text = serde_json::to_string(&read).unwrap();
        assert_eq!(serde_json::from_str::<TicketDue>(&text).unwrap(), read);
        assert!(serde_json::from_str::<TicketDue>(r#"{"time_zone":"UTC","x":1}"#).is_err());
        let empty = serde_json::to_value(TicketDue {
            time_zone: "UTC".into(),
            ..TicketDue::default()
        })
        .unwrap();
        assert_eq!(empty, serde_json::json!({"time_zone": "UTC"}));
    }
}

#[cfg(test)]
mod merge_tests {
    use super::super::{TicketFacts, TicketSeen};
    use super::*;

    fn read(at_ms: u64, due: Option<TicketDue>) -> TicketFacts {
        TicketFacts {
            observed: Some(TicketSeen {
                work_focus_admitted: None,
                work_focus_settings_unavailable: false,
                at_ms,
                exists: true,
                status: "not_started".into(),
                priority: None,
                up_next: None,
                created_at_ms: None,
                opted_out: None,
                slug: None,
                due,
            }),
            unreachable: None,
        }
    }
    fn dated(date: Option<&str>) -> Option<TicketDue> {
        Some(TicketDue {
            due_on: date.map(Into::into),
            time_zone: "UTC".into(),
            ..TicketDue::default()
        })
    }
    fn due_of(facts: &TicketFacts) -> Option<String> {
        facts
            .observed
            .as_ref()
            .and_then(|seen| seen.due.as_ref())
            .and_then(TicketDue::effective)
            .map(|due| due.due_on)
    }

    /// HS2-QY5YRN: a newer read that says nothing of the date (a run's observation)
    /// keeps the last one; a newer read that says "no date" clears it, in either order.
    #[test]
    fn hs2_qy5yrn_a_read_that_does_not_say_keeps_the_date_and_one_that_does_wins() {
        let dated_read = read(10, dated(Some("2026-12-04")));
        let silent = read(20, None);
        let kept = dated_read.clone().merge(silent.clone());
        assert_eq!(due_of(&kept).as_deref(), Some("2026-12-04"));
        assert_eq!(kept.observed.as_ref().unwrap().at_ms, 20);
        // Out of order: the late arrival of the older read changes nothing.
        assert_eq!(
            due_of(&silent.clone().merge(dated_read.clone())).as_deref(),
            Some("2026-12-04")
        );
        // Cleared: the newer read has no date, and none is resurrected.
        let cleared = read(30, dated(None));
        assert_eq!(due_of(&kept.clone().merge(cleared.clone())), None);
        assert_eq!(due_of(&cleared.clone().merge(kept.clone())), None);
        // Set again after clearing (empty, then refilled).
        let again = read(40, dated(Some("2026-12-10")));
        assert_eq!(
            due_of(&kept.merge(cleared).merge(again)).as_deref(),
            Some("2026-12-10")
        );
    }
}
