//! The **people roster** (`docs/10` §10.2, HS2-20) — a **committed** `people.json` at the
//! store root that maps a person's git identity (email) to a friendly name (and optionally a
//! GitHub login). Because it's committed (Tier A shared, `docs/02` §2.11) it syncs to the
//! whole team, so `dana@example.com` renders as "Dana" everywhere without a separate accounts
//! system. Assignment itself uses the raw git email; this is only the display/seed layer.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// One roster entry, keyed by git `email`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Person {
    pub email: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github: Option<String>,
}

/// The committed `people.json` roster.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Roster {
    #[serde(default)]
    pub people: Vec<Person>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct GitHubProfile {
    pub login: String,
    pub name: Option<String>,
    pub email: Option<String>,
}

/// Seed email-keyed roster entries from GitHub profiles. Profiles with no public email
/// are reported/skipped because a login must never be fabricated into a git identity.
pub fn seed_github_profiles(
    roster: &mut Roster,
    profiles: Vec<GitHubProfile>,
) -> (usize, Vec<String>) {
    let mut changed = 0;
    let mut skipped = Vec::new();
    for p in profiles {
        match p.email.filter(|v| !v.trim().is_empty()) {
            Some(email) => {
                changed += usize::from(roster.upsert(Person {
                    email,
                    name: p.name,
                    github: Some(p.login),
                }));
            }
            None => skipped.push(p.login),
        }
    }
    (changed, skipped)
}

impl Roster {
    /// Load the store's `people.json`, or an empty roster if absent (a fresh store has none).
    pub fn load(store_root: &Path) -> io::Result<Roster> {
        match std::fs::read_to_string(Self::path(store_root)) {
            Ok(s) => serde_json::from_str(&s).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Roster::default()),
            Err(e) => Err(e),
        }
    }

    /// Write `people.json` (committed with the next store commit / sync).
    pub fn save(&self, store_root: &Path) -> io::Result<()> {
        let json = serde_json::to_string_pretty(self).map_err(io::Error::other)?;
        std::fs::write(Self::path(store_root), json + "\n")
    }

    /// Add or update a person (matched by email); returns whether an existing entry changed.
    pub fn upsert(&mut self, person: Person) -> bool {
        if let Some(existing) = self.people.iter_mut().find(|p| p.email == person.email) {
            let changed = *existing != person;
            *existing = person;
            changed
        } else {
            self.people.push(person);
            true
        }
    }

    /// The friendly display name for an email — the roster `name` if present, else the email.
    pub fn display_name<'a>(&'a self, email: &'a str) -> &'a str {
        self.people
            .iter()
            .find(|p| p.email == email)
            .and_then(|p| p.name.as_deref())
            .unwrap_or(email)
    }

    fn path(store_root: &Path) -> PathBuf {
        store_root.join(FILE_NAME)
    }

    /// The text [`Roster::save`] writes.
    fn to_text(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into()) + "\n"
    }
}

/// The roster's file name at the store root.
pub const FILE_NAME: &str = "people.json";

/// HS2-WWH6Q3: the semantic three-way merge of `people.json` that Git's
/// `merge=hotsheet-roster` driver runs, so teammates editing the roster on two clones never
/// block a sync. Entries are keyed by email:
///
/// - an entry added on either side is kept (ours' order, then theirs' new entries);
/// - an entry deleted on one side and untouched on the other stays deleted; an entry one
///   side deleted and the other edited is kept as edited;
/// - a field (`name`, `github`) changed on one side takes that change; changed differently
///   on both sides, the value is chosen the same way whichever side is ours: a value over
///   none, else the greater text, so every clone reaches the same file.
///
/// An empty base (both sides added the file) is an empty roster. `None` when any side is
/// not a readable roster; the caller then falls back to Git's text merge.
#[must_use]
pub fn merge_rosters(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let parse = |text: &str| -> Option<Roster> {
        if text.trim().is_empty() {
            return Some(Roster::default());
        }
        serde_json::from_str(text).ok()
    };
    let (base, ours, theirs) = (parse(base)?, parse(ours)?, parse(theirs)?);
    let find = |roster: &Roster, email: &str| -> Option<Person> {
        roster.people.iter().find(|p| p.email == email).cloned()
    };
    let mut emails: Vec<String> = Vec::new();
    for person in ours.people.iter().chain(&theirs.people) {
        if !emails.contains(&person.email) {
            emails.push(person.email.clone());
        }
    }
    let mut merged = Roster::default();
    for email in emails {
        let (b, o, t) = (
            find(&base, &email),
            find(&ours, &email),
            find(&theirs, &email),
        );
        let kept = match (o, t) {
            (Some(o), Some(t)) => Some(merge_person(b.as_ref(), o, t)),
            // Deleted on one side: gone unless the other side edited it since the base.
            (Some(one), None) | (None, Some(one)) => match &b {
                Some(base) if *base == one => None,
                _ => Some(one),
            },
            (None, None) => None,
        };
        merged.people.extend(kept);
    }
    Some(merged.to_text())
}

fn merge_person(base: Option<&Person>, ours: Person, theirs: Person) -> Person {
    let field = |b: Option<&Option<String>>, o: &Option<String>, t: &Option<String>| {
        if o == t || b == Some(t) {
            o.clone()
        } else if b == Some(o) {
            t.clone()
        } else {
            // Changed differently on both sides: the same answer on every clone.
            o.clone().max(t.clone())
        }
    };
    Person {
        name: field(base.map(|p| &p.name), &ours.name, &theirs.name),
        github: field(base.map(|p| &p.github), &ours.github, &theirs.github),
        email: ours.email,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_missing_is_empty_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Roster::load(dir.path()).unwrap().people.is_empty());

        let mut r = Roster::default();
        assert!(r.upsert(Person {
            email: "dana@x.co".into(),
            name: Some("Dana".into()),
            github: None
        }));
        r.save(dir.path()).unwrap();

        let back = Roster::load(dir.path()).unwrap();
        assert_eq!(back.people.len(), 1);
        assert_eq!(back.display_name("dana@x.co"), "Dana");
        assert_eq!(
            back.display_name("nobody@x.co"),
            "nobody@x.co",
            "unknown → the email"
        );
    }

    type Row = (String, Option<String>, Option<String>);

    fn roster(people: &[(&str, Option<&str>, Option<&str>)]) -> String {
        Roster {
            people: people
                .iter()
                .map(|(email, name, login)| Person {
                    email: (*email).into(),
                    name: name.map(Into::into),
                    github: login.map(Into::into),
                })
                .collect(),
        }
        .to_text()
    }

    fn merged(base: &str, ours: &str, theirs: &str) -> Vec<Row> {
        let text = merge_rosters(base, ours, theirs).expect("rosters merge");
        let roster: Roster = serde_json::from_str(&text).unwrap();
        roster
            .people
            .into_iter()
            .map(|p| (p.email, p.name, p.github))
            .collect()
    }

    fn row(email: &str, name: Option<&str>, login: Option<&str>) -> Row {
        (email.into(), name.map(Into::into), login.map(Into::into))
    }

    /// HS2-WWH6Q3: both sides' adds are kept, ours' order first; a one-sided delete of an
    /// untouched entry stays deleted; a delete against an edit keeps the edit.
    #[test]
    fn hs2_wwh6q3_adds_union_and_deletes_are_base_relative() {
        let base = roster(&[
            ("seed@x.co", Some("Seed"), None),
            ("old@x.co", None, None),
            ("kept@x.co", None, None),
        ]);
        // Ours deleted `old` (theirs left it alone) and edited `kept`, which theirs deleted.
        let ours = roster(&[
            ("seed@x.co", Some("Seed"), None),
            ("kept@x.co", Some("Kept"), None),
            ("dana@x.co", Some("Dana"), None),
        ]);
        let theirs = roster(&[
            ("seed@x.co", Some("Seed"), None),
            ("old@x.co", None, None),
            ("sam@x.co", Some("Sam"), None),
        ]);
        assert_eq!(
            merged(&base, &ours, &theirs),
            [
                row("seed@x.co", Some("Seed"), None),
                row("kept@x.co", Some("Kept"), None),
                row("dana@x.co", Some("Dana"), None),
                row("sam@x.co", Some("Sam"), None),
            ]
        );
        // Deleted on both sides stays deleted; an empty base is an empty roster.
        let gone = roster(&[("seed@x.co", Some("Seed"), None)]);
        assert_eq!(
            merged(&base, &gone, &gone),
            [row("seed@x.co", Some("Seed"), None)]
        );
        assert_eq!(
            merged(
                "",
                &roster(&[("a@x.co", None, None)]),
                &roster(&[("b@x.co", None, None)])
            ),
            [row("a@x.co", None, None), row("b@x.co", None, None)]
        );
    }

    /// HS2-WWH6Q3: one side's field change wins over the base; a field changed differently
    /// on both sides gets the same value whichever side is ours.
    #[test]
    fn hs2_wwh6q3_field_conflicts_resolve_the_same_on_every_clone() {
        let base = roster(&[("dana@x.co", Some("Dana"), None)]);
        let renamed = roster(&[("dana@x.co", Some("Dana R."), None)]);
        let linked = roster(&[("dana@x.co", Some("Dana"), Some("dana-login"))]);
        let both = [row("dana@x.co", Some("Dana R."), Some("dana-login"))];
        assert_eq!(merged(&base, &renamed, &linked), both);
        assert_eq!(merged(&base, &linked, &renamed), both);
        let a = roster(&[("dana@x.co", Some("Dana A"), None)]);
        let b = roster(&[("dana@x.co", Some("Dana B"), None)]);
        assert_eq!(merged(&base, &a, &b), merged(&base, &b, &a));
        assert_eq!(
            merged(&base, &a, &b),
            [row("dana@x.co", Some("Dana B"), None)]
        );
        // A value wins over a cleared one when both changed.
        let cleared = roster(&[("dana@x.co", None, None)]);
        assert_eq!(merged(&base, &cleared, &a), merged(&base, &a, &cleared));
        assert_eq!(
            merged(&base, &cleared, &a),
            [row("dana@x.co", Some("Dana A"), None)]
        );
        // Unreadable input is left to Git's text merge.
        assert!(merge_rosters(&base, "{not json", &a).is_none());
    }

    #[test]
    fn upsert_updates_in_place() {
        let mut r = Roster::default();
        r.upsert(Person {
            email: "a@x.co".into(),
            name: None,
            github: None,
        });
        let changed = r.upsert(Person {
            email: "a@x.co".into(),
            name: Some("Alex".into()),
            github: None,
        });
        assert!(changed);
        assert_eq!(r.people.len(), 1, "same email updates, not duplicates");
        assert_eq!(r.display_name("a@x.co"), "Alex");
    }

    #[test]
    fn github_seed_never_invents_an_email() {
        let mut r = Roster::default();
        let (changed, skipped) = seed_github_profiles(
            &mut r,
            vec![
                GitHubProfile {
                    login: "dana".into(),
                    name: Some("Dana".into()),
                    email: Some("dana@x.co".into()),
                },
                GitHubProfile {
                    login: "private".into(),
                    name: None,
                    email: None,
                },
            ],
        );
        assert_eq!(changed, 1);
        assert_eq!(skipped, ["private"]);
        assert_eq!(r.people[0].github.as_deref(), Some("dana"));
    }
}
