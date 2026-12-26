//! Automation rules (HS2-RTPZFT, `docs/39-automation-rules.md`).
//!
//! A project's shared, committed `automation_rules` setting is an ordered list of rules. Each
//! rule names a ticket search (`when`, in the saved-view query language; empty matches every
//! ticket) and one action that runs when a *new* ticket matches it:
//!
//! - `instructions`: start an AI session for the new ticket whose prompt is the rule's own
//!   instructions. The session is a full AI session that can do any work the instructions ask
//!   for; Hot Sheet does not limit it to a field list (HS2-V34WMB). The legacy `triage` kind
//!   still loads and means the same.
//! - `session`: start an AI session with a saved command for the new ticket (HS2-DFC0T3).
//!
//! The built-in "Group new tickets" rule is not stored here: it is today's
//! `auto_group_new_tickets` behavior (`docs/35` §35.8), shown first in Settings › Automation.
//! Nor are the other built-in rules (HS2-FK6PBA), which [`crate::automation_built_ins`] defines
//! and the `automation_built_in_rules` setting turns on.
//!
//! This module is pure: parsing, validation and matching. The server's `automation`
//! subscriber owns events and session starts.

use std::collections::HashSet;

use hotsheet_model::Ticket;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The shared project setting holding the ordered rule list.
pub const SETTING: &str = "automation_rules";
/// The id the client and API use for the built-in "Group new tickets" rule. It is reserved: a
/// stored rule may not use it.
pub const BUILT_IN_GROUP_RULE_ID: &str = "group-new-tickets";
/// The most rules a project may store.
pub const MAX_RULES: usize = 20;
/// The longest rule name.
pub const MAX_NAME_CHARS: usize = 80;
/// The longest rule instructions.
pub const MAX_INSTRUCTIONS_CHARS: usize = 4000;

/// One automation rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutomationRule {
    /// Stable id, unique within the project: lowercase letters, digits and `-`.
    pub id: String,
    /// The name shown in Settings › Automation and in ticket notes.
    pub name: String,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    /// A ticket search; empty matches every new ticket.
    #[serde(default)]
    pub when: String,
    pub action: RuleAction,
    /// A specific AI tool; absent uses the project's ordered AI tools with their backups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ai_tool: Option<String>,
}

fn enabled_default() -> bool {
    true
}

/// What a rule does for a matching new ticket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuleAction {
    /// Start an AI session for the ticket that carries out the rule's instructions, with full
    /// tool access (HS2-V34WMB). `triage` is the legacy name of this kind.
    #[serde(alias = "triage")]
    Instructions {
        instructions: String,
        #[serde(default)]
        mode: SessionMode,
    },
    /// Start an AI session with a saved command for the ticket (HS2-DFC0T3).
    Session {
        command_id: String,
        #[serde(default)]
        mode: SessionMode,
    },
}

/// Where a rule's AI session runs; background is the default (Design v1 choice 2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionMode {
    #[default]
    Background,
    Terminal,
}

/// Parse and validate a stored or submitted rule list.
pub fn parse_rules(value: Value) -> Result<Vec<AutomationRule>, String> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let rules: Vec<AutomationRule> =
        serde_json::from_value(value).map_err(|error| format!("expected a rule list: {error}"))?;
    validate_rules(&rules)?;
    Ok(rules)
}

/// Validate a rule list: bounded size, unique well-formed ids, and complete actions.
pub fn validate_rules(rules: &[AutomationRule]) -> Result<(), String> {
    if rules.len() > MAX_RULES {
        return Err(format!("at most {MAX_RULES} automation rules are allowed"));
    }
    let mut ids = HashSet::new();
    for rule in rules {
        validate_rule(rule)?;
        if !ids.insert(rule.id.as_str()) {
            return Err(format!("duplicate automation rule id `{}`", rule.id));
        }
    }
    Ok(())
}

fn validate_rule(rule: &AutomationRule) -> Result<(), String> {
    let id_ok = !rule.id.is_empty()
        && rule.id.len() <= 64
        && rule
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        return Err(format!(
            "rule id `{}` must be 1-64 lowercase letters, digits or `-`",
            rule.id
        ));
    }
    if rule.id == BUILT_IN_GROUP_RULE_ID {
        return Err(format!(
            "rule id `{BUILT_IN_GROUP_RULE_ID}` is reserved for the built-in grouping rule"
        ));
    }
    if crate::automation_built_ins::is_reserved(&rule.id) {
        // HS2-FK6PBA: the built-in rules run under their own ids.
        return Err(format!(
            "rule id `{}` is reserved for a built-in automation rule",
            rule.id
        ));
    }
    let name = rule.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || name.contains('\n') {
        return Err(format!(
            "rule `{}` needs a one-line name of at most {MAX_NAME_CHARS} characters",
            rule.id
        ));
    }
    if rule.when.contains('\n') || rule.when.chars().count() > 500 {
        return Err(format!(
            "rule `{}` needs a one-line search of at most 500 characters",
            rule.id
        ));
    }
    if rule
        .ai_tool
        .as_deref()
        .is_some_and(|tool| tool.trim().is_empty())
    {
        return Err(format!("rule `{}` names an empty AI tool", rule.id));
    }
    match &rule.action {
        RuleAction::Instructions { instructions, .. } => {
            if instructions.trim().is_empty() {
                return Err(format!("rule `{}` needs instructions", rule.id));
            }
            if instructions.chars().count() > MAX_INSTRUCTIONS_CHARS {
                return Err(format!(
                    "rule `{}` instructions exceed {MAX_INSTRUCTIONS_CHARS} characters",
                    rule.id
                ));
            }
        }
        RuleAction::Session { command_id, .. } => {
            if command_id.trim().is_empty() {
                return Err(format!("session rule `{}` needs a command", rule.id));
            }
        }
    }
    Ok(())
}

/// Whether a new ticket matches a rule's search; an empty search matches every ticket.
pub fn rule_matches(
    rule: &AutomationRule,
    ticket: &Ticket,
    now: time::OffsetDateTime,
    group_names: Option<&crate::groups::GroupNames>,
) -> bool {
    let when = rule.when.trim();
    if when.is_empty() {
        return true;
    }
    let mut query = crate::saved_views::ViewQuery::parse(when);
    if let Some(names) = group_names {
        query = query.with_group_names(names.clone());
    }
    query.matches(ticket, now)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn instructions_rule(when: &str) -> AutomationRule {
        AutomationRule {
            id: "triage-bugs".into(),
            name: "Triage bugs".into(),
            enabled: true,
            when: when.into(),
            action: RuleAction::Instructions {
                instructions: "Tag by area and set priority.".into(),
                mode: SessionMode::Background,
            },
            ai_tool: None,
        }
    }

    #[test]
    fn hs2_rtpzft_rule_list_round_trips_with_defaults() {
        let rules = parse_rules(json!([
            {"id": "ux", "name": "UX review intake", "when": "tag:ux-review",
             "action": {"kind": "session", "command_id": "ux-intake"}},
            {"id": "triage", "name": "Triage", "enabled": false,
             "action": {"kind": "instructions", "instructions": "Sort it.", "mode": "terminal"},
             "ai_tool": "codex"}
        ]))
        .unwrap();
        assert_eq!(rules.len(), 2);
        assert!(rules[0].enabled, "enabled defaults on");
        assert_eq!(
            rules[0].action,
            RuleAction::Session {
                command_id: "ux-intake".into(),
                mode: SessionMode::Background
            },
            "session mode defaults to background"
        );
        assert!(!rules[1].enabled);
        assert_eq!(
            rules[1].action,
            RuleAction::Instructions {
                instructions: "Sort it.".into(),
                mode: SessionMode::Terminal
            }
        );
        let stored = serde_json::to_value(&rules).unwrap();
        assert_eq!(parse_rules(stored).unwrap(), rules);
        assert!(parse_rules(Value::Null).unwrap().is_empty());
    }

    /// A rule saved before HS2-V34WMB as `triage` loads as an instructions rule that runs a
    /// full AI session in the background, and is stored back under the new kind.
    #[test]
    fn hs2_v34wmb_legacy_triage_rules_load_as_instructions_sessions() {
        let rules = parse_rules(json!([
            {"id": "intake", "name": "Intake UX review", "when": "tag:ux-review",
             "action": {"kind": "triage", "instructions": "Do the intake work."}}
        ]))
        .unwrap();
        assert_eq!(
            rules[0].action,
            RuleAction::Instructions {
                instructions: "Do the intake work.".into(),
                mode: SessionMode::Background
            }
        );
        let stored = serde_json::to_value(&rules).unwrap();
        assert_eq!(
            stored[0]["action"],
            json!({"kind": "instructions", "instructions": "Do the intake work.", "mode": "background"})
        );
        assert_eq!(parse_rules(stored).unwrap(), rules);
    }

    #[test]
    fn hs2_rtpzft_invalid_rule_lists_are_refused() {
        let base = |action: Value| json!([{ "id": "a", "name": "A", "action": action }]);
        let triage = |instructions: &str, _unused: Value| json!({"kind": "instructions", "instructions": instructions});
        for (value, needle) in [
            (json!({"id": "a"}), "rule list"),
            (base(json!({"kind": "launch"})), "rule list"),
            (base(triage("", json!(["tags"]))), "needs instructions"),
            (
                base(json!({"kind": "triage", "instructions": "x", "allowed": ["tags"]})),
                "rule list",
            ),
            (
                base(json!({"kind": "instructions", "instructions": "x", "mode": "visible"})),
                "rule list",
            ),
            (
                base(
                    json!({"kind": "instructions", "instructions": "x".repeat(MAX_INSTRUCTIONS_CHARS + 1)}),
                ),
                "exceed",
            ),
            (
                base(json!({"kind": "session", "command_id": " "})),
                "needs a command",
            ),
            (
                json!([{"id": "Bad Id", "name": "A", "action": triage("x", json!(["tags"]))}]),
                "lowercase",
            ),
            (
                json!([{"id": BUILT_IN_GROUP_RULE_ID, "name": "A", "action": triage("x", json!(["tags"]))}]),
                "reserved",
            ),
            (
                json!([{"id": "a", "name": " ", "action": triage("x", json!(["tags"]))}]),
                "one-line name",
            ),
            (
                json!([{"id": "a", "name": "A", "action": triage("x", json!(["tags"])), "extra": 1}]),
                "rule list",
            ),
            (
                json!([
                    {"id": "a", "name": "A", "action": triage("x", json!(["tags"]))},
                    {"id": "a", "name": "B", "action": triage("x", json!(["tags"]))}
                ]),
                "duplicate",
            ),
        ] {
            let error = parse_rules(value.clone()).unwrap_err();
            assert!(error.contains(needle), "{value}: {error}");
        }
        let too_many: Vec<Value> = (0..=MAX_RULES)
            .map(|index| {
                json!({"id": format!("r{index}"), "name": "R",
                       "action": {"kind": "session", "command_id": "c"}})
            })
            .collect();
        assert!(
            parse_rules(Value::Array(too_many))
                .unwrap_err()
                .contains("at most")
        );
    }

    #[test]
    fn hs2_rtpzft_search_selects_new_tickets() {
        let now = time::OffsetDateTime::now_utc();
        let ticket = Ticket {
            tags: vec!["ux-review".into()],
            category: "bug".into(),
            ..Ticket::default()
        };
        assert!(rule_matches(&instructions_rule(""), &ticket, now, None));
        assert!(rule_matches(
            &instructions_rule("tag:ux-review"),
            &ticket,
            now,
            None
        ));
        assert!(rule_matches(
            &instructions_rule("type:bug AND NOT has:group"),
            &ticket,
            now,
            None
        ));
        assert!(!rule_matches(
            &instructions_rule("tag:security"),
            &ticket,
            now,
            None
        ));
    }

    /// HS2-R77EVX: an AI that splits a UX review intake copies the `ux-review` tag and captures
    /// onto the new tickets, so `tag:ux-review` alone re-fires the intake rule on each split. The
    /// intake's `review.json` bundle marks the real intake; the recommended rule matches the intake
    /// and none of its splits.
    #[test]
    fn hs2_r77evx_the_intake_rule_skips_tickets_split_from_an_intake() {
        let now = time::OffsetDateTime::now_utc();
        let attachment = |name: &str| -> hotsheet_model::Attachment {
            serde_json::from_value(json!({
                "id": hotsheet_model::Ulid::new().to_string(),
                "filename": name,
                "created_at": "2026-12-08T05:01:24Z",
            }))
            .unwrap()
        };
        let intake = Ticket {
            tags: vec!["ux-review".into()],
            attachments: vec![attachment("capture-1.png"), attachment("review.json")],
            ..Ticket::default()
        };
        let split = Ticket {
            tags: vec!["ux-review".into()],
            attachments: vec![attachment("capture-1.png")],
            ..Ticket::default()
        };
        let tag_only = instructions_rule("tag:ux-review");
        assert!(
            rule_matches(&tag_only, &split, now, None),
            "the tag alone matches a split"
        );
        let intake_rule = instructions_rule("tag:ux-review AND attachment:review.json");
        assert!(rule_matches(&intake_rule, &intake, now, None));
        assert!(!rule_matches(&intake_rule, &split, now, None));
    }

    /// HS2-QZQQAD: a rule searching `priority:default` matches a new ticket at the default
    /// priority and stops matching once its priority is chosen.
    #[test]
    fn hs2_qzqqad_a_priority_rule_matches_only_default_priority_tickets() {
        let now = time::OffsetDateTime::now_utc();
        let rule = instructions_rule("priority:default");
        let mut ticket = Ticket::default();
        assert!(rule_matches(&rule, &ticket, now, None));
        ticket.priority = hotsheet_model::Priority::High;
        assert!(!rule_matches(&rule, &ticket, now, None));
        assert!(rule_matches(
            &instructions_rule("priority:high OR priority:urgent"),
            &ticket,
            now,
            None
        ));
    }

    /// HS2-F3WJ5Z: the creator is the one fact a split cannot copy. The human `ux-review` intake
    /// matches `tag:ux-review AND created-by:ux-review`; an AI split carrying the tag and every
    /// attachment, including `review.json`, does not.
    #[test]
    fn hs2_f3wj5z_the_intake_rule_matches_only_the_intake_creator() {
        let now = time::OffsetDateTime::now_utc();
        let creator =
            |role, id: &str| Some(hotsheet_model::NoteActor::new(role, Some(id.to_owned())));
        let intake = Ticket {
            tags: vec!["ux-review".into()],
            created_by: creator(hotsheet_model::AttachmentActorRole::Human, "ux-review"),
            ..Ticket::default()
        };
        let split = Ticket {
            tags: vec!["ux-review".into()],
            created_by: creator(hotsheet_model::AttachmentActorRole::Ai, "claude-split"),
            ..Ticket::default()
        };
        let unknown = Ticket {
            tags: vec!["ux-review".into()],
            ..Ticket::default()
        };
        let rule = instructions_rule("tag:ux-review AND created-by:ux-review");
        assert!(rule_matches(&rule, &intake, now, None));
        assert!(!rule_matches(&rule, &split, now, None));
        assert!(!rule_matches(&rule, &unknown, now, None));
        assert!(rule_matches(
            &instructions_rule("tag:ux-review AND NOT created-by:ai"),
            &intake,
            now,
            None
        ));
    }

    /// The headless `settings set automation_rules` path validates and stays shared-only.
    #[test]
    fn hs2_rtpzft_setting_is_shared_only_and_validated_on_write() {
        use crate::settings::{Scope, Settings};
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::for_project(dir.path());
        assert!(settings.automation_rules().unwrap().is_empty());
        let rules = json!([{"id": "triage", "name": "Triage",
                            "action": {"kind": "triage", "instructions": "Sort it."}}]);
        assert!(settings.set(SETTING, rules.clone(), Scope::Local).is_err());
        assert!(
            settings
                .set(
                    SETTING,
                    json!([{"id": "a", "name": "A",
                            "action": {"kind": "triage", "instructions": ""}}]),
                    Scope::Shared
                )
                .is_err()
        );
        settings.set(SETTING, rules, Scope::Shared).unwrap();
        let stored = settings.automation_rules().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "Triage");
        // HS2-1G8WY3: the legacy `triage` kind is stored and returned as `instructions` with a
        // background session, as `PUT /automation-rules` stores it, also in the settings file.
        let written = settings.get(SETTING, Scope::Shared).unwrap().unwrap();
        assert_eq!(
            written[0]["action"],
            json!({"kind": "instructions", "instructions": "Sort it.", "mode": "background"})
        );
        let file: Value = serde_json::from_slice(
            &std::fs::read(dir.path().join(".hotsheet2/settings.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(file[SETTING][0]["action"]["kind"], "instructions");
        assert_eq!(written, serde_json::to_value(&stored).unwrap());
        // An unset list stays unset.
        settings.set(SETTING, Value::Null, Scope::Shared).unwrap();
        assert_eq!(
            settings.get(SETTING, Scope::Shared).unwrap(),
            Some(Value::Null)
        );
    }
}
