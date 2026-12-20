//! The live change-event contract the server shares with every client (HS2-BMG3CP).
//!
//! `docs/contracts/v1/change-event.schema.json` owns the vocabulary: its `$defs/known_kind`
//! enumerates every `kind` this server emits on `/ws/sync` and `/ws/poll`, while `kind` stays
//! open so clients ignore kinds they do not know. [`KNOWN_KINDS`] mirrors that enum, and the
//! web client mirrors it as `CHANGE_EVENT_KINDS` in `clients/web/src/change-stream-protocol.ts`.
//! Tests below pin the three lists, the native long-poll limits and every kind literal the
//! server source emits, so a new kind cannot ship without the schema and client knowing it.

/// Every change-event kind the server emits, sorted. Mirrors the schema's `known_kind` enum.
/// Test-only: the emit check in `EventLog::push` and the parity tests below enforce it.
#[cfg(test)]
pub(crate) const KNOWN_KINDS: &[&str] = &[
    "activity",
    "advisory_claim_changed",
    "announce",
    "assigned",
    "assignment",
    "attachment_added",
    "attachment_annotations_updated",
    "attachment_markup_updated",
    "attachment_metadata_updated",
    "attachment_removed",
    "attachment_renamed",
    "automation_changed",
    "browser_grants",
    "changed",
    "claimed",
    "closed",
    "code_plugins_changed",
    "code_refs_changed",
    "command_schedules_updated",
    "command_updated",
    "coordination_pool_changed",
    "created",
    "deleted",
    "development_strategy_changed",
    "drive_provider_usage",
    "drive_updated",
    "feature_settings",
    "group_registry_changed",
    "group_registry_sync",
    "host_health",
    "jobs_changed",
    "live_state",
    "mcp_presence",
    "milestone_registry_sync",
    "milestone_risk_changed",
    "milestones_changed",
    "moved",
    "note_added",
    "notification",
    "notification_acknowledged",
    "orchestration_changed",
    "orchestration_session",
    "pairing_requests",
    "permission_asked",
    "permission_resolved",
    "permission_rules_changed",
    "process_claim_changed",
    "provider_usage",
    "pull_request_changed",
    "released",
    "renewed",
    "repository_changed",
    "repository_size",
    "site_handoff_push",
    "standby_settings",
    "target_store_changed",
    "terminal_ai_connection",
    "terminal_exited",
    "terminal_feedback_primary",
    "terminal_halted",
    "terminal_hook_report",
    "terminal_orchestrator",
    "terminal_provider_usage",
    "terminal_question",
    "terminal_renamed",
    "ticket_store_sync",
    "tool_capacity",
    "turn_event",
    "updated",
    "views_updated",
    "withheld",
];

/// The wait `/ws/poll` uses when a request names none (OpenAPI `default`).
pub(crate) const POLL_DEFAULT_TIMEOUT_MS: u64 = 25_000;
/// The longest wait `/ws/poll` honours; larger requests are clamped (OpenAPI `maximum`).
pub(crate) const POLL_MAX_TIMEOUT_MS: u64 = 55_000;

/// Whether the contract names `kind`.
#[cfg(test)]
pub(crate) fn is_known_kind(kind: &str) -> bool {
    KNOWN_KINDS.binary_search(&kind).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    /// Every `"..."` literal in `text`, in order.
    fn literals(text: &str) -> Vec<&str> {
        text.split('"').skip(1).step_by(2).collect()
    }

    /// The non-test Rust sources of this crate.
    fn production_sources() -> Vec<(PathBuf, String)> {
        fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
            for entry in std::fs::read_dir(dir).expect("source dir").flatten() {
                let path = entry.path();
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                if path.is_dir() {
                    if name != "tests" {
                        walk(&path, out);
                    }
                } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
                    let text = read(&path);
                    // Drop an inline `#[cfg(test)] mod tests` tail: fixtures may use any kind.
                    let text = text
                        .find("#[cfg(test)]\nmod tests")
                        .map_or(text.clone(), |at| text[..at].to_owned());
                    out.push((path, text));
                }
            }
        }
        let mut out = Vec::new();
        walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut out);
        out
    }

    #[test]
    fn hs2_bmg3cp_known_kinds_are_sorted_and_unique() {
        assert!(KNOWN_KINDS.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn hs2_bmg3cp_known_kinds_match_the_change_event_schema() {
        let schema: serde_json::Value = serde_json::from_str(&read(
            &repo().join("docs/contracts/v1/change-event.schema.json"),
        ))
        .expect("schema json");
        let listed: Vec<&str> = schema["$defs"]["known_kind"]["enum"]
            .as_array()
            .expect("known_kind enum")
            .iter()
            .map(|kind| kind.as_str().expect("string kind"))
            .collect();
        assert_eq!(listed, KNOWN_KINDS);
        // `kind` stays open: a known kind or any string, so clients ignore unknown kinds.
        assert_eq!(
            schema["properties"]["kind"]["anyOf"],
            serde_json::json!([{ "$ref": "#/$defs/known_kind" }, { "type": "string" }])
        );
    }

    #[test]
    fn hs2_bmg3cp_known_kinds_match_the_client_protocol() {
        let client = read(&repo().join("clients/web/src/change-stream-protocol.ts"));
        let start = client
            .find("CHANGE_EVENT_KINDS = [")
            .expect("client kind list");
        let end = start + client[start..].find("] as const").expect("list end");
        let listed: Vec<&str> = client[start..end].split('\'').skip(1).step_by(2).collect();
        assert_eq!(listed, KNOWN_KINDS);
    }

    #[test]
    fn hs2_bmg3cp_poll_limits_match_the_openapi_contract() {
        // HS2-S17XGB: the web client no longer polls `/ws/poll`, so the published contract is the
        // other side of these limits until HS2-WFNQKA removes the route.
        let contract = read(&repo().join("docs/contracts/v1/openapi.yaml"));
        let route = &contract[contract.find("\n  /ws/poll:").expect("/ws/poll route")..];
        let timeout = &route[route
            .find("- name: timeout_ms")
            .expect("timeout_ms parameter")..];
        let value = |field: &str| -> u64 {
            let at = timeout.find(&format!("{field}: ")).expect(field) + field.len() + 2;
            let digits: String = timeout[at..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().expect("numeric limit")
        };
        assert_eq!(value("default"), POLL_DEFAULT_TIMEOUT_MS);
        assert_eq!(value("maximum"), POLL_MAX_TIMEOUT_MS);
    }

    /// Every literal kind the server source emits is a known kind: `kind:` inside a
    /// `ChangeEvent { .. }`, the kind argument of `changed_in`/`changed_many_in`, and the
    /// file-local `*_KIND`/`*_EVENT` change-kind constants. Kinds passed through variables are
    /// covered at runtime by the test-only check in `EventLog::push`.
    #[test]
    fn hs2_bmg3cp_server_source_emits_only_known_kinds() {
        let mut unknown = Vec::new();
        let mut seen = 0;
        for (path, text) in production_sources() {
            let mut check = |kind: &str, what: &str| {
                seen += 1;
                if !is_known_kind(kind) {
                    unknown.push(format!("{}: {what} {kind:?}", path.display()));
                }
            };
            for (at, _) in text.match_indices("ChangeEvent {") {
                let block = &text[at..];
                let block = &block[..block.find("\n}").unwrap_or(block.len())];
                let Some(kind_at) = block.find("kind: ") else {
                    continue;
                };
                let expr = &block[kind_at + "kind: ".len()..];
                if let Some(rest) = expr.strip_prefix('"') {
                    check(
                        &rest[..rest.find('"').expect("closed literal")],
                        "ChangeEvent kind",
                    );
                }
            }
            for call in ["changed_in(", "changed_many_in("] {
                for (at, _) in text.match_indices(call) {
                    let args = &text[at + call.len()..];
                    let args = &args[..args.find(';').unwrap_or(args.len())];
                    if let Some(kind) = literals(args).first() {
                        check(kind, call);
                    }
                }
            }
            for line in text.lines() {
                let line = line.trim();
                let is_kind_const = line.contains("const ")
                    && (line.contains("_KIND: &str = \"") || line.contains("_EVENT: &str = \""));
                if is_kind_const {
                    check(literals(line)[0], "constant");
                }
            }
        }
        assert!(seen > 100, "the scan found only {seen} emit sites");
        assert!(
            unknown.is_empty(),
            "unknown change-event kinds: {unknown:#?}"
        );
    }

    /// The real-time mirror routes kinds by name (HS2-MA5VQA); each name it lists is a kind.
    #[test]
    fn hs2_bmg3cp_realtime_mirror_routes_known_kinds() {
        let mirror = read(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/realtime/mirror.rs"));
        let start = mirror.find("const HOST_MUST").expect("host must list");
        let end = start
            + mirror[start..]
                .find("pub(crate) fn route")
                .expect("route fn");
        let named: Vec<&str> = mirror[start..end]
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with('"'))
            .flat_map(literals)
            .collect();
        assert!(named.len() >= 19, "mirror names {named:?}");
        let unknown: Vec<_> = named.iter().filter(|k| !is_known_kind(k)).collect();
        assert!(
            unknown.is_empty(),
            "mirror routes unknown kinds {unknown:?}"
        );
    }
}
