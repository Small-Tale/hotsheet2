//! A lenient RFC3339 timestamp.
//!
//! Ticket files carry timestamps as RFC3339 text. We want typed, chronological
//! comparison (for last-writer-wins merges, `docs/02` §2.7) **without** losing the
//! round-trip guarantee or panicking on a malformed value (`docs/17` §17.4). So a
//! [`Timestamp`] always keeps the **raw** text verbatim (what serializes back to
//! disk) and, *when the text is valid RFC3339*, also an [`OffsetDateTime`] for
//! comparison. An unparseable value degrades to `instant() == None` rather than
//! erroring — the raw text is preserved untouched.

use std::cmp::Ordering;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// A timestamp's total ticket-list sort key. Unparseable legacy values sort before
/// valid instants and compare as raw text to one another. Equivalent instants share
/// a key even when their on-disk spelling differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TimestampSortKey<'a> {
    Legacy(&'a str),
    Instant(i128),
}

impl<'a> TimestampSortKey<'a> {
    /// Build a key from wire or index text.
    #[must_use]
    pub fn from_text(raw: &'a str) -> Self {
        Self::new(raw, parse_tracker_instant(raw))
    }

    fn new(raw: &'a str, parsed: Option<OffsetDateTime>) -> Self {
        parsed.map_or(Self::Legacy(raw), |instant| {
            Self::Instant(instant.unix_timestamp_nanos())
        })
    }
}

fn parse_rfc3339(raw: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(raw, &Rfc3339).ok()
}

/// Parse API tracker timestamps, including Jira's compact offsets such as `-0800`.
#[must_use]
pub fn parse_tracker_instant(raw: &str) -> Option<OffsetDateTime> {
    parse_rfc3339(raw).or_else(|| parse_basic_offset(raw))
}

fn parse_basic_offset(raw: &str) -> Option<OffsetDateTime> {
    let start = raw.len().checked_sub(5)?;
    match &raw.as_bytes()[start..] {
        [b'+' | b'-', digits @ ..] if digits.iter().all(u8::is_ascii_digit) => {
            let (date, minutes) = raw.split_at(start + 3);
            parse_rfc3339(&format!("{date}:{minutes}"))
        }
        _ => None,
    }
}

/// An RFC3339 timestamp that preserves its exact on-disk text and, when valid, a
/// parsed instant. Equality is textual (so parse→serialize round-trips); use
/// [`Timestamp::instant`] / [`Timestamp::is_after`] for chronological order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Timestamp {
    raw: String,
    parsed: Option<OffsetDateTime>,
}

impl Timestamp {
    /// Build from raw text, parsing it as RFC3339 if possible (invalid → preserved
    /// verbatim with no instant). Never fails.
    pub fn new(raw: impl Into<String>) -> Self {
        let raw = raw.into();
        let parsed = parse_rfc3339(&raw);
        Self { raw, parsed }
    }

    /// Build from a parsed instant, rendering canonical RFC3339 text.
    pub fn from_datetime(dt: OffsetDateTime) -> Self {
        let raw = dt.format(&Rfc3339).unwrap_or_default();
        Self {
            raw,
            parsed: Some(dt),
        }
    }

    /// The exact on-disk text.
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// The parsed instant, or `None` if the text isn't valid RFC3339.
    pub fn instant(&self) -> Option<OffsetDateTime> {
        self.parsed
    }

    /// Reuse the parsed value when sorting stored tickets.
    #[must_use]
    pub fn sort_key(&self) -> TimestampSortKey<'_> {
        // A parsed datetime outside RFC 3339's wire format can render as empty.
        if self.raw.is_empty() {
            return TimestampSortKey::Legacy(&self.raw);
        }
        TimestampSortKey::new(
            &self.raw,
            self.parsed.or_else(|| parse_basic_offset(&self.raw)),
        )
    }

    /// This timestamp plus `minutes` (used to compute a claim-lease expiry). If the text
    /// isn't valid RFC3339, returns a clone unchanged.
    pub fn plus_minutes(&self, minutes: i64) -> Timestamp {
        match self.parsed {
            Some(dt) => Timestamp::from_datetime(dt + time::Duration::minutes(minutes)),
            None => self.clone(),
        }
    }

    /// Whether the text parsed as valid RFC3339.
    pub fn is_valid(&self) -> bool {
        self.parsed.is_some()
    }

    /// Whether the raw text is empty.
    pub fn is_empty(&self) -> bool {
        self.raw.is_empty()
    }

    /// Chronological order **when both are valid**; `None` if either is unparseable
    /// (callers decide how to break the tie — e.g. last-writer-wins keeps the current
    /// value). Distinct from `Eq`, which is textual.
    pub fn chronological_cmp(&self, other: &Self) -> Option<Ordering> {
        match (self.parsed, other.parsed) {
            (Some(a), Some(b)) => Some(a.cmp(&b)),
            _ => None,
        }
    }

    /// Compare against a query bound. Date-only and malformed values retain
    /// the text comparison used by legacy filters.
    pub fn compare_bound(&self, bound: &Self) -> Ordering {
        self.chronological_cmp(bound)
            .unwrap_or_else(|| self.as_str().cmp(bound.as_str()))
    }

    /// True when `self` is strictly later than `other` (both must be valid).
    pub fn is_after(&self, other: &Self) -> bool {
        self.chronological_cmp(other) == Some(Ordering::Greater)
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

impl From<String> for Timestamp {
    fn from(raw: String) -> Self {
        Self::new(raw)
    }
}

impl From<&str> for Timestamp {
    fn from(raw: &str) -> Self {
        Self::new(raw)
    }
}

impl From<OffsetDateTime> for Timestamp {
    fn from(dt: OffsetDateTime) -> Self {
        Self::from_datetime(dt)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.raw)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Accept any scalar as text — YAML may hand us a bare (unquoted) timestamp.
        let raw = String::deserialize(deserializer)?;
        Ok(Self::new(raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_rfc3339_parses_and_preserves_text() {
        let t = Timestamp::new("2026-08-19T14:03:11Z");
        assert!(t.is_valid());
        assert_eq!(t.as_str(), "2026-08-19T14:03:11Z");
        assert!(t.instant().is_some());
    }

    #[test]
    fn invalid_text_degrades_but_is_preserved() {
        let t = Timestamp::new("not a timestamp");
        assert!(!t.is_valid());
        assert_eq!(t.as_str(), "not a timestamp");
        assert_eq!(t.instant(), None);
    }

    #[test]
    fn fractional_seconds_and_offsets_parse() {
        assert!(Timestamp::new("2026-08-19T01:30:27.831Z").is_valid());
        assert!(Timestamp::new("2026-08-19T14:03:11+02:00").is_valid());
    }

    #[test]
    fn chronological_order_uses_the_instant_not_the_text() {
        let earlier = Timestamp::new("2026-08-19T14:03:11Z");
        let later = Timestamp::new("2026-08-19T15:20:44Z");
        assert!(later.is_after(&earlier));
        assert!(!earlier.is_after(&later));
        // An unparseable side yields no ordering.
        assert_eq!(later.chronological_cmp(&Timestamp::new("x")), None);
    }

    #[test]
    fn hs2_6g4m4d_total_sort_key_matches_instants_and_groups_legacy_text() {
        let cases = [
            ("", "legacy"),
            ("legacy", "1969-12-31T23:59:59.999999999Z"),
            ("1969-12-31T23:59:59.999999999Z", "1970-01-01T00:00:00Z"),
            (
                "2026-08-19T20:35:53.788Z",
                "2026-08-19T12:35:53.788058-08:00",
            ),
            (
                "2026-08-19T20:35:53.788058Z",
                "2026-08-19T20:35:53.7880581Z",
            ),
        ];
        for (earlier, later) in cases {
            assert!(TimestampSortKey::from_text(earlier) < TimestampSortKey::from_text(later));
            assert_eq!(
                Timestamp::new(later).sort_key(),
                TimestampSortKey::from_text(later)
            );
        }
        assert_eq!(
            TimestampSortKey::from_text("2026-08-19T12:35:53.788058-08:00"),
            TimestampSortKey::from_text("2026-08-19T20:35:53.788058Z")
        );
        let basic_offset = Timestamp::new("2026-08-19T12:35:53.788058-0800");
        assert_eq!(
            basic_offset.sort_key(),
            TimestampSortKey::from_text("2026-08-19T20:35:53.788058Z")
        );
        assert_eq!(
            basic_offset.sort_key(),
            TimestampSortKey::from_text(basic_offset.as_str())
        );
        assert_eq!(basic_offset.instant(), None, "legacy parsing stays lenient");

        let outside_rfc3339 = time::Date::from_calendar_date(-1, time::Month::January, 1)
            .unwrap()
            .midnight()
            .assume_utc();
        let empty_wire = Timestamp::from_datetime(outside_rfc3339);
        assert!(empty_wire.is_empty());
        assert_eq!(
            empty_wire.sort_key(),
            TimestampSortKey::from_text(empty_wire.as_str())
        );
    }

    #[test]
    fn equality_is_textual() {
        // Same instant, different text ⇒ not equal (round-trip identity).
        let z = Timestamp::new("2026-08-19T14:03:11Z");
        let plus = Timestamp::new("2026-08-19T14:03:11+00:00");
        assert_ne!(z, plus);
        assert_eq!(z.chronological_cmp(&plus), Some(Ordering::Equal));
    }
}
