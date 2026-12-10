//! The one time-zone database every stored zone name resolves against (HS2-N90CTK,
//! HS2-NS1B5Q).
//!
//! Zone names that Hot Sheet stores (the project `time_zone`, command schedules, notifier
//! quiet hours) and names it reads from text (stuck-cause reset times) resolve against jiff's
//! bundled copy of the IANA database, compiled in with the `tzdb-bundle-always` feature.
//! `jiff::tz::TimeZone::get` and `jiff::tz::db()` prefer the host's zoneinfo instead, so a
//! host without `tzdata`, or with another tzdata release, would refuse a name or apply
//! different rules. The device's own zone (`TimeZone::system()`) stays the host's: it answers
//! "what is local time here", not "what does this name mean".

use jiff::tz::{TimeZone, TimeZoneDatabase};

/// The bundled database, opened once.
pub fn database() -> &'static TimeZoneDatabase {
    static DATABASE: std::sync::OnceLock<TimeZoneDatabase> = std::sync::OnceLock::new();
    DATABASE.get_or_init(TimeZoneDatabase::bundled)
}

/// The zone `name` names in the bundled database, as `TimeZone::get` would look it up
/// (case-insensitively, `UTC` included).
pub fn named(name: &str) -> Result<TimeZone, jiff::Error> {
    database().get(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-NS1B5Q: named zones come from the bundle on every host.
    #[test]
    fn hs2_ns1b5q_named_zones_resolve_from_the_bundle() {
        let bundled = TimeZoneDatabase::bundled();
        assert!(!bundled.is_definitively_empty());
        assert_eq!(format!("{:?}", database()), format!("{bundled:?}"));
        let berlin = named("Europe/Berlin").unwrap();
        assert_eq!(berlin.iana_name(), Some("Europe/Berlin"));
        let summer: jiff::Timestamp = "2026-07-01T12:00:00Z".parse().unwrap();
        assert_eq!(berlin.to_offset(summer).seconds(), 2 * 3600);
        assert!(named("utc").unwrap().iana_name() == Some("UTC"));
        assert!(named("Not/AZone").is_err());
    }

    /// HS2-NS1B5Q: shipped code resolves zone names only through [`named`]. A direct
    /// `TimeZone::get` or `jiff::tz::db()` would read the host's zoneinfo again. Tests and
    /// this module are exempt; `TimeZone::system()` (the device's own zone) stays allowed.
    #[test]
    fn hs2_ns1b5q_shipped_code_resolves_zone_names_only_through_the_bundle() {
        fn visit(dir: &std::path::Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if path.is_dir() {
                    if name != "tests" && name != "target" {
                        visit(&path, found);
                    }
                    continue;
                }
                let exempt =
                    name == "zone_database.rs" || name.ends_with("_tests.rs") || name == "tests.rs";
                if exempt || !name.ends_with(".rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                // Unit tests sit below the module's test attribute; only shipped code counts.
                let shipped = text.split("#[cfg(test)]").next().unwrap_or_default();
                for (index, line) in shipped.lines().enumerate() {
                    let code = line.split("//").next().unwrap_or_default();
                    if code.contains("TimeZone::get(") || code.contains("tz::db()") {
                        found.push(format!("{}:{}", path.display(), index + 1));
                    }
                }
            }
        }
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut found = Vec::new();
        visit(&crates, &mut found);
        assert!(
            found.is_empty(),
            "resolve zone names with zone_database::named: {found:?}"
        );
    }
}
