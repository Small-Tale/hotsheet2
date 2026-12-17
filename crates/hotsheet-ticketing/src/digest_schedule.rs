//! When a project's activity digest goes out (HS2-0JTWR2, slice 2 of HS2-D33WPH).
//!
//! The shared project setting `digest.schedule` is absent (no digest) or one of:
//! `{"every": "24h"}` (hours or days, at least one hour), `{"daily": "09:00"}`,
//! `{"weekly": {"day": "mon", "at": "09:00"}}`, or `{"monthly": {"day": 1, "at": "09:00"}}`.
//! Times read in the project `time_zone`; a monthly day past the month's end means its last day.
//! [`due`] is pure, so the server's existing minute tick asks it without any polling of its own.

use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{Span, Timestamp, ToSpan};
use serde_json::Value;

/// The project setting naming the digest schedule.
pub const DIGEST_SCHEDULE_SETTING: &str = "digest.schedule";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DigestSchedule {
    /// A fixed interval since the last digest, in whole seconds (at least one hour).
    Every {
        seconds: i64,
    },
    Daily {
        at: Time,
    },
    Weekly {
        day: Weekday,
        at: Time,
    },
    /// Day 1–31; a shorter month uses its last day.
    Monthly {
        day: i8,
        at: Time,
    },
}

/// What the scheduler should do now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Due {
    /// Not yet.
    No,
    /// No digest has gone out: record `now` as the start of the first window, send nothing.
    Baseline,
    /// Send the window `[last_sent, now)`.
    Send,
}

fn time_of_day(raw: &str) -> Result<Time, String> {
    let (hours, minutes) = raw
        .trim()
        .split_once(':')
        .ok_or_else(|| format!("{raw:?} is not a time of day; use HH:MM, such as 09:00"))?;
    let hours: i8 = hours
        .parse()
        .map_err(|_| format!("{raw:?} is not a time of day; use HH:MM"))?;
    let minutes: i8 = minutes
        .parse()
        .map_err(|_| format!("{raw:?} is not a time of day; use HH:MM"))?;
    Time::new(hours, minutes, 0, 0).map_err(|_| format!("{raw:?} is not a time of day; use HH:MM"))
}

fn weekday(raw: &str) -> Result<Weekday, String> {
    Ok(match raw.trim().to_ascii_lowercase().as_str() {
        "mon" | "monday" => Weekday::Monday,
        "tue" | "tuesday" => Weekday::Tuesday,
        "wed" | "wednesday" => Weekday::Wednesday,
        "thu" | "thursday" => Weekday::Thursday,
        "fri" | "friday" => Weekday::Friday,
        "sat" | "saturday" => Weekday::Saturday,
        "sun" | "sunday" => Weekday::Sunday,
        _ => return Err(format!("{raw:?} is not a weekday; use mon … sun")),
    })
}

fn interval(raw: &str) -> Result<i64, String> {
    let raw = raw.trim();
    let (count, unit) = if let Some(count) = raw.strip_suffix('h') {
        (count, 3_600)
    } else if let Some(count) = raw.strip_suffix('d') {
        (count, 86_400)
    } else {
        return Err(format!(
            "{raw:?} is not an interval; use hours or days, such as 24h or 7d"
        ));
    };
    match count.parse::<i64>() {
        Ok(count) if (1..=366 * 24).contains(&count) => Ok(count * unit),
        _ => Err(format!(
            "{raw:?} is not an interval; use hours or days, such as 24h or 7d"
        )),
    }
}

/// Read a stored schedule. `null` or an absent value means no digest.
pub fn parse(value: &Value) -> Result<Option<DigestSchedule>, String> {
    if value.is_null() {
        return Ok(None);
    }
    let object = value
        .as_object()
        .filter(|object| object.len() == 1)
        .ok_or("a digest schedule is one of every, daily, weekly or monthly")?;
    let (kind, spec) = object.iter().next().unwrap();
    let text = |value: &Value, what: &str| {
        value
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{kind} needs {what} as a string"))
    };
    let field = |name: &str| spec.get(name).ok_or_else(|| format!("{kind} needs {name}"));
    Ok(Some(match kind.as_str() {
        "every" => DigestSchedule::Every {
            seconds: interval(&text(spec, "an interval such as 24h")?)?,
        },
        "daily" => DigestSchedule::Daily {
            at: time_of_day(&text(spec, "a time such as 09:00")?)?,
        },
        "weekly" => DigestSchedule::Weekly {
            day: weekday(&text(field("day")?, "a weekday")?)?,
            at: time_of_day(&text(field("at")?, "a time")?)?,
        },
        "monthly" => {
            let day = field("day")?
                .as_i64()
                .filter(|day| (1..=31).contains(day))
                .ok_or("monthly needs day as a number from 1 to 31")?;
            DigestSchedule::Monthly {
                day: i8::try_from(day).unwrap_or(1),
                at: time_of_day(&text(field("at")?, "a time")?)?,
            }
        }
        other => {
            return Err(format!(
                "{other:?} is not a digest schedule; use every, daily, weekly or monthly"
            ));
        }
    }))
}

fn at_in_zone(date: Date, at: Time, zone: &TimeZone) -> Option<Timestamp> {
    // A wall time a DST gap skips resolves to the instant just after it (jiff's
    // compatible rule), so a scheduled day is never lost.
    date.to_datetime(at)
        .to_zoned(zone.clone())
        .ok()
        .map(|zoned| zoned.timestamp())
}

fn month_day(year: i16, month: i8, day: i8) -> Option<Date> {
    let first = Date::new(year, month, 1).ok()?;
    let last = first.last_of_month().day();
    Date::new(year, month, day.min(last)).ok()
}

/// The latest calendar occurrence at or before `now`. `Every` has none.
pub fn previous_occurrence(
    schedule: DigestSchedule,
    now: Timestamp,
    zone: &TimeZone,
) -> Option<Timestamp> {
    let today = now.to_zoned(zone.clone()).date();
    let candidates: Vec<Date> = match schedule {
        DigestSchedule::Every { .. } => return None,
        DigestSchedule::Daily { .. } => (0..=1)
            .filter_map(|back| today.checked_sub(back.days()).ok())
            .collect(),
        DigestSchedule::Weekly { day, .. } => (0..=7)
            .filter_map(|back| today.checked_sub(back.days()).ok())
            .filter(|date| date.weekday() == day)
            .collect(),
        DigestSchedule::Monthly { day, .. } => {
            let this = month_day(today.year(), today.month(), day);
            let previous = today
                .first_of_month()
                .checked_sub(Span::new().days(1))
                .ok()
                .and_then(|date| month_day(date.year(), date.month(), day));
            this.into_iter().chain(previous).collect()
        }
    };
    let at = match schedule {
        DigestSchedule::Daily { at }
        | DigestSchedule::Weekly { at, .. }
        | DigestSchedule::Monthly { at, .. } => at,
        DigestSchedule::Every { .. } => unreachable!(),
    };
    candidates
        .into_iter()
        .filter_map(|date| at_in_zone(date, at, zone))
        .filter(|instant| *instant <= now)
        .max()
}

/// Whether a digest is due at `now`, given when the last one went out.
pub fn due(
    schedule: DigestSchedule,
    last_sent: Option<Timestamp>,
    now: Timestamp,
    zone: &TimeZone,
) -> Due {
    let Some(last) = last_sent else {
        return Due::Baseline;
    };
    let ready = match schedule {
        DigestSchedule::Every { seconds } => now.as_second() - last.as_second() >= seconds,
        _ => previous_occurrence(schedule, now, zone).is_some_and(|occurrence| last < occurrence),
    };
    if ready { Due::Send } else { Due::No }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ts(raw: &str) -> Timestamp {
        raw.parse().unwrap()
    }

    fn zone(name: &str) -> TimeZone {
        crate::project_time_zone::resolve_time_zone(name).unwrap().1
    }

    #[test]
    fn hs2_0jtwr2_parses_each_form_and_refuses_the_rest() {
        assert_eq!(parse(&Value::Null), Ok(None));
        assert_eq!(
            parse(&json!({"every": "24h"})),
            Ok(Some(DigestSchedule::Every { seconds: 86_400 }))
        );
        assert_eq!(
            parse(&json!({"every": "7d"})),
            Ok(Some(DigestSchedule::Every { seconds: 604_800 }))
        );
        assert_eq!(
            parse(&json!({"daily": "09:30"})),
            Ok(Some(DigestSchedule::Daily {
                at: Time::new(9, 30, 0, 0).unwrap()
            }))
        );
        assert_eq!(
            parse(&json!({"weekly": {"day": "Monday", "at": "08:00"}})),
            Ok(Some(DigestSchedule::Weekly {
                day: Weekday::Monday,
                at: Time::new(8, 0, 0, 0).unwrap()
            }))
        );
        assert_eq!(
            parse(&json!({"monthly": {"day": 31, "at": "07:00"}})),
            Ok(Some(DigestSchedule::Monthly {
                day: 31,
                at: Time::new(7, 0, 0, 0).unwrap()
            }))
        );
        for bad in [
            json!("daily"),
            json!({}),
            json!({"daily": "09:00", "every": "24h"}),
            json!({"every": "0h"}),
            json!({"every": "30m"}),
            json!({"daily": "25:00"}),
            json!({"daily": "9"}),
            json!({"weekly": {"day": "funday", "at": "09:00"}}),
            json!({"weekly": {"at": "09:00"}}),
            json!({"monthly": {"day": 0, "at": "09:00"}}),
            json!({"monthly": {"day": 32, "at": "09:00"}}),
            json!({"hourly": "1"}),
        ] {
            assert!(parse(&bad).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn hs2_0jtwr2_settings_refuse_a_bad_schedule_and_any_unshared_scope() {
        let dir = tempfile::tempdir().unwrap();
        let settings = crate::Settings::for_project(dir.path());
        let key = DIGEST_SCHEDULE_SETTING;
        settings
            .set_registered(key, json!({"daily": "09:00"}), crate::Scope::Shared)
            .unwrap();
        assert_eq!(
            settings.get(key, crate::Scope::Shared).unwrap(),
            Some(json!({"daily": "09:00"}))
        );
        assert!(
            settings
                .set_registered(key, json!({"daily": "9am"}), crate::Scope::Shared)
                .is_err()
        );
        assert!(
            settings
                .set_registered(key, json!({"daily": "09:00"}), crate::Scope::Local)
                .is_err()
        );
        assert_eq!(
            settings.get(key, crate::Scope::Shared).unwrap(),
            Some(json!({"daily": "09:00"})),
            "a refused write changes nothing"
        );
    }

    #[test]
    fn hs2_0jtwr2_first_look_records_a_baseline_and_intervals_wait_their_length() {
        let every = DigestSchedule::Every { seconds: 86_400 };
        let utc = TimeZone::UTC;
        assert_eq!(
            due(every, None, ts("2026-12-17T00:00:00Z"), &utc),
            Due::Baseline
        );
        let last = Some(ts("2026-12-16T00:00:00Z"));
        assert_eq!(due(every, last, ts("2026-12-16T23:59:59Z"), &utc), Due::No);
        assert_eq!(
            due(every, last, ts("2026-12-17T00:00:00Z"), &utc),
            Due::Send
        );
        // A server that was down for days sends one digest, not one per missed interval.
        assert_eq!(
            due(every, last, ts("2026-12-20T00:00:00Z"), &utc),
            Due::Send
        );
    }

    #[test]
    fn hs2_0jtwr2_calendar_schedules_use_the_project_zone() {
        let berlin = zone("Europe/Berlin");
        let daily = DigestSchedule::Daily {
            at: Time::new(9, 0, 0, 0).unwrap(),
        };
        // 09:00 in Berlin in winter is 08:00 UTC.
        let sent = Some(ts("2026-12-16T08:00:00Z"));
        assert_eq!(
            due(daily, sent, ts("2026-12-17T07:59:00Z"), &berlin),
            Due::No
        );
        assert_eq!(
            due(daily, sent, ts("2026-12-17T08:00:00Z"), &berlin),
            Due::Send
        );
        // After sending at the occurrence, the same day is not due again.
        assert_eq!(
            due(
                daily,
                Some(ts("2026-12-17T08:00:30Z")),
                ts("2026-12-17T20:00:00Z"),
                &berlin
            ),
            Due::No
        );

        let weekly = DigestSchedule::Weekly {
            day: Weekday::Monday,
            at: Time::new(9, 0, 0, 0).unwrap(),
        };
        // 2026-12-14 is a Monday.
        assert_eq!(
            previous_occurrence(weekly, ts("2026-12-17T12:00:00Z"), &TimeZone::UTC),
            Some(ts("2026-12-14T09:00:00Z"))
        );
        assert_eq!(
            previous_occurrence(weekly, ts("2026-12-14T08:59:00Z"), &TimeZone::UTC),
            Some(ts("2026-12-07T09:00:00Z"))
        );

        // Day 31 in a 30-day month and in February means the month's last day.
        let monthly = DigestSchedule::Monthly {
            day: 31,
            at: Time::new(0, 0, 0, 0).unwrap(),
        };
        assert_eq!(
            previous_occurrence(monthly, ts("2026-11-30T12:00:00Z"), &TimeZone::UTC),
            Some(ts("2026-11-30T00:00:00Z"))
        );
        assert_eq!(
            previous_occurrence(monthly, ts("2026-03-15T00:00:00Z"), &TimeZone::UTC),
            Some(ts("2026-02-28T00:00:00Z"))
        );
    }

    #[test]
    fn hs2_0jtwr2_a_daylight_saving_gap_still_yields_that_days_digest() {
        // 2026-03-29 02:30 does not exist in Berlin (clocks jump 02:00 → 03:00).
        let berlin = zone("Europe/Berlin");
        let daily = DigestSchedule::Daily {
            at: Time::new(2, 30, 0, 0).unwrap(),
        };
        let occurrence = previous_occurrence(daily, ts("2026-03-29T12:00:00Z"), &berlin).unwrap();
        assert_eq!(
            occurrence.to_zoned(berlin.clone()).date(),
            Date::new(2026, 3, 29).unwrap()
        );
        assert_eq!(
            due(
                daily,
                Some(ts("2026-03-28T02:00:00Z")),
                ts("2026-03-29T12:00:00Z"),
                &berlin
            ),
            Due::Send
        );
    }
}
