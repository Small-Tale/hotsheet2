//! Structured stdout protocols a spawn-per-run tool can declare (`[drive] output`,
//! HS2-93YCV5). Without one, the child's stdout is the host's and the turn streams nothing.
//!
//! `step-stream-json` is a generic shape, named for what it carries rather than for a tool
//! (HS2-WXBD02); agy's `--output-format stream-json` is its first speaker (observed on agy
//! 1.5.10). One JSON object per line with an `event` member. `init` and every later event carry the
//! `conversation_id` that `--conversation <id>` resumes; a `step_update` whose `step_type`
//! is `agent_response` carries the reply as `text_delta` increments; `result` ends the
//! turn. Only those members are read. Any other line or member is ignored.

use serde_json::Value;

/// A declared stdout protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnOutput {
    /// Conversation step events as NDJSON (agy `--output-format stream-json`).
    StepStreamJson,
}

impl SpawnOutput {
    /// The protocol a manifest names, or `None` for an absent or unknown name.
    pub fn from_manifest(name: Option<&str>) -> Option<Self> {
        match name? {
            "step-stream-json" => Some(Self::StepStreamJson),
            _ => None,
        }
    }
}

/// What one stdout line says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputLine {
    /// The tool's session (agy conversation) id, when the line names one.
    pub session_id: Option<String>,
    /// Reply text the line adds.
    pub text: Option<String>,
}

/// Read one stdout line under `protocol`.
pub fn parse_line(protocol: SpawnOutput, line: &str) -> OutputLine {
    match protocol {
        SpawnOutput::StepStreamJson => step_stream_line(line),
    }
}

fn step_stream_line(line: &str) -> OutputLine {
    let Ok(Value::Object(event)) = serde_json::from_str::<Value>(line.trim()) else {
        return OutputLine::default();
    };
    let kind = event
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // The event's own body: `init`, `step_update`, `result`, … ; the id may sit at the top.
    let body = event.get(kind).and_then(Value::as_object);
    let session_id = event
        .get("conversation_id")
        .or_else(|| body.and_then(|body| body.get("conversation_id")))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    let text = (kind == "step_update")
        .then_some(body)
        .flatten()
        .filter(|step| step.get("step_type").and_then(Value::as_str) == Some("agent_response"))
        .and_then(|step| step.get("text_delta"))
        .and_then(Value::as_str)
        .filter(|delta| !delta.is_empty())
        .map(str::to_owned);
    OutputLine { session_id, text }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-93YCV5: the observed agy 1.5.10 stream-json shape, with synthetic values.
    #[test]
    fn hs2_93ycv5_reads_agy_stream_json_ids_and_reply_deltas() {
        let p = SpawnOutput::StepStreamJson;
        let init = r#"{"event":"init","conversation_id":"c-1","init":{"model":"m","cwd":"/w","tools":[],"permission_mode":"default"}}"#;
        assert_eq!(
            parse_line(p, init),
            OutputLine {
                session_id: Some("c-1".into()),
                text: None
            }
        );
        let user = r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_index":0,"state":"DONE","step_type":"user_input"}}"#;
        assert_eq!(parse_line(p, user).text, None);
        let delta = r#"{"event":"step_update","step_update":{"conversation_id":"c-1","step_index":2,"state":"ACTIVE","step_type":"agent_response","text_delta":"po"}}"#;
        assert_eq!(
            parse_line(p, delta),
            OutputLine {
                session_id: Some("c-1".into()),
                text: Some("po".into())
            }
        );
        let result = r#"{"event":"result","result":{"conversation_id":"c-2","status":"SUCCESS","response":"pong","duration_seconds":1.0,"num_turns":1}}"#;
        assert_eq!(parse_line(p, result).session_id.as_deref(), Some("c-2"));
        assert_eq!(
            parse_line(p, result).text,
            None,
            "the result repeats the reply"
        );
        for noise in [
            "",
            "not json",
            "[1,2]",
            r#"{"event":"init","conversation_id":""}"#,
        ] {
            assert_eq!(parse_line(p, noise), OutputLine::default(), "{noise}");
        }
        assert_eq!(
            SpawnOutput::from_manifest(Some("step-stream-json")),
            Some(SpawnOutput::StepStreamJson)
        );
        assert_eq!(SpawnOutput::from_manifest(Some("other")), None);
        assert_eq!(SpawnOutput::from_manifest(None), None);
    }
}
