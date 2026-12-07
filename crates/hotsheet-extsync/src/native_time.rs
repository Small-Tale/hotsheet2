//! HS2-6QJ59C: lower bounds a provider's native listing can be asked for. Each selects a
//! superset of what the exact, shared post-filter keeps (`timestamp_in_range`, the
//! HS2-7T5YT7 rule), so native pushdown never drops a row before that filter sees it.
//! A value that cannot be read yields no bound: the full listing is filtered instead.

use time::format_description::well_known::Rfc3339;
use time::{Date, Duration, OffsetDateTime, Time, UtcOffset};

/// The earliest instant a bound can mean: an RFC 3339 value as written, and a bare
/// `YYYY-MM-DD` date at its first moment in the easternmost zone (UTC+14).
fn earliest(value: &str) -> Option<OffsetDateTime> {
    let value = value.trim();
    if let Ok(instant) = OffsetDateTime::parse(value, &Rfc3339) {
        return Some(instant);
    }
    let date = parse_date(value)?;
    let easternmost = UtcOffset::from_hms(14, 0, 0).ok()?;
    Some(date.with_time(Time::MIDNIGHT).assume_offset(easternmost))
}

/// A whole-second UTC RFC 3339 bound (`…Z`) for GitHub's `since` and GitLab's
/// `updated_after`, truncated down so sub-second precision never excludes a row.
pub(crate) fn utc_lower_bound(value: &str) -> Option<String> {
    earliest(value)?
        .to_offset(UtcOffset::UTC)
        .replace_nanosecond(0)
        .ok()?
        .format(&Rfc3339)
        .ok()
}

/// A JQL `updated >=` date: the bound's UTC date a day earlier, because Jira reads a
/// date at midnight in the user's own zone (at most a day from UTC either way).
pub(crate) fn jql_lower_date(value: &str) -> Option<String> {
    let date = (earliest(value)?.to_offset(UtcOffset::UTC) - Duration::days(1)).date();
    Some(format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    ))
}

/// Jira writes offsets as `+0000`, which RFC 3339 spells `+00:00`. The range filter
/// compares the RFC 3339 spelling so a Jira timestamp orders by instant rather than by
/// text; the stored value, which is also the concurrency token, stays as Jira sent it.
pub(crate) fn rfc3339_offset(value: &str) -> std::borrow::Cow<'_, str> {
    let bytes = value.as_bytes();
    let n = bytes.len();
    if n > 5
        && matches!(bytes[n - 5], b'+' | b'-')
        && bytes[n - 4..].iter().all(u8::is_ascii_digit)
        && bytes[n - 6].is_ascii_digit()
        && value.contains('T')
    {
        std::borrow::Cow::Owned(format!("{}:{}", &value[..n - 2], &value[n - 2..]))
    } else {
        std::borrow::Cow::Borrowed(value)
    }
}

/// A strict `YYYY-MM-DD` calendar date.
fn parse_date(value: &str) -> Option<Date> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| {
        value[range]
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then_some(())
    };
    digits(0..4)?;
    digits(5..7)?;
    digits(8..10)?;
    let month = time::Month::try_from(value[5..7].parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(value[0..4].parse().ok()?, month, value[8..10].parse().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_6qj59c_bounds_are_utc_supersets_without_a_plus_sign() {
        // Equivalent instants give one bound; a positive offset never reaches the URL.
        assert_eq!(
            utc_lower_bound("2026-08-01T10:00:00+08:00").as_deref(),
            Some("2026-08-01T02:00:00Z")
        );
        assert_eq!(
            utc_lower_bound("2026-08-01T02:00:00Z").as_deref(),
            Some("2026-08-01T02:00:00Z")
        );
        assert_eq!(
            utc_lower_bound("2026-07-31T21:00:00-05:00").as_deref(),
            Some("2026-08-01T02:00:00Z")
        );
        // Sub-second precision is truncated down, never rounded up past a row.
        assert_eq!(
            utc_lower_bound("2026-08-01T02:00:00.999+00:00").as_deref(),
            Some("2026-08-01T02:00:00Z")
        );
        // A bare date starts at its earliest moment anywhere.
        assert_eq!(
            utc_lower_bound("2026-08-01").as_deref(),
            Some("2026-07-31T10:00:00Z")
        );
        // Unreadable: no native bound; the exact filter decides on the full listing.
        assert_eq!(utc_lower_bound("last tuesday"), None);
        assert_eq!(utc_lower_bound(""), None);
        assert_eq!(utc_lower_bound("2026-02-30"), None);
        assert_eq!(utc_lower_bound("2026-8-01"), None);
    }

    #[test]
    fn hs2_6qj59c_jira_offsets_read_as_rfc3339() {
        assert_eq!(
            rfc3339_offset("2026-08-01T05:00:00.000+0200"),
            "2026-08-01T05:00:00.000+02:00"
        );
        assert_eq!(
            rfc3339_offset("2026-08-01T05:00:00.000-0530"),
            "2026-08-01T05:00:00.000-05:30"
        );
        for unchanged in [
            "2026-08-01T05:00:00Z",
            "2026-08-01T05:00:00+02:00",
            "2026-08-01",
            "x+0200",
        ] {
            assert_eq!(rfc3339_offset(unchanged), unchanged);
        }
    }

    #[test]
    fn hs2_6qj59c_jql_dates_cover_every_user_time_zone() {
        assert_eq!(
            jql_lower_date("2026-08-01T10:00:00+08:00").as_deref(),
            Some("2026-07-31")
        );
        assert_eq!(
            jql_lower_date("2026-08-01T23:59:59Z").as_deref(),
            Some("2026-07-31")
        );
        assert_eq!(jql_lower_date("2026-08-01").as_deref(), Some("2026-07-30"));
        assert_eq!(jql_lower_date("not a date"), None);
    }
}
