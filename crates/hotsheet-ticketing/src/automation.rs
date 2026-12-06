//! Automation rules (HS2-RTPZFT, `docs/39-automation-rules.md`).
//!
//! A project's shared, committed `automation_rules` setting is an ordered list of rules. Each
//! rule names a ticket search (`when`, in the saved-view query language; empty matches every
//! ticket) and one action that runs when a *new* ticket matches it:
//!
//! - `triage`: one private AI turn per burst of new tickets, with the rule's instructions. The AI
//!   may change any triage field ([`TriageField`]); the maintainer chose no per-rule
//!   allowed-changes list (HS2-S54KA4 Design v1 feedback). Anything else in a reply is ignored.
//! - `session`: start an AI session with a saved command for the new ticket (HS2-DFC0T3).
//!
//! The built-in "Group new tickets" rule is not stored here: it is today's
//! `auto_group_new_tickets` behavior (`docs/35` §35.8), shown first in Settings › Automation.
//!
//! This module is pure: parsing, validation, matching, and the triage prompt and reply. The
//! server's `automation` subscriber owns events, AI turns, and writes.

use std::collections::HashSet;

use hotsheet_model::{Priority, Status, Ticket};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The shared project setting holding the ordered rule list.
pub const SETTING: &str = "automation_rules";
/// The id the client and API use for the built-in "Group new tickets" rule. It is reserved: a
/// stored rule may not use it.
pub const BUILT_IN_GROUP_RULE_ID: &str = "group-new-tickets";
/// The most rules a project may store, which bounds the AI turns one burst can spend.
pub const MAX_RULES: usize = 20;
/// The most tickets one triage turn describes.
pub const TRIAGE_BATCH_LIMIT: usize = 20;
/// The longest rule name.
pub const MAX_NAME_CHARS: usize = 80;
/// The longest triage instructions.
pub const MAX_INSTRUCTIONS_CHARS: usize = 4000;
/// How much of a ticket's details a triage prompt includes.
const DETAILS_EXCERPT_CHARS: usize = 1200;
/// The most tags a reply may add to one ticket.
const MAX_ADDED_TAGS: usize = 8;
/// The longest tag a reply may add.
const MAX_TAG_CHARS: usize = 60;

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
    /// Ask the AI to evaluate the tickets and apply the triage changes it chooses.
    Triage { instructions: String },
    /// Start an AI session with a saved command for the ticket (HS2-DFC0T3).
    Session {
        command_id: String,
        #[serde(default)]
        mode: SessionMode,
    },
}

/// A ticket field a triage reply may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriageField {
    /// Add tags (never remove them).
    Tags,
    Priority,
    /// Mark the ticket Up Next or clear it.
    UpNext,
    /// Move the ticket between Not Started and Backlog.
    Status,
    Category,
}

impl TriageField {
    pub const ALL: [Self; 5] = [
        Self::Tags,
        Self::Priority,
        Self::UpNext,
        Self::Status,
        Self::Category,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Tags => "tags",
            Self::Priority => "priority",
            Self::UpNext => "up_next",
            Self::Status => "status",
            Self::Category => "category",
        }
    }
}

/// Where a session rule's AI session runs; background is the default (Design v1 choice 2).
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
        RuleAction::Triage { instructions } => {
            if instructions.trim().is_empty() {
                return Err(format!("triage rule `{}` needs instructions", rule.id));
            }
            if instructions.chars().count() > MAX_INSTRUCTIONS_CHARS {
                return Err(format!(
                    "triage rule `{}` instructions exceed {MAX_INSTRUCTIONS_CHARS} characters",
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

/// A new ticket as a triage prompt describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TriageTicket {
    pub slug: String,
    pub title: String,
    pub category: String,
    pub priority: Priority,
    pub status: Status,
    pub up_next: bool,
    pub tags: Vec<String>,
    pub details: String,
}

impl TriageTicket {
    pub fn from_ticket(ticket: &Ticket) -> Self {
        Self {
            slug: ticket.slug.clone(),
            title: ticket.title.clone(),
            category: ticket.category.clone(),
            priority: ticket.priority,
            status: ticket.status,
            up_next: ticket.up_next,
            tags: ticket.tags.clone(),
            details: ticket.details.chars().take(DETAILS_EXCERPT_CHARS).collect(),
        }
    }
}

/// The one-shot prompt for a triage rule. The last line is the JSON context, so tests and the
/// AI read the same facts.
pub fn triage_prompt(
    rule: &AutomationRule,
    instructions: &str,
    tickets: &[TriageTicket],
    categories: &[String],
) -> String {
    let context = serde_json::json!({
        "rule": rule.name,
        "categories": categories,
        "priorities": ["highest", "high", "default", "low", "lowest"],
        "tickets": tickets,
    });
    format!(
        "You triage new tickets for a Hot Sheet automation rule named \"{name}\". Do not use any \
tools, do not run commands, and do not edit files: only answer.\n\n\
Instructions from the project:\n{instructions}\n\n\
Answer with JSON only, in this shape, one entry per ticket you change and none for a ticket \
that needs no change:\n\
{{\"changes\":[{{\"slug\":\"…\",\"add_tags\":[\"…\"],\"priority\":\"high\",\"up_next\":true,\
\"status\":\"backlog\",\"category\":\"bug\",\"reason\":\"one short sentence\"}}]}}\n\
Include only the fields you want to change. Tags are only ever added. status may be \"backlog\" or \
\"not_started\". category must be one of categories. priority must be one of priorities.\n\n\
{context}",
        name = rule.name.replace('"', "'"),
    )
}

/// One ticket's usable triage changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TriageChange {
    pub slug: String,
    pub add_tags: Vec<String>,
    pub priority: Option<Priority>,
    pub up_next: Option<bool>,
    pub status: Option<Status>,
    pub category: Option<String>,
    pub reason: Option<String>,
}

impl TriageChange {
    pub fn is_empty(&self) -> bool {
        self.add_tags.is_empty()
            && self.priority.is_none()
            && self.up_next.is_none()
            && self.status.is_none()
            && self.category.is_none()
    }
}

/// Parse a triage reply. A reply that is not JSON with a `changes` list is an error (so the
/// next configured AI tool can answer); inside it, every unusable field, unknown ticket, or
/// repeated ticket is dropped on its own.
pub fn parse_triage_reply(
    reply: &str,
    tickets: &[TriageTicket],
    categories: &[String],
) -> Result<Vec<TriageChange>, String> {
    let value = extract_json(reply).ok_or_else(|| "the reply is not JSON".to_owned())?;
    let changes = value
        .get("changes")
        .and_then(Value::as_array)
        .ok_or_else(|| "the reply has no changes list".to_owned())?;
    let allows = |field: TriageField| TriageField::ALL.contains(&field);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in changes {
        let Some(slug) = entry.get("slug").and_then(Value::as_str) else {
            continue;
        };
        let Some(ticket) = tickets.iter().find(|ticket| ticket.slug == slug) else {
            continue;
        };
        if !seen.insert(slug.to_owned()) {
            continue;
        }
        let mut change = TriageChange {
            slug: slug.to_owned(),
            ..TriageChange::default()
        };
        if allows(TriageField::Tags)
            && let Some(tags) = entry.get("add_tags").and_then(Value::as_array)
        {
            for tag in tags.iter().filter_map(Value::as_str) {
                let tag = tag.trim();
                let usable = !tag.is_empty()
                    && tag.chars().count() <= MAX_TAG_CHARS
                    && !tag.chars().any(char::is_whitespace);
                let known = ticket.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
                    || change.add_tags.iter().any(|t| t.eq_ignore_ascii_case(tag));
                if usable && !known && change.add_tags.len() < MAX_ADDED_TAGS {
                    change.add_tags.push(tag.to_owned());
                }
            }
        }
        if allows(TriageField::Priority)
            && let Some(priority) = entry
                .get("priority")
                .and_then(|value| serde_json::from_value::<Priority>(value.clone()).ok())
            && priority != ticket.priority
        {
            change.priority = Some(priority);
        }
        if allows(TriageField::UpNext)
            && let Some(up_next) = entry.get("up_next").and_then(Value::as_bool)
            && up_next != ticket.up_next
        {
            change.up_next = Some(up_next);
        }
        if allows(TriageField::Status)
            && let Some(status) = entry
                .get("status")
                .and_then(|value| serde_json::from_value::<Status>(value.clone()).ok())
            && matches!(status, Status::Backlog | Status::NotStarted)
            && matches!(ticket.status, Status::Backlog | Status::NotStarted)
            && status != ticket.status
        {
            change.status = Some(status);
        }
        if allows(TriageField::Category)
            && let Some(category) = entry.get("category").and_then(Value::as_str)
            && categories.iter().any(|known| known == category)
            && category != ticket.category
        {
            change.category = Some(category.to_owned());
        }
        change.reason = entry
            .get("reason")
            .and_then(Value::as_str)
            .map(|reason| reason.trim().chars().take(300).collect::<String>())
            .filter(|reason| !reason.is_empty());
        if !change.is_empty() {
            out.push(change);
        }
    }
    Ok(out)
}

/// The reply's JSON object: the whole reply, a fenced block, or the outermost braces.
fn extract_json(reply: &str) -> Option<Value> {
    let trimmed = reply.trim();
    if let Ok(value) = serde_json::from_str::<Value>(trimmed)
        && value.is_object()
    {
        return Some(value);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    (start < end)
        .then(|| serde_json::from_str::<Value>(&trimmed[start..=end]).ok())
        .flatten()
        .filter(Value::is_object)
}

/// The note recorded on a ticket a triage rule changed.
pub fn triage_note(rule: &AutomationRule, change: &TriageChange) -> String {
    let mut lines = vec![format!(
        "Automation rule **{}** changed this ticket:",
        rule.name.trim()
    )];
    if !change.add_tags.is_empty() {
        lines.push(format!("- Added tags: {}", change.add_tags.join(", ")));
    }
    if let Some(priority) = change.priority {
        lines.push(format!("- Priority: {}", enum_key(&priority)));
    }
    if let Some(up_next) = change.up_next {
        lines.push(if up_next {
            "- Marked Up Next".to_owned()
        } else {
            "- Cleared Up Next".to_owned()
        });
    }
    if let Some(status) = change.status {
        lines.push(match status {
            Status::Backlog => "- Moved to Backlog".to_owned(),
            _ => "- Moved to Not Started".to_owned(),
        });
    }
    if let Some(category) = &change.category {
        lines.push(format!("- Category: {category}"));
    }
    if let Some(reason) = &change.reason {
        lines.push(String::new());
        lines.push(format!("Reason: {reason}"));
    }
    lines.join("\n")
}

fn enum_key<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The categories a triage reply may choose: the project's configured categories, or the
/// default set when the project configures none.
pub fn category_keys(configured: Option<&Value>) -> Vec<String> {
    let from_setting: Vec<String> = configured
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    item.as_str()
                        .map(str::to_owned)
                        .or_else(|| item.get("id").and_then(Value::as_str).map(str::to_owned))
                        .or_else(|| item.get("key").and_then(Value::as_str).map(str::to_owned))
                })
                .collect()
        })
        .unwrap_or_default();
    if from_setting.is_empty() {
        [
            "issue",
            "bug",
            "feature",
            "requirement_change",
            "task",
            "investigation",
        ]
        .iter()
        .map(|key| (*key).to_owned())
        .collect()
    } else {
        from_setting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn triage_rule(when: &str) -> AutomationRule {
        AutomationRule {
            id: "triage-bugs".into(),
            name: "Triage bugs".into(),
            enabled: true,
            when: when.into(),
            action: RuleAction::Triage {
                instructions: "Tag by area and set priority.".into(),
            },
            ai_tool: None,
        }
    }

    fn triage_ticket(slug: &str) -> TriageTicket {
        TriageTicket {
            slug: slug.into(),
            title: "Synthetic ticket".into(),
            category: "issue".into(),
            priority: Priority::Default,
            status: Status::NotStarted,
            up_next: false,
            tags: vec!["existing".into()],
            details: String::new(),
        }
    }

    fn categories() -> Vec<String> {
        category_keys(None)
    }

    #[test]
    fn hs2_rtpzft_rule_list_round_trips_with_defaults() {
        let rules = parse_rules(json!([
            {"id": "ux", "name": "UX review intake", "when": "tag:ux-review",
             "action": {"kind": "session", "command_id": "ux-intake"}},
            {"id": "triage", "name": "Triage", "enabled": false,
             "action": {"kind": "triage", "instructions": "Sort it."},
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
        let stored = serde_json::to_value(&rules).unwrap();
        assert_eq!(parse_rules(stored).unwrap(), rules);
        assert!(parse_rules(Value::Null).unwrap().is_empty());
    }

    #[test]
    fn hs2_rtpzft_invalid_rule_lists_are_refused() {
        let base = |action: Value| json!([{ "id": "a", "name": "A", "action": action }]);
        let triage = |instructions: &str, _unused: Value| json!({"kind": "triage", "instructions": instructions});
        for (value, needle) in [
            (json!({"id": "a"}), "rule list"),
            (base(json!({"kind": "launch"})), "rule list"),
            (base(triage("", json!(["tags"]))), "needs instructions"),
            (
                base(json!({"kind": "triage", "instructions": "x", "allowed": ["tags"]})),
                "rule list",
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
        assert!(rule_matches(&triage_rule(""), &ticket, now, None));
        assert!(rule_matches(
            &triage_rule("tag:ux-review"),
            &ticket,
            now,
            None
        ));
        assert!(rule_matches(
            &triage_rule("type:bug AND NOT has:group"),
            &ticket,
            now,
            None
        ));
        assert!(!rule_matches(
            &triage_rule("tag:security"),
            &ticket,
            now,
            None
        ));
    }

    #[test]
    fn hs2_rtpzft_prompt_carries_rule_instructions_and_context() {
        let rule = triage_rule("");
        let prompt = triage_prompt(
            &rule,
            "Tag by area and set priority.",
            &[triage_ticket("HS-1")],
            &categories(),
        );
        assert!(prompt.contains("Tag by area and set priority."));
        let context: Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
        assert_eq!(context["rule"], "Triage bugs");
        assert_eq!(context["tickets"][0]["slug"], "HS-1");
        assert_eq!(context["tickets"][0]["status"], "not_started");
    }

    #[test]
    fn hs2_rtpzft_reply_keeps_only_usable_changes() {
        let tickets = [triage_ticket("HS-1"), triage_ticket("HS-2")];
        let reply = r#"Here you go:
```json
{"changes":[
  {"slug":"HS-1","add_tags":["ui","existing","has space","ui"],"priority":"high",
   "up_next":true,"status":"completed","category":"bug","reason":" Looks like a UI bug. "},
  {"slug":"HS-1","priority":"lowest"},
  {"slug":"HS-9","priority":"high"},
  {"slug":"HS-2","priority":"default","category":"nonsense","status":"backlog"}
]}
```"#;
        let changes = parse_triage_reply(reply, &tickets, &categories()).unwrap();
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[0].slug, "HS-1");
        assert_eq!(changes[0].add_tags, ["ui"]);
        assert_eq!(changes[0].priority, Some(Priority::High));
        assert_eq!(changes[0].up_next, Some(true));
        assert_eq!(changes[0].status, None, "only Backlog or Not Started");
        assert_eq!(changes[0].category.as_deref(), Some("bug"));
        assert_eq!(changes[0].reason.as_deref(), Some("Looks like a UI bug."));
        // HS-2: same priority and unknown category drop out; Backlog is a usable status.
        assert_eq!(changes[1].status, Some(Status::Backlog));
        assert_eq!(changes[1].priority, None);
        assert_eq!(changes[1].category, None);
    }

    #[test]
    fn hs2_rtpzft_unusable_reply_is_an_error_for_the_next_tool() {
        let tickets = [triage_ticket("HS-1")];
        assert!(parse_triage_reply("", &tickets, &categories()).is_err());
        assert!(parse_triage_reply("no thanks", &tickets, &categories()).is_err());
        assert!(parse_triage_reply(r#"{"other":[]}"#, &tickets, &categories()).is_err());
        assert!(
            parse_triage_reply(r#"{"changes":[]}"#, &tickets, &categories())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn hs2_rtpzft_note_names_the_rule_and_each_change() {
        let rule = triage_rule("");
        let note = triage_note(
            &rule,
            &TriageChange {
                slug: "HS-1".into(),
                add_tags: vec!["ui".into()],
                priority: Some(Priority::High),
                up_next: Some(true),
                status: Some(Status::Backlog),
                category: Some("bug".into()),
                reason: Some("UI bug.".into()),
            },
        );
        assert!(note.starts_with("Automation rule **Triage bugs** changed this ticket:"));
        for needle in [
            "Added tags: ui",
            "Priority: high",
            "Marked Up Next",
            "Moved to Backlog",
            "Category: bug",
            "Reason: UI bug.",
        ] {
            assert!(note.contains(needle), "{needle} in {note}");
        }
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
    }

    #[test]
    fn hs2_rtpzft_categories_follow_the_project_setting() {
        assert!(category_keys(None).contains(&"bug".to_owned()));
        assert_eq!(
            category_keys(Some(&json!(["bug", {"id": "chore"}]))),
            ["bug", "chore"]
        );
        assert_eq!(category_keys(Some(&json!([]))), category_keys(None));
    }
}
