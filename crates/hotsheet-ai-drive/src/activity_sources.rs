//! The native activity vocabularies this crate's drives emit (HS2-XV1VCR), registered by
//! [`crate::install`] as the host's `hotsheet_aitools::tool_progress` sources (HS2-HSPDJM):
//! Claude's stream/hook records and Codex's started and completed items. The host reads
//! them back into a tool start or finish without naming a tool.

use hotsheet_aitools::tool_progress::{ActivitySource, ToolTransition};
use serde_json::Value;

/// Native activity source of a Claude stream/hook record.
pub const CLAUDE_HOOKS_SOURCE: &str = "claude-hooks";
/// Native activity source of a completed Codex transcript item.
pub const CODEX_TRANSCRIPT_SOURCE: &str = "codex-transcript";
/// Native activity source of a Codex item that has started but not completed (HS2-90FMR2).
pub const CODEX_ITEM_STARTED_SOURCE: &str = "codex-item-started";

/// Register every vocabulary with the host. Idempotent.
pub(crate) fn register() {
    hotsheet_aitools::tool_progress::register(&ClaudeHooks);
    hotsheet_aitools::tool_progress::register(&CodexItemStarted);
    hotsheet_aitools::tool_progress::register(&CodexTranscript);
}

/// Claude hook records: `PreToolUse` starts a call and `PostToolUse(Failure)` finishes it.
/// Sub-agent records (`parent_tool_use_id`) are not edges.
struct ClaudeHooks;

impl ActivitySource for ClaudeHooks {
    fn name(&self) -> &'static str {
        CLAUDE_HOOKS_SOURCE
    }

    fn transition(&self, payload: &Value) -> Option<ToolTransition> {
        if payload
            .get("parent_tool_use_id")
            .is_some_and(|parent| !parent.is_null())
        {
            return None;
        }
        let id = text(payload, "tool_use_id");
        let name = text(payload, "tool_name");
        match payload.get("hook_event_name").and_then(Value::as_str)? {
            "PreToolUse" => Some(ToolTransition::Started { id, name: name? }),
            "PostToolUse" | "PostToolUseFailure" => Some(ToolTransition::Finished { id, name }),
            _ => None,
        }
    }
}

/// A Codex tool-like item that has started.
struct CodexItemStarted;

impl ActivitySource for CodexItemStarted {
    fn name(&self) -> &'static str {
        CODEX_ITEM_STARTED_SOURCE
    }

    fn transition(&self, payload: &Value) -> Option<ToolTransition> {
        Some(ToolTransition::Started {
            name: codex_tool_name(payload)?,
            id: text(payload, "id"),
        })
    }
}

/// A completed Codex tool-like item.
struct CodexTranscript;

impl ActivitySource for CodexTranscript {
    fn name(&self) -> &'static str {
        CODEX_TRANSCRIPT_SOURCE
    }

    fn transition(&self, payload: &Value) -> Option<ToolTransition> {
        Some(ToolTransition::Finished {
            name: Some(codex_tool_name(payload)?),
            id: text(payload, "id"),
        })
    }
}

/// The display name of a Codex tool-like transcript item, or `None` for message items.
pub fn codex_tool_name(item: &Value) -> Option<String> {
    let kind = item.get("type").and_then(Value::as_str)?;
    Some(match kind {
        "commandExecution" => "Shell".to_owned(),
        "mcpToolCall" => text(item, "tool").unwrap_or_else(|| "MCP tool".to_owned()),
        "dynamicToolCall" => text(item, "tool").unwrap_or_else(|| "Tool".to_owned()),
        "webSearch" => "Web search".to_owned(),
        "fileChange" => "File edit".to_owned(),
        "collabAgentToolCall" => "Agent".to_owned(),
        "imageGeneration" => "Image generation".to_owned(),
        _ => return None,
    })
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use hotsheet_aitools::TurnEvent;
    use hotsheet_aitools::tool_progress::tool_transition;
    use serde_json::json;

    use super::*;

    fn native(source: &str, payload: Value) -> TurnEvent {
        crate::install();
        TurnEvent::NativeActivity {
            source: source.into(),
            payload,
        }
    }

    #[test]
    fn claude_pre_and_post_tool_use_are_a_start_and_a_finish() {
        assert_eq!(
            tool_transition(&native(
                CLAUDE_HOOKS_SOURCE,
                json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t1"}),
            )),
            Some(ToolTransition::Started {
                id: Some("t1".into()),
                name: "Bash".into()
            })
        );
        for hook in ["PostToolUse", "PostToolUseFailure"] {
            assert_eq!(
                tool_transition(&native(
                    CLAUDE_HOOKS_SOURCE,
                    json!({"hook_event_name": hook, "tool_use_id": "t1"}),
                )),
                Some(ToolTransition::Finished {
                    id: Some("t1".into()),
                    name: None
                })
            );
        }
    }

    #[test]
    fn claude_sub_agent_records_and_nameless_starts_are_not_transitions() {
        assert_eq!(
            tool_transition(&native(
                CLAUDE_HOOKS_SOURCE,
                json!({"hook_event_name": "PreToolUse", "tool_name": "Read", "parent_tool_use_id": "task"}),
            )),
            None
        );
        assert_eq!(
            tool_transition(&native(
                CLAUDE_HOOKS_SOURCE,
                json!({"hook_event_name": "PreToolUse", "tool_name": " "}),
            )),
            None
        );
        assert_eq!(
            tool_transition(&native(
                CLAUDE_HOOKS_SOURCE,
                json!({"hook_event_name": "Stop"})
            )),
            None
        );
        assert_eq!(tool_transition(&native("other", json!({}))), None);
    }

    #[test]
    fn codex_items_start_and_finish_by_item_id() {
        let item = json!({"type": "commandExecution", "id": "item-1", "command": "ls"});
        assert_eq!(
            tool_transition(&native(CODEX_ITEM_STARTED_SOURCE, item.clone())),
            Some(ToolTransition::Started {
                id: Some("item-1".into()),
                name: "Shell".into()
            })
        );
        assert_eq!(
            tool_transition(&native(CODEX_TRANSCRIPT_SOURCE, item)),
            Some(ToolTransition::Finished {
                id: Some("item-1".into()),
                name: Some("Shell".into())
            })
        );
        for (item, name) in [
            (
                json!({"type": "mcpToolCall", "tool": "hotsheet_get"}),
                "hotsheet_get",
            ),
            (json!({"type": "mcpToolCall"}), "MCP tool"),
            (json!({"type": "dynamicToolCall"}), "Tool"),
            (json!({"type": "dynamicToolCall", "tool": "x"}), "x"),
            (json!({"type": "webSearch"}), "Web search"),
            (json!({"type": "fileChange"}), "File edit"),
            (json!({"type": "collabAgentToolCall"}), "Agent"),
            (json!({"type": "imageGeneration"}), "Image generation"),
        ] {
            assert_eq!(
                tool_transition(&native(CODEX_ITEM_STARTED_SOURCE, item)),
                Some(ToolTransition::Started {
                    id: None,
                    name: name.into()
                })
            );
        }
        for item in [
            json!({"type": "agentMessage"}),
            json!({"type": "reasoning"}),
            json!({}),
        ] {
            assert_eq!(
                tool_transition(&native(CODEX_ITEM_STARTED_SOURCE, item.clone())),
                None
            );
            assert_eq!(
                tool_transition(&native(CODEX_TRANSCRIPT_SOURCE, item)),
                None
            );
        }
    }
}
