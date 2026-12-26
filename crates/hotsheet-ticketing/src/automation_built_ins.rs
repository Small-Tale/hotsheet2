//! Built-in automation rules (HS2-FK6PBA, `docs/39-automation-rules.md` §39.5).
//!
//! Hot Sheet ships a fixed set of ready-made rules, one per task, each **off by default**. Hot
//! Sheet maintains their search and instructions, so later versions can improve them without
//! anyone editing a rule; Settings › Automation's **Customize…** copies one into an editable
//! project rule instead.
//!
//! A project turns built-ins on with the shared, committed setting `automation_built_in_rules`:
//! the list of enabled built-in ids. Absent means every built-in is off. Enabled built-ins run as
//! ordinary `instructions` rules in a background session, ahead of the project's own rules and in
//! the order of [`BUILT_IN_RULES`], through the same chain as every other rule (HS2-EW11CA).
//!
//! This module is pure: definitions, parsing, validation and materialization.

use std::collections::HashSet;

use serde_json::Value;

use crate::automation::{AutomationRule, RuleAction, SessionMode};

/// The shared project setting listing the enabled built-in rules' ids.
pub const SETTING: &str = "automation_built_in_rules";

/// One built-in rule, as Hot Sheet maintains it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltInRule {
    /// Stable id, reserved: a project rule may not use it.
    pub id: &'static str,
    /// The name shown in Settings › Automation and in the notes the rule writes.
    pub name: &'static str,
    /// The "Then …" half of the row's hint in Settings › Automation.
    pub then: &'static str,
    /// An extra line for the row, when the rule needs one (its cost).
    pub caution: Option<&'static str>,
    /// The ticket search; empty matches every new ticket.
    pub when: &'static str,
    /// The session's prompt.
    pub instructions: &'static str,
}

/// UX review intake.
pub const UX_REVIEW_INTAKE: &str = "built-in-ux-review-intake";
/// Choose a milestone.
pub const CHOOSE_MILESTONE: &str = "built-in-choose-milestone";
/// Choose a priority (HS2-7B9CN6).
pub const CHOOSE_PRIORITY: &str = "built-in-choose-priority";
/// Check the category.
pub const CHECK_CATEGORY: &str = "built-in-check-category";
/// Find duplicates and related tickets.
pub const FIND_RELATED: &str = "built-in-find-related";
/// Investigate right away.
pub const INVESTIGATE: &str = "built-in-investigate";

/// Every built-in rule, in the order they run.
pub const BUILT_IN_RULES: &[BuiltInRule] = &[
    BuiltInRule {
        id: UX_REVIEW_INTAKE,
        name: "UX review intake",
        then: "turn each finding into its own ticket",
        caution: None,
        // HS2-F3WJ5Z: the creator is the one fact a split cannot copy, so the intake's own splits
        // never start the rule again (docs/39 §39.1).
        when: "tag:ux-review AND created-by:ux-review",
        instructions: "This ticket is a UX review intake. Read its review file and every screen \
capture attached to it. Create one new ticket for each finding, using the reviewer's own nouns for \
components, placement, states and viewports, and attach the capture that shows the finding. Don't \
implement anything or change any code. When every finding has a ticket, claim this intake ticket \
and complete it with a note that lists the slugs of the tickets you created.",
    },
    BuiltInRule {
        id: CHOOSE_MILESTONE,
        name: "Choose a milestone",
        then: "choose an open milestone whose goals fit",
        caution: None,
        when: "NOT has:milestone",
        instructions: "This ticket has no milestone. Read the project's open milestones and their \
goals, and set the one whose goals fit what this ticket asks for. If none fits, use the project's \
catchall milestone (such as Future Work), if it has one. If you're unsure, leave the milestone \
unset and add a note headed FEEDBACK NEEDED that names the two likeliest milestones and why. When \
you set a milestone, add a short note saying why. Change nothing else, and don't start the ticket.",
    },
    // HS2-7B9CN6: the maintainer's sixth rule; `priority:` is HS2-QZQQAD's search term.
    BuiltInRule {
        id: CHOOSE_PRIORITY,
        name: "Choose a priority",
        then: "pick a priority from what it asks and affects",
        caution: None,
        when: "priority:default",
        instructions: "This ticket has the default priority. Read what it asks for and what it \
affects, and pick the priority that fits: highest, high, default, low or lowest. Change the \
priority only when you're confident, and then add a short note explaining the choice. If you're \
not confident, leave it at default and write nothing. Change nothing else, and don't start the \
ticket.",
    },
    BuiltInRule {
        id: CHECK_CATEGORY,
        name: "Check the category",
        then: "correct a clearly wrong category",
        caution: None,
        when: "",
        instructions: "Compare this ticket's title and details with the project's ticket \
categories. If its category is clearly wrong (for example, a bug report filed as a feature), \
change it and add a note explaining why. Otherwise leave it as it is and write nothing. Change \
nothing else, and don't start the ticket.",
    },
    BuiltInRule {
        id: FIND_RELATED,
        name: "Find duplicates and related tickets",
        then: "list likely duplicates and related tickets in a note",
        caution: None,
        when: "",
        instructions: "Search the project's open tickets for likely duplicates of this ticket and \
for closely related work. If you find any, add one note that lists them by slug, likely \
duplicates first, each with a one-line reason. If you find none, write nothing. Never close, \
merge or change this ticket or any other ticket, and don't start this one.",
    },
    BuiltInRule {
        id: INVESTIGATE,
        name: "Investigate right away",
        then: "do the investigation and file follow-up tickets",
        caution: Some("This does the actual work, so it costs more than the other rules."),
        when: "category:investigation",
        instructions: "This is an investigation ticket. Claim it, then do the investigation it \
asks for: read the relevant code, documents and tickets, and run what you need to answer its \
question. Write up your findings in a note. File a follow-up ticket for each piece of work you \
recommend and name their slugs in the note, but don't implement them. Complete the ticket when \
the investigation is done, or leave a FEEDBACK NEEDED note and release it if it needs a decision.",
    },
];

/// The built-in rule with `id`, if any.
pub fn built_in(id: &str) -> Option<&'static BuiltInRule> {
    BUILT_IN_RULES.iter().find(|rule| rule.id == id)
}

/// Whether `id` is reserved for a built-in rule.
pub fn is_reserved(id: &str) -> bool {
    built_in(id).is_some()
}

/// Parse and validate a stored or submitted list of enabled built-in ids.
pub fn parse_enabled(value: Value) -> Result<Vec<String>, String> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let ids: Vec<String> = serde_json::from_value(value)
        .map_err(|error| format!("expected a list of built-in rule ids: {error}"))?;
    validate_enabled(&ids)?;
    Ok(ids)
}

/// Every id must name a built-in rule, at most once.
pub fn validate_enabled(ids: &[String]) -> Result<(), String> {
    let mut seen = HashSet::new();
    for id in ids {
        if !is_reserved(id) {
            return Err(format!("`{id}` is not a built-in automation rule"));
        }
        if !seen.insert(id.as_str()) {
            return Err(format!("built-in automation rule `{id}` is listed twice"));
        }
    }
    Ok(())
}

/// The enabled ids in run order, whatever order they were listed in.
pub fn normalized(ids: &[String]) -> Vec<String> {
    BUILT_IN_RULES
        .iter()
        .filter(|rule| ids.iter().any(|id| id == rule.id))
        .map(|rule| rule.id.to_owned())
        .collect()
}

impl BuiltInRule {
    /// The rule this built-in runs as: an `instructions` rule in a background session.
    pub fn as_rule(&self, enabled: bool) -> AutomationRule {
        AutomationRule {
            id: self.id.to_owned(),
            name: self.name.to_owned(),
            enabled,
            when: self.when.to_owned(),
            action: RuleAction::Instructions {
                instructions: self.instructions.to_owned(),
                mode: SessionMode::Background,
            },
            ai_tool: None,
        }
    }
}

/// The enabled built-ins as rules, in run order.
pub fn enabled_rules(ids: &[String]) -> Vec<AutomationRule> {
    BUILT_IN_RULES
        .iter()
        .filter(|rule| ids.iter().any(|id| id == rule.id))
        .map(|rule| rule.as_rule(true))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hs2_fk6pba_every_built_in_is_a_valid_rule_with_a_reserved_id() {
        let rules: Vec<AutomationRule> = BUILT_IN_RULES
            .iter()
            .map(|rule| rule.as_rule(true))
            .collect();
        assert_eq!(rules.len(), 6);
        crate::automation::validate_rules(&[]).unwrap();
        for rule in &rules {
            assert!(rule.id.starts_with("built-in-"), "{}", rule.id);
            // The definition itself meets every limit a project rule must.
            let mut copy = rule.clone();
            copy.id = "copy".into();
            crate::automation::validate_rules(std::slice::from_ref(&copy)).unwrap();
            // But a project rule may not take its id.
            let error = crate::automation::validate_rules(std::slice::from_ref(rule)).unwrap_err();
            assert!(error.contains("reserved"), "{error}");
        }
        let ids: HashSet<&str> = BUILT_IN_RULES.iter().map(|rule| rule.id).collect();
        assert_eq!(ids.len(), BUILT_IN_RULES.len(), "ids are unique");
        assert!(!ids.contains(crate::automation::BUILT_IN_GROUP_RULE_ID));
    }

    #[test]
    fn hs2_fk6pba_built_ins_are_off_by_default_and_run_in_their_fixed_order() {
        assert!(parse_enabled(Value::Null).unwrap().is_empty());
        assert!(
            enabled_rules(&[]).is_empty(),
            "no built-in runs unless enabled"
        );
        let listed =
            parse_enabled(json!([INVESTIGATE, UX_REVIEW_INTAKE, CHOOSE_MILESTONE])).unwrap();
        let order: Vec<String> = enabled_rules(&listed)
            .into_iter()
            .map(|rule| rule.id)
            .collect();
        assert_eq!(order, [UX_REVIEW_INTAKE, CHOOSE_MILESTONE, INVESTIGATE]);
        assert_eq!(normalized(&listed), order);
    }

    #[test]
    fn hs2_fk6pba_invalid_enabled_lists_are_refused() {
        for (value, needle) in [
            (json!({"built-in-check-category": true}), "list of built-in"),
            (json!(["triage"]), "not a built-in"),
            (
                json!([crate::automation::BUILT_IN_GROUP_RULE_ID]),
                "not a built-in",
            ),
            (json!([CHECK_CATEGORY, CHECK_CATEGORY]), "twice"),
            (json!([1]), "list of built-in"),
        ] {
            let error = parse_enabled(value.clone()).unwrap_err();
            assert!(error.contains(needle), "{value}: {error}");
        }
    }

    /// The maintainer's searches (HS2-FK6PBA scope, 2026-12-08), with the intake narrowed by
    /// HS2-F3WJ5Z, select the tickets each built-in is for.
    #[test]
    fn hs2_fk6pba_built_in_searches_select_their_tickets() {
        use hotsheet_model::{AttachmentActorRole, NoteActor, Ticket};
        let now = time::OffsetDateTime::now_utc();
        let matches = |id: &str, ticket: &Ticket| {
            crate::automation::rule_matches(&built_in(id).unwrap().as_rule(true), ticket, now, None)
        };
        let plain = Ticket {
            category: "feature".into(),
            ..Ticket::default()
        };
        let intake = Ticket {
            tags: vec!["ux-review".into()],
            created_by: Some(NoteActor::new(
                AttachmentActorRole::Human,
                Some("ux-review".into()),
            )),
            ..Ticket::default()
        };
        let split = Ticket {
            tags: vec!["ux-review".into()],
            created_by: Some(NoteActor::new(
                AttachmentActorRole::Ai,
                Some("claude".into()),
            )),
            ..Ticket::default()
        };
        let investigation = Ticket {
            category: "investigation".into(),
            milestone: Some("2M07YJP6DK".into()),
            ..Ticket::default()
        };
        assert!(matches(UX_REVIEW_INTAKE, &intake));
        assert!(
            !matches(UX_REVIEW_INTAKE, &split),
            "an intake's split never re-fires it"
        );
        assert!(!matches(UX_REVIEW_INTAKE, &plain));
        assert!(matches(CHOOSE_MILESTONE, &plain));
        // HS2-7B9CN6: only a ticket nobody has prioritized yet.
        assert!(matches(CHOOSE_PRIORITY, &plain));
        let prioritized = Ticket {
            priority: hotsheet_model::Priority::High,
            ..plain.clone()
        };
        assert!(
            !matches(CHOOSE_PRIORITY, &prioritized),
            "a ticket with a chosen priority is skipped"
        );
        assert!(
            !matches(CHOOSE_MILESTONE, &investigation),
            "a ticket with a milestone is skipped"
        );
        for id in [CHECK_CATEGORY, FIND_RELATED] {
            assert!(matches(id, &plain) && matches(id, &intake) && matches(id, &investigation));
        }
        assert!(matches(INVESTIGATE, &investigation));
        assert!(!matches(INVESTIGATE, &plain));
    }

    /// The setting is shared-only and validated by every writer, `settings set` included, and it
    /// is stored in run order.
    #[test]
    fn hs2_fk6pba_setting_is_shared_only_and_validated_on_write() {
        use crate::settings::{Scope, Settings};
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::for_project(dir.path());
        assert!(settings.automation_built_in_rules().unwrap().is_empty());
        assert!(settings.effective_automation_rules().unwrap().is_empty());
        let ids = json!([FIND_RELATED, CHOOSE_MILESTONE]);
        assert!(settings.set(SETTING, ids.clone(), Scope::Local).is_err());
        assert!(settings.set(SETTING, ids.clone(), Scope::Global).is_err());
        assert!(
            settings
                .set(SETTING, json!(["nope"]), Scope::Shared)
                .is_err()
        );
        settings.set(SETTING, ids, Scope::Shared).unwrap();
        assert_eq!(
            settings.get(SETTING, Scope::Shared).unwrap(),
            Some(json!([CHOOSE_MILESTONE, FIND_RELATED])),
            "stored in run order"
        );
        // Enabled built-ins run ahead of the project's own rules.
        settings
            .set(
                crate::automation::SETTING,
                json!([{"id": "own", "name": "Own", "action": {"kind": "instructions", "instructions": "x"}}]),
                Scope::Shared,
            )
            .unwrap();
        let order: Vec<String> = settings
            .effective_automation_rules()
            .unwrap()
            .into_iter()
            .map(|rule| rule.id)
            .collect();
        assert_eq!(order, [CHOOSE_MILESTONE, FIND_RELATED, "own"]);
        // Writing the same list again changes nothing; clearing it turns every built-in off.
        settings
            .set(
                SETTING,
                json!([CHOOSE_MILESTONE, FIND_RELATED]),
                Scope::Shared,
            )
            .unwrap();
        assert_eq!(settings.automation_built_in_rules().unwrap().len(), 2);
        settings.set(SETTING, json!([]), Scope::Shared).unwrap();
        assert!(settings.automation_built_in_rules().unwrap().is_empty());
    }

    /// docs/39 §39.5 is the headless reference for Customize: it carries each built-in's name,
    /// search and full instructions exactly as Hot Sheet runs them.
    #[test]
    fn hs2_fk6pba_docs_list_every_built_in_verbatim() {
        let doc = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../docs/39-automation-rules.md"),
        )
        .unwrap();
        let flat = doc.split_whitespace().collect::<Vec<_>>().join(" ");
        for rule in BUILT_IN_RULES {
            assert!(
                doc.contains(&format!("`{}`", rule.id)),
                "docs/39 names {}",
                rule.id
            );
            assert!(doc.contains(rule.name), "docs/39 names {}", rule.name);
            if !rule.when.is_empty() {
                assert!(
                    doc.contains(&format!("`{}`", rule.when)),
                    "docs/39 shows {}",
                    rule.when
                );
            }
            let instructions = rule
                .instructions
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                flat.contains(&instructions),
                "docs/39 quotes {}'s instructions",
                rule.name
            );
        }
    }
}
