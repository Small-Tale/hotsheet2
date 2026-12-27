//! Provider-neutral tool start/finish classification for a running turn (HS2-XV1VCR).
//!
//! The host tracks which tool call is in flight so a client can tell a long silent tool from a
//! hung turn. Each transport reports tool lifecycles in its own native activity vocabulary
//! (a [`TurnEvent::NativeActivity`] source). Reading one vocabulary is tool-specific, so a
//! first-party plugin crate registers an [`ActivitySource`] here for each source it emits
//! (`hotsheet-ai-drive`'s `install()`, the native in-process fallback, HS2-HSPDJM). A source
//! that nothing registered reports no tool lifecycle.
//!
//! This module never names a tool (HS2-WXBD02).

use std::sync::RwLock;

use hotsheet_sync::RwLockExt;
use serde_json::Value;

use crate::drive::TurnEvent;

/// One tool lifecycle edge read from a turn event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolTransition {
    /// A tool call began. `id` is the provider's call id when it reports one.
    Started { id: Option<String>, name: String },
    /// A tool call ended, successfully or not.
    Finished {
        id: Option<String>,
        name: Option<String>,
    },
}

/// One native activity vocabulary, served by a plugin crate.
pub trait ActivitySource: Send + Sync {
    /// The [`TurnEvent::NativeActivity`] source name this reads.
    fn name(&self) -> &'static str;

    /// The tool lifecycle edge `payload` records, if any. A sub-agent's own tools run
    /// inside the parent call, which stays the in-flight tool until it finishes, so a
    /// sub-agent record is not an edge.
    fn transition(&self, payload: &Value) -> Option<ToolTransition>;
}

static SOURCES: RwLock<Vec<&'static dyn ActivitySource>> = RwLock::new(Vec::new());

/// Make `source` classifiable in this process. Registering a name again keeps the first.
pub fn register(source: &'static dyn ActivitySource) {
    let mut sources = SOURCES.write_or_recover();
    if !sources.iter().any(|known| known.name() == source.name()) {
        sources.push(source);
    }
}

/// Classify a turn event as a tool start or finish. Events that are not tool lifecycle
/// edges, and native activity from a source nothing registered, return `None`.
pub fn tool_transition(event: &TurnEvent) -> Option<ToolTransition> {
    let TurnEvent::NativeActivity { source, payload } = event else {
        return None;
    };
    let reader = SOURCES
        .read_or_recover()
        .iter()
        .copied()
        .find(|known| known.name() == source.as_str())?;
    reader.transition(payload)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn native(source: &str, payload: Value) -> TurnEvent {
        TurnEvent::NativeActivity {
            source: source.into(),
            payload,
        }
    }

    /// A synthetic vocabulary: `{"start": name}` starts a call and `{"end": id}` ends one.
    struct Synthetic(&'static str);

    impl ActivitySource for Synthetic {
        fn name(&self) -> &'static str {
            self.0
        }
        fn transition(&self, payload: &Value) -> Option<ToolTransition> {
            if let Some(name) = payload.get("start").and_then(Value::as_str) {
                return Some(ToolTransition::Started {
                    id: None,
                    name: name.into(),
                });
            }
            payload
                .get("end")
                .and_then(Value::as_str)
                .map(|id| ToolTransition::Finished {
                    id: Some(id.into()),
                    name: None,
                })
        }
    }

    /// The second registration of a name, which never wins.
    struct Shadow;

    impl ActivitySource for Shadow {
        fn name(&self) -> &'static str {
            "hs2-hspdjm-first"
        }
        fn transition(&self, _payload: &Value) -> Option<ToolTransition> {
            panic!("the first registration of a source name is kept")
        }
    }

    #[test]
    fn hs2_hspdjm_native_activity_routes_to_the_source_registered_for_it() {
        let unregistered = native("hs2-hspdjm-first", json!({"start": "Shell"}));
        assert_eq!(tool_transition(&unregistered), None);

        register(&Synthetic("hs2-hspdjm-first"));
        register(&Shadow);
        register(&Synthetic("hs2-hspdjm-second"));
        assert_eq!(
            tool_transition(&unregistered),
            Some(ToolTransition::Started {
                id: None,
                name: "Shell".into()
            })
        );
        assert_eq!(
            tool_transition(&native("hs2-hspdjm-second", json!({"end": "t1"}))),
            Some(ToolTransition::Finished {
                id: Some("t1".into()),
                name: None
            })
        );
        assert_eq!(
            tool_transition(&native("hs2-hspdjm-second", json!({"other": 1}))),
            None
        );
        assert_eq!(
            tool_transition(&native("hs2-hspdjm-unknown", json!({"start": "x"}))),
            None
        );
        assert_eq!(tool_transition(&TurnEvent::Output("hi".into())), None);
    }
}
