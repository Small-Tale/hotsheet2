#![recursion_limit = "512"] // HS2-YDY5HJ: the hotsheet_targets schema literal outgrew 256 json! levels
//! MCP shim: a stdio JSON-RPC 2.0 server exposing the `hotsheet_*` tools
//! (`docs/05-ai-tool-plugins.md` §5.8). Per-project — an AI tool spawns it from its
//! own config so the tool config owns which project it reaches.
//!
//! Two backends implement the same [`Backend`] trait, so the tool surface is
//! identical either way (this is what makes a headless, server-less agent work):
//! - [`CoreBackend`] — **direct to disk** over `hotsheet_ticketing::ops`, no server
//!   required (symmetric with the CLI's direct-to-disk path). The default.
//! - [`HttpBackend`] — proxies a running `hotsheet-server` over HTTP, for
//!   index-backed reads + instant broadcast when a server is up.

mod feature_tools;
mod job_tools;
mod lost_claim_notices;
mod orchestration_tools;
pub mod presence;
mod remote_tools;
mod resource_claim_tools;

use hotsheet_ticketing::orchestration::transport_paths::is_machine_path;
use serde_json::{Value, json};

/// The MCP protocol revision we speak.
pub const PROTOCOL_VERSION: &str = "2024-11-05";

/// The HTTP backend a tool call proxies to (real in the binary; faked in tests).
pub trait Backend {
    /// File-based enrollment must never copy local credentials to a remote backend.
    fn machine_local(&self) -> bool {
        false
    }
    fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, BackendError>;
    fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, BackendError>;
    /// Notices to append to a tool result once its call has finished, such as a serverless
    /// write that no running host accepted to sync (HS2-4BG2QN). Never a failure: the call's
    /// own outcome is already decided.
    fn after_tool_call(&self) -> Vec<String> {
        Vec::new()
    }
}

/// A failed backend call: an HTTP status (when the server answered) + a message.
#[derive(Debug)]
pub struct BackendError {
    pub status: Option<u16>,
    pub message: String,
}

/// The sanitized `source_errors` reason for a hosted source a serverless checkout read
/// omits (HS2-DX78E7). It names no credential or provider response.
const SERVERLESS_HOSTED_SOURCE_UNAVAILABLE: &str =
    "hosted provider sources need a running Hot Sheet server in serverless MCP mode";

/// HS2-9DV32Q: retain the historical array for a complete checkout read, but
/// make an incomplete read impossible to mistake for one. `source_errors` names
/// each omitted source as `{connection id}: <reason>` when the backend knows them
/// (HS2-C1E8Q4); naming a source always marks the result partial.
fn checkout_array_result(
    value: Value,
    source_errors: Vec<String>,
    partial: bool,
    truncated: bool,
) -> Value {
    let partial = partial || !source_errors.is_empty();
    if !value.is_array() || (!partial && !truncated) {
        return value;
    }
    let mut warnings = Vec::new();
    if partial {
        warnings.push("Results are partial: one or more ticket sources were omitted.");
    }
    if truncated {
        warnings.push("Results are truncated: the requested limit omitted matching tickets; use page_size and cursor to read all rows.");
    }
    let mut result =
        json!({ "items": value, "partial": partial, "truncated": truncated, "warnings": warnings });
    if !source_errors.is_empty() {
        result["source_errors"] = json!(source_errors);
    }
    result
}

/// Handle one JSON-RPC message. Returns the response value, or `None` for a
/// notification (no `id`). Transport-level infallible.
pub fn handle_message(msg: &Value, backend: &dyn Backend) -> Option<Value> {
    handle_message_for_checkout(msg, backend, None)
}

/// Project-launched MCP sessions implicitly target their checkout. A caller may still
/// name a different checkout or a qualified connection for an individual operation.
pub fn handle_message_for_checkout(
    msg: &Value,
    backend: &dyn Backend,
    checkout: Option<&str>,
) -> Option<Value> {
    let id = msg.get("id").cloned()?; // notifications (no id) get no reply
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");

    let result = match method {
        "initialize" => Ok(initialize_result()),
        "tools/list" => Ok(tools_list()),
        "tools/call" => call_tool(msg.get("params"), backend, checkout),
        "ping" => Ok(json!({})),
        other => Err(RpcError::method_not_found(other)),
    };
    Some(match result {
        Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
        Err(e) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.message } })
        }
    })
}

struct RpcError {
    code: i64,
    message: String,
}

impl RpcError {
    fn method_not_found(m: &str) -> Self {
        Self {
            code: -32601,
            message: format!("method not found: {m}"),
        }
    }
    fn invalid_params(m: impl Into<String>) -> Self {
        Self {
            code: -32602,
            message: m.into(),
        }
    }
}

fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "hotsheet-mcp", "version": env!("CARGO_PKG_VERSION") }
    })
}

fn tools_list() -> Value {
    let mut tools = base_tools_list();
    tools["tools"]
        .as_array_mut()
        .expect("tool inventory")
        .extend(job_tools::definitions());
    for tool in tools["tools"].as_array_mut().into_iter().flatten() {
        let mutating = tool["name"]
            .as_str()
            .is_some_and(|name| MUTATING_TOOLS.contains(&name));
        if let (true, Some(properties)) =
            (mutating, tool["inputSchema"]["properties"].as_object_mut())
        {
            properties.insert(
                "actor_role".into(),
                json!({ "type": "string", "enum": ["human", "ai", "system"], "description": "who is acting; AI agents pass \"ai\" (or set HOTSHEET_ACTOR_ROLE for the shim). An ai completion must include note_confidence or it is rejected with confidence_required" }),
            );
            properties.insert(
                "actor_id".into(),
                json!({ "type": "string", "description": "stable id of the acting worker/session (for example your HOTSHEET_WORKER_ID)" }),
            );
        }
    }
    tools
}

fn base_tools_list() -> Value {
    let str_prop = |desc: &str| json!({ "type": "string", "description": desc });
    json!({ "tools": [
        remote_tools::definition(),
        feature_tools::definition(),
        orchestration_tools::definition(),
        resource_claim_tools::definition(),
        {
            "name": "hotsheet_provider_usage",
            "description": "Read the running host's sanitized AI provider allowance snapshot. This does not start a turn or query a provider.",
            "inputSchema": { "type": "object", "properties": {}, "additionalProperties": false }
        },
        {
            "name": "hotsheet_provider_outbox",
            "description": "List, retry, or discard queued Jira write-behind edits for one connection through the running Hot Sheet host, the same routes the web inspector uses (`hotsheet-cli provider-outbox`). retry requeues a needs_attention operation; discard withdraws one that is not being sent, and after an attempted send the host reads Jira first and marks an applied edit confirmed. Both are idempotent: repeating either, or calling it after Jira confirmed the edit, returns the unchanged status. Retrying a discarded operation is refused; queue the edit again instead.",
            "inputSchema": { "type": "object", "properties": {
                "connection": str_prop("Jira connection id"),
                "action": { "type": "string", "enum": ["list", "retry", "discard"], "description": "list pending and recent operations, retry one, or discard one" },
                "operation_id": str_prop("operation id from list; required for retry and discard")
            }, "required": ["connection", "action"], "additionalProperties": false }
        },
        {
            "name": "hotsheet_providers",
            "description": "List configured ticket-provider connections and their structured capabilities.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "hotsheet_confidence_report",
            "description": "Completion-confidence calibration: compare the confidence reported at each completion with what happened next (reopened vs. verified), per rubric band (verified 90-100, assumed 70-89, partial 40-69, unverified 0-39, unscored), with reopen rate over resolved completions and mean score, plus every completion event. Read-only.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("optional checkout id/alias/path; aggregates its git stores")
            } }
        },
        {
            "name": "hotsheet_phase_report",
            "description": "Phase-duration report: for tickets completed in [since, until), how many recorded each started_phase and the median, p75, p90, and total of per-ticket wall time and active (live-claim) time, plus a per-ticket breakdown. Same report as `hotsheet-cli phase-report --json`. Read-only.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("optional checkout id/alias/path; aggregates its git stores"),
                "since": str_prop("optional inclusive start: YYYY-MM-DD (midnight UTC) or an RFC 3339 instant"),
                "until": str_prop("optional exclusive end: YYYY-MM-DD (midnight UTC) or an RFC 3339 instant")
            } }
        },
        {
            "name": "hotsheet_groups",
            "description": "Ticket groups: a ticket belongs to at most one group, stored as a group id; the project's group registry (under the code checkout) names each id. A group is listed while at least one ticket outside Trash names it; with a checkout, all=true also lists empty registry groups. Names need a checkout: without one, groups are listed as ids under placeholders and only ids are accepted. action=list returns {registry,groups:[{id,name,count,named,legacy,duplicate}]} (named=false: placeholder for an id this project does not name; legacy: an unmigrated name value; duplicate: another group has the same name); action=create makes (or finds) the group `name` and returns {id,name,created}; action=rename renames `group` to `to` as a registry edit and returns {id,name,updated} (fails when `to` is another listed group); action=ungroup clears `group` from every member and returns {updated}; action=merge moves every member of `from` into `into` and returns {id,name,updated}, keeping the source entry unless remove_source=true; action=delete unassigns every member and removes the registry entry, returning {name,updated}; merge and delete also accept a nonempty groups array in place of from or group. Arrays apply distinct exact inputs in order and stop at the first failure, returning {applied} or {applied,error:{group,message}}, where applied counts successful groups; action=migrate rewrites tickets that still store a group name to registry ids and returns {created,reused,updated}. all=true, remove_source=true, and delete require a checkout without a connection override. A group is named by its id or by its name (case and spacing do not matter; a duplicated name needs the id). Put one ticket in a group with hotsheet_update's group field.",
            "inputSchema": { "type": "object", "properties": {
                "action": { "type": "string", "enum": ["list", "create", "rename", "ungroup", "merge", "delete", "migrate"], "description": "defaults to list" },
                "all": { "type": "boolean", "description": "list with a checkout: include groups with no members" },
                "remove_source": { "type": "boolean", "description": "merge with a checkout: also remove the empty source registry entry" },
                "group": str_prop("rename/ungroup/delete: the group's id or name"),
                "groups": {
                    "type": "array", "minItems": 1, "items": { "type": "string", "minLength": 1 },
                    "description": "merge/delete: ordered group ids or names, instead of from/group"
                },
                "to": str_prop("rename: the new name (at most 120 characters, no line breaks)"),
                "name": str_prop("create: the group's name"),
                "from": str_prop("merge: the group whose members move (id or name)"),
                "into": str_prop("merge: the group they join (id or name)"),
                "checkout": str_prop("optional checkout id/alias/path; one namespace across its git stores"), "connection": str_prop("optional ticket-provider connection id; only connections with the groups capability")
            } }
        },
        {
            "name": "hotsheet_milestones",
            "description": "Project milestones (docs/38): the registry under the code checkout holds each milestone's title, optional Markdown description, optional due date (YYYY-MM-DD), optional Git integration branch, and open or closed state; every write is committed in the checkout. Needs a checkout (the launched one, or `checkout`); without one it fails with milestone_registry_required. A milestone is named by its id or its title (case and spacing do not matter; a duplicated title needs the id). action=list returns {registry,time_zone,milestones:[{id,title,description,due_on,integration_branch,state,closed_reason,closed_at,duplicate,conflict,named,rollup}],registry_sync} with open, conflicted and unknown milestones (all=true adds closed ones); `rollup` is derived from the linked tickets: {progress:{members,not_started,started,awaiting_ci,finished,dropped,unavailable,percent},risk:[{ticket,code,detail}] (blocked, stale, low_confidence, red_gate, overdue),clarity:[…] (feedback_needed, no_details),health (done, dropped, off_track, at_risk, unclear, on_track),due_at_ms,overdue,open_members}; an id tickets name that the registry does not is listed as `Milestone <id>` with state unknown. action=show returns one milestone with its rollup; action=commits reports a page of ticket-linked code commits and their exact reachability from the cached default branch, with next_cursor for more; action=create makes an open milestone from `title` (+ optional `description`, `due_on`, `integration_branch`); action=edit changes `title`, `description`, `due_on`, or `integration_branch` (null clears an optional field); action=close closes it with `reason` completed (default) or not_planned (allowed with open tickets: open_members lists them); action=reopen reopens it; these return {milestone,changed,open_members}. action=delete clears the milestone from every ticket first, then deletes it, returning {milestone,updated,changed}; action=move_open relinks every unfinished ticket of `milestone` to `to`, returning {milestone,to,updated,changed}. Link a ticket with hotsheet_update/hotsheet_create `milestone` (id or title; a title never creates a milestone) and set its own date with `due_on`. Repeating a write changes and commits nothing (changed=false). Refusal codes: milestone_title_taken, milestone_not_found, milestone_ambiguous, invalid_milestone_title, invalid_due_on, invalid_milestone_branch, invalid_milestone_close_reason, milestone_registry_conflict (the file holds Git conflict markers or does not parse; resolve it with Git), milestone_registry_required.",
            "inputSchema": { "type": "object", "properties": {
                "action": { "type": "string", "enum": ["list", "show", "commits", "create", "edit", "close", "reopen", "delete", "move_open"], "description": "defaults to list" },
                "milestone": str_prop("show/commits/edit/close/reopen/delete/move_open: the milestone's id or title"),
                "to": str_prop("move_open: the milestone (id or title) to move the open tickets to"),
                "title": str_prop("create: the title; edit: the new title (one line, at most 120 characters)"),
                "description": { "type": ["string", "null"], "description": "create/edit: Markdown description; null (edit) clears it" },
                "due_on": { "type": ["string", "null"], "description": "create/edit: due date YYYY-MM-DD; null (edit) clears it" },
                "integration_branch": { "type": ["string", "null"], "description": "create/edit: Git integration branch name; null clears it" },
                "cursor": { "type": "integer", "minimum": 0, "description": "commits: next_cursor from a previous page" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "commits: maximum results (default 50)" },
                "reason": { "type": "string", "enum": ["completed", "not_planned"], "description": "close: why (default completed)" },
                "all": { "type": "boolean", "description": "list: also list closed milestones" },
                "checkout": str_prop("optional checkout id/alias/path whose registry to use; defaults to the launched checkout")
            } }
        },
        {
            "name": "hotsheet_query",
            "description": "List/filter tickets (status, priority, category, tags, text, up_next, open, close_reason, closed, group, has_group, sort). Returns compact rows (no Markdown body) by default — pass compact=false for bodies, or use hotsheet_get for one ticket. Complete unpaged checkout results are arrays; partial or truncated results are {items, partial, truncated, warnings}, plus source_errors naming each omitted source when known. Use limit to cap results. Every query returns at most 500 rows: an uncapped query matching more fails, so pass limit (at most 500) and page — store queries with page_after, checkout queries with page_size + cursor (served with or without a running server).",
            "inputSchema": { "type": "object", "properties": {
                "status": str_prop("filter by status"),
                "priority": str_prop("filter by priority"),
                "category": str_prop("filter by category"),
                "tags": str_prop("comma-separated tags the ticket must all carry"),
                "text": str_prop("substring across title/details/notes"),
                "up_next": { "type": "boolean" },
                "is": str_prop("comma-separated search states a ticket must all be in, the web search's is: values: ai-created, up-next, active, needs-review, blocked, open, closed, duplicate, not-started, started, completed, verified, backlog, archived"),
                "open": { "type": "boolean" },
                "close_reason": str_prop("filter by close reason (completed|not_planned|duplicate|obsolete|works_as_designed)"),
                "closed": { "type": "boolean", "description": "true = only closed tickets (a close_reason is set); false = only tickets with none" },
                "assignee": str_prop("filter to tickets assigned to this person (git email, or 'me' for your git identity)"),
                "review_requested": str_prop("filter to tickets with a review request for this person (git email, or 'me')"),
                "review_by": str_prop("filter to tickets whose review was requested by this person (git email, or 'me')"),
                "claimed": { "type": "boolean", "description": "true = only claimed tickets; false = only unclaimed" },
                "blocked": { "type": "boolean", "description": "true = only blocked tickets (a blocker isn't done); false = only unblocked" },
                "group": str_prop("only tickets in this group: its id, or its name (case and spacing do not matter; names resolve through the checkout's registry)"),
                "has_group": { "type": "boolean", "description": "true = only grouped tickets; false = only ungrouped" },
                "milestone": str_prop("only tickets linked to this milestone: its id, or its title (resolved through the checkout's registry)"),
                "has_milestone": { "type": "boolean", "description": "true = only tickets with a milestone; false = only tickets without" },
                "due_before": str_prop("only tickets whose effective due date (their own due_on, or their open milestone's date, whichever is earlier) is on or before this YYYY-MM-DD date"),
                "created_after": str_prop("only tickets created at/after this ISO-8601 time"),
                "created_before": str_prop("only tickets created at/before this ISO-8601 time"),
                "updated_after": str_prop("only tickets updated at/after this ISO-8601 time"),
                "updated_before": str_prop("only tickets updated at/before this ISO-8601 time"),
                "completed_after": str_prop("only tickets completed at/after this ISO-8601 time"),
                "completed_before": str_prop("only tickets completed at/before this ISO-8601 time"),
                "verified_after": str_prop("only tickets verified at/after this ISO-8601 time"),
                "verified_before": str_prop("only tickets verified at/before this ISO-8601 time"),
                "min_confidence": { "type": "integer", "minimum": 0, "maximum": 100, "description": "only completed/verified tickets whose derived completion confidence is at least this" },
                "max_confidence": { "type": "integer", "minimum": 0, "maximum": 100, "description": "only completed/verified tickets whose derived completion confidence is at most this (find low-confidence completions to review)" },
                "sort": str_prop("id|created|updated|priority|status|title|confidence (confidence: least confident first, unscored last)"),
                "direction": { "type": "string", "enum": ["ascending", "descending"], "description": "sort direction; defaults to ascending" },
                "limit": { "type": "integer", "description": "cap the number of rows returned (after sort); at most 500" },
                "page_size": { "type": "integer", "description": "checkout queries only: return a bounded page envelope {items, next_cursor, counts} of 1-500 rows" },
                "cursor": str_prop("checkout queries only: the previous page's next_cursor, with the same filters, sort, and page_size"),
                "counts": { "type": "boolean", "description": "checkout pages only: false returns counts as null, skipping a full summary read per page (use when walking every page)" },
                "page_after": str_prop("keyset cursor: a ULID; return only rows strictly after it in sort order (page a large store without OFFSET)"),
                "fields": str_prop("comma-separated field allow-list for a leaner row (e.g. 'slug,status,up_next,title'); slug is always kept; an unknown field name is an error"),
                "compact": { "type": "boolean", "description": "omit the Markdown body from each row (default true)" }
                ,"checkout": str_prop("optional checkout id/alias/path; aggregates all linked stores"), "connection": str_prop("optional ticket-provider connection id")
            } }
        },
        {
            "name": "hotsheet_get",
            "description": "Fetch one ticket by slug or ULID.",
            "inputSchema": { "type": "object", "properties": { "id": str_prop("provider-native id, slug, or ULID"), "checkout": str_prop("optional checkout id/alias/path"), "connection": str_prop("optional ticket-provider connection id") }, "required": ["id"] }
        },
        {
            "name": "hotsheet_note_doctor",
            "description": "Read-only deterministic note findings for one ticket or note, or with all=true a sweep of every open ticket that lists only tickets with findings (HS2-AYSFZ1). With all=true and checkout, sweeps every Markdown/Git store linked to that checkout, labels each ticket with its connection_id and qualified_id, and lists every linked source with status swept, unsupported (other providers) or unavailable (HS2-ZD72B0). Returns the same report as the CLI and server route.",
            "inputSchema": { "type": "object", "properties": { "id": str_prop("ticket slug or ULID (omit with all=true)"), "note": str_prop("optional note ULID"), "all": { "type": "boolean", "description": "sweep every open ticket (the primary store, or with checkout every linked store) instead of one ticket" }, "finding": str_prop("with all=true, keep only this finding id (e.g. unflagged_feedback_prompt)"), "checkout": str_prop("optional checkout id/alias/path; with all=true sweeps every store linked to it") } }
        },
        {
            "name": "hotsheet_annotate_attachment",
            "description": "Replace a git-backed attachment's media annotations. The attachment may be its ULID or unique filename; an empty array clears annotations. An unchanged batch is a no-op.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("ticket slug or ULID"),
                "attachment": str_prop("attachment ULID or unique filename"),
                "annotations": { "type": "array", "items": { "type": "object" } },
                "checkout": str_prop("optional checkout id/alias/path")
            }, "required": ["id", "attachment", "annotations"] }
        },
        {
            "name": "hotsheet_rename_attachment",
            "description": "Rename one git-backed attachment by stable ULID. Repeating the same name is a no-op.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id/alias/path"),
                "id": str_prop("ticket slug or ULID"),
                "attachment": str_prop("stable attachment ULID"),
                "filename": str_prop("new filename")
            }, "required": ["checkout", "id", "attachment", "filename"] }
        },
        {
            "name": "hotsheet_delete_attachment",
            "description": "Delete one git-backed attachment and its payload by stable ULID.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id/alias/path"),
                "id": str_prop("ticket slug or ULID"),
                "attachment": str_prop("stable attachment ULID")
            }, "required": ["checkout", "id", "attachment"] }
        },
        {
            "name": "hotsheet_set_attachment_metadata",
            "description": "Replace batch, actor, and purpose metadata for one or more git-backed attachment ULIDs; unchanged values are a no-op.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id/alias/path"),
                "id": str_prop("ticket slug or ULID"),
                "attachments": { "type": "array", "items": { "type": "string" }, "minItems": 1 },
                "metadata": { "type": "object", "description": "complete replacement: batch_id, batch_label, actor, purpose; {} clears all" }
            }, "required": ["checkout", "id", "attachments", "metadata"] }
        },
        {
            "name": "hotsheet_create",
            "description": "Create a ticket. When a person asked you for this ticket (in chat, one ticket or several, or through intake of their own request such as a UX review intake ticket), pass actor_role \"ai\" with on_behalf_of \"human\": it is recorded as created by AI for that person and shown like a person's ticket. Omit on_behalf_of for tickets you file on your own initiative (follow-ups or bugs you discovered). on_behalf_of with any other actor role is refused with on_behalf_of_requires_ai.",
            "inputSchema": { "type": "object", "properties": {
                "title": str_prop("required"),
                "category": str_prop(""), "priority": str_prop(""),
                "status": str_prop("not_started|started|backlog; defaults to not_started"),
                "details": str_prop(""), "tags": { "type": "array", "items": { "type": "string" } },
                "up_next": { "type": "boolean" },
                "blocked_by": { "type": "array", "items": { "type": "string" }, "description": "blocker tickets (slug or ULID)" },
                "group": str_prop("put the ticket in this group: a group id, or a name (with a checkout, resolved through its group registry and created when new)")
                ,"milestone": str_prop("link the ticket to this milestone: its id, or (with a checkout) its title; an unknown title is refused with milestone_not_found")
                ,"due_on": str_prop("the ticket's own due date, YYYY-MM-DD")
                ,"follow_up_to": str_prop("qualified @project/connection:native source ticket; requires checkout")
                ,"on_behalf_of": { "type": "string", "enum": ["human"], "description": "human when a person asked for this ticket (HS2-BZQ5V6); requires actor_role ai" }
                ,"checkout": str_prop("optional checkout id/alias/path"), "store": str_prop("linked store id; required when checkout has multiple stores"), "connection": str_prop("optional ticket-provider connection id")
            }, "required": ["title"] }
        },
        {
            "name": "hotsheet_link_follow_up",
            "description": "Idempotently repair a source link to an already-created follow-up. Never creates another ticket.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("checkout containing the target"),
                "source": str_prop("qualified @project/connection:native source"),
                "target": str_prop("qualified @project/connection:native existing target")
            }, "required": ["checkout", "source", "target"] }
        },
        {
            "name": "hotsheet_update",
            "description": "Update ticket fields and/or append or edit a note.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "title": str_prop(""), "details": str_prop(""), "category": str_prop(""),
                "priority": str_prop(""), "status": str_prop(""),
                "started_phase": { "type": ["string", "null"], "enum": ["analyzing", "planning", "working", "initial_testing", "integrating", "final_testing", null], "description": "optional progress within Started; null clears it" },
                "expected_token": str_prop("opaque optimistic-concurrency token returned by get"),
                "tags": { "type": "array", "items": { "type": "string" } }, "up_next": { "type": "boolean" },
                "blocked_by": { "type": "array", "items": { "type": "string" }, "description": "replace the blocker set (slug or ULID); [] clears it" },
                "blocked_reason": { "type": ["string", "null"], "description": "set the freeform block reason, or null to clear it" },
                "group": { "type": ["string", "null"], "description": "put the ticket in this group (a ticket has at most one): a group id, or a name resolved through the checkout's group registry (created when new); null removes it from its group" },
                "milestone": { "type": ["string", "null"], "description": "link the ticket to this milestone (a ticket has at most one): its id, or with a checkout its title (never creates one; unknown titles fail with milestone_not_found); null unlinks it. Does not change updated_at. Sources without the milestones capability refuse" },
                "due_on": { "type": ["string", "null"], "description": "the ticket's own due date YYYY-MM-DD, or null to clear it. Does not change updated_at. Sources without the due_dates capability refuse" },
                "note": str_prop("Markdown note text to append, or replacement text when note_id is present. AI authors: lead with the outcome; use short sections and bullets for substantial notes; avoid dense prose and raw-log dumps"),
                "note_kind": str_prop("regular|activity|feedback_needed|feedback_draft|status; explicit selection wins inference; omitted append kind retains legacy inference; with note_id intentionally corrects kind (feedback_draft refused)"),
                "note_summary": { "type": ["string", "null"], "description": "concise plain-text timeline headline; with note_id, null clears the existing summary" },
                "response_to": { "type": ["string", "null"], "description": "feedback request note id answered by the appended note; with note_id, links that existing note as the response (null removes the link; providers without note_response_link refuse)" },
                "note_confidence": { "type": ["integer", "null"], "minimum": 0, "maximum": 100, "description": "AI completion confidence (0-100) for the appended note; required with status completed by AI authors, alongside a ## Confidence section in the note. With note_id it corrects that note's score (note text optional), and null clears it" },
                "commits": { "type": "array", "items": { "type": "string" }, "description": "commits holding this ticket's work; an AI completion verifies they are on the remote instead of searching for slug-first commits (HS2-R8ZH4K)" },
                "no_commit": { "type": "boolean", "description": "the ticket has no code commits: an AI completion skips the remote-commit check and records the opt-out; otherwise it is rejected with commit_not_on_remote, commit_remote_unverified or commits_not_found when its commits are not on a remote branch" },
                "note_id": str_prop("existing note ULID to edit instead of appending")
                ,"checkout": str_prop("optional checkout id/alias/path"), "connection": str_prop("optional ticket-provider connection id")
            }, "required": ["id"] }
        },
        {
            "name": "hotsheet_close",
            "description": "Record a close outcome (completed|not_planned|duplicate|obsolete|works_as_designed).",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "reason": str_prop("completed|not_planned|duplicate|obsolete|works_as_designed"),
                "duplicate_of": str_prop("required when reason=duplicate"),
                "commits": { "type": "array", "items": { "type": "string" }, "description": "commits holding this ticket's work; an AI completion verifies they are on the remote instead of searching for slug-first commits (HS2-R8ZH4K)" },
                "no_commit": { "type": "boolean", "description": "the ticket has no code commits: an AI completion skips the remote-commit check and records the opt-out; otherwise it is rejected with commit_not_on_remote, commit_remote_unverified or commits_not_found when its commits are not on a remote branch" }
                ,"checkout": str_prop("optional checkout id/alias/path"), "connection": str_prop("optional ticket-provider connection id")
            }, "required": ["id", "reason"] }
        },
        {
            "name": "hotsheet_restore",
            "description": "Restore a git-backed Trash ticket to its pre-deletion status.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "checkout": str_prop("optional checkout id/alias/path"),
                "connection": str_prop("provider connection; non-git providers do not support Hot Sheet Trash")
            }, "required": ["id"] }
        },
        {
            "name": "hotsheet_assign",
            "description": "Replace assignees, remove review requests and/or add review requests. Removals (by request id, or by email for every request of that person) apply before additions. Emits targeted assignment notifications when using a server.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "assignees": { "type": "array", "items": { "type": "string" } },
                "reviews": { "type": "array", "items": { "type": "object", "properties": { "who": str_prop("git email"), "kind": str_prop("feedback|review|fyi|work") }, "required": ["who","kind"] } },
                "remove_reviews": { "type": "array", "items": str_prop("review request id, or a git email to remove every request for that person") },
                "expected_token": str_prop("optional opaque concurrency token from the current ticket; a stale one is refused and nothing changes"),
                "checkout": str_prop("optional checkout id/alias/path"), "connection": str_prop("optional ticket-provider connection id")
            }, "required": ["id"] }
        },
        {
            "name": "hotsheet_delete_note",
            "description": "Delete one note by stable id when the selected ticket provider supports note deletion.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("ticket slug or provider-native id"),
                "note_id": str_prop("stable note id"),
                "checkout": str_prop("optional checkout id/alias/path"),
                "connection": str_prop("optional ticket-provider connection id")
            }, "required": ["id", "note_id"] }
        },
        {
            "name": "hotsheet_report_not_working",
            "description": "Atomically reopen a Not Working ticket with a note and/or base64 evidence, when supported; an expected token guards against stale edits.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("ticket slug or provider-native id"),
                "note": str_prop("optional explanation"),
                "expected_token": str_prop("optional opaque concurrency token from the current ticket"),
                "evidence": { "type": "array", "items": { "type": "object", "properties": {
                    "filename": str_prop("evidence filename"),
                    "content_base64": str_prop("file bytes encoded as base64")
                }, "required": ["filename", "content_base64"] } },
                "connection": str_prop("required ticket-provider connection id, including a git connection")
            }, "required": ["id", "connection"] }
        },
        {
            "name": "hotsheet_batch",
            "description": "Apply the same field update (status/priority/tags/up_next/category/group) to many tickets at once. Returns {updated:[slugs], errors:[{id,message}]} — one bad id never aborts the rest.",
            "inputSchema": { "type": "object", "properties": {
                "ids": { "type": "array", "items": { "type": "string" }, "description": "tickets to update (slug, ULID, or provider-native id), resolved exactly as hotsheet_update resolves one" },
                "status": str_prop(""), "priority": str_prop(""), "category": str_prop(""),
                "up_next": { "type": "boolean" },
                "tags": { "type": "array", "items": { "type": "string" }, "description": "replace the tag set on each" },
                "group": { "type": ["string", "null"], "description": "put each ticket in this group (an id, or a name with a checkout), or null to remove each from its group" },
                "milestone": { "type": ["string", "null"], "description": "link each ticket to this milestone (an id, or a title with a checkout), or null to unlink each" },
                "due_on": { "type": ["string", "null"], "description": "set each ticket's own due date YYYY-MM-DD, or null to clear it" },
                "checkout": str_prop("optional checkout id/alias/path"), "connection": str_prop("optional ticket-provider connection id")
            }, "required": ["ids"] }
        },
        {
            "name": "hotsheet_announce",
            "description": "Broadcast an ephemeral message to everyone watching this project live (over the WebSocket bus). Not persisted — it isn't a ticket note and isn't replayed; a client not connected when it fires misses it. Requires a running server (the serverless direct-to-disk mode has no bus).",
            "inputSchema": { "type": "object", "properties": {
                "message": str_prop("the announcement text"),
                "store": str_prop("target store URL id (default: this project's store)")
            }, "required": ["message"] }
        },
        {
            "name": "hotsheet_checkouts",
            "description": "List machine-registered code checkouts. Checkout ids are readable path identities, not ticket-store ids or secrets.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "hotsheet_resolve_checkout",
            "description": "Resolve a checkout by full/id-prefix, alias, or canonical path.",
            "inputSchema": { "type": "object", "properties": {
                "reference": str_prop("checkout id, id prefix, alias, or path")
            }, "required": ["reference"] }
        },
        {
            "name": "hotsheet_repository_size",
            "description": "Read-only: report git object size (what a push to GitHub carries) for a checkout's code repository and each linked ticket store, plus each store's attachment payload. Each entry has a level: ok, warning (at GitHub's 5 GB soft limit), or critical (over its 10 GB hard limit). Same JSON as `hotsheet-cli checkout repo-size --json` and GET /checkouts/{id}/repository/size.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("checkout id, id prefix, alias, or path")
            }, "required": ["checkout"] }
        },
        {
            "name": "hotsheet_repair_attachment_names",
            "description": "Rename unsafe attachment filenames in the Git ticket store that holds one corrupt ticket whose corrupt-listing error_code is unsafe_attachment_filename (HS2-39CT3J). Same transactional, idempotent repair as `hotsheet-cli doctor --repair-attachment-names` and POST /checkouts/{id}/corrupt-tickets/repair-attachment-names; it touches only tickets failing for that reason and returns {repaired: [{id, slug, renames: [{from, to}]}], refused: [{id, slug, reason}]}.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("checkout id, id prefix, alias, or path"),
                "path": str_prop("the corrupt ticket's path, as the corrupt-ticket listing reports it")
            }, "required": ["checkout", "path"] }
        },
        {
            "name": "hotsheet_sync_health",
            "description": "Read-only: each linked Git ticket store's sync health for a checkout (state, unpublished and incoming commits, last attempt and success, failure reason, next step, stranded saved writes). Computed locally without contacting the remote. Same JSON as GET /checkouts/{id}/repository/sync; `hotsheet-cli sync --status --json` prints one store's health.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("checkout id, id prefix, alias, or path")
            }, "required": ["checkout"] }
        },
        {
            "name": "hotsheet_workers",
            "description": "Read the authoritative worker view for a registered checkout and linked source. Shows exact coordination sessions, assignments, claims, and unknown source coverage; `speculation` lists provisional assignments with their speculative base SHA, pending CI gates, state and the repairs that come first (HS2-2SJPCH; opt a ticket out with the `speculate:never` tag through hotsheet_update). `starving_tickets` lists current strict-preference starvation episodes after the project delay, including age, the strict filters that exclude them and notification outcome (HS2-JXQJKR). It never registers a worker, claims a ticket or records starvation observations.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "connection_id": str_prop("optional linked Git source id; required when no unambiguous default exists"),
                "after": str_prop("optional worker snapshot cursor for event-backed long polling"),
                "wait_ms": { "type": "integer", "description": "maximum long-poll wait, 0 to 30000 milliseconds" },
                "include_past": { "type": "boolean", "description": "also list past workers: expired sessions that hold no assignment, claim, plan entry, or live connection. By default only their count is reported as past_workers." }
            }, "required": ["checkout"] }
        },
        {
            "name": "hotsheet_speculation",
            "description": "Provisional readiness of a registered checkout (HS2-2SJPCH, HS2-7J2ZSE): action policy_show reads the committed policy and policy_set changes it (enabled, max_depth, integration push-per-ticket or parked, base_branch or clear_base_branch, ci_workflow or clear_ci_workflow; the same change again writes nothing); status lists provisional assignments with their base SHA, pending gates and state; explain says why one ticket is or is not ready; result records a CI result for a gate commit when no CI watch reports it (green confirms, red marks dependents at risk); sync applies the CI watch's gate results and with wait_ms (at most 25000) waits for the next change instead of polling; rebase records that at-risk work rests on the repaired gate commit; reopen reopens provisional work with a ticket note. The same as the `coordination speculation-*` commands; the worktree branch record stays a local command.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "action": {"type":"string","enum":["policy_show","policy_set","status","explain","result","sync","rebase","reopen"]},
                "connection_id": str_prop("optional linked Git source id; required when no unambiguous default exists"),
                "enabled": {"type":"boolean","description":"policy_set"},
                "max_depth": {"type":"integer","minimum":1,"description":"policy_set: unconfirmed gates that may stack beneath one ticket"},
                "integration": {"type":"string","enum":["push-per-ticket","parked"],"description":"policy_set"},
                "base_branch": str_prop("policy_set: branch a gate commit must be reachable from"),
                "clear_base_branch": {"type":"boolean","description":"policy_set"},
                "ci_workflow": str_prop("policy_set: the CI workflow gates are watched in (default CI)"),
                "clear_ci_workflow": {"type":"boolean","description":"policy_set"},
                "ticket": str_prop("explain: slug or id"),
                "gate_commit": str_prop("result/rebase: the gate commit"),
                "result": {"type":"string","enum":["pending","green","red","superseded","cancelled"],"description":"result"},
                "run": str_prop("result: provider run identifier"),
                "wait_ms": {"type":"integer","minimum":0,"maximum":25000,"description":"sync: wait for the next gate change"},
                "assignment": str_prop("rebase/reopen: the assignment"),
                "replaces": str_prop("rebase: the gate commit being replaced"),
                "base": str_prop("rebase: the base the work was rebased onto"),
                "reason": str_prop("reopen: a stable reason code")
            }, "required": ["checkout","action"] }
        },
        {
            "name": "hotsheet_worker_plan_replace",
            "description": "Replace ordered tentative worker intent at an exact plan revision; no ticket is claimed or changed.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "connection_id": str_prop("linked Git source id"),
                "authority": str_prop("active assignment authority id"),
                "generation": str_prop("active authority generation"),
                "expected_revision": {"type":"integer"},
                "entries": {"type":"array", "items":{"type":"object"}},
                "all_participants_upgraded": {"type":"boolean"}
            }, "required": ["checkout","connection_id","authority","generation","expected_revision","entries"] }
        },
        {
            "name": "hotsheet_worker_plan_events",
            "description": "Replay ordered plan events after a revision; an overflow requires a fresh workers snapshot.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "connection_id": str_prop("linked Git source id"),
                "after_revision": {"type":"integer"}
            }, "required": ["checkout","connection_id","after_revision"] }
        },
        {
            "name": "hotsheet_worker_plan_dispatch",
            "description": "Recheck and reserve one exact planned operation through the authoritative coordinator. The worker must claim the ticket separately.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "connection_id": str_prop("linked Git source id"),
                "authority": str_prop("active assignment authority id"),
                "generation": str_prop("active authority generation"),
                "expected_revision": {"type":"integer"},
                "operation": str_prop("planned operation id"),
                "base": str_prop("full safe shipping SHA")
            }, "required": ["checkout","connection_id","authority","generation","expected_revision","operation","base"] }
        },
        {
            "name": "hotsheet_claim",
            "description": "Claim one exact open ticket by slug or ULID. A blocked ticket is claimable: its blocked_reason is a note to re-evaluate, and the result carries blocked_notice while it is set. A live same-worker retry is idempotent. Uses the launched project checkout unless checkout is supplied. Under an enabled speculation policy the result carries provisional {integration, prerequisites, red_gates} when a blocked_by prerequisite awaits CI (build on a base containing its base_commit) or its gate first reads red for this claim (rebase onto the repair or reopen); absent otherwise.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "checkout": str_prop("optional checkout id, alias, or path; defaults to the launched project"),
                "connection": str_prop("provider connection id: id is then its native ticket id, process-claimed through the connection's bound claim backend"),
                "worker": str_prop("worker id recorded on the claim; required unless this MCP server has HOTSHEET_WORKER_ID"),
                "label": str_prop("human-readable worker label"),
                "lease_minutes": { "type": "integer", "minimum": 1, "maximum": 1440, "description": "lease length in minutes, 1 to 1440 (default 30)" },
                "eta": str_prop("estimated completion time for a non-trivial ticket: a duration from now (45m, 2h, 1h30m) or an RFC 3339 timestamp"),
                "start": { "type": "boolean", "description": "false leases the ticket without starting it: a Not Started ticket keeps its status and phase until you set the status or record a started phase. Default true. Refused on a Backlog ticket." }
            }, "required": ["id"] }
        },
        {
            "name": "hotsheet_advisory_claim_status",
            "description": "Read best-effort external process claims for one checkout-qualified provider ticket. Conflicts and provisional claims never prove exclusive ownership; requires a running server for external providers.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "connection_id": str_prop("linked provider connection id"),
                "native_id": str_prop("provider-native ticket id")
            }, "required": ["checkout", "connection_id", "native_id"] }
        },
        {
            "name": "hotsheet_advisory_claim_event",
            "description": "Append one advisory claim, renewal, or release event for a checkout-qualified external ticket. The marker is best effort, not an exclusive lease. A provisional claim remains unsafe for automatic handoff.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("registered checkout id or alias"),
                "connection_id": str_prop("linked provider connection id"),
                "native_id": str_prop("provider-native ticket id"),
                "worker": str_prop("process or AI-session identity"),
                "operation_id": str_prop("stable v2:<13-digit-issued-ms>:<random> id reused for retries, renewals and release"),
                "kind": { "type": "object", "description": "{type: claim|renew, expires_unix_ms: epoch milliseconds}, or {type: release}", "properties": {
                    "type": { "type": "string", "enum": ["claim", "renew", "release"] },
                    "expires_unix_ms": { "type": "integer" }
                }, "required": ["type"] },
                "provisional": { "type": "boolean", "description": "admit a local offline claim intent; never authorizes automatic handoff" }
            }, "required": ["checkout", "connection_id", "native_id", "worker", "operation_id", "kind"] }
        },
        {
            "name": "hotsheet_claim_next",
            "description": "Atomically claim the next available ticket (open, unblocked, unclaimed/expired; automatic selection skips blocked tickets, which hotsheet_claim can still take explicitly; prefers Up Next, then priority, then creation order). Uses the launched project checkout unless checkout is supplied: its local ticket sources form one queue, the default source winning a tie. GitHub, GitLab, and Jira sources have no claim leases and are skipped; a project with only those sources returns an unsupported error. Returns the claimed ticket with its store, or null if nothing is claimable. Under an enabled speculation policy the result carries provisional {integration, prerequisites, red_gates} when a blocked_by prerequisite awaits CI (build on a base containing its base_commit) or its gate first reads red for this claim (rebase onto the repair or reopen); absent otherwise.",
            "inputSchema": { "type": "object", "properties": {
                "checkout": str_prop("optional checkout id, alias, or path; defaults to the launched project"),
                "worker": str_prop("worker id recorded on the claim; required unless this MCP server has HOTSHEET_WORKER_ID"),
                "label": str_prop("human-readable worker label"),
                "lease_minutes": { "type": "integer", "minimum": 1, "maximum": 1440, "description": "lease length in minutes, 1 to 1440 (default 30)" },
                "eta": str_prop("estimated completion time for a non-trivial ticket: a duration from now (45m, 2h, 1h30m) or an RFC 3339 timestamp"),
                "assignee": str_prop("only select tickets assigned to this person: an email, or me for the project's git user.email (exact match)"),
                "unassigned": { "type": "boolean", "description": "only select tickets with no assignee; not combinable with assignee" }
            } }
        },
        {
            "name": "hotsheet_release",
            "description": "Release a claim (only the holding worker unless force).",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "checkout": str_prop("optional checkout id, alias, or path; defaults to the launched project"),
                "connection": str_prop("provider connection id: id is then its native ticket id, process-claimed through the connection's bound claim backend"),
                "worker": str_prop("the releasing worker; required unless this MCP server has HOTSHEET_WORKER_ID"),
                "force": { "type": "boolean", "description": "release even if held by another worker" }
            }, "required": ["id"] }
        },
        {
            "name": "hotsheet_renew",
            "description": "Renew a claim's lease (must be the holding worker). Pass eta to replace the estimated completion time; the result carries eta_expired: true when the current estimate has passed and should be re-estimated, and blocked_notice while the ticket has a blocked_reason to re-evaluate. Under an enabled speculation policy the result carries provisional {integration, prerequisites, red_gates} when a blocked_by prerequisite awaits CI (build on a base containing its base_commit) or its gate first reads red for this claim (rebase onto the repair or reopen); absent otherwise.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("slug or ULID"),
                "checkout": str_prop("optional checkout id, alias, or path; defaults to the launched project"),
                "connection": str_prop("provider connection id: id is then its native ticket id, process-claimed through the connection's bound claim backend"),
                "worker": str_prop("the holding worker; required unless this MCP server has HOTSHEET_WORKER_ID"),
                "lease_minutes": { "type": "integer", "minimum": 1, "maximum": 1440, "description": "new lease length in minutes, 1 to 1440 (default 30)" },
                "eta": str_prop("new estimated completion time: a duration from now (45m, 2h) or an RFC 3339 timestamp; omit to keep the current one")
            }, "required": ["id"] }
        },
        {
            "name": "hotsheet_copy",
            "description": "Copy a ticket into another store as a NEW ticket (new ULID, destination prefix, copied_from provenance). The source is untouched; workflow/claim/close state is reset. Returns the new ticket + its destination store.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("source ticket (slug or ULID)"),
                "to": str_prop("destination store: its URL id (server) or path (serverless)")
            }, "required": ["id", "to"] }
        },
        {
            "name": "hotsheet_move",
            "description": "Move a ticket to another store, KEEPING the same ULID so references survive. The source keeps a `moved` tombstone redirecting to the destination. Requires confirm=true: git history in the source never forgets, so the ticket (and attachments) remain recoverable there.",
            "inputSchema": { "type": "object", "properties": {
                "id": str_prop("ticket to move (slug or ULID)"),
                "to": str_prop("destination store: its URL id (server) or path (serverless)"),
                "confirm": { "type": "boolean", "description": "must be true — acknowledges the source git-retention caveat" }
            }, "required": ["id", "to", "confirm"] }
        },
        {
            "name": "hotsheet_provider_copy",
            "description": "Idempotently copy a ticket between provider connections. Reusing operation_id resolves the same destination.",
            "inputSchema": { "type": "object", "properties": {
                "source_connection": str_prop("source provider connection id"),
                "source_id": str_prop("provider-native source ticket id"),
                "destination_connection": str_prop("destination provider connection id"),
                "destination_locator": str_prop("serverless-only destination git store path"),
                "operation_id": str_prop("stable caller-generated idempotency key")
            }, "required": ["source_connection", "source_id", "destination_connection", "operation_id"] }
        },
        {
            "name": "hotsheet_provider_move",
            "description": "Idempotently copy across providers, then close the source only after destination creation succeeds.",
            "inputSchema": { "type": "object", "properties": {
                "source_connection": str_prop("source provider connection id"),
                "source_id": str_prop("provider-native source ticket id"),
                "destination_connection": str_prop("destination provider connection id"),
                "destination_locator": str_prop("serverless-only destination git store path"),
                "operation_id": str_prop("stable caller-generated idempotency key"),
                "confirm": { "type": "boolean" }
            }, "required": ["source_connection", "source_id", "destination_connection", "operation_id", "confirm"] }
        }
    ] })
}

fn call_tool(
    params: Option<&Value>,
    backend: &dyn Backend,
    checkout: Option<&str>,
) -> Result<Value, RpcError> {
    let params = params.ok_or_else(|| RpcError::invalid_params("missing params"))?;
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("missing tool name"))?;
    let mut args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));
    // Machine-wide operations are independent of a project selector.
    if let (Some(checkout), Some(object)) = (
        checkout.filter(|_| {
            !matches!(
                name,
                "hotsheet_remotes" | "hotsheet_provider_usage" | feature_tools::NAME
            )
        }),
        args.as_object_mut(),
    ) && !object.contains_key("checkout")
        && (!object.contains_key("connection")
            // HS2-JZ7RG9: a provider lease resolves its claim backend binding through the
            // launched project's registry, so it keeps the project checkout.
            || matches!(name, "hotsheet_claim" | "hotsheet_renew" | "hotsheet_release"))
    {
        object.insert("checkout".to_owned(), Value::String(checkout.to_owned()));
    }

    // HS2-1D5NM4: a lease tool needs the caller's own identity. A launched session's MCP
    // server carries it as HOTSHEET_WORKER_ID; an explicit `worker` argument wins, and with
    // neither the call is refused rather than sharing one default identity.
    if matches!(
        name,
        "hotsheet_claim" | "hotsheet_claim_next" | "hotsheet_release" | "hotsheet_renew"
    ) && let (Some(object), Ok(worker)) =
        (args.as_object_mut(), std::env::var("HOTSHEET_WORKER_ID"))
        && !worker.trim().is_empty()
        && !object.contains_key("worker")
    {
        object.insert("worker".to_owned(), Value::String(worker));
    }

    // HS2-0M383C: a worker without a live terminal learns of a claim a sync gave to another
    // machine on its next call that names it, once.
    let outcome = dispatch(name, &args, backend);
    let lost = lost_claim_notices::after_call(name, &args, backend);
    // Tool-level failures are reported as an `isError` result, not an RPC error.
    let mut result = match outcome {
        Ok(value) => tool_text(
            &render_result(&lost_claim_notices::attach(value, &lost)),
            false,
        ),
        Err(message) => tool_text(&message, true),
    };
    if let Some(content) = result["content"].as_array_mut() {
        content.extend(
            lost.messages()
                .map(|message| json!({ "type": "text", "text": message })),
        );
    }
    // HS2-4BG2QN: a notice is an extra text item, so the first item stays the tool's own
    // result and `isError` keeps the call's outcome.
    if let Some(content) = result["content"].as_array_mut() {
        content.extend(
            backend
                .after_tool_call()
                .into_iter()
                .map(|notice| json!({ "type": "text", "text": notice })),
        );
    }
    Ok(result)
}

/// Above this many bytes the pretty-printer's indentation is pure token overhead (a
/// whole-store list dump), so we drop to compact JSON. Small results stay pretty for
/// readability (HS2-GY3GWT item 2).
const PRETTY_MAX_BYTES: usize = 8 * 1024;

/// Serialize a tool result: pretty when small, compact once it crosses [`PRETTY_MAX_BYTES`]
/// (the whitespace on a big list would otherwise inflate the caller's token count).
fn render_result(value: &Value) -> String {
    let pretty = serde_json::to_string_pretty(value).unwrap_or_default();
    if pretty.len() <= PRETTY_MAX_BYTES {
        pretty
    } else {
        serde_json::to_string(value).unwrap_or(pretty)
    }
}

/// Tools that change state; each accepts `actor_role` / `actor_id` (HS2-RD4M29).
const MUTATING_TOOLS: &[&str] = &[
    feature_tools::NAME,
    "hotsheet_job_start",
    "hotsheet_job_step",
    "hotsheet_job_progress",
    "hotsheet_job_feed",
    "hotsheet_job_finish",
    "hotsheet_job_cancel",
    "hotsheet_job_stop_watching",
    "hotsheet_remotes",
    "hotsheet_targets",
    "hotsheet_resource_claim",
    "hotsheet_annotate_attachment",
    "hotsheet_rename_attachment",
    "hotsheet_delete_attachment",
    "hotsheet_set_attachment_metadata",
    "hotsheet_create",
    "hotsheet_link_follow_up",
    "hotsheet_update",
    "hotsheet_close",
    "hotsheet_restore",
    "hotsheet_assign",
    "hotsheet_delete_note",
    "hotsheet_report_not_working",
    "hotsheet_batch",
    "hotsheet_groups",
    "hotsheet_milestones",
    "hotsheet_announce",
    "hotsheet_claim",
    "hotsheet_advisory_claim_event",
    "hotsheet_claim_next",
    "hotsheet_release",
    "hotsheet_renew",
    "hotsheet_copy",
    "hotsheet_move",
    "hotsheet_provider_copy",
    "hotsheet_provider_move",
];

/// The acting role for a mutating tool call: the `actor_role` / `actor_id` arguments, else
/// the shim's `HOTSHEET_ACTOR_ROLE` / `HOTSHEET_ACTOR_ID` environment (so an AI client's MCP
/// config can declare it once). Absent stays unspecified, never assumed AI.
fn call_actor(args: &Value) -> Result<Option<Value>, String> {
    let arg = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let env = |key: &str| {
        actor_env_var(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let role = arg("actor_role").or_else(|| env("HOTSHEET_ACTOR_ROLE"));
    let id = arg("actor_id").or_else(|| env("HOTSHEET_ACTOR_ID"));
    let Some(role) = role else {
        return if id.is_some() {
            Err("actor_id requires actor_role (human, ai, or system)".into())
        } else {
            Ok(None)
        };
    };
    let actor = hotsheet_ticketing::actor::MutationActor::parse(&role, id)?;
    serde_json::to_value(actor)
        .map(Some)
        .map_err(|error| error.to_string())
}

/// Reads an actor default from the shim's process environment.
#[cfg(not(test))]
fn actor_env_var(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

/// Unit tests read actor defaults from a per-thread fake instead of the process environment,
/// so a test run inherited from an AI-launched session (which exports `HOTSHEET_ACTOR_ROLE` /
/// `HOTSHEET_ACTOR_ID`) cannot change their expectations, and no test has to mutate the
/// shared process environment (HS2-8JT960).
#[cfg(test)]
fn actor_env_var(key: &str) -> Option<String> {
    tests::FAKE_ACTOR_ENV.with(|env| env.borrow().get(key).cloned())
}

/// Adds the call's `actor` to every mutating request body the tool sends.
struct ActorBackend<'a> {
    inner: &'a dyn Backend,
    actor: Value,
}

impl Backend for ActorBackend<'_> {
    fn machine_local(&self) -> bool {
        self.inner.machine_local()
    }
    fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, BackendError> {
        self.inner.get(path, query)
    }
    fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, BackendError> {
        // HS2-VSCVZQ: the machine settings route takes a flat map of registered feature IDs.
        // The MCP actor was already validated; the existing route has no actor field.
        if method == "PUT" && path == feature_tools::PATH {
            return self.inner.send(method, path, body);
        }
        let mut body = body.clone();
        if let Some(object) = body.as_object_mut() {
            object.entry("actor").or_insert_with(|| self.actor.clone());
        }
        self.inner.send(method, path, &body)
    }
}

fn dispatch(name: &str, args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    if MUTATING_TOOLS.contains(&name) {
        let actor = call_actor(args)?;
        let args = without_many(args, &["actor_role", "actor_id"]);
        if let Some(actor) = actor {
            return dispatch_tool(
                name,
                &args,
                &ActorBackend {
                    inner: backend,
                    actor,
                },
            );
        }
        return dispatch_tool(name, &args, backend);
    }
    dispatch_tool(name, args, backend)
}

fn dispatch_tool(name: &str, args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    match name {
        feature_tools::NAME => feature_tools::dispatch(args, backend),
        name if name.starts_with("hotsheet_job_") => job_tools::dispatch(name, args, backend),
        "hotsheet_remotes" => remote_tools::dispatch(args, backend),
        "hotsheet_targets" => orchestration_tools::dispatch(args, backend),
        "hotsheet_resource_claim" => resource_claim_tools::dispatch(args, backend),
        "hotsheet_provider_usage" => backend
            .get("/host-health/provider-usage", &[])
            .map_err(be_msg),
        "hotsheet_annotate_attachment" => {
            if args.get("connection").is_some() {
                return Err("media annotations require a git-backed ticket".into());
            }
            let id = arg_str(args, "id")?;
            let attachment = arg_str(args, "attachment")?;
            let annotations = args
                .get("annotations")
                .filter(|value| value.is_array())
                .ok_or_else(|| "annotations must be an array".to_string())?;
            let ticket_path = checkout_route(args, &format!("/tickets/{id}"));
            let current = backend.get(&ticket_path, &[]).map_err(be_msg)?;
            let ticket = current.get("ticket").unwrap_or(&current);
            let matches = ticket
                .get("attachments")
                .and_then(Value::as_array)
                .ok_or_else(|| "ticket has no attachment list".to_string())?
                .iter()
                .filter(|item| {
                    item.get("id").and_then(Value::as_str) == Some(attachment.as_str())
                        || item.get("filename").and_then(Value::as_str) == Some(attachment.as_str())
                })
                .collect::<Vec<_>>();
            let [target] = matches.as_slice() else {
                return Err(format!(
                    "attachment '{attachment}' must identify one attachment on {id}"
                ));
            };
            let attachment_id = target
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| "attachment has no id".to_string())?;
            backend
                .send(
                    "PUT",
                    &checkout_route(args, &format!("/tickets/{id}/attachments/{attachment_id}")),
                    &json!({ "annotations": annotations }),
                )
                .map_err(be_msg)
        }
        "hotsheet_rename_attachment" => {
            let _checkout = arg_str(args, "checkout")?;
            let id = arg_str(args, "id")?;
            let attachment = arg_str(args, "attachment")?;
            let filename = arg_str(args, "filename")?;
            let value = backend
                .send(
                    "PATCH",
                    &checkout_route(args, &format!("/tickets/{id}/attachments/{attachment}")),
                    &json!({"filename":filename}),
                )
                .map_err(be_msg)?;
            Ok(value.get("ticket").cloned().unwrap_or(value))
        }
        "hotsheet_delete_attachment" => {
            let _checkout = arg_str(args, "checkout")?;
            let id = arg_str(args, "id")?;
            let attachment = arg_str(args, "attachment")?;
            let value = backend
                .send(
                    "DELETE",
                    &checkout_route(args, &format!("/tickets/{id}/attachments/{attachment}")),
                    &json!({}),
                )
                .map_err(be_msg)?;
            Ok(value.get("ticket").cloned().unwrap_or(value))
        }
        "hotsheet_set_attachment_metadata" => {
            let _checkout = arg_str(args, "checkout")?;
            let id = arg_str(args, "id")?;
            let ids = args
                .get("attachments")
                .and_then(Value::as_array)
                .filter(|ids| !ids.is_empty())
                .ok_or_else(|| "attachments must be a nonempty array".to_string())?;
            if ids.iter().any(|id| id.as_str().is_none()) {
                return Err("attachment ids must be strings".into());
            }
            let metadata = args
                .get("metadata")
                .and_then(Value::as_object)
                .ok_or_else(|| "metadata must be an object".to_string())?;
            let mut body = metadata.clone();
            body.insert("attachment_ids".into(), Value::Array(ids.clone()));
            let value = backend
                .send(
                    "PATCH",
                    &checkout_route(args, &format!("/tickets/{id}/attachments")),
                    &Value::Object(body),
                )
                .map_err(be_msg)?;
            Ok(value.get("ticket").cloned().unwrap_or(value))
        }
        "hotsheet_provider_outbox" => provider_outbox(args, backend),
        "hotsheet_providers" => backend.get("/providers", &[]).map_err(be_msg),
        "hotsheet_confidence_report" => {
            if args
                .get("connection")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty())
            {
                return Err(
                    "confidence report covers git ticket stores; pass checkout, not connection"
                        .into(),
                );
            }
            backend
                .get(&checkout_route(args, "/confidence-report"), &[])
                .map_err(be_msg)
        }
        "hotsheet_phase_report" => {
            if args
                .get("connection")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty())
            {
                return Err(
                    "phase report covers git ticket stores; pass checkout, not connection".into(),
                );
            }
            let range: Vec<(String, String)> = ["since", "until"]
                .into_iter()
                .filter_map(|key| {
                    args.get(key)
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                        .map(|value| (key.to_string(), value.to_string()))
                })
                .collect();
            backend
                .get(&checkout_route(args, "/phase-report"), &range)
                .map_err(be_msg)
        }
        "hotsheet_query" => {
            let mut query = query_pairs(args);
            // HS2-DXD7DZ: a provider list returns full tickets unless asked otherwise, so a
            // qualified-connection query sends this tool's documented compact default.
            if has_connection(args) && !query.iter().any(|(key, _)| key == "compact") {
                query.push(("compact".into(), "true".into()));
            }
            backend
                .get(&checkout_route(args, "/tickets"), &query)
                .map_err(be_msg)
        }
        "hotsheet_get" => backend
            .get(
                &checkout_route(args, &format!("/tickets/{}", arg_str(args, "id")?)),
                &[],
            )
            .map_err(be_msg),
        "hotsheet_note_doctor" if args.get("all").and_then(Value::as_bool) == Some(true) => {
            // HS2-AYSFZ1: the store-wide sweep reads the primary store; with `checkout` it
            // sweeps every store linked to that checkout (HS2-ZD72B0).
            for single in ["id", "note"] {
                if args.get(single).is_some_and(|value| !value.is_null()) {
                    return Err(format!(
                        "hotsheet_note_doctor: '{single}' cannot be combined with all=true"
                    ));
                }
            }
            let query = args
                .get("finding")
                .and_then(Value::as_str)
                .map(|finding| vec![("finding".into(), finding.into())])
                .unwrap_or_default();
            let route = args
                .get("checkout")
                .and_then(Value::as_str)
                .filter(|checkout| !checkout.is_empty())
                .map_or_else(
                    || "/note-doctor".to_owned(),
                    |checkout| {
                        format!(
                            "/checkouts/{}/note-doctor",
                            encode_checkout_reference(checkout)
                        )
                    },
                );
            backend.get(&route, &query).map_err(be_msg)
        }
        "hotsheet_note_doctor" => {
            let query = args
                .get("note")
                .and_then(Value::as_str)
                .map(|note| vec![("note".into(), note.into())])
                .unwrap_or_default();
            backend
                .get(
                    &checkout_route(
                        args,
                        &format!("/tickets/{}/note-doctor", arg_str(args, "id")?),
                    ),
                    &query,
                )
                .map_err(be_msg)
        }
        "hotsheet_create" => {
            let query = args
                .get("store")
                .and_then(Value::as_str)
                .map(|v| format!("?store={v}"))
                .unwrap_or_default();
            backend
                .send(
                    "POST",
                    &format!("{}{}", checkout_route(args, "/tickets"), query),
                    &without_many(args, &["checkout", "store", "connection"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_link_follow_up" => backend
            .send(
                "POST",
                &checkout_route(args, "/follow-up-links"),
                &without_many(args, &["checkout"]),
            )
            .map_err(be_msg),
        "hotsheet_update" => {
            let id = arg_str(args, "id")?;
            let updated = backend
                .send(
                    "PATCH",
                    &checkout_route(args, &format!("/tickets/{id}")),
                    &without_many(args, &["id", "checkout", "connection"]),
                )
                .map_err(be_msg)?;
            let completes = args.get("status").and_then(Value::as_str) == Some("completed");
            Ok(with_completion_phase_reminder(updated, completes))
        }
        "hotsheet_close" => {
            let id = arg_str(args, "id")?;
            let reason = arg_str(args, "reason")?;
            let mut body = json!({
                "reason": reason,
                "duplicate_of": args.get("duplicate_of").cloned().unwrap_or(Value::Null),
            });
            // HS2-Z0VYZ5: forward the commit claim only when given. A null `commits` or
            // `no_commit` is not a list or a boolean, so the server refused every close
            // through the HTTP backend that omitted them.
            for field in ["commits", "no_commit"] {
                if let Some(value) = args.get(field).filter(|value| !value.is_null()) {
                    body[field] = value.clone();
                }
            }
            let closed = backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/close")),
                    &body,
                )
                .map_err(be_msg)?;
            Ok(with_completion_phase_reminder(
                closed,
                reason == "completed",
            ))
        }
        "hotsheet_restore" => {
            let id = arg_str(args, "id")?;
            backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/restore")),
                    &json!({}),
                )
                .map_err(be_msg)
        }
        "hotsheet_assign" => {
            let id = arg_str(args, "id")?;
            backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/assign")),
                    &without_many(args, &["id", "checkout", "connection"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_delete_note" => {
            let id = arg_str(args, "id")?;
            let note_id = arg_str(args, "note_id")?;
            backend
                .send(
                    "DELETE",
                    &checkout_route(args, &format!("/tickets/{id}/notes/{note_id}")),
                    &json!({}),
                )
                .map_err(be_msg)
        }
        "hotsheet_report_not_working" => {
            let id = arg_str(args, "id")?;
            let _connection = arg_str(args, "connection")?;
            backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/not-working-json")),
                    &without_many(args, &["id", "checkout", "connection"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_batch" => batch_update(args, backend),
        "hotsheet_groups" => groups_tool(args, backend),
        "hotsheet_milestones" => milestones_tool(args, backend),
        "hotsheet_announce" => backend.send("POST", "/announce", args).map_err(be_msg),
        "hotsheet_checkouts" => backend.get("/checkouts", &[]).map_err(be_msg),
        "hotsheet_resolve_checkout" => backend
            .get(
                &format!(
                    "/checkouts/{}",
                    encode_checkout_reference(&arg_str(args, "reference")?)
                ),
                &[],
            )
            .map_err(be_msg),
        "hotsheet_repository_size" => backend
            .get(
                &format!(
                    "/checkouts/{}/repository/size",
                    encode_checkout_reference(&arg_str(args, "checkout")?)
                ),
                &[],
            )
            .map_err(be_msg),
        "hotsheet_repair_attachment_names" => backend
            .send(
                "POST",
                &format!(
                    "/checkouts/{}/corrupt-tickets/repair-attachment-names",
                    encode_checkout_reference(&arg_str(args, "checkout")?)
                ),
                &json!({ "path": arg_str(args, "path")? }),
            )
            .map_err(be_msg),
        // HS2-G7RTP4: ticket-store sync health, read-only.
        "hotsheet_sync_health" => backend
            .get(
                &format!(
                    "/checkouts/{}/repository/sync",
                    encode_checkout_reference(&arg_str(args, "checkout")?)
                ),
                &[],
            )
            .map_err(be_msg),
        "hotsheet_workers" => {
            let checkout = arg_str(args, "checkout")?;
            let mut query = Vec::new();
            if let Some(connection_id) = args.get("connection_id").and_then(Value::as_str) {
                query.push(("connection_id".to_owned(), connection_id.to_owned()));
            }
            if let Some(after) = args.get("after").and_then(Value::as_str) {
                query.push(("after".to_owned(), after.to_owned()));
            }
            if let Some(value) = args.get("wait_ms") {
                let wait_ms = value
                    .as_u64()
                    .ok_or_else(|| "wait_ms must be a non-negative integer".to_owned())?;
                query.push(("wait_ms".to_owned(), wait_ms.to_string()));
            }
            // HS2-7R945V: the headless `--include-past` and the route's `include_past=true`.
            if let Some(value) = args.get("include_past")
                && value
                    .as_bool()
                    .ok_or_else(|| "include_past must be a boolean".to_owned())?
            {
                query.push(("include_past".to_owned(), "true".to_owned()));
            }
            backend
                .get(
                    &format!(
                        "/checkouts/{}/workers",
                        encode_checkout_reference(&checkout)
                    ),
                    &query,
                )
                .map_err(be_msg)
        }
        // HS2-7J2ZSE: provisional readiness over the same routes the server has.
        "hotsheet_speculation" => {
            let checkout = arg_str(args, "checkout")?;
            let base = format!(
                "/checkouts/{}/speculation",
                encode_checkout_reference(&checkout)
            );
            let action = arg_str(args, "action")?;
            let pick = |keys: &[&str]| {
                let mut body = serde_json::Map::new();
                for key in keys {
                    if let Some(value) = args.get(*key).filter(|value| !value.is_null()) {
                        body.insert((*key).into(), value.clone());
                    }
                }
                Value::Object(body)
            };
            let mut query = Vec::new();
            if let Some(connection_id) = args.get("connection_id").and_then(Value::as_str) {
                query.push(("connection_id".to_owned(), connection_id.to_owned()));
            }
            match action.as_str() {
                "policy_show" => backend.get(&format!("{base}/policy"), &[]),
                "policy_set" => backend.send(
                    "PUT",
                    &format!("{base}/policy"),
                    &pick(&[
                        "enabled",
                        "max_depth",
                        "integration",
                        "base_branch",
                        "clear_base_branch",
                        "ci_workflow",
                        "clear_ci_workflow",
                    ]),
                ),
                "status" => backend.get(&format!("{base}/status"), &query),
                "explain" => {
                    query.push(("ticket".to_owned(), arg_str(args, "ticket")?));
                    backend.get(&format!("{base}/explain"), &query)
                }
                "result" | "sync" | "rebase" | "reopen" => {
                    let keys: &[&str] = match action.as_str() {
                        "result" => &["connection_id", "gate_commit", "result", "run"],
                        "sync" => &["connection_id", "wait_ms"],
                        "rebase" => &[
                            "connection_id",
                            "assignment",
                            "replaces",
                            "gate_commit",
                            "base",
                        ],
                        _ => &["connection_id", "assignment", "reason"],
                    };
                    let mut body = pick(keys);
                    if let Some(actor) = args.get("actor_id").and_then(Value::as_str) {
                        body["actor_id"] = actor.into();
                    }
                    backend.send("POST", &format!("{base}/{action}"), &body)
                }
                _ => return Err("unsupported speculation action".into()),
            }
            .map_err(be_msg)
        }
        "hotsheet_worker_plan_replace" | "hotsheet_worker_plan_dispatch" => {
            let checkout = arg_str(args, "checkout")?;
            let endpoint = if name == "hotsheet_worker_plan_replace" {
                "worker-plan"
            } else {
                "worker-plan/dispatch"
            };
            backend
                .send(
                    if name == "hotsheet_worker_plan_replace" {
                        "PUT"
                    } else {
                        "POST"
                    },
                    &format!(
                        "/checkouts/{}/{endpoint}",
                        encode_checkout_reference(&checkout)
                    ),
                    &without_many(args, &["checkout"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_worker_plan_events" => {
            let checkout = arg_str(args, "checkout")?;
            let connection_id = arg_str(args, "connection_id")?;
            let after_revision = args
                .get("after_revision")
                .and_then(Value::as_u64)
                .ok_or_else(|| "after_revision must be a non-negative integer".to_owned())?;
            backend
                .get(
                    &format!(
                        "/checkouts/{}/worker-plan/events",
                        encode_checkout_reference(&checkout)
                    ),
                    &[
                        ("connection_id".into(), connection_id),
                        ("after_revision".into(), after_revision.to_string()),
                    ],
                )
                .map_err(be_msg)
        }
        "hotsheet_claim" => {
            if let Some(answer) = provider_lease(args, "claim", backend) {
                return answer;
            }
            let id = arg_str(args, "id")?;
            backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/claim")),
                    &without_many(args, &["id", "checkout", "connection"]),
                )
                .map(with_blocked_notice)
                .map_err(be_msg)
        }
        "hotsheet_advisory_claim_status" => {
            let path = advisory_claim_route(args)?;
            backend.get(&path, &[]).map_err(be_msg)
        }
        "hotsheet_advisory_claim_event" => {
            let path = advisory_claim_route(args)?;
            backend
                .send(
                    "POST",
                    &path,
                    &without_many(args, &["checkout", "connection_id", "native_id"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_claim_next" => {
            // HS2-AV80C4: self-serve from the launched project's sources, not the machine
            // server's default store. A provider connection has no claim-next queue.
            if args
                .get("connection")
                .and_then(Value::as_str)
                .is_some_and(|value| !value.is_empty())
            {
                return Err("claim-next is unsupported for a provider connection; pass checkout to claim from a project's local ticket sources".into());
            }
            backend
                .send(
                    "POST",
                    &checkout_route(args, "/claim-next"),
                    &without_many(args, &["checkout", "connection"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_release" => {
            if let Some(answer) = provider_lease(args, "release", backend) {
                return answer;
            }
            let id = arg_str(args, "id")?;
            backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/release")),
                    &without_many(args, &["id", "checkout", "connection"]),
                )
                .map_err(be_msg)
        }
        "hotsheet_renew" => {
            if let Some(answer) = provider_lease(args, "renew", backend) {
                return answer;
            }
            let id = arg_str(args, "id")?;
            let mut renewed = backend
                .send(
                    "POST",
                    &checkout_route(args, &format!("/tickets/{id}/renew")),
                    &without_many(args, &["id", "checkout", "connection"]),
                )
                .map_err(be_msg)?;
            // Prompt a re-estimate at the renewal touchpoint once the ETA has passed (HS2-DQQ0AX).
            // The serverless backend reports it against its own clock; a server response is
            // judged here against the wall clock the server also uses.
            if let Some(object) = renewed.as_object_mut()
                && !object.contains_key("eta_expired")
            {
                let now = hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc());
                let expired = object
                    .get("claim_eta_at")
                    .and_then(Value::as_str)
                    .and_then(|eta| hotsheet_model::Timestamp::new(eta).chronological_cmp(&now))
                    .is_some_and(|order| order != std::cmp::Ordering::Greater);
                object.insert("eta_expired".into(), Value::Bool(expired));
            }
            Ok(with_blocked_notice(renewed))
        }
        // Cross-store copy / move (HS2-60 / HS2-S4H2AM): `to` + `confirm` ride the body
        // (a serverless `to` is a store path with slashes, so it can't go in the URL).
        "hotsheet_copy" => {
            let id = arg_str(args, "id")?;
            backend
                .send("POST", &format!("/tickets/{id}/copy"), &without(args, "id"))
                .map_err(be_msg)
        }
        "hotsheet_move" => {
            let id = arg_str(args, "id")?;
            backend
                .send("POST", &format!("/tickets/{id}/move"), &without(args, "id"))
                .map_err(be_msg)
        }
        "hotsheet_provider_copy" | "hotsheet_provider_move" => {
            let body = json!({
                "source": {
                    "connection_id": arg_str(args, "source_connection")?,
                    "native_id": arg_str(args, "source_id")?,
                },
                "destination_connection": arg_str(args, "destination_connection")?,
                "destination_locator": args.get("destination_locator").cloned().unwrap_or(Value::Null),
                "operation_id": arg_str(args, "operation_id")?,
                "confirm": args.get("confirm").cloned().unwrap_or(Value::Bool(false)),
            });
            let action = if name == "hotsheet_provider_copy" {
                "copy"
            } else {
                "move"
            };
            backend
                .send("POST", &format!("/provider-transfers/{action}"), &body)
                .map_err(be_msg)
        }
        other => Err(format!("unknown tool: {other}")),
    }
}

fn query_pairs(args: &Value) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for key in [
        "status",
        "priority",
        "category",
        "tags",
        "text",
        "up_next",
        "is",
        "open",
        "close_reason",
        "closed",
        "assignee",
        "review_requested",
        "review_by",
        "claimed",
        "blocked",
        "group",
        "has_group",
        "milestone",
        "has_milestone",
        "due_before",
        "created_after",
        "created_before",
        "updated_after",
        "updated_before",
        "completed_after",
        "completed_before",
        "verified_after",
        "verified_before",
        "min_confidence",
        "max_confidence",
        "sort",
        "direction",
        "limit",
        "page_size",
        "cursor",
        "counts",
        "page_after",
        "fields",
        "compact",
    ] {
        if let Some(v) = args.get(key) {
            let s = match v {
                Value::String(s) => s.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Null => continue,
                other => other.to_string(),
            };
            if !s.is_empty() {
                pairs.push((key.to_string(), s));
            }
        }
    }
    pairs
}

/// HS2-FGM2K4: the Jira write-behind operation controls over the host's
/// `/providers/{connection}/outbox` routes. The routes own idempotency.
fn provider_outbox(args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    let connection = arg_str(args, "connection")?;
    let base = format!(
        "/providers/{}/outbox",
        encode_checkout_reference(&connection)
    );
    let operation = || {
        arg_str(args, "operation_id")
            .map(|operation| format!("{base}/{}", encode_checkout_reference(&operation)))
    };
    match arg_str(args, "action")?.as_str() {
        "list" => backend.get(&base, &[]),
        "retry" => backend.send("POST", &operation()?, &json!({})),
        "discard" => backend.send("DELETE", &operation()?, &json!({})),
        other => {
            return Err(format!(
                "action must be list, retry, or discard, not '{other}'"
            ));
        }
    }
    .map_err(be_msg)
}

/// Whether `path` is a `/providers/{connection}/outbox[/{operation}]` route (HS2-FGM2K4).
fn is_provider_outbox_path(path: &str) -> bool {
    path.strip_prefix("/providers/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(connection, rest)| {
            !connection.is_empty()
                && (rest == "outbox"
                    || rest
                        .strip_prefix("outbox/")
                        .is_some_and(|operation| !operation.is_empty() && !operation.contains('/')))
        })
}

fn arg_str(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("missing required argument '{key}'"))
}

fn without(args: &Value, key: &str) -> Value {
    let mut v = args.clone();
    if let Some(obj) = v.as_object_mut() {
        obj.remove(key);
    }
    v
}

fn without_many(args: &Value, keys: &[&str]) -> Value {
    let mut v = args.clone();
    if let Some(obj) = v.as_object_mut() {
        for key in keys {
            obj.remove(*key);
        }
    }
    v
}

/// HS2-BAK4BC: claims take blocked tickets, so an explicit claim or renewal of one says so
/// instead of succeeding silently. Adds `blocked_notice` while the ticket's `blocked_reason`
/// is non-empty; any other response is returned unchanged.
fn with_blocked_notice(mut response: Value) -> Value {
    let notice = {
        let ticket = response.get("ticket").unwrap_or(&response);
        ticket
            .get("blocked_reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|reason| !reason.is_empty())
            .map(|reason| {
                format!(
                    "Blocked: {reason}. Re-evaluate it: update blocked_reason with hotsheet_update, \
                     or set it to null when it no longer applies."
                )
            })
    };
    if let (Some(notice), Some(object)) = (notice, response.as_object_mut()) {
        object.insert("blocked_notice".into(), Value::String(notice));
    }
    response
}

/// HS2-8N7QZ2: a completion through MCP gets the same skipped-phase reminder as the CLI's,
/// appended to the response's `warnings` (kept alongside any other warning). A response that
/// is not a ticket, or a completion whose phase history is whole, is returned unchanged.
fn with_completion_phase_reminder(mut response: Value, completes: bool) -> Value {
    if !completes {
        return response;
    }
    let Ok(ticket) = serde_json::from_value::<hotsheet_ticketing::ApiTicket>(response.clone())
    else {
        return response;
    };
    let Some(reminder) = hotsheet_ticketing::phase_report::api_completion_phase_reminder(&ticket)
    else {
        return response;
    };
    if let Some(object) = response.as_object_mut() {
        match object.get_mut("warnings").and_then(Value::as_array_mut) {
            Some(warnings) => warnings.push(Value::String(reminder)),
            None => {
                object.insert("warnings".into(), json!([reminder]));
            }
        }
    }
    response
}

fn has_connection(args: &Value) -> bool {
    args.get("connection")
        .and_then(Value::as_str)
        .is_some_and(|value| !value.is_empty())
}

/// `hotsheet_batch`: the same update applied to each id through exactly the route
/// `hotsheet_update` takes, so a slug, ULID, or provider id resolves in the same checkout or
/// connection (including the session's default checkout) for both tools (HS2-0ADMDX). The
/// root `/batch` route resolves only in the server's own store. One bad id never aborts the
/// rest.
fn batch_update(args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    let ids = args
        .get("ids")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing ids".to_string())?;
    let update = without_many(args, &["ids", "checkout", "connection"]);
    let mut updated = Vec::new();
    let mut errors = Vec::new();
    for id in ids {
        let Some(id) = id.as_str().filter(|id| !id.is_empty()) else {
            errors.push(json!({"id": id, "message": "id must be a non-empty string"}));
            continue;
        };
        match backend.send(
            "PATCH",
            &checkout_route(args, &format!("/tickets/{id}")),
            &update,
        ) {
            Ok(ticket) => updated.push(
                ["slug", "native_id"]
                    .iter()
                    .find_map(|key| ticket.get(*key).filter(|value| value.is_string()).cloned())
                    .unwrap_or_else(|| Value::from(id)),
            ),
            Err(error) => errors.push(json!({"id": id, "message": error.message})),
        }
    }
    Ok(json!({"updated": updated, "errors": errors}))
}

/// Group actions share the server routes used by other clients, including full
/// registry listing, merge with source removal, and deletion (HS2-7Y4J3E).
fn groups_tool(args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("list");
    let (suffix, fields): (&str, &[&str]) = match action {
        "list" => ("/groups", &[]),
        "create" => ("/groups", &["name"]),
        "rename" => ("/groups/rename", &["group", "to"]),
        "ungroup" => ("/groups/ungroup", &["group"]),
        "merge" => ("/groups/merge", &["from", "into"]),
        "delete" => ("/groups/delete", &["group"]),
        "migrate" => ("/groups/migrate", &[]),
        other => {
            return Err(format!(
                "unknown action '{other}' (list, create, rename, ungroup, merge, delete, or migrate)"
            ));
        }
    };
    let flag = |name: &str| {
        args.get(name).map_or(Ok(false), |value| {
            value
                .as_bool()
                .ok_or_else(|| format!("{name} must be a boolean"))
        })
    };
    let all = action == "list" && flag("all")?;
    let remove_source = action == "merge" && flag("remove_source")?;
    let path = checkout_route(args, suffix);
    if (all || remove_source || action == "delete") && !path.starts_with("/checkouts/") {
        return Err(format!(
            "group action '{action}' requires a checkout without a connection override"
        ));
    }
    let batch = if let Some(groups) = args.get("groups") {
        let field = match action {
            "merge" => "from",
            "delete" => "group",
            _ => return Err("groups is only supported for merge and delete".into()),
        };
        if args.get(field).is_some() {
            return Err(format!("use either groups or {field}, not both"));
        }
        Some((field, groups))
    } else {
        None
    };
    if action == "list" {
        let query = if all {
            vec![("all".to_owned(), "true".to_owned())]
        } else {
            Vec::new()
        };
        return backend.get(&path, &query).map_err(be_msg);
    }
    let mut body = serde_json::Map::new();
    if remove_source {
        body.insert("remove_source".into(), Value::Bool(true));
    }
    for field in fields {
        if batch.is_some_and(|(batch_field, _)| *field == batch_field) {
            continue;
        }
        // The pre-registry argument names stay accepted: rename `from`, ungroup `name`.
        let alias = match (action, *field) {
            ("rename", "group") => Some("from"),
            ("ungroup", "group") => Some("name"),
            _ => None,
        };
        let value = arg_str(args, field)
            .or_else(|error| alias.map_or(Err(error), |alias| arg_str(args, alias)))?;
        body.insert((*field).into(), value.into());
    }
    let body = Value::Object(body);
    if let Some((field, groups)) = batch {
        return group_batch(backend, &path, body, field, groups);
    }
    backend.send("POST", &path, &body).map_err(be_msg)
}

/// HS2-3PYXJ5: the same ordered, first-failure operation as the CLI. Keep
/// earlier successes visible, and do not send a request for any later group.
fn group_batch(
    backend: &dyn Backend,
    path: &str,
    mut body: Value,
    field: &str,
    groups: &Value,
) -> Result<Value, String> {
    let invalid = || "groups must be a non-empty array of non-empty strings".to_owned();
    let groups = groups
        .as_array()
        .filter(|groups| !groups.is_empty())
        .ok_or_else(invalid)?;
    let mut groups = groups
        .iter()
        .map(|group| {
            group
                .as_str()
                .filter(|group| !group.is_empty())
                .ok_or_else(invalid)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut seen = std::collections::HashSet::new();
    groups.retain(|group| seen.insert(*group));
    for (applied, group) in groups.iter().copied().enumerate() {
        body[field] = group.into();
        if let Err(error) = backend.send("POST", path, &body) {
            return Ok(
                json!({"applied": applied, "error": {"group": group, "message": be_msg(error)}}),
            );
        }
    }
    Ok(json!({"applied": groups.len()}))
}

/// `hotsheet_milestones` (HS2-9PYNCN, docs/38 §38.6): list, show, create, edit, close, or
/// reopen milestones through the checkout-scoped routes the server and the serverless backend
/// both serve. Milestones live in a checkout's registry, so a call without one is refused.
fn milestones_tool(args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("list");
    let Some(checkout) = args
        .get("checkout")
        .and_then(Value::as_str)
        .filter(|checkout| !checkout.is_empty())
    else {
        return Err(hotsheet_ticketing::milestones::MilestoneError::RegistryRequired.to_string());
    };
    let base = format!(
        "/checkouts/{}/milestones",
        encode_checkout_reference(checkout)
    );
    let one = || {
        arg_str(args, "milestone")
            .map(|milestone| format!("{base}/{}", encode_checkout_reference(&milestone)))
    };
    // Copy the given fields; `null` stays null so an edit can clear a field.
    let body = |fields: &[&str]| {
        let mut body = serde_json::Map::new();
        for field in fields {
            if let Some(value) = args.get(*field) {
                body.insert((*field).into(), value.clone());
            }
        }
        Value::Object(body)
    };
    let result = match action {
        "list" => {
            let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            let query = if all {
                vec![("all".to_string(), "true".to_string())]
            } else {
                Vec::new()
            };
            backend.get(&base, &query)
        }
        "show" => backend.get(&one()?, &[]),
        "commits" => {
            let query = ["cursor", "limit"]
                .into_iter()
                .filter_map(|key| {
                    args.get(key)
                        .map(|value| (key.to_owned(), value.to_string()))
                })
                .collect::<Vec<_>>();
            backend.get(&format!("{}/commits", one()?), &query)
        }
        "create" => {
            arg_str(args, "title")?;
            backend.send(
                "POST",
                &base,
                &body(&["title", "description", "due_on", "integration_branch"]),
            )
        }
        "edit" => backend.send(
            "PATCH",
            &one()?,
            &body(&["title", "description", "due_on", "integration_branch"]),
        ),
        "close" => backend.send("POST", &format!("{}/close", one()?), &body(&["reason"])),
        "reopen" => backend.send("POST", &format!("{}/reopen", one()?), &body(&[])),
        "delete" => backend.send("DELETE", &one()?, &body(&[])),
        "move_open" => {
            arg_str(args, "to")?;
            backend.send("POST", &format!("{}/move-open", one()?), &body(&["to"]))
        }
        other => {
            return Err(format!(
                "unknown action '{other}' (list, show, commits, create, edit, close, reopen, delete, or move_open)"
            ));
        }
    };
    result.map_err(be_msg)
}

/// HS2-JZ7RG9: a lease on a provider ticket (`connection` set, `id` its native id) is a
/// process claim through the connection's bound claim backend, served by
/// `POST /checkouts/{checkout}/providers/{connection}/tickets/{id}/process-claim/{action}`.
/// The checkout selects the project registry that binds the connection. A connection bound
/// to no backend answers `unsupported`, naming `hotsheet-cli resource source bind`; `force`
/// has no provider meaning and is refused. `None` for a local ticket.
fn provider_lease(
    args: &Value,
    action: &str,
    backend: &dyn Backend,
) -> Option<Result<Value, String>> {
    let connection = args
        .get("connection")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())?;
    Some((|| {
        let checkout = args
            .get("checkout")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                format!(
                    "{action} on a provider ticket needs checkout: the project whose registry binds connection '{connection}' to a claim backend"
                )
            })?;
        if args.get("force").and_then(Value::as_bool) == Some(true) {
            return Err(
                "force is unsupported for a provider process claim; a stuck claim lapses when its lease ends"
                    .to_owned(),
            );
        }
        let id = arg_str(args, "id")?;
        let mut body = json!({ "worker": args.get("worker").cloned().unwrap_or(Value::Null) });
        for key in ["label", "lease_minutes"] {
            if let Some(value) = args.get(key).filter(|value| !value.is_null()) {
                body[key] = value.clone();
            }
        }
        backend
            .send(
                "POST",
                &format!(
                    "/checkouts/{}/providers/{}/tickets/{}/process-claim/{action}",
                    encode_checkout_reference(checkout),
                    encode_checkout_reference(connection),
                    encode_checkout_reference(&id)
                ),
                &body,
            )
            .map_err(be_msg)
    })())
}

fn checkout_route(args: &Value, suffix: &str) -> String {
    if let Some(connection) = args
        .get("connection")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
    {
        return format!("/providers/{connection}{suffix}");
    }
    args.get("checkout")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .map_or_else(
            || suffix.to_owned(),
            |checkout| format!("/checkouts/{}{suffix}", encode_checkout_reference(checkout)),
        )
}

fn advisory_claim_route(args: &Value) -> Result<String, String> {
    let checkout = arg_str(args, "checkout")?;
    let connection = arg_str(args, "connection_id")?;
    let native_id = arg_str(args, "native_id")?;
    Ok(format!(
        "/checkouts/{}/providers/{}/tickets/{}/advisory-claim",
        encode_checkout_reference(&checkout),
        encode_checkout_reference(&connection),
        encode_checkout_reference(&native_id)
    ))
}

/// A checkout path is one HTTP route parameter even when it contains separators.
/// Keep the same route shape for the serverless backend, which decodes it before
/// resolving the registry entry (HS2-VHWWA6).
fn encode_checkout_reference(reference: &str) -> String {
    use std::fmt::Write as _;

    let mut encoded = String::with_capacity(reference.len());
    for byte in reference.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            write!(&mut encoded, "%{byte:02X}").expect("writing to a String");
        }
    }
    encoded
}

/// HS2-7J2ZSE: `(reference, operation)` of a `/checkouts/{reference}/speculation/{operation}`
/// path; the reference stays encoded.
fn speculation_path(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("/checkouts/")?;
    let (reference, operation) = rest.split_once("/speculation/")?;
    (!reference.is_empty() && !operation.contains('/')).then_some((reference, operation))
}

fn decode_checkout_reference(reference: &str) -> Result<std::borrow::Cow<'_, str>, BackendError> {
    percent_encoding::percent_decode_str(reference)
        .decode_utf8()
        .map_err(|_| BackendError {
            status: Some(400),
            message: "checkout reference is not valid UTF-8".into(),
        })
}

fn be_msg(e: BackendError) -> String {
    // Backend-neutral: a CoreBackend has no server, and an HttpBackend's transport
    // error already reads as a connection problem.
    match e.status {
        Some(code) => format!("error {code}: {}", e.message),
        None => e.message,
    }
}

fn tool_text(text: &str, is_error: bool) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error })
}

// ---- direct-core backend (serverless) --------------------------------------------

mod core_backend {
    use super::{
        Backend, BackendError, checkout_array_result, decode_checkout_reference, feature_tools,
        orchestration_tools, remote_tools, resource_claim_tools,
    };
    use base64::Engine;
    use hotsheet_coordination::CoordinationError;
    use hotsheet_model::{NoteKind, ReviewKind, ReviewRequest, Status, Ticket, Timestamp, Ulid};
    use hotsheet_notify::serverless::Watch;
    use hotsheet_ticketing::ProviderIdentity;
    use hotsheet_ticketing::machine_home::hotsheet_home;
    use hotsheet_ticketing::orchestration::transport_paths::is_path;
    use hotsheet_ticketing::store_git::StoreRole;
    use hotsheet_ticketing::{
        ApiTicket, FsStore, GitProvider, NewTicket, NotWorkingReport, OpError, ProviderEvidence,
        ProviderRegistry, Settings, SortKey, StoreError, StoreRegistry, TicketPatch,
        TicketProvider, TicketQuery, TicketRef, TicketRow, auto_context, copy_between,
        move_between, ops,
    };
    use serde_json::Value;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use time::OffsetDateTime;

    fn note_doctor_value(
        ticket: &Ticket,
        query: &[(String, String)],
    ) -> Result<Value, BackendError> {
        let note_id = query
            .iter()
            .find(|(key, _)| key == "note")
            .map(|(_, value)| {
                Ulid::from_string(value).map_err(|error| bad_request(error.to_string()))
            })
            .transpose()?;
        if let Some(id) = note_id
            && !ticket.notes.iter().any(|note| note.id == id)
        {
            return Err(not_found(&id.to_string()));
        }
        Ok(to_value(&hotsheet_model::note_doctor::diagnose_notes(
            ticket, note_id,
        )))
    }

    /// Open a store this backend selects as a ticket source (HS2-726EXJ): the serverless
    /// counterpart of the server's hosting check, so an unowned or repository-less store, or
    /// the machine bootstrap anchor, is refused with its recovery step (HTTP-like 409).
    fn open_source(path: &Path) -> Result<FsStore, BackendError> {
        FsStore::open_admitted(path, StoreRole::TicketSource).map_err(store_err)
    }

    /// The stores, project registry, and action tail of one group route (HS2-9KZSD4).
    type GroupScope<'p> = (
        Vec<FsStore>,
        Option<hotsheet_ticketing::groups::GroupRegistry>,
        &'p str,
    );

    /// Serves the `hotsheet_*` tools straight from the store on disk — no server, no
    /// index (reads are an `ops::query` file scan, per `docs/04` §4.4). A running
    /// server's watcher still picks up whatever this writes. Time + id minting go
    /// through injected closures so tests can be deterministic.
    pub struct CoreBackend {
        remote_runtime: Option<Arc<hotsheet_remotes::RemoteRuntime>>,
        orchestration_runtime: Option<Arc<hotsheet_orchestration::OrchestrationRuntime>>,
        store: FsStore,
        /// Explicit project identity for checkout-scoped calls. Store-only/serverless
        /// calls leave this absent and retain legacy store-owned settings behavior.
        checkout: Option<hotsheet_ticketing::checkouts::Checkout>,
        checkout_registry: hotsheet_ticketing::checkouts::CheckoutRegistry,
        /// `HOTSHEET_HOME` whose running host is asked to sync each store this process
        /// committed to with a headless push (HS2-4BG2QN). Off unless the binary enables it.
        host_sync_home: Option<PathBuf>,
        now: Box<dyn Fn() -> Timestamp>,
        mint: Box<dyn Fn() -> Ulid>,
    }

    impl CoreBackend {
        fn milestone_focus(
            &self,
        ) -> Result<hotsheet_ticketing::settings::MilestoneFocus, BackendError> {
            let focus = if let Some(checkout) = &self.checkout {
                checkout.settings().milestone_focus()
            } else {
                self.checkout_registry
                    .milestone_focus_for_store(self.store.root(), None)
            };
            focus.map_err(focus_error)
        }

        /// Open the store at `path` with real wall-clock time + random ULIDs.
        ///
        /// HS2-726EXJ: the store is admitted for its role. A ticket store must be an
        /// owned or designated Git store; the machine bootstrap anchor serves only its
        /// machine-wide tools and is never wrapped in a `GitProvider` ([`Self::own_provider`]).
        pub fn open(path: &Path) -> Result<Self, StoreError> {
            Ok(Self::new(FsStore::open_admitted(
                path,
                StoreRole::of(path),
            )?))
        }

        /// The `GitProvider` over this backend's own store, refused for the machine
        /// bootstrap anchor (HS2-726EXJ).
        fn own_provider(&self, connection_id: String) -> Result<GitProvider, BackendError> {
            if hotsheet_ticketing::store_git::is_machine_anchor(self.store.root()) {
                return Err(store_err(
                    hotsheet_ticketing::store_git::AdmissionError::MachineAnchorAsSource {
                        root: self.store.root().to_path_buf(),
                    }
                    .into(),
                ));
            }
            Ok(GitProvider::new(connection_id, self.store.clone()))
        }

        /// HS2-R8ZH4K: an AI completion's commits must be on the remote. The code checkout
        /// is this call's checkout, else any registered checkout linked to the store.
        fn check_remote_commits(
            &self,
            actor: Option<&hotsheet_ticketing::actor::MutationActor>,
            completes: bool,
            slug: &str,
            body: &Value,
        ) -> Result<hotsheet_ticketing::completion_remote::Outcome, BackendError> {
            use hotsheet_ticketing::completion_remote as remote;
            let claim = commit_claim(body)?;
            if !completes || !actor.is_some_and(hotsheet_ticketing::actor::MutationActor::is_ai) {
                return Ok(remote::Outcome::NotApplicable);
            }
            let preferred = self
                .checkout
                .as_ref()
                .map(|checkout| PathBuf::from(&checkout.root));
            let candidates = remote::checkout_candidates(
                &self.checkout_registry,
                self.store.root(),
                preferred.as_deref(),
            );
            let repo = remote::code_checkout(&candidates, self.store.root());
            remote::check(actor, completes, slug, repo.as_deref(), &claim, true).map_err(rule_err)
        }

        /// Wrap an already-open store (used by tests via a `TempStore`).
        pub fn new(store: FsStore) -> Self {
            Self {
                store,
                remote_runtime: None,
                orchestration_runtime: None,
                checkout: None,
                checkout_registry: checkout_registry(),
                host_sync_home: None,
                now: Box::new(default_now),
                mint: Box::new(Ulid::new),
            }
        }

        fn for_checkout(
            &self,
            store: FsStore,
            checkout: hotsheet_ticketing::checkouts::Checkout,
        ) -> Self {
            Self {
                checkout: Some(checkout),
                remote_runtime: self.remote_runtime.clone(),
                orchestration_runtime: self.orchestration_runtime.clone(),
                checkout_registry: self.checkout_registry.clone(),
                host_sync_home: self.host_sync_home.clone(),
                store,
                now: Box::new(default_now),
                mint: Box::new(Ulid::new),
            }
        }

        /// HS2-XYF4YT: add the provisional prerequisites of `claimed` to a claim answer,
        /// judged in the launched checkout, else in the one checkout linking this store.
        fn with_provisional(&self, mut answer: Value, claimed: &Ticket) -> Value {
            use hotsheet_coordination::provisional_claims::{
                ProvisionalContext, attach, claim_provisional,
            };
            if claimed.blocked_by.is_empty() {
                return answer;
            }
            let home = self.machine_home();
            let context = match &self.checkout {
                Some(checkout) => Some(ProvisionalContext::for_checkout(checkout, &home)),
                None => ProvisionalContext::for_store(self.store.root(), &home),
            };
            attach(
                &mut answer,
                claim_provisional(context.as_ref(), &self.store, claimed).as_ref(),
            );
            answer
        }

        /// After each tool call, ask the running host under `home` to sync every store this
        /// process committed to with a headless push, and report each store no host
        /// accepted as a local-only notice naming `hotsheet-cli sync` (HS2-4BG2QN,
        /// `docs/02-ticket-storage.md` §2.12). The serverless binary enables this. The
        /// recorded stores are process-wide, so library callers that share a process with
        /// other stores leave it off.
        #[must_use]
        pub fn with_host_sync_kick(mut self, home: PathBuf) -> Self {
            self.host_sync_home = Some(home);
            self
        }

        /// Resolve checkouts through this registry instead of `${HOTSHEET_HOME}`'s.
        #[must_use]
        pub fn with_checkout_registry(
            mut self,
            checkout_registry: hotsheet_ticketing::checkouts::CheckoutRegistry,
        ) -> Self {
            self.checkout_registry = checkout_registry;
            self
        }

        pub fn with_remote_runtime(mut self, runtime: hotsheet_remotes::RemoteRuntime) -> Self {
            self.remote_runtime = Some(Arc::new(runtime));
            self
        }

        fn remote_runtime(&self) -> Result<Arc<hotsheet_remotes::RemoteRuntime>, BackendError> {
            if let Some(runtime) = &self.remote_runtime {
                return Ok(Arc::clone(runtime));
            }
            let home = self
                .checkout_registry
                .path()
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .ok_or_else(|| BackendError {
                    status: Some(500),
                    message: "machine registry home is unavailable".into(),
                })?;
            Ok(Arc::new(hotsheet_remotes::RemoteRuntime::live(home)))
        }

        pub fn with_orchestration_runtime(
            mut self,
            runtime: hotsheet_orchestration::OrchestrationRuntime,
        ) -> Self {
            self.orchestration_runtime = Some(Arc::new(runtime));
            self
        }

        /// HS2-FMHH9Y: serve a resource-claim route from the machine home, with the same
        /// workflow the server routes call.
        fn resource_claim_request(
            &self,
            method: &str,
            path: &str,
            body: &Value,
        ) -> Result<Value, BackendError> {
            let home = self
                .checkout_registry
                .path()
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .ok_or_else(|| bad_request("machine registry home is unavailable"))?;
            hotsheet_resource_claims::ClaimService::new(home)
                .request(method, path, body)
                .map_err(resource_claim_tools::backend_error)
        }

        /// HS2-DJY6D4: serverless parity for `/checkouts/{reference}/resource-claims/...`. The
        /// checkout root is the project whose registry binds namespaces over the machine's, the
        /// same resolution as the server route and `hotsheet-cli resource --project`.
        fn checkout_resource_claim_request(
            &self,
            method: &str,
            reference: &str,
            path: &str,
            body: &Value,
        ) -> Result<Value, BackendError> {
            let reference = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            hotsheet_resource_claims::ClaimService::new(self.machine_home())
                .with_project(PathBuf::from(&checkout.root))
                .request(method, path, body)
                .map_err(resource_claim_tools::backend_error)
        }

        /// This machine's one provider configuration (HS2-7QPJ05), under the
        /// home that holds the injected checkout registry.
        fn provider_config(
            &self,
        ) -> Result<hotsheet_ticketing::ProviderConfigRegistry, hotsheet_ticketing::ProviderError>
        {
            let home = self
                .checkout_registry
                .path()
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .map_or_else(
                    hotsheet_ticketing::machine_home::hotsheet_home,
                    Path::to_path_buf,
                );
            hotsheet_ticketing::ProviderConfigRegistry::for_store_in(&home, self.store.root())
        }

        fn orchestration_request(
            &self,
            method: &str,
            path: &str,
            body: &Value,
        ) -> Result<Value, BackendError> {
            let home = self
                .checkout_registry
                .path()
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .ok_or_else(|| bad_request("machine registry home is unavailable"))?;
            if let Some(result) =
                hotsheet_orchestration::request_cleanup_now(home, method, path, body)
            {
                return result.map_err(orchestration_tools::backend_error);
            }
            if let Some(runtime) = &self.orchestration_runtime {
                return runtime
                    .request_now(method, path, body)
                    .map_err(orchestration_tools::backend_error);
            }
            // HS2-7QPJ05: this machine's one provider configuration.
            hotsheet_ticketing::ProviderConfigRegistry::for_store_in(home, self.store.root())
                .map_err(|error| {
                    hotsheet_ticketing::orchestration::OrchestrationError::Storage(
                        std::io::Error::other(error.to_string()),
                    )
                })
                .and_then(|providers| {
                    hotsheet_orchestration::OrchestrationRuntime::live(
                        home,
                        self.checkout_registry.clone(),
                        providers,
                    )
                })
                .and_then(|runtime| runtime.request_now(method, path, body))
                .map_err(orchestration_tools::backend_error)
        }

        /// Override the clock + minter (deterministic tests).
        pub fn with_mint(
            mut self,
            now: impl Fn() -> Timestamp + 'static,
            mint: impl Fn() -> Ulid + 'static,
        ) -> Self {
            self.now = Box::new(now);
            self.mint = Box::new(mint);
            self
        }

        fn resolve(&self, needle: &str) -> Result<Ticket, BackendError> {
            ops::resolve(&self.store, needle)
                .map_err(store_err)?
                .ok_or_else(|| not_found(needle))
        }

        /// Open the destination store for a copy/move — serverless, `to` is its path.
        fn open_dest(&self, body: &Value) -> Result<FsStore, BackendError> {
            let to = str_field(body, "to").ok_or_else(|| bad_request("'to' is required"))?;
            open_source(Path::new(&to))
        }

        fn api(&self, ticket: &Ticket) -> Result<Value, BackendError> {
            api_for_settings(&self.store, ticket, &self.settings())
        }

        fn settings(&self) -> Settings {
            self.checkout
                .as_ref()
                .map(hotsheet_ticketing::checkouts::Checkout::settings)
                .unwrap_or_else(|| Settings::new(self.store.root()))
        }

        fn machine_home(&self) -> PathBuf {
            self.checkout_registry
                .path()
                .parent()
                .map_or_else(hotsheet_home, Path::to_path_buf)
        }

        /// HS2-JZ7RG9: serverless parity for the provider process-claim routes. The checkout
        /// root is the project whose registry binds the connection, as the server resolves it.
        /// Afterwards this machine's claims on the ticket are reconciled, so a loss waits for
        /// its worker's `/claim-conflicts` read (there is no terminal to push to here).
        fn process_claim_request(
            &self,
            route: &hotsheet_resource_claims::ticket_claim_routes::TicketClaimRoute<'_>,
            serve: impl FnOnce(
                &hotsheet_resource_claims::ticket_claims::TicketClaims,
                &str,
                &str,
            ) -> Result<
                Value,
                hotsheet_resource_claims::ticket_claims::TicketClaimError,
            >,
        ) -> Result<Value, BackendError> {
            let reference = decode_checkout_reference(route.checkout)?;
            let connection = decode_checkout_reference(route.connection)?;
            let native_id = decode_checkout_reference(route.native_id)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            let claims = hotsheet_resource_claims::ticket_claims::TicketClaims::open(
                &self.machine_home(),
                Some(Path::new(&checkout.root)),
            );
            let answer = serve(&claims, &connection, &native_id);
            let _ = claims.reconcile(&connection, &native_id); // reason: best effort; the answer stands
            answer.map_err(|error| BackendError {
                status: Some(hotsheet_resource_claims::ticket_claim_routes::http_status(
                    &error,
                )),
                message: format!("{}: {error}", error.code()),
            })
        }

        /// HS2-AV80C4: serverless parity for `POST /checkouts/{reference}/claim-next`.
        fn claim_checkout_next(
            &self,
            reference: &str,
            body: &Value,
        ) -> Result<Value, BackendError> {
            let reference = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            let stores = checkout
                .claim_next_sources()
                .map_err(|message| BackendError {
                    status: Some(409),
                    message,
                })?
                .into_iter()
                .map(|source| open_source(Path::new(&source.locator)))
                .collect::<Result<Vec<_>, _>>()?;
            let scope = claim_next_scope(body, Path::new(&checkout.root))?
                .with_focus(checkout.settings().milestone_focus().map_err(focus_error)?);
            let now = (self.now)();
            let lease = now.plus_minutes(lease_minutes(body)?);
            let worker = claim_worker(body)?;
            let label = str_field(body, "label");
            let eta = claim_eta(body, &now)?;
            let actor = claim_note_actor(body)?;
            // Deliver the claim's ticket transition like a direct-to-disk CLI write.
            let home = hotsheet_home();
            let watches = stores
                .iter()
                .map(|store| Watch::before(&home, store.root()))
                .collect::<Vec<_>>();
            let claimed = ops::claim_next_across_for(
                &stores.iter().collect::<Vec<_>>(),
                &now,
                lease,
                &worker,
                label,
                eta,
                &scope,
                actor.as_ref(),
            )
            .map_err(store_err)?;
            let Some((index, ticket)) = claimed else {
                return Ok(Value::Null);
            };
            if let Some(watch) = watches.into_iter().nth(index).flatten() {
                watch.after();
            }
            let backend = self.for_checkout(stores[index].clone(), checkout);
            let answer = backend.api(&ticket)?;
            Ok(backend.with_provisional(answer, &ticket))
        }

        /// The stores a group route addresses, the project registry (a checkout only),
        /// and its action tail, or `None` when `path` is not a group route.
        /// Deletion is checkout-only. A checkout is one namespace across its Git
        /// stores, named by its registry, as on the server
        /// (HS2-PDSHNN, HS2-9KZSD4).
        fn group_scope<'p>(&self, path: &'p str) -> Result<Option<GroupScope<'p>>, BackendError> {
            let tail = |rest: &'p str| {
                matches!(rest, "" | "/rename" | "/ungroup" | "/merge" | "/migrate").then_some(rest)
            };
            if let Some(rest) = path.strip_prefix("/groups").and_then(tail) {
                return Ok(Some((vec![self.store.clone()], None, rest)));
            }
            if let Some((reference, rest)) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.split_once("/groups"))
                && let Some(rest) = tail(rest).or_else(|| (rest == "/delete").then_some(rest))
            {
                let (checkout, stores) = self.checkout_context(reference, false)?;
                let registry = hotsheet_ticketing::groups::GroupRegistry::for_checkout(Path::new(
                    &checkout.root,
                ));
                return Ok(Some((stores, Some(registry), rest)));
            }
            if let Some((connection, rest)) = path
                .strip_prefix("/providers/")
                .and_then(|rest| rest.split_once("/groups"))
                && let Some(rest) = tail(rest)
            {
                if connection != hotsheet_ticketing::git_connection_id(&self.store) {
                    return Err(BackendError {
                        status: Some(409),
                        message: format!(
                            "provider connection '{connection}' is not available in the serverless MCP backend"
                        ),
                    });
                }
                return Ok(Some((vec![self.store.clone()], None, rest)));
            }
            Ok(None)
        }

        /// The milestone routes (HS2-9PYNCN, HS2-A820C1), served from the checkout's registry
        /// and its stores' files exactly as the server's `routes::milestones` does:
        /// `GET|POST /checkouts/{reference}/milestones`, `GET|PATCH|DELETE …/{milestone}`, and
        /// `POST …/{milestone}/close|reopen|move-open`. `None` when `path` is not a milestone
        /// route.
        fn milestones_request(
            &self,
            method: &str,
            path: &str,
            query: &[(String, String)],
            body: &Value,
        ) -> Option<Result<Value, BackendError>> {
            use hotsheet_ticketing::milestone_project::{
                self as project, MilestoneOpError, MilestoneWriteResult, ProjectMembers,
                RollupClock,
            };
            use hotsheet_ticketing::milestones::{
                CloseReason, MilestoneEdit, MilestoneRegistry, MilestoneWrite,
            };
            let (reference, rest) = path
                .strip_prefix("/checkouts/")?
                .split_once("/milestones")?;
            let rest = rest.strip_prefix('/').unwrap_or(rest);
            let mut parts = rest.split('/').filter(|part| !part.is_empty());
            let (milestone, verb) = (parts.next(), parts.next());
            if parts.next().is_some()
                || !matches!(
                    verb,
                    None | Some("close" | "reopen" | "move-open" | "commits")
                )
            {
                return None;
            }
            Some((|| {
                let (checkout, stores) = self.checkout_context(reference, false)?;
                let registry = MilestoneRegistry::for_checkout(Path::new(&checkout.root));
                let store_refs: Vec<&FsStore> = stores.iter().collect();
                let members = || ProjectMembers::scan(&store_refs);
                let settings = checkout.settings();
                let zone = hotsheet_ticketing::project_time_zone::project_time_zone(&settings)
                    .unwrap_or_else(|_| {
                        hotsheet_ticketing::project_time_zone::ProjectTimeZone::utc()
                    });
                let thresholds = settings.milestone_rollup_thresholds().unwrap_or_default();
                let mut clock = RollupClock::now(zone, thresholds);
                if let Some(home) = self.checkout_registry.path().parent() {
                    clock = clock.with_checkout_gates(home, &self.checkout_registry, &checkout.id);
                }
                let write = |write: MilestoneWrite| {
                    Ok(to_value(&MilestoneWriteResult::of(
                        write,
                        &members(),
                        &clock,
                    )))
                };
                let op_err = |error: MilestoneOpError| match error {
                    MilestoneOpError::Milestone(error) => milestone_err(error),
                    MilestoneOpError::Store(error) => store_err(error),
                    error @ MilestoneOpError::SourcesUnavailable(_) => BackendError {
                        status: Some(503),
                        message: error.to_string(),
                    },
                };
                let resolve = |milestone: &str| -> Result<String, BackendError> {
                    let milestone = decode_checkout_reference(milestone)?;
                    Ok(registry.resolve(&milestone).map_err(milestone_err)?.id)
                };
                if method != "GET" {
                    body_actor(body)?;
                }
                let text = |key: &str| -> Result<Option<String>, BackendError> {
                    match body.get(key) {
                        None | Some(Value::Null) => Ok(None),
                        Some(Value::String(text)) => Ok(Some(text.clone())),
                        Some(_) => Err(bad_request(format!("{key} must be a string"))),
                    }
                };
                let patch = |key: &str| -> Result<Option<Option<String>>, BackendError> {
                    match body.get(key) {
                        None => Ok(None),
                        Some(Value::Null) => Ok(Some(None)),
                        Some(Value::String(text)) => Ok(Some(Some(text.clone()))),
                        Some(_) => Err(bad_request(format!("{key} must be a string or null"))),
                    }
                };
                match (method, milestone, verb) {
                    ("GET", None, None) => {
                        let all = query
                            .iter()
                            .any(|(key, value)| key == "all" && value == "true");
                        project::listing(Some(&registry), all, &members(), &clock)
                            .map(|listing| to_value(&listing))
                            .map_err(milestone_err)
                    }
                    ("POST", None, None) => {
                        let title =
                            text("title")?.ok_or_else(|| bad_request("title is required"))?;
                        let milestone = registry
                            .create_with_branch(
                                &title,
                                text("description")?.as_deref(),
                                text("due_on")?.as_deref(),
                                text("integration_branch")?.as_deref(),
                            )
                            .map_err(milestone_err)?;
                        write(MilestoneWrite {
                            milestone,
                            changed: true,
                        })
                    }
                    ("GET", Some(milestone), None) => {
                        let milestone = decode_checkout_reference(milestone)?;
                        project::show(Some(&registry), &members(), &milestone, &clock)
                            .map(|summary| to_value(&summary))
                            .map_err(milestone_err)
                    }
                    ("GET", Some(milestone), Some("commits")) => {
                        use hotsheet_ticketing::milestone_git::{
                            MilestoneGitError, milestone_commit_page,
                        };
                        let page_param = |key: &str, default| {
                            query.iter().find(|(name, _)| name == key).map_or(
                                Ok(default),
                                |(_, value)| {
                                    value.parse::<usize>().map_err(|_| {
                                        bad_request(format!("{key} must be a nonnegative integer"))
                                    })
                                },
                            )
                        };
                        let members = members();
                        let name = decode_checkout_reference(milestone)?;
                        let id = project::find(Some(&registry), &members, &name)
                            .map_err(milestone_err)?
                            .id;
                        milestone_commit_page(
                            registry.checkout_root(),
                            &members,
                            &id,
                            page_param("cursor", 0)?,
                            page_param("limit", 50)?,
                        )
                        .map(|page| to_value(&page))
                        .map_err(|error| BackendError {
                            status: Some(match error {
                                MilestoneGitError::NotRepository => 422,
                                MilestoneGitError::Git(_) => 500,
                            }),
                            message: error.to_string(),
                        })
                    }
                    ("PATCH", Some(milestone), None) => {
                        let edit = MilestoneEdit {
                            title: text("title")?,
                            description: patch("description")?,
                            due_on: patch("due_on")?,
                        };
                        let id = resolve(milestone)?;
                        let branch = patch("integration_branch")?;
                        write(
                            registry
                                .edit_with_branch(
                                    &id,
                                    &edit,
                                    branch.as_ref().map(|name| name.as_deref()),
                                )
                                .map_err(milestone_err)?,
                        )
                    }
                    ("DELETE", Some(milestone), None) => {
                        let milestone = decode_checkout_reference(milestone)?;
                        project::delete_milestone(
                            Some(&registry),
                            &store_refs,
                            &members(),
                            &milestone,
                        )
                        .map(|outcome| to_value(&outcome))
                        .map_err(op_err)
                    }
                    ("POST", Some(milestone), Some("move-open")) => {
                        let milestone = decode_checkout_reference(milestone)?;
                        let to = text("to")?.ok_or_else(|| bad_request("to is required"))?;
                        project::move_open_members(
                            Some(&registry),
                            &store_refs,
                            &members(),
                            &milestone,
                            &to,
                        )
                        .map(|outcome| to_value(&outcome))
                        .map_err(op_err)
                    }
                    ("POST", Some(milestone), Some("close")) => {
                        let reason = text("reason")?
                            .map(|reason| CloseReason::parse(&reason))
                            .transpose()
                            .map_err(milestone_err)?
                            .unwrap_or_default();
                        let id = resolve(milestone)?;
                        write(registry.close(&id, reason).map_err(milestone_err)?)
                    }
                    ("POST", Some(milestone), Some("reopen")) => {
                        let id = resolve(milestone)?;
                        write(registry.reopen(&id).map_err(milestone_err)?)
                    }
                    _ => Err(BackendError {
                        status: Some(405),
                        message: format!("{method} is not supported on {path}"),
                    }),
                }
            })())
        }

        /// The launched checkout's milestone registry, when this backend serves a project.
        fn milestone_registry(&self) -> Option<hotsheet_ticketing::milestones::MilestoneRegistry> {
            self.checkout.as_ref().map(|checkout| {
                hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(Path::new(
                    &checkout.root,
                ))
            })
        }

        /// The `milestone` field of a create or update body, resolved to the id to store: an
        /// id or (with a checkout) a title of a listed milestone; without one, ids only
        /// (HS2-A820C1). Never creates a milestone.
        fn milestone_change(&self, body: &Value) -> Result<Option<Option<String>>, BackendError> {
            let change = match body.get("milestone") {
                None => return Ok(None),
                Some(Value::Null) => return Ok(Some(None)),
                Some(Value::String(input)) => Some(Some(input.clone())),
                Some(_) => return Err(bad_request("milestone must be a string or null")),
            };
            hotsheet_ticketing::milestone_project::resolve_link(
                self.milestone_registry().as_ref(),
                change,
            )
            .map_err(milestone_err)
        }

        /// The `due_on` field of a create or update body: a date, null to clear, or absent.
        fn due_on_change(body: &Value) -> Result<Option<Option<String>>, BackendError> {
            match body.get("due_on") {
                None => Ok(None),
                Some(Value::Null) => Ok(Some(None)),
                Some(Value::String(date)) if date.trim().is_empty() => Ok(Some(None)),
                Some(Value::String(date)) => Ok(Some(Some(date.clone()))),
                Some(_) => Err(bad_request("due_on must be a string or null")),
            }
        }

        /// Resolve a query's `milestone` filter to registry ids and its `due_before` bound to
        /// the open milestones due by then, through the checkout's registry (HS2-A820C1).
        fn resolve_milestone_filter(
            q: &mut TicketQuery,
            checkout: Option<&hotsheet_ticketing::checkouts::Checkout>,
        ) {
            let registry = checkout.map(|checkout| {
                hotsheet_ticketing::milestones::MilestoneRegistry::for_checkout(Path::new(
                    &checkout.root,
                ))
            });
            // The parsed query holds the raw `milestone` text until it is resolved here.
            if let Some([input]) = q.milestone_ids.as_deref() {
                q.milestone_ids = Some(hotsheet_ticketing::milestone_project::filter_ids(
                    registry.as_ref(),
                    input,
                ));
            }
            if let Some(date) = q.due_before.clone() {
                // Trimmed as the server resolves it (HS2-B7JY3E), so both hash one query.
                q.due_milestone_ids = hotsheet_ticketing::milestone_project::due_milestone_ids(
                    registry.as_ref(),
                    date.trim(),
                );
            }
        }

        /// The launched checkout's group registry, when this backend serves a project.
        fn group_registry(&self) -> Option<hotsheet_ticketing::groups::GroupRegistry> {
            self.checkout.as_ref().map(|checkout| {
                hotsheet_ticketing::groups::GroupRegistry::for_checkout(Path::new(&checkout.root))
            })
        }

        /// Add the ids a project's registry gives a typed `group` filter (HS2-9KZSD4).
        fn resolve_group_filter(
            q: &mut TicketQuery,
            checkout: Option<&hotsheet_ticketing::checkouts::Checkout>,
        ) {
            let (Some(input), Some(checkout)) = (q.group.as_deref(), checkout) else {
                return;
            };
            let Some(key) = hotsheet_model::group_key_of_input(input) else {
                return;
            };
            let names =
                hotsheet_ticketing::groups::GroupRegistry::for_checkout(Path::new(&checkout.root))
                    .names()
                    .unwrap_or_default();
            q.group_ids = names
                .into_iter()
                .filter(|(_, name)| hotsheet_model::group_key(name) == key)
                .map(|(id, _)| id)
                .collect();
        }

        /// The `group` field of a create or update body, validated and resolved to the
        /// value to store: an id as is, a name through the launched checkout's registry
        /// (created when new). With no checkout a name is refused (HS2-9KZSD4).
        fn group_change(&self, body: &Value) -> Result<Option<Option<String>>, BackendError> {
            let change = match body.get("group") {
                None => return Ok(None),
                Some(Value::Null) => return Ok(Some(None)),
                Some(Value::String(name)) => Some(Some(name.clone())),
                Some(_) => return Err(bad_request("group must be a string or null")),
            };
            // HS2-00K0M0: an id the registry does not name must already be in use in the
            // project; HS2-2X9JBN: in any Git store the checkout links, not only the one
            // holding this ticket. A linked store that cannot be opened is an error.
            hotsheet_ticketing::groups::resolve_group_change(
                self.group_registry().as_ref(),
                change,
                |id| {
                    let directory = match &self.checkout {
                        Some(checkout) => {
                            let stores = checkout
                                .stores
                                .iter()
                                .map(FsStore::open)
                                .collect::<Result<Vec<_>, _>>()?;
                            hotsheet_ticketing::groups::GroupDirectory::scan_all(&stores)?
                        }
                        None => hotsheet_ticketing::groups::GroupDirectory::scan(&self.store)?,
                    };
                    Ok(directory.uses(id))
                },
            )
            .map_err(group_err)
        }

        /// The checkout and its opened git stores. A checkout-wide listing also accepts a
        /// checkout whose only sources are hosted providers, so it can name them as
        /// omitted instead of failing (HS2-DX78E7).
        fn checkout_context(
            &self,
            reference: &str,
            listing: bool,
        ) -> Result<(hotsheet_ticketing::checkouts::Checkout, Vec<FsStore>), BackendError> {
            let reference = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            let external_only = listing
                && checkout
                    .sources
                    .iter()
                    .any(|source| source.is_external_provider());
            if checkout.stores.is_empty() && !external_only {
                return Err(bad_request("checkout has no linked ticket stores"));
            }
            let stores = if listing {
                hotsheet_ticketing::store_git::open_admitted_checkout_sources(&checkout.stores)
                    .map_err(store_err)?
            } else {
                checkout
                    .stores
                    .iter()
                    .map(|p| open_source(Path::new(p)))
                    .collect::<Result<Vec<_>, _>>()?
            };
            Ok((checkout, stores))
        }

        /// HS2-ZD72B0: the checkout-wide note-doctor sweep, as the server's
        /// `/checkouts/{reference}/note-doctor` answers it: each linked Git store's open
        /// tickets are read by file scan; other providers are listed as unsupported.
        fn checkout_note_doctor(
            &self,
            reference: &str,
            query: &[(String, String)],
        ) -> Result<Value, BackendError> {
            let finding = query
                .iter()
                .find(|(key, _)| key == "finding")
                .map(|(_, value)| value.as_str());
            let reference = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            hotsheet_ticketing::note_doctor_checkout::sweep_checkout_notes(
                &checkout.id,
                &checkout.sources,
                finding,
                |source| {
                    let store = open_source(Path::new(&source.locator))
                        .map_err(|_| "linked Git store is unavailable".to_owned())?;
                    ops::query(
                        &store,
                        &TicketQuery {
                            open_only: true,
                            ..Default::default()
                        },
                    )
                    .map_err(|error| format!("linked Git store could not be read: {error}"))
                },
            )
            .map(|sweep| to_value(&sweep))
            .map_err(|error| bad_request(error.to_string()))
        }

        /// HS2-7J2ZSE: provisional readiness over the shared library, as the server's
        /// `/checkouts/{reference}/speculation/...` routes answer it.
        fn speculation(
            &self,
            method: &str,
            reference: &str,
            operation: &str,
            mut body: Value,
        ) -> Result<Value, BackendError> {
            use hotsheet_coordination::speculation_api as api;
            let decoded = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&decoded)
                .map_err(checkout_err)?;
            let failed = |error: hotsheet_coordination::CoordinationError| BackendError {
                status: Some(409),
                message: error.to_string(),
            };
            if operation == "policy" {
                let change: api::PolicyChange = if method == "PUT" {
                    serde_json::from_value(body).map_err(|error| bad_request(error.to_string()))?
                } else {
                    api::PolicyChange::default()
                };
                return api::speculation_policy(Path::new(&checkout.root), &change)
                    .map(|policy| to_value(&policy))
                    .map_err(failed);
            }
            let object = body
                .as_object_mut()
                .ok_or_else(|| bad_request("a JSON object is required"))?;
            let connection = object
                .remove("connection_id")
                .and_then(|value| value.as_str().map(str::to_owned))
                .or_else(|| checkout.default_source.clone())
                .or_else(|| {
                    let git: Vec<_> = checkout
                        .sources
                        .iter()
                        .filter(|source| source.is_native_store())
                        .collect();
                    (git.len() == 1).then(|| git[0].connection_id.clone())
                })
                .ok_or_else(|| bad_request("select a linked Git source with connection_id"))?;
            let actor = object
                .remove("actor_id")
                .and_then(|value| value.as_str().map(str::to_owned));
            let allowed = match method {
                "GET" => matches!(operation, "status" | "explain"),
                "POST" => matches!(operation, "result" | "sync" | "rebase" | "reopen"),
                _ => false,
            };
            if !allowed {
                return Err(bad_request("unsupported provisional readiness request"));
            }
            object.insert("operation".into(), operation.into());
            let request: api::SpeculationRequest =
                serde_json::from_value(body).map_err(|error| bad_request(error.to_string()))?;
            let coordinator = self.worker_plan_coordinator(reference, &connection)?;
            let store = checkout
                .verified_git_source(&connection)
                .map_err(checkout_err)?;
            api::speculation_request(
                &coordinator,
                Path::new(&checkout.root),
                Some(&store),
                request,
                actor.as_deref(),
                api::MAX_HTTP_SYNC_WAIT_MS,
                OffsetDateTime::now_utc().unix_timestamp(),
            )
            .map_err(failed)
        }

        fn worker_plan_coordinator(
            &self,
            reference: &str,
            source_id: &str,
        ) -> Result<hotsheet_coordination::Coordinator, BackendError> {
            let reference = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            let source = checkout.source(source_id).ok_or_else(|| {
                worker_coordination_error(CoordinationError::NotFound(
                    "source is not linked to this checkout".into(),
                ))
            })?;
            if source.is_external_provider() {
                return Err(worker_coordination_error(
                    CoordinationError::UnsupportedSource(
                        "worker planning is unavailable for this source".into(),
                    ),
                ));
            }
            let store = checkout
                .verified_git_source(source_id)
                .map_err(checkout_err)?;
            let registry_home = self
                .checkout_registry
                .path()
                .parent()
                .ok_or_else(|| bad_request("invalid checkout registry path"))?
                .to_path_buf();
            hotsheet_coordination::Coordinator::open_with_registry_home(
                Path::new(&checkout.root),
                store.root(),
                registry_home,
            )
            .map_err(worker_coordination_error)
        }
    }

    impl CoreBackend {
        /// The hosted-provider sources the server would merge into this checkout read,
        /// selected by the server's own rule (HS2-DX78E7). Serverless `--path` has no
        /// trusted credential broker (`docs/16-external-sync-interface.md` §16.8.1), so
        /// every one of them is omitted and named rather than silently skipped. An
        /// unreadable connection registry counts a source as enabled, so it is reported
        /// as omitted instead of hiding it.
        fn omitted_external_sources<'a>(
            &self,
            checkout: &'a hotsheet_ticketing::checkouts::Checkout,
            query: &[(String, String)],
        ) -> Result<Vec<&'a hotsheet_ticketing::checkouts::TicketSource>, BackendError> {
            let source = query
                .iter()
                .find(|(key, _)| key == "source")
                .map(|(_, value)| value.as_str());
            if source.is_some_and(|source| source.is_external_provider()) {
                return Err(bad_request("source must be git"));
            }
            // HS2-7QPJ05: this machine's one provider configuration.
            let registry = self.provider_config().ok();
            hotsheet_ticketing::checkout_page::merged_external_sources(
                checkout,
                source.is_some(),
                |id| {
                    Ok::<_, std::convert::Infallible>(
                        registry
                            .as_ref()
                            .is_some_and(|registry| registry.disabled(id).unwrap_or(false)),
                    )
                },
            )
            .map_err(|never| match never {})
        }

        /// One bounded checkout page over file scans (HS2-JVF20F): the same shared value-
        /// keyset merge, cursor codec, and `{items, next_cursor, counts}` envelope the server
        /// returns, so a serverless agent can page a whole checkout. The source set
        /// includes the checkout's hosted providers under their `provider:{connection id}`
        /// keys, exactly as on the server, so cursors interchange; each hosted source is
        /// read as exhausted and named in `source_errors`, and `counts` cover only the git
        /// stores, as the server reports a failed source (HS2-DX78E7).
        fn checkout_page(
            &self,
            checkout: &hotsheet_ticketing::checkouts::Checkout,
            stores: &[FsStore],
            query: &[(String, String)],
        ) -> Result<Value, BackendError> {
            use hotsheet_ticketing::checkout_order::{
                self, AfterKey, CHECKOUT_READ_MAX_ROWS, MergeKey,
            };
            use hotsheet_ticketing::checkout_page;
            let get = |key: &str| {
                query
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.as_str())
            };
            let page_size = match get("page_size") {
                None => return Err(bad_request("cursor requires page_size")),
                Some(raw) => raw
                    .parse::<usize>()
                    .ok()
                    .filter(|size| (1..=CHECKOUT_READ_MAX_ROWS).contains(size))
                    .ok_or_else(|| {
                        bad_request(format!(
                            "page_size must be between 1 and {CHECKOUT_READ_MAX_ROWS}"
                        ))
                    })?,
            };
            // HS2-B7JY3E: the cursor's filter fingerprint covers the resolved query, as on
            // the server: group and milestone names, and a due bound, become the ids the
            // checkout's registries give them before hashing, so a cursor continues on
            // either backend.
            let mut order = build_query(query, self.store.root())?;
            Self::resolve_group_filter(&mut order, Some(checkout));
            Self::resolve_milestone_filter(&mut order, Some(checkout));
            let filters = checkout_page::filter_fingerprint(&order, None);
            let connections = stores
                .iter()
                .map(hotsheet_ticketing::git_connection_id)
                .collect::<Vec<_>>();
            let external = self.omitted_external_sources(checkout, query)?;
            let source_keys = connections
                .iter()
                .map(|connection| checkout_page::git_source_key(connection))
                .chain(
                    external
                        .iter()
                        .map(|source| checkout_page::provider_source_key(&source.connection_id)),
                )
                .collect::<Vec<_>>();
            // Validate the cursor before paying for counts.
            checkout_page::decode_cursor(
                get("cursor"),
                &source_keys,
                order.sort,
                order.descending,
                &filters,
            )?;
            let now = OffsetDateTime::now_utc();
            let now_text = now
                .format(&time::format_description::well_known::Rfc3339)
                .map_err(|error| bad_request(error.to_string()))?;
            let day_starts = checkout_page::completion_day_starts(get("summary_days"), now)?;
            let with_counts = checkout_page::wants_counts(get("counts"))?;
            let mut counts = checkout_page::CheckoutTicketCounts::for_days(&day_starts);
            for (store, connection) in stores.iter().zip(&connections).filter(|_| with_counts) {
                // The same per-source key as the server's counts (HS2-AP1ZCS).
                let source = store
                    .metadata()
                    .ok()
                    .and_then(|metadata| metadata.instance_id)
                    .map_or_else(
                        || format!("store:{connection}"),
                        |instance| format!("instance:{instance}"),
                    );
                counts.add_source(
                    source,
                    GitProvider::new(connection.clone(), store.clone())
                        .summary(&now_text, &day_starts)
                        .map_err(|error| bad_request(error.to_string()))?,
                );
            }
            let compact = wants_compact(query);
            let fields = query_fields(query)?;
            let contexts = auto_context::effective(&checkout.settings())
                .map_err(|e| bad_request(e.to_string()))?;
            let fetch = |request: checkout_page::SourceFetch<'_>| {
                let Some(store) = stores.get(request.source) else {
                    // A hosted source: unreadable here, so it contributes no rows.
                    return Ok(checkout_page::SourceBatch {
                        exhausted: true,
                        ..Default::default()
                    });
                };
                let connection = &connections[request.source];
                let mut source_query = build_query(query, store.root())?;
                Self::resolve_group_filter(&mut source_query, Some(checkout));
                Self::resolve_milestone_filter(&mut source_query, Some(checkout));
                source_query.limit = None;
                source_query.page_after = None;
                source_query.after_key = request.after.cloned().map(|key| AfterKey {
                    key,
                    connection_id: connection.clone(),
                });
                // A file scan sorts by its own order; re-sort by the shared checkout order
                // (ASCII title folding, qualified tiebreakers) before cutting the batch.
                let mut rows = ops::query(store, &source_query)
                    .map_err(store_err)?
                    .iter()
                    .map(|ticket| {
                        let mut row = if compact {
                            TicketRow::compact(ticket)
                        } else {
                            TicketRow::from(ticket)
                        };
                        row.set_connection(connection);
                        (MergeKey::from_row(&row), row)
                    })
                    .collect::<Vec<_>>();
                rows.sort_by(|(left, _), (right, _)| {
                    checkout_order::compare(left, right, order.sort, order.descending)
                });
                let exhausted = rows.len() <= request.want;
                let store_path = store.root().to_string_lossy().into_owned();
                let rows = rows
                    .into_iter()
                    .take(request.want)
                    .map(|(key, mut row)| {
                        row.add_auto_context(&contexts);
                        let mut value = to_value(&row);
                        hotsheet_ticketing::wire::project_fields(
                            std::slice::from_mut(&mut value),
                            &fields,
                        );
                        if let Some(object) = value.as_object_mut() {
                            object.insert("store".into(), Value::String(store_path.clone()));
                        }
                        checkout_page::SourceRow {
                            key,
                            resume: None,
                            value: Some(value),
                        }
                    })
                    .collect();
                Ok::<_, BackendError>(checkout_page::SourceBatch {
                    rows,
                    exhausted,
                    ..Default::default()
                })
            };
            let page = checkout_page::merge_page(
                &source_keys,
                get("cursor"),
                order.sort,
                order.descending,
                &filters,
                page_size,
                fetch,
            )?;
            Ok(to_value(&checkout_page::CheckoutTicketPage {
                items: page.items,
                next_cursor: page.next_cursor,
                counts: with_counts.then_some(counts),
                source_errors: Self::omitted_source_errors(&external),
            }))
        }

        /// The `source_errors` entries naming each hosted source a serverless read omits,
        /// shared by paged and unpaged checkout reads (HS2-C1E8Q4).
        fn omitted_source_errors(
            external: &[&hotsheet_ticketing::checkouts::TicketSource],
        ) -> Vec<String> {
            external
                .iter()
                .map(|source| {
                    hotsheet_ticketing::checkout_page::source_error(
                        &source.connection_id,
                        crate::SERVERLESS_HOSTED_SOURCE_UNAVAILABLE,
                    )
                })
                .collect()
        }
    }

    impl CoreBackend {
        /// This store's rows for `q` (a file scan, capped only by `q.limit`), compact
        /// unless `compact=false`, with the optional `fields=` projection (HS2-GY3GWT).
        fn store_rows(
            &self,
            q: &TicketQuery,
            query: &[(String, String)],
        ) -> Result<Vec<Value>, BackendError> {
            let compact = wants_compact(query);
            let contexts = auto_context::effective(&self.settings())
                .map_err(|e| bad_request(e.to_string()))?;
            let connection = hotsheet_ticketing::git_connection_id(&self.store);
            let rows: Vec<TicketRow> = ops::query(&self.store, q)
                .map_err(store_err)?
                .iter()
                .map(|t| {
                    let mut row = if compact {
                        TicketRow::compact(t)
                    } else {
                        TicketRow::from(t)
                    };
                    row.add_auto_context(&contexts);
                    row.set_connection(&connection);
                    row
                })
                .collect();
            let fields = query_fields(query)?;
            let mut vals: Vec<Value> = rows.iter().map(to_value).collect();
            hotsheet_ticketing::wire::project_fields(&mut vals, &fields);
            Ok(vals)
        }
    }

    impl From<hotsheet_ticketing::checkout_page::CheckoutPageError> for BackendError {
        fn from(error: hotsheet_ticketing::checkout_page::CheckoutPageError) -> Self {
            use hotsheet_ticketing::checkout_page::CheckoutPageError;
            let status = match error {
                CheckoutPageError::StaleCursor
                | CheckoutPageError::InvalidCursor
                | CheckoutPageError::InvalidSummaryDays
                | CheckoutPageError::InvalidCounts => 400,
                CheckoutPageError::NonAdvancing | CheckoutPageError::Internal(_) => 500,
            };
            BackendError {
                status: Some(status),
                message: error.to_string(),
            }
        }
    }

    type ReportBounds = (
        Option<hotsheet_model::Timestamp>,
        Option<hotsheet_model::Timestamp>,
    );

    /// The server's `since`/`until` parsing for the phase report: a bad bound is a 400.
    fn phase_report_bounds(query: &[(String, String)]) -> Result<ReportBounds, BackendError> {
        let bound = |name: &str| {
            query
                .iter()
                .find(|(key, value)| key == name && !value.is_empty())
                .map(|(_, raw)| hotsheet_ticketing::phase_report::parse_report_bound(name, raw))
                .transpose()
                .map_err(|error| BackendError {
                    status: Some(400),
                    message: error.to_string(),
                })
        };
        Ok((bound("since")?, bound("until")?))
    }

    fn phase_report_of(
        tickets: &[hotsheet_model::Ticket],
        (since, until): &ReportBounds,
    ) -> hotsheet_ticketing::phase_report::PhaseReport {
        hotsheet_ticketing::phase_report::phase_report(
            tickets,
            since.as_ref(),
            until.as_ref(),
            time::OffsetDateTime::now_utc(),
        )
    }

    impl Backend for CoreBackend {
        fn machine_local(&self) -> bool {
            true
        }
        fn after_tool_call(&self) -> Vec<String> {
            let Some(home) = &self.host_sync_home else {
                return Vec::new();
            };
            let stores = hotsheet_ticketing::take_headless_published_stores();
            if stores.is_empty() {
                return Vec::new();
            }
            hotsheet_launch::sync_kick::kick_after_writes(home, stores)
        }
        fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, BackendError> {
            // HS2-DJY6D4: first, so a namespace named like another checkout route (`jobs`)
            // still reaches the claim workflow.
            if let Some((reference, claim_path)) = hotsheet_resource_claims::checkout_path(path) {
                return self.checkout_resource_claim_request(
                    "GET",
                    reference,
                    claim_path,
                    &Value::Null,
                );
            }
            if path == feature_tools::PATH {
                let settings = Settings::with_global_home(self.store.root(), self.machine_home());
                return feature_tools::read(&settings);
            }
            if crate::is_provider_outbox_path(path) {
                return self.forward_outbox("GET", path, &Value::Null);
            }
            if let Some(result) = crate::job_tools::local_request(
                &self.checkout_registry,
                "GET",
                path,
                query,
                &Value::Null,
            ) {
                return result;
            }
            if path == "/host-health/provider-usage" {
                let unavailable = || BackendError {
                    status: Some(503),
                    message: "provider usage needs a running Hot Sheet host".into(),
                };
                let home = self.host_sync_home.as_ref().ok_or_else(unavailable)?;
                let instance = hotsheet_remotes::local_host::discover_local_host(
                    self.store.root(),
                    home,
                    hotsheet_remotes::local_host::HostScope::Machine,
                )
                .map_err(|_| unavailable())?;
                return crate::HttpBackend::new(instance.url, instance.secret.into_inner())
                    .get(path, &[]);
            }
            if let Some((reference, operation)) = crate::speculation_path(path) {
                let mut body = serde_json::Map::new();
                for (key, value) in query {
                    body.insert(key.clone(), value.clone().into());
                }
                return self.speculation("GET", reference, operation, Value::Object(body));
            }
            if is_path(path) {
                return self.orchestration_request("GET", path, &Value::Null);
            }
            if hotsheet_resource_claims::is_path(path) {
                return self.resource_claim_request("GET", path, &Value::Null);
            }
            if remote_tools::is_registry_path(path) {
                return self
                    .remote_runtime()?
                    .request("GET", path, &serde_json::Value::Null)
                    .map_err(remote_tools::backend_error);
            }
            if path.starts_with("/checkouts/") && path.ends_with("/advisory-claim") {
                return Err(BackendError {
                    status: Some(409),
                    message: "external advisory claims require a running Hot Sheet server in serverless MCP mode".into(),
                });
            }
            if let Some(route) = hotsheet_resource_claims::ticket_claim_routes::route(path)
                && route.action.is_none()
            {
                let worker = query
                    .iter()
                    .find(|(key, _)| key == "worker")
                    .map(|(_, value)| value.as_str());
                return self.process_claim_request(&route, |claims, connection, native| {
                    hotsheet_resource_claims::ticket_claim_routes::status(
                        claims, connection, native, worker,
                    )
                });
            }
            if path == "/providers" {
                // The machine bootstrap anchor is not a ticket provider (HS2-726EXJ).
                if hotsheet_ticketing::store_git::is_machine_anchor(self.store.root()) {
                    return Ok(to_value(
                        &Vec::<hotsheet_ticketing::ProviderDescriptor>::new(),
                    ));
                }
                let descriptor = hotsheet_ticketing::GitProvider::new(
                    hotsheet_ticketing::git_connection_id(&self.store),
                    self.store.clone(),
                )
                .with_default(true)
                .descriptor();
                return Ok(to_value(&vec![descriptor]));
            }
            if path == "/checkouts" {
                return self
                    .checkout_registry
                    .list()
                    .map(|v| to_value(&v))
                    .map_err(checkout_err);
            }
            // Milestones (HS2-9PYNCN): the server's checkout-scoped milestone routes.
            if let Some(answer) = self.milestones_request("GET", path, query, &Value::Null) {
                return answer;
            }
            // Ticket groups (HS2-PDSHNN, HS2-9KZSD4): the server's `GET …/groups` shape.
            if let Some((stores, registry, "")) = self.group_scope(path)? {
                let directory = group_directory(&stores)?;
                let all = query
                    .iter()
                    .any(|(key, value)| key == "all" && value == "true");
                let list = if all {
                    hotsheet_ticketing::groups::list_all_groups
                } else {
                    hotsheet_ticketing::groups::list_groups
                };
                let groups = list(&directory, registry.as_ref()).map_err(group_err)?;
                return Ok(serde_json::json!({
                    "registry": registry.is_some(),
                    "groups": groups,
                }));
            }
            // Completion-confidence calibration (HS2-Q1WCCY): the server's report shape.
            if path == "/confidence-report" {
                let tickets = self
                    .store
                    .list_tickets_resilient()
                    .map_err(store_err)?
                    .tickets;
                return Ok(to_value(&hotsheet_ticketing::calibration::calibration(
                    &tickets,
                )));
            }
            // Phase-duration report (HS2-8N7QZ2): the server's report shape and bounds.
            if path == "/phase-report" {
                let bounds = phase_report_bounds(query)?;
                let tickets = self
                    .store
                    .list_tickets_resilient()
                    .map_err(store_err)?
                    .tickets;
                return Ok(to_value(&phase_report_of(&tickets, &bounds)));
            }
            if let Some(checkout) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/phase-report"))
            {
                let bounds = phase_report_bounds(query)?;
                let (_, stores) = self.checkout_context(checkout, false)?;
                let mut tickets = Vec::new();
                for store in stores {
                    tickets.extend(store.list_tickets_resilient().map_err(store_err)?.tickets);
                }
                return Ok(to_value(&phase_report_of(&tickets, &bounds)));
            }
            if let Some(checkout) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/confidence-report"))
            {
                let (_, stores) = self.checkout_context(checkout, false)?;
                let mut tickets = Vec::new();
                for store in stores {
                    tickets.extend(store.list_tickets_resilient().map_err(store_err)?.tickets);
                }
                return Ok(to_value(&hotsheet_ticketing::calibration::calibration(
                    &tickets,
                )));
            }
            if let Some(reference) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/worker-plan/events"))
            {
                let connection_id = query
                    .iter()
                    .find(|(key, _)| key == "connection_id")
                    .map(|(_, value)| value.as_str())
                    .ok_or_else(|| bad_request("connection_id is required"))?;
                let after_revision = query
                    .iter()
                    .find(|(key, _)| key == "after_revision")
                    .and_then(|(_, value)| value.parse::<u64>().ok())
                    .ok_or_else(|| bad_request("after_revision is required"))?;
                let coordinator = self.worker_plan_coordinator(reference, connection_id)?;
                return coordinator
                    .next_plan_events(after_revision)
                    .map(|events| to_value(&events))
                    .map_err(worker_coordination_error);
            }
            if let Some(reference) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/workers"))
            {
                let reference = decode_checkout_reference(reference)?;
                let checkout = self
                    .checkout_registry
                    .resolve(&reference)
                    .map_err(checkout_err)?;
                let selected = query
                    .iter()
                    .find(|(key, _)| key == "connection_id")
                    .map(|(_, value)| value.clone())
                    .or_else(|| checkout.default_source.clone())
                    .or_else(|| {
                        let git: Vec<_> = checkout
                            .sources
                            .iter()
                            .filter(|source| source.is_native_store())
                            .collect();
                        (git.len() == 1).then(|| git[0].connection_id.clone())
                    })
                    .ok_or_else(|| {
                        worker_coordination_error(CoordinationError::Conflict(
                            "select a linked Git source with connection_id".into(),
                        ))
                    })?;
                let source = checkout.source(&selected).ok_or_else(|| {
                    worker_coordination_error(CoordinationError::NotFound(
                        "source is not linked to this checkout".into(),
                    ))
                })?;
                if source.is_external_provider() {
                    return Err(worker_coordination_error(
                        CoordinationError::UnsupportedSource(
                            "worker coordination is unavailable for this source".into(),
                        ),
                    ));
                }
                let store = checkout
                    .verified_git_source(&selected)
                    .map_err(checkout_err)?;
                let now = OffsetDateTime::now_utc().unix_timestamp();
                let registry_home = self
                    .checkout_registry
                    .path()
                    .parent()
                    .ok_or_else(|| bad_request("invalid checkout registry path"))?
                    .to_path_buf();
                let coordinator = hotsheet_coordination::Coordinator::open_with_registry_home(
                    Path::new(&checkout.root),
                    store.root(),
                    registry_home,
                )
                .map_err(worker_coordination_error)?;
                let after = query
                    .iter()
                    .find(|(key, _)| key == "after")
                    .map(|(_, value)| value.as_str());
                let wait_ms = query
                    .iter()
                    .find(|(key, _)| key == "wait_ms")
                    .map(|(_, value)| value.parse::<u64>())
                    .transpose()
                    .map_err(|_| bad_request("invalid wait_ms"))?
                    .unwrap_or(30_000);
                if wait_ms > 30_000 || after.is_some_and(|value| value.len() > 160) {
                    return Err(bad_request("invalid worker cursor or wait_ms"));
                }
                let snapshot = match after {
                    Some(after) => coordinator.watch_worker_snapshot(
                        hotsheet_coordination::worker_view::WorkerView::coordination_cursor(after),
                        std::time::Duration::from_millis(wait_ms),
                    ),
                    None => coordinator.snapshot(now),
                }
                .map_err(worker_coordination_error)?;
                let include_past = query
                    .iter()
                    .any(|(key, value)| key == "include_past" && value == "true");
                let project = if include_past {
                    hotsheet_coordination::worker_view::WorkerView::from_snapshot_including_past
                } else {
                    hotsheet_coordination::worker_view::WorkerView::from_snapshot
                };
                let mut view = project(
                    &snapshot,
                    OffsetDateTime::now_utc().unix_timestamp(),
                    &std::collections::BTreeMap::new(),
                    false,
                );
                // HS2-F27PB6: only validated worker locations are shown.
                view.locate(&snapshot, coordinator.git_common_dir());
                return Ok(to_value(&view));
            }
            // Repository size (HS2-R0131R): the server endpoint's and `checkout repo-size
            // --json`'s report, computed locally from git object counts.
            if let Some(reference) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/repository/size"))
            {
                let reference = decode_checkout_reference(reference)?;
                let checkout = self
                    .checkout_registry
                    .resolve(&reference)
                    .map_err(checkout_err)?;
                return Ok(to_value(&hotsheet_ticketing::repository_size::report(
                    &checkout,
                )));
            }
            // Ticket-store sync health (HS2-G7RTP4): the server endpoint's report, read locally.
            if let Some(reference) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/repository/sync"))
            {
                let reference = decode_checkout_reference(reference)?;
                let checkout = self
                    .checkout_registry
                    .resolve(&reference)
                    .map_err(checkout_err)?;
                return Ok(to_value(&hotsheet_ticketing::sync_health::checkout_report(
                    &checkout,
                )));
            }
            // HS2-ZD72B0: the checkout-wide note-doctor sweep over every linked source.
            if let Some(reference) = path
                .strip_prefix("/checkouts/")
                .and_then(|rest| rest.strip_suffix("/note-doctor"))
                .filter(|reference| !reference.contains('/'))
            {
                return self.checkout_note_doctor(reference, query);
            }
            if let Some(reference) = path.strip_prefix("/checkouts/") {
                if let Some((checkout, suffix)) = reference.split_once("/tickets") {
                    let (checkout, stores) = self.checkout_context(checkout, suffix.is_empty())?;
                    if let Some(id) = suffix
                        .strip_prefix('/')
                        .and_then(|rest| rest.strip_suffix("/note-doctor"))
                    {
                        let mut found = Vec::new();
                        for store in stores {
                            if let Some(ticket) = ops::resolve(&store, id).map_err(store_err)? {
                                found.push(ticket);
                            }
                        }
                        return match found.as_slice() {
                            [ticket] => note_doctor_value(ticket, query),
                            [] => Err(not_found(id)),
                            _ => Err(BackendError {
                                status: Some(409),
                                message: format!("ticket {id} is ambiguous across checkout stores"),
                            }),
                        };
                    }
                    if suffix.is_empty() {
                        // Read every store unprojected, merge into one checkout-wide
                        // order, cap by `limit`, then project (HS2-M0YTB6). The same
                        // 500-row bound as the server applies (HS2-CYXS0N).
                        if query
                            .iter()
                            .any(|(key, _)| key == "page_size" || key == "cursor")
                        {
                            return self.checkout_page(&checkout, &stores, query);
                        }
                        // Name every omitted hosted source, as a page does (HS2-C1E8Q4).
                        let source_errors = Self::omitted_source_errors(
                            &self.omitted_external_sources(&checkout, query)?,
                        );
                        let order = build_query(query, self.store.root())?;
                        let max = hotsheet_ticketing::checkout_order::CHECKOUT_READ_MAX_ROWS;
                        if order.limit.is_some_and(|limit| limit > max) {
                            return Err(bad_request(format!(
                                "limit must be at most {max}; page larger reads with page_size and cursor"
                            )));
                        }
                        let source_query = query
                            .iter()
                            .filter(|(key, _)| key != "fields")
                            .cloned()
                            .collect::<Vec<_>>();
                        let mut all = Vec::new();
                        for store in stores {
                            let backend = self.for_checkout(store.clone(), checkout.clone());
                            // Each source reads at most one row past the checkout cap; the
                            // merged result is bounded below with checkout-specific errors.
                            let mut source = build_query(&source_query, store.root())?;
                            Self::resolve_group_filter(&mut source, Some(&checkout));
                            Self::resolve_milestone_filter(&mut source, Some(&checkout));
                            source.limit = Some(order.limit.map_or(max + 1, |limit| limit + 1));
                            for mut row in backend.store_rows(&source, &source_query)? {
                                if let Some(obj) = row.as_object_mut() {
                                    obj.insert(
                                        "store".into(),
                                        Value::String(store.root().to_string_lossy().into_owned()),
                                    );
                                }
                                all.push(row);
                            }
                        }
                        let mut all = hotsheet_ticketing::checkout_order::merge_rows(
                            all,
                            order.sort,
                            order.descending,
                            Some(order.limit.map_or(max + 1, |limit| limit + 1)),
                        );
                        if order.limit.is_none() && all.len() > max {
                            return Err(bad_request(format!(
                                "more than {max} tickets match; pass limit (at most {max}) or page with page_size and cursor"
                            )));
                        }
                        let truncated = order.limit.is_some_and(|limit| all.len() > limit);
                        if let Some(limit) = order.limit {
                            all.truncate(limit);
                        }
                        let fields = query_fields(query)?;
                        for row in &mut all {
                            let store = row.get("store").cloned();
                            hotsheet_ticketing::wire::project_fields(
                                std::slice::from_mut(row),
                                &fields,
                            );
                            if let (Some(store), Some(obj)) = (store, row.as_object_mut()) {
                                obj.insert("store".into(), store);
                            }
                        }
                        return Ok(checkout_array_result(
                            Value::Array(all),
                            source_errors,
                            false,
                            truncated,
                        ));
                    }
                    let id = suffix.trim_start_matches('/');
                    let settings = checkout.settings();
                    let mut found = Vec::new();
                    for store in stores {
                        if let Some(ticket) = ops::resolve(&store, id).map_err(store_err)? {
                            found.push(api_for_settings(&store, &ticket, &settings)?);
                        }
                    }
                    return match found.as_slice() {
                        [one] => Ok(one.clone()),
                        [] => Err(not_found(id)),
                        _ => Err(BackendError {
                            status: Some(409),
                            message: format!("ticket {id} is ambiguous across checkout stores"),
                        }),
                    };
                }
                return self
                    .checkout_registry
                    .resolve(&decode_checkout_reference(reference)?)
                    .map(|v| to_value(&v))
                    .map_err(checkout_err);
            }
            if let Some(connection) = path
                .strip_prefix("/providers/")
                .and_then(|rest| rest.strip_suffix("/tickets"))
            {
                // HS2-DXD7DZ: the local connection's list is this store's list, with the
                // same compact/fields projection; any other connection needs a server.
                if connection != hotsheet_ticketing::git_connection_id(&self.store) {
                    return Err(BackendError {
                        status: Some(409),
                        message: format!(
                            "provider connection '{connection}' is not available in the serverless MCP backend"
                        ),
                    });
                }
                if wants_compact(query) {
                    return self.get("/tickets", query);
                }
                // `compact=false` is the server's full provider ticket, notes included.
                let mut q = build_query(query, self.store.root())?;
                Self::resolve_group_filter(&mut q, self.checkout.as_ref());
                Self::resolve_milestone_filter(&mut q, self.checkout.as_ref());
                let bound =
                    ops::StoreReadBound::new(q.limit).map_err(|e| bad_request(e.to_string()))?;
                q.limit = Some(bound.fetch_limit());
                let mut vals = ops::query(&self.store, &q)
                    .map_err(store_err)?
                    .iter()
                    .map(|ticket| self.api(ticket))
                    .collect::<Result<Vec<_>, _>>()?;
                bound
                    .finish(&mut vals)
                    .map_err(|e| bad_request(e.to_string()))?;
                hotsheet_ticketing::wire::project_fields(&mut vals, &query_fields(query)?);
                return Ok(Value::Array(vals));
            }
            if path == "/tickets" {
                // The bounded-response contract for an unpaged store list (HS2-3JEFQT).
                let mut q = build_query(query, self.store.root())?;
                Self::resolve_group_filter(&mut q, self.checkout.as_ref());
                Self::resolve_milestone_filter(&mut q, self.checkout.as_ref());
                let bound =
                    ops::StoreReadBound::new(q.limit).map_err(|e| bad_request(e.to_string()))?;
                q.limit = Some(bound.fetch_limit());
                let mut vals = self.store_rows(&q, query)?;
                bound
                    .finish(&mut vals)
                    .map_err(|e| bad_request(e.to_string()))?;
                return Ok(Value::Array(vals));
            }
            if let Some(id) = path
                .strip_prefix("/tickets/")
                .and_then(|rest| rest.strip_suffix("/note-doctor"))
            {
                let ticket = self.resolve(id)?;
                return note_doctor_value(&ticket, query);
            }
            // HS2-AYSFZ1: the store-wide sweep, read from the store without a server.
            if path == "/note-doctor" {
                let finding = query
                    .iter()
                    .find(|(key, _)| key == "finding")
                    .map(|(_, value)| value.as_str());
                let open = ops::query(
                    &self.store,
                    &TicketQuery {
                        open_only: true,
                        ..Default::default()
                    },
                )
                .map_err(store_err)?;
                return hotsheet_model::note_doctor::sweep_notes(&open, finding)
                    .map(|sweep| to_value(&sweep))
                    .map_err(|error| bad_request(error.to_string()));
            }
            if let Some(id) = ticket_id(path) {
                let t = self.resolve(id)?;
                return self.api(&t);
            }
            // A qualified single-ticket read of this backend's own Git store returns the
            // server's provider-read body; other connections get `send`'s 409 (HS2-G78TZ9).
            if let Some((connection, id)) =
                provider_ticket_suffix(path).filter(|(_, id)| !id.contains('/'))
            {
                let expected = hotsheet_ticketing::git_connection_id(&self.store);
                if connection != expected {
                    return Err(BackendError {
                        status: Some(409),
                        message: format!(
                            "provider connection '{connection}' is not available in the serverless MCP backend"
                        ),
                    });
                }
                let t = self.resolve(id)?;
                return Ok(to_value(&ApiTicket::from_provider(&t, &expected, None)));
            }
            Err(bad_request(format!("unsupported GET {path}")))
        }

        /// HS2-FYZ5S9: with no live server hosting the store, a direct-to-disk write delivers
        /// its own ticket transitions, like a `hotsheet-cli` write. Checkout-scoped and
        /// provider-qualified paths are re-dispatched through `send` on the store they
        /// resolve to, so only that final store call is watched and nothing is sent twice.
        fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, BackendError> {
            if method == "PUT" && path == feature_tools::PATH {
                let home = self.machine_home();
                let settings = Settings::with_global_home(self.store.root(), &home);
                return feature_tools::write(&settings, &home, body);
            }
            if crate::is_provider_outbox_path(path) {
                return self.forward_outbox(method, path, body);
            }
            let watch = (!path.starts_with("/checkouts/")
                && provider_ticket_suffix(path).is_none())
            .then(|| Watch::before(&hotsheet_home(), self.store.root()))
            .flatten();
            let result = self.route(method, path, body);
            if let (Ok(_), Some(watch)) = (&result, watch) {
                watch.after();
            }
            result
        }
    }

    impl CoreBackend {
        /// HS2-FGM2K4: Jira write-behind lives in the running host (its outbox, dispatcher
        /// and discard read-back), so a serverless call is forwarded to the host serving this
        /// store, the same discovery `hotsheet-cli provider-outbox` uses. With no host, or a
        /// library caller that did not opt in to host discovery, the call is refused.
        fn forward_outbox(
            &self,
            method: &str,
            path: &str,
            body: &Value,
        ) -> Result<Value, BackendError> {
            let unavailable = || BackendError {
                status: Some(503),
                message: "Jira write-behind operations need a running Hot Sheet host; open the \
                          Hot Sheet app or run `hotsheet-cli serve`"
                    .into(),
            };
            let home = self.host_sync_home.as_ref().ok_or_else(unavailable)?;
            let instance = hotsheet_remotes::local_host::discover_local_host(
                self.store.root(),
                home,
                hotsheet_remotes::local_host::HostScope::Project,
            )
            .map_err(|_| unavailable())?;
            let host = crate::HttpBackend::new(instance.url, instance.secret.into_inner());
            if method == "GET" {
                host.get(path, &[])
            } else {
                host.send(method, path, body)
            }
        }

        /// The serverless counterpart of `POST /checkouts/{reference}/corrupt-tickets/
        /// repair-attachment-names` (HS2-39CT3J): the same shared store decision on each of
        /// the checkout's linked Git sources, in order.
        fn repair_corrupt_attachment_names(
            &self,
            reference: &str,
            body: &Value,
        ) -> Result<Value, BackendError> {
            let reference = decode_checkout_reference(reference)?;
            let checkout = self
                .checkout_registry
                .resolve(&reference)
                .map_err(checkout_err)?;
            let path = str_field(body, "path").ok_or_else(|| bad_request("path is required"))?;
            for source in checkout
                .sources
                .iter()
                .filter(|source| source.is_native_store())
            {
                let store = open_source(Path::new(&source.locator))?;
                match store
                    .repair_corrupt_attachment_names(Path::new(&path), (self.now)())
                    .map_err(store_err)?
                {
                    hotsheet_ticketing::CorruptAttachmentNameRepair::NotHere => {}
                    hotsheet_ticketing::CorruptAttachmentNameRepair::OtherDamage => {
                        return Err(BackendError {
                            status: Some(409),
                            message: "This ticket is not damaged by an unsafe attachment \
                                      filename; use its other recovery."
                                .into(),
                        });
                    }
                    hotsheet_ticketing::CorruptAttachmentNameRepair::Repaired(report) => {
                        return Ok(to_value(
                            &hotsheet_ticketing::AttachmentNameRepairSummary::from(&report),
                        ));
                    }
                }
            }
            Err(BackendError {
                status: Some(404),
                message: "The corrupt ticket is no longer present in this checkout.".into(),
            })
        }
    }

    impl CoreBackend {
        fn route(&self, method: &str, path: &str, body: &Value) -> Result<Value, BackendError> {
            // HS2-DJY6D4: first, so a namespace named like another checkout route (`jobs`)
            // still reaches the claim workflow.
            if let Some((reference, claim_path)) = hotsheet_resource_claims::checkout_path(path) {
                return self.checkout_resource_claim_request(method, reference, claim_path, body);
            }
            if let Some(result) =
                crate::job_tools::local_request(&self.checkout_registry, method, path, &[], body)
            {
                return result;
            }
            if let Some((reference, operation)) = crate::speculation_path(path) {
                return self.speculation(method, reference, operation, body.clone());
            }
            // HS2-39CT3J: the attachment-name repair for one corrupt ticket, run on its store.
            if method == "POST"
                && let Some(reference) = path
                    .strip_prefix("/checkouts/")
                    .and_then(|rest| rest.strip_suffix("/corrupt-tickets/repair-attachment-names"))
            {
                return self.repair_corrupt_attachment_names(reference, body);
            }
            if is_path(path) {
                return self.orchestration_request(method, path, body);
            }
            if hotsheet_resource_claims::is_path(path) {
                return self.resource_claim_request(method, path, body);
            }
            if remote_tools::is_registry_path(path) {
                return self
                    .remote_runtime()?
                    .request(method, path, body)
                    .map_err(remote_tools::backend_error);
            }
            if path.starts_with("/checkouts/") && path.ends_with("/advisory-claim") {
                return Err(BackendError {
                    status: Some(409),
                    message: "external advisory claims require a running Hot Sheet server in serverless MCP mode".into(),
                });
            }
            if method == "POST"
                && let Some(route) = hotsheet_resource_claims::ticket_claim_routes::route(path)
                && let Some(action) = route.action
            {
                use hotsheet_resource_claims::ticket_claim_routes::{
                    TicketClaimAction, TicketClaimRequest, answer,
                };
                let action = TicketClaimAction::parse(action).ok_or_else(|| {
                    bad_request("unknown process-claim action (claim, renew, or release)")
                })?;
                let request: TicketClaimRequest = serde_json::from_value(body.clone())
                    .map_err(|error| bad_request(error.to_string()))?;
                return self.process_claim_request(&route, |claims, connection, native| {
                    answer(claims, connection, native, action, &request)
                });
            }
            if let Some(answer) = self.milestones_request(method, path, &[], body) {
                return answer;
            }
            // Ticket groups (HS2-8CDFKR, HS2-9KZSD4): the server's create, rename,
            // ungroup, merge, delete, and migrate routes, through the same workflows.
            if method == "POST"
                && let Some((stores, registry, action)) = self.group_scope(path)?
            {
                body_actor(body)?;
                use hotsheet_ticketing::groups;
                let field = |name: &str| {
                    str_field(body, name).ok_or_else(|| bad_request(format!("{name} is required")))
                };
                // The pre-registry field names stay accepted, as on the server.
                let group_field = |name: &str, alias: &str| {
                    str_field(body, name)
                        .or_else(|| str_field(body, alias))
                        .ok_or_else(|| bad_request(format!("{name} is required")))
                };
                if action.is_empty() {
                    let (id, name, created) =
                        groups::create_group(registry.as_ref(), &field("name")?)
                            .map_err(group_err)?;
                    return Ok(serde_json::json!({ "id": id, "name": name, "created": created }));
                }
                let refs: Vec<&FsStore> = stores.iter().collect();
                let directory = group_directory(&stores)?;
                if action == "/migrate" {
                    let registry = registry.ok_or_else(|| {
                        group_err(groups::GroupError::RegistryRequired("migrate".into()))
                    })?;
                    let migration =
                        groups::migrate_groups(&refs, &directory, &registry).map_err(group_err)?;
                    return Ok(serde_json::json!({
                        "created": migration.created,
                        "reused": migration.reused,
                        "updated": migration.updated,
                    }));
                }
                let outcome = match action {
                    "/rename" => groups::rename_group(
                        &refs,
                        &directory,
                        registry.as_ref(),
                        &group_field("group", "from")?,
                        &field("to")?,
                    ),
                    "/ungroup" => groups::ungroup(
                        &refs,
                        &directory,
                        registry.as_ref(),
                        &group_field("group", "name")?,
                    ),
                    "/delete" => {
                        groups::delete_group(&refs, &directory, registry.as_ref(), &field("group")?)
                    }
                    _ => {
                        let merge = if body.get("remove_source") == Some(&Value::Bool(true)) {
                            groups::merge_groups_removing
                        } else {
                            groups::merge_groups
                        };
                        merge(
                            &refs,
                            &directory,
                            registry.as_ref(),
                            &field("from")?,
                            &field("into")?,
                        )
                    }
                }
                .map_err(group_err)?;
                return Ok(match action {
                    "/ungroup" => serde_json::json!({ "updated": outcome.updated }),
                    "/delete" => serde_json::json!({
                        "name": outcome.name.unwrap_or_default(),
                        "updated": outcome.updated,
                    }),
                    _ => serde_json::json!({
                        "id": outcome.id,
                        "name": outcome.name,
                        "updated": outcome.updated,
                    }),
                });
            }
            if let Some((connection, suffix)) = provider_ticket_suffix(path) {
                let expected = hotsheet_ticketing::git_connection_id(&self.store);
                if connection != expected {
                    return Err(BackendError {
                        status: Some(409),
                        message: if suffix.ends_with("/restore") {
                            format!(
                                "provider connection '{connection}' does not support git-backed Hot Sheet Trash restore"
                            )
                        } else {
                            format!(
                                "provider connection '{connection}' is not available in the serverless MCP backend"
                            )
                        },
                    });
                }
                return self.send(method, &format!("/tickets/{suffix}"), body);
            }
            if let Some(rest) = path.strip_prefix("/checkouts/") {
                // HS2-0M383C: serverless parity for `POST /checkouts/{reference}/claim-conflicts`.
                if let Some(reference) = rest.strip_suffix("/claim-conflicts")
                    && method == "POST"
                {
                    let reference = decode_checkout_reference(reference)?;
                    let checkout = self
                        .checkout_registry
                        .resolve(&reference)
                        .map_err(checkout_err)?;
                    let stores = checkout
                        .claim_next_sources()
                        .unwrap_or_default()
                        .into_iter()
                        .filter_map(|source| open_source(Path::new(&source.locator)).ok())
                        .collect::<Vec<_>>();
                    return Ok(crate::lost_claim_notices::take(
                        &stores,
                        &self.machine_home(),
                        body,
                    ));
                }
                if let Some(reference) = rest.strip_suffix("/worker-plan")
                    && method == "PUT"
                {
                    let connection_id = str_field(body, "connection_id")
                        .ok_or_else(|| bad_request("connection_id is required"))?;
                    let coordinator = self.worker_plan_coordinator(reference, &connection_id)?;
                    let authority = str_field(body, "authority")
                        .ok_or_else(|| bad_request("authority is required"))?;
                    let generation = str_field(body, "generation")
                        .ok_or_else(|| bad_request("generation is required"))?;
                    let expected_revision =
                        body.get("expected_revision")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| bad_request("expected_revision is required"))?;
                    let entries: Vec<hotsheet_coordination::NextPlanEntry> =
                        serde_json::from_value(
                            body.get("entries")
                                .cloned()
                                .ok_or_else(|| bad_request("entries are required"))?,
                        )
                        .map_err(|error| bad_request(error.to_string()))?;
                    let revision = coordinator
                        .replace_next_plan(
                            &authority,
                            &generation,
                            &|| OffsetDateTime::now_utc().unix_timestamp(),
                            expected_revision,
                            entries,
                            body.get("all_participants_upgraded")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                        )
                        .map_err(worker_coordination_error)?;
                    return Ok(serde_json::json!({"plan_revision": revision}));
                }
                if let Some(reference) = rest.strip_suffix("/worker-plan/dispatch")
                    && method == "POST"
                {
                    let connection_id = str_field(body, "connection_id")
                        .ok_or_else(|| bad_request("connection_id is required"))?;
                    let coordinator = self.worker_plan_coordinator(reference, &connection_id)?;
                    let authority = str_field(body, "authority")
                        .ok_or_else(|| bad_request("authority is required"))?;
                    let generation = str_field(body, "generation")
                        .ok_or_else(|| bad_request("generation is required"))?;
                    let expected_revision =
                        body.get("expected_revision")
                            .and_then(Value::as_u64)
                            .ok_or_else(|| bad_request("expected_revision is required"))?;
                    let operation = str_field(body, "operation")
                        .ok_or_else(|| bad_request("operation is required"))?;
                    let base =
                        str_field(body, "base").ok_or_else(|| bad_request("base is required"))?;
                    let assignment = coordinator
                        .dispatch_next_plan(
                            &authority,
                            &generation,
                            &OffsetDateTime::now_utc,
                            expected_revision,
                            &operation,
                            &base,
                        )
                        .map_err(worker_coordination_error)?;
                    return Ok(to_value(&assignment));
                }
                if let Some(reference) = rest.strip_suffix("/claim-next")
                    && method == "POST"
                {
                    return self.claim_checkout_next(reference, body);
                }
                if let Some(reference) = rest.strip_suffix("/follow-up-links") {
                    let (checkout, stores) = self.checkout_context(reference, false)?;
                    return self
                        .for_checkout(stores.into_iter().next().unwrap(), checkout)
                        .send(method, "/follow-up-links", body);
                }
                if let Some((checkout, suffix)) = rest.split_once("/tickets") {
                    let (checkout, stores) = self.checkout_context(checkout, false)?;
                    if method == "POST" && (suffix.is_empty() || suffix.starts_with('?')) {
                        let requested = suffix.split_once("store=").map(|(_, v)| v);
                        let store = match requested {
                            Some(v) => stores
                                .into_iter()
                                .find(|s| s.root().to_string_lossy() == v)
                                .ok_or_else(|| {
                                    bad_request("requested store is not linked to checkout")
                                })?,
                            None if stores.len() == 1 => stores.into_iter().next().unwrap(),
                            None => {
                                return Err(BackendError {
                                    status: Some(409),
                                    message: "checkout has multiple stores; specify store".into(),
                                });
                            }
                        };
                        return self
                            .for_checkout(store, checkout)
                            .send("POST", "/tickets", body);
                    }
                    let tail = suffix.trim_start_matches('/');
                    if method == "PATCH"
                        && let Some(id) = tail.strip_suffix("/attachments")
                    {
                        let (store, native_id) = checkout_attachment_store(stores, id)?;
                        return self.for_checkout(store, checkout).send(
                            "PATCH",
                            &format!("/tickets/{native_id}/attachments"),
                            body,
                        );
                    }
                    if matches!(method, "PATCH" | "DELETE")
                        && let Some((id, attachment_id)) = tail.split_once("/attachments/")
                    {
                        let (store, native_id) = checkout_attachment_store(stores, id)?;
                        return self.for_checkout(store, checkout).send(
                            method,
                            &format!("/tickets/{native_id}/attachments/{attachment_id}"),
                            body,
                        );
                    }
                    if method == "PUT"
                        && let Some((id, attachment_id)) = tail.split_once("/attachments/")
                    {
                        let mut matched = Vec::new();
                        for store in stores {
                            if ops::resolve(&store, id).map_err(store_err)?.is_some() {
                                matched.push(store);
                            }
                        }
                        let store = match matched.as_slice() {
                            [store] => store.clone(),
                            [] => return Err(not_found(id)),
                            _ => {
                                return Err(BackendError {
                                    status: Some(409),
                                    message: format!(
                                        "ticket {id} is ambiguous across checkout stores"
                                    ),
                                });
                            }
                        };
                        return self.for_checkout(store, checkout).send(
                            "PUT",
                            &format!("/tickets/{id}/attachments/{attachment_id}"),
                            body,
                        );
                    }
                    if method == "DELETE"
                        && let Some((id, note_id)) = tail.split_once("/notes/")
                    {
                        let mut matched = Vec::new();
                        for store in stores {
                            if ops::resolve(&store, id).map_err(store_err)?.is_some() {
                                matched.push(store);
                            }
                        }
                        let store = match matched.as_slice() {
                            [store] => store.clone(),
                            [] => return Err(not_found(id)),
                            _ => {
                                return Err(BackendError {
                                    status: Some(409),
                                    message: format!(
                                        "ticket {id} is ambiguous across checkout stores"
                                    ),
                                });
                            }
                        };
                        return self.for_checkout(store, checkout).send(
                            "DELETE",
                            &format!("/tickets/{id}/notes/{note_id}"),
                            body,
                        );
                    }
                    let (id, action) = tail
                        .strip_suffix("/close")
                        .map(|v| (v, "close"))
                        .or_else(|| tail.strip_suffix("/restore").map(|v| (v, "restore")))
                        .or_else(|| tail.strip_suffix("/assign").map(|v| (v, "assign")))
                        .or_else(|| tail.strip_suffix("/claim").map(|v| (v, "claim")))
                        .or_else(|| tail.strip_suffix("/release").map(|v| (v, "release")))
                        .or_else(|| tail.strip_suffix("/renew").map(|v| (v, "renew")))
                        .unwrap_or((tail, "update"));
                    let mut matched = Vec::new();
                    for store in stores {
                        if ops::resolve(&store, id).map_err(store_err)?.is_some() {
                            matched.push(store);
                        }
                    }
                    let store = match matched.as_slice() {
                        [s] => s.clone(),
                        [] => return Err(not_found(id)),
                        _ => {
                            return Err(BackendError {
                                status: Some(409),
                                message: format!("ticket {id} is ambiguous across checkout stores"),
                            });
                        }
                    };
                    let target = match action {
                        "close" => format!("/tickets/{id}/close"),
                        "restore" => format!("/tickets/{id}/restore"),
                        "assign" => format!("/tickets/{id}/assign"),
                        "claim" => format!("/tickets/{id}/claim"),
                        "release" => format!("/tickets/{id}/release"),
                        "renew" => format!("/tickets/{id}/renew"),
                        _ => format!("/tickets/{id}"),
                    };
                    return self
                        .for_checkout(store, checkout)
                        .send(method, &target, body);
                }
            }
            match method {
                "PATCH" if attachment_metadata_id(path).is_some() => {
                    let id = attachment_metadata_id(path).unwrap();
                    let ticket = self.resolve(id)?;
                    let raw_ids = body
                        .get("attachment_ids")
                        .and_then(Value::as_array)
                        .filter(|ids| !ids.is_empty())
                        .ok_or_else(|| bad_request("attachment_ids must not be empty"))?;
                    let mut seen = std::collections::HashSet::new();
                    let ids = raw_ids
                        .iter()
                        .map(|value| {
                            let raw = value
                                .as_str()
                                .ok_or_else(|| bad_request("invalid attachment ULID"))?;
                            let id = Ulid::from_string(raw)
                                .map_err(|_| bad_request("invalid attachment ULID"))?;
                            if !seen.insert(id) {
                                return Err(bad_request("attachment_ids must be unique"));
                            }
                            Ok(id)
                        })
                        .collect::<Result<Vec<_>, BackendError>>()?;
                    let metadata: hotsheet_model::AttachmentMetadata =
                        serde_json::from_value(body.clone())
                            .map_err(|error| bad_request(error.to_string()))?;
                    metadata.validate().map_err(bad_request)?;
                    let updated = self
                        .store
                        .set_attachment_metadata(&ticket.id, &ids, metadata, (self.now)())
                        .map_err(store_err)?;
                    self.api(&updated)
                }
                "PATCH" if attachment_item_ids(path).is_some() => {
                    let (id, attachment_id) = attachment_item_ids(path).unwrap();
                    let ticket = self.resolve(id)?;
                    let attachment_id = Ulid::from_string(attachment_id)
                        .map_err(|_| bad_request("invalid attachment ULID"))?;
                    let filename = str_field(body, "filename")
                        .filter(|name| !name.trim().is_empty())
                        .ok_or_else(|| bad_request("filename is required"))?;
                    let updated = self
                        .store
                        .rename_attachment(&ticket.id, &attachment_id, (self.now)(), &filename)
                        .map_err(store_err)?;
                    self.api(&updated)
                }
                "DELETE" if attachment_item_ids(path).is_some() => {
                    let (id, attachment_id) = attachment_item_ids(path).unwrap();
                    let ticket = self.resolve(id)?;
                    let attachment_id = Ulid::from_string(attachment_id)
                        .map_err(|_| bad_request("invalid attachment ULID"))?;
                    let updated = self
                        .store
                        .remove_attachment(&ticket.id, &attachment_id, (self.now)())
                        .map_err(store_err)?;
                    self.api(&updated)
                }
                "DELETE" if note_ids(path).is_some() => {
                    let (id, note_id) = note_ids(path).unwrap();
                    let ticket = self.resolve(id)?;
                    let note_id = Ulid::from_string(note_id).map_err(|_| not_found(note_id))?;
                    let updated = ops::delete_note(&self.store, &ticket.id, &note_id, (self.now)())
                        .map_err(store_err)?;
                    self.api(&updated)
                }
                "POST" if not_working_id(path).is_some() => {
                    let id = not_working_id(path).unwrap();
                    let ticket = self.resolve(id)?;
                    let timestamp = (self.now)();
                    let note = str_field(body, "note")
                        .and_then(|text| (!text.trim().is_empty()).then(|| ((self.mint)(), text)));
                    let evidence = body
                        .get("evidence")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|item| {
                            let filename = str_field(item, "filename")
                                .filter(|value| !value.trim().is_empty())
                                .ok_or_else(|| bad_request("evidence filename is required"))?;
                            let encoded = str_field(item, "content_base64").ok_or_else(|| {
                                bad_request("evidence content_base64 is required")
                            })?;
                            let bytes = base64::engine::general_purpose::STANDARD
                                .decode(encoded)
                                .map_err(|_| bad_request("invalid evidence base64"))?;
                            Ok(ProviderEvidence {
                                id: (self.mint)(),
                                filename,
                                created_at: timestamp.clone(),
                                bytes,
                            })
                        })
                        .collect::<Result<Vec<_>, BackendError>>()?;
                    if note.is_none() && evidence.is_empty() {
                        return Err(bad_request(
                            "a Not Working report requires a note or at least one evidence attachment",
                        ));
                    }
                    let provider =
                        self.own_provider(hotsheet_ticketing::git_connection_id(&self.store))?;
                    let updated = provider
                        .report_not_working(
                            &ticket.id.to_string(),
                            timestamp,
                            NotWorkingReport {
                                expected_token: str_field(body, "expected_token"),
                                note,
                                evidence,
                            },
                        )
                        .map_err(|error| BackendError {
                            status: Some(409),
                            message: error.to_string(),
                        })?;
                    Ok(to_value(&updated))
                }
                "PUT" if path.starts_with("/tickets/") && path.contains("/attachments/") => {
                    let (id, attachment_id) = path
                        .trim_start_matches("/tickets/")
                        .split_once("/attachments/")
                        .ok_or_else(|| bad_request("invalid annotation path"))?;
                    let ticket = self.resolve(id)?;
                    let attachment_id =
                        Ulid::from_string(attachment_id).map_err(|_| not_found(attachment_id))?;
                    let annotations = serde_json::from_value(
                        body.get("annotations")
                            .cloned()
                            .ok_or_else(|| bad_request("annotations is required"))?,
                    )
                    .map_err(|error| bad_request(error.to_string()))?;
                    let actor = body_actor(body)?;
                    let updated = self
                        .store
                        .set_attachment_annotations_with_activity(
                            &ticket.id,
                            &attachment_id,
                            annotations,
                            hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                            (self.mint)(),
                            (self.now)(),
                        )
                        .map_err(store_err)?;
                    self.api(&updated)
                }
                "POST" if path == "/tickets" => {
                    let follow_up_to = match body.get("follow_up_to") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(value)) => Some(value.as_str()),
                        Some(_) => return Err(bad_request("follow_up_to must be a string")),
                    };
                    let follow_up_source = follow_up_to
                        .map(|raw| {
                            let reference = hotsheet_ticketing::ProjectTicketRef::from_qualified(raw)
                                .ok_or_else(|| bad_request("follow_up_to must be a qualified ticket reference"))?;
                            if self.checkout.is_none() {
                                return Err(bad_request("follow_up_to requires a checkout-scoped create"));
                            }
                            let (_, source) = self.checkout_registry
                                .resolve_source(&reference.project_id, &reference.connection_id)
                                .map_err(|error| bad_request(error.to_string()))?;
                            if source.is_external_provider() {
                                return Err(bad_request("follow-up relationships are not supported by this source provider"));
                            }
                            let source_store = open_source(std::path::Path::new(&source.locator))?;
                            let source_ticket = ops::resolve(&source_store, &reference.native_id)
                                .map_err(store_err)?
                                .ok_or_else(|| not_found(&reference.qualified()))?;
                            Ok::<_, BackendError>((source_store, source_ticket.id))
                        })
                        .transpose()?;
                    let prefix = self.store.metadata().map_err(store_err)?.ticket_prefix;
                    let blocked_by =
                        ops::resolve_blockers(&self.store, None, &str_vec(body, "blocked_by"))
                            .map_err(op_err)?;
                    let status = opt_enum(body, "status")?.unwrap_or_default();
                    if !matches!(
                        status,
                        Status::NotStarted | Status::Started | Status::Backlog
                    ) {
                        return Err(bad_request("status cannot be used when creating a ticket"));
                    }
                    let new = NewTicket {
                        group: self.group_change(body)?.flatten(),
                        milestone: self.milestone_change(body)?.flatten(),
                        due_on: Self::due_on_change(body)?.flatten(),
                        title: str_field(body, "title")
                            .ok_or_else(|| bad_request("title is required"))?,
                        category: str_field(body, "category").unwrap_or_else(|| "issue".into()),
                        priority: opt_enum(body, "priority")?.unwrap_or_default(),
                        status,
                        details: str_field(body, "details").unwrap_or_default(),
                        tags: str_vec(body, "tags"),
                        up_next: body
                            .get("up_next")
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                        blocked_by,
                    };
                    let created_by = hotsheet_ticketing::actor::creator(
                        body_actor(body)?.as_ref(),
                        hotsheet_ticketing::actor::parse_on_behalf_of(
                            body.get("on_behalf_of").and_then(Value::as_str),
                        )
                        .map_err(rule_err)?,
                    )
                    .map_err(rule_err)?;
                    let t = ops::create_by(
                        &self.store,
                        (self.mint)(),
                        &prefix,
                        (self.now)(),
                        new,
                        created_by,
                    )
                    .map_err(store_err)?;
                    let mut result = self.api(&t)?;
                    if let Some((source_store, source_id)) = follow_up_source {
                        let project_id = self.checkout.as_ref().unwrap().id.clone();
                        if let Err(error) = ops::add_follow_up(
                            &source_store,
                            &source_id,
                            hotsheet_ticketing::ProjectTicketRef {
                                project_id,
                                connection_id: hotsheet_ticketing::git_connection_id(&self.store),
                                native_id: t.id.to_string(),
                            },
                            (self.now)(),
                        ) {
                            result["follow_up_link_error"] = serde_json::json!(format!(
                                "target {} was created, but its source link was not saved: {error}; call hotsheet_link_follow_up with this target",
                                t.slug
                            ));
                        }
                    }
                    Ok(result)
                }
                "POST" if path == "/follow-up-links" => {
                    let checkout = self
                        .checkout
                        .as_ref()
                        .ok_or_else(|| bad_request("checkout is required"))?;
                    let source = hotsheet_ticketing::ProjectTicketRef::from_qualified(
                        body.get("source")
                            .and_then(Value::as_str)
                            .ok_or_else(|| bad_request("source is required"))?,
                    )
                    .ok_or_else(|| bad_request("source must be qualified"))?;
                    let target = hotsheet_ticketing::ProjectTicketRef::from_qualified(
                        body.get("target")
                            .and_then(Value::as_str)
                            .ok_or_else(|| bad_request("target is required"))?,
                    )
                    .ok_or_else(|| bad_request("target must be qualified"))?;
                    if target.project_id != checkout.id {
                        return Err(bad_request("target project must match checkout"));
                    }
                    self.checkout_registry
                        .resolve_source(&target.project_id, &target.connection_id)
                        .map_err(|error| bad_request(error.to_string()))?;
                    let (_, source_connection) = self
                        .checkout_registry
                        .resolve_source(&source.project_id, &source.connection_id)
                        .map_err(|error| bad_request(error.to_string()))?;
                    if source_connection.is_external_provider() {
                        return Err(bad_request(
                            "follow-up relationships are not supported by this source provider",
                        ));
                    }
                    let source_store =
                        open_source(std::path::Path::new(&source_connection.locator))?;
                    let source_ticket = ops::resolve(&source_store, &source.native_id)
                        .map_err(store_err)?
                        .ok_or_else(|| not_found(&source.qualified()))?;
                    ops::add_follow_up(&source_store, &source_ticket.id, target, (self.now)())
                        .map_err(store_err)?;
                    Ok(serde_json::json!({"linked": true}))
                }
                "POST" if close_id(path).is_some() => {
                    let t = self.resolve(close_id(path).unwrap())?;
                    let reason = opt_enum(body, "reason")?
                        .ok_or_else(|| bad_request("reason is required"))?;
                    let actor = body_actor(body)?;
                    let completes = hotsheet_ticketing::actor::close_completes(t.status, reason);
                    hotsheet_ticketing::actor::check_completion(
                        actor.as_ref(),
                        &t.slug,
                        completes,
                        hotsheet_ticketing::actor::scored_in_current_cycle(&t),
                    )
                    .map_err(rule_err)?;
                    let remote =
                        self.check_remote_commits(actor.as_ref(), completes, &t.slug, body)?;
                    let dup = match body
                        .get("duplicate_of")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        Some(d) => Some(self.resolve(d)?.id.to_string()),
                        None => None,
                    };
                    let closed = ops::close_as(
                        &self.store,
                        &t.id,
                        (self.now)(),
                        reason,
                        dup,
                        hotsheet_ticketing::actor::note_actor(actor.as_ref()).as_ref(),
                    )
                    .map_err(op_err)?;
                    let closed = hotsheet_ticketing::completion_remote::record(
                        &self.store,
                        &closed.id,
                        (self.now)(),
                        actor.as_ref(),
                        &remote,
                    )
                    .map_err(store_err)?
                    .unwrap_or(closed);
                    let mut response = self.api(&closed)?;
                    if let Some(warning) = remote.warning() {
                        response["warnings"] = serde_json::json!([warning]);
                    }
                    Ok(response)
                }
                "POST" if restore_id(path).is_some() => {
                    let ticket = self.resolve(restore_id(path).unwrap())?;
                    let restored =
                        ops::restore(&self.store, &ticket.id, (self.now)()).map_err(op_err)?;
                    self.api(&restored)
                }
                "POST" if assign_id(path).is_some() => {
                    let t = self.resolve(assign_id(path).unwrap())?;
                    let now = (self.now)();
                    let assignees = body
                        .get("assignees")
                        .filter(|v| !v.is_null())
                        .map(|_| str_vec(body, "assignees"));
                    let reviews = body
                        .get("reviews")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|v| {
                            let who = v
                                .get("who")
                                .and_then(Value::as_str)
                                .ok_or_else(|| bad_request("review who is required"))?
                                .to_owned();
                            let kind: ReviewKind = serde_json::from_value(
                                v.get("kind")
                                    .cloned()
                                    .ok_or_else(|| bad_request("review kind is required"))?,
                            )
                            .map_err(|_| bad_request("invalid review kind"))?;
                            Ok(ReviewRequest {
                                who,
                                kind,
                                by: (self.mint)(),
                                at: now.clone(),
                                requested_by: None,
                            })
                        })
                        .collect::<Result<Vec<_>, BackendError>>()?;
                    // HS2-GWT24J: removals by request id or email, applied before additions.
                    let remove_reviews = body
                        .get("remove_reviews")
                        .filter(|v| !v.is_null())
                        .map(|_| str_vec(body, "remove_reviews"))
                        .unwrap_or_default();
                    // HS2-6PDA6C: the token is compared under the ticket transaction, as on
                    // the HTTP route, so a stale assignment writes nothing.
                    let expected_token = str_field(body, "expected_token");
                    let assigned = ops::assign_if(
                        &self.store,
                        &t.id,
                        now,
                        assignees,
                        reviews,
                        &remove_reviews,
                        |current| {
                            if expected_token
                                .as_deref()
                                .is_some_and(|token| token != current.updated_at.as_str())
                            {
                                return Err(AssignRefusal::Changed(current.slug.clone()));
                            }
                            Ok(())
                        },
                    )
                    .map_err(|error| match error {
                        AssignRefusal::Changed(slug) => BackendError {
                            status: Some(409),
                            message: format!("ticket '{slug}' changed since it was read"),
                        },
                        AssignRefusal::Store(error) => store_err(error),
                    })?;
                    self.api(&assigned)
                }
                "PATCH" if ticket_id(path).is_some() => {
                    let t = self.resolve(ticket_id(path).unwrap())?;
                    let edit_note_id = str_field(body, "note_id")
                        .map(|note_id| {
                            Ulid::from_string(&note_id)
                                .map_err(|_| bad_request(format!("invalid note ULID '{note_id}'")))
                        })
                        .transpose()?;
                    if let Some(note_id) = edit_note_id
                        && !t.notes.iter().any(|note| note.id == note_id)
                    {
                        return Err(not_found(&format!("note {note_id}")));
                    }
                    if edit_note_id.is_none()
                        && body.get("note_summary").is_some()
                        && str_field(body, "note").is_none_or(|note| note.is_empty())
                    {
                        return Err(bad_request("note_summary requires a non-empty note"));
                    }
                    if edit_note_id.is_none()
                        && body.get("note_summary").is_some_and(Value::is_null)
                    {
                        return Err(bad_request("cannot clear a newly appended note summary"));
                    }
                    let note_summary = match body.get("note_summary") {
                        None => None,
                        Some(Value::Null) => Some(None),
                        Some(Value::String(summary)) => Some(Some(summary.clone())),
                        Some(_) => {
                            return Err(bad_request("note_summary must be a string or null"));
                        }
                    };
                    // The optimistic token guards every edit, as on the HTTP route (HS2-J4G9GB).
                    if str_field(body, "expected_token")
                        .is_some_and(|token| token != t.updated_at.as_str())
                    {
                        return Err(BackendError {
                            status: Some(409),
                            message: format!("ticket '{}' changed since it was read", t.slug),
                        });
                    }
                    // With note_id the link applies to that existing note; null removes it.
                    let response_to = match body.get("response_to") {
                        None => None,
                        Some(Value::Null) => Some(None),
                        Some(Value::String(id)) => Some(Some(id.clone())),
                        Some(_) => {
                            return Err(bad_request("response_to must be a string or null"));
                        }
                    };
                    if response_to.is_some()
                        && edit_note_id.is_none()
                        && str_field(body, "note").is_none_or(|note| note.is_empty())
                    {
                        return Err(bad_request(
                            "response_to requires an appended note or note_id",
                        ));
                    }
                    if let (Some(note_id), Some(Some(request_id))) =
                        (edit_note_id, response_to.as_ref())
                    {
                        ops::validate_note_response_link(
                            &t,
                            &note_id,
                            opt_enum(body, "note_kind")?,
                            request_id,
                        )
                        .map_err(store_err)?;
                    }
                    let confidence_change = note_confidence_change(body, edit_note_id.is_some())?;
                    let new_note_kind = opt_enum(body, "note_kind")?;
                    if edit_note_id.is_some() {
                        ops::validate_note_kind_edit(new_note_kind).map_err(store_err)?;
                    }
                    let note_text = str_field(body, "note").filter(|text| !text.is_empty());
                    if new_note_kind.is_some() && edit_note_id.is_none() && note_text.is_none() {
                        return Err(bad_request("note_kind requires note or note_id"));
                    }
                    // A present `blocked_by` (even []) replaces the set; absent leaves it.
                    let blocked_by = match body.get("blocked_by").filter(|v| !v.is_null()) {
                        Some(_) => Some(
                            ops::resolve_blockers(
                                &self.store,
                                Some(&t.id),
                                &str_vec(body, "blocked_by"),
                            )
                            .map_err(op_err)?,
                        ),
                        None => None,
                    };
                    let actor = body_actor(body)?;
                    let patch = TicketPatch {
                        group: self.group_change(body)?,
                        milestone: self.milestone_change(body)?,
                        due_on: Self::due_on_change(body)?,
                        actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                        title: str_field(body, "title"),
                        details: str_field(body, "details"),
                        category: str_field(body, "category"),
                        priority: opt_enum(body, "priority")?,
                        status: opt_enum(body, "status")?,
                        started_phase: match body.get("started_phase") {
                            None => None,
                            Some(Value::Null) => Some(None),
                            Some(_) => Some(opt_enum(body, "started_phase")?),
                        },
                        tags: body
                            .get("tags")
                            .filter(|v| !v.is_null())
                            .map(|_| str_vec(body, "tags")),
                        up_next: body.get("up_next").and_then(Value::as_bool),
                        blocked_by,
                        follow_ups: None,
                        blocked_reason: match body.get("blocked_reason") {
                            None => None,
                            Some(Value::Null) => Some(None),
                            Some(Value::String(reason)) => Some(Some(reason.clone())),
                            Some(_) => {
                                return Err(bad_request("blocked_reason must be a string or null"));
                            }
                        },
                    };
                    // Role-specific rules run before any write (HS2-RD4M29).
                    let scores_now = match edit_note_id {
                        Some(_) => matches!(confidence_change, Some(Some(_))),
                        None => note_text.is_some() && confidence_change.flatten().is_some(),
                    };
                    let completes = hotsheet_ticketing::actor::completes(t.status, patch.status);
                    hotsheet_ticketing::actor::check_completion(
                        actor.as_ref(),
                        &t.slug,
                        completes,
                        scores_now || hotsheet_ticketing::actor::scored_in_current_cycle(&t),
                    )
                    .map_err(rule_err)?;
                    let remote =
                        self.check_remote_commits(actor.as_ref(), completes, &t.slug, body)?;
                    let updated =
                        ops::update(&self.store, &t.id, (self.now)(), patch).map_err(store_err)?;
                    let mut written_note = None;
                    let latest = match edit_note_id {
                        Some(note_id) => {
                            let edit = ops::NoteEditInput {
                                kind: new_note_kind,
                                text: note_text.clone(),
                                summary: note_summary.clone(),
                                confidence: confidence_change,
                                actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                                allow_feedback_prompt_edit: false,
                                response_to: response_to.clone(),
                            };
                            if edit.is_empty() {
                                updated
                            } else {
                                written_note = Some(note_id);
                                ops::edit_note_with_metadata(
                                    &self.store,
                                    &t.id,
                                    &note_id,
                                    (self.now)(),
                                    edit,
                                )
                                .map_err(store_err)?
                            }
                        }
                        None => match note_text.clone() {
                            Some(text) => ops::add_note_with_metadata(
                                &self.store,
                                &t.id,
                                *written_note.insert((self.mint)()),
                                (self.now)(),
                                new_note_kind.unwrap_or(NoteKind::Regular),
                                ops::NoteMetadataInput {
                                    kind_explicit: new_note_kind.is_some(),
                                    human_edited: false,
                                    summary: str_field(body, "note_summary"),
                                    confidence: confidence_change.flatten(),
                                    actor: hotsheet_ticketing::actor::note_actor(actor.as_ref()),
                                    ai_feedback: None,
                                    response_to: response_to.clone().flatten(),
                                },
                                text,
                            )
                            .map_err(store_err)?,
                            None => updated,
                        },
                    };
                    let latest = hotsheet_ticketing::completion_remote::record(
                        &self.store,
                        &latest.id,
                        (self.now)(),
                        actor.as_ref(),
                        &remote,
                    )
                    .map_err(store_err)?
                    .unwrap_or(latest);
                    let mut response = self.api(&latest)?;
                    let mut warnings = note_text
                        .map(|text| ops::attachment_reference_warnings(&self.store, &latest, &text))
                        .unwrap_or_default();
                    warnings.extend(remote.warning().map(str::to_owned));
                    // HS2-C1CFSH: an explicit regular note never opens a request; say so.
                    warnings.extend(
                        written_note
                            .into_iter()
                            .flat_map(|id| ops::note_feedback_marker_warning(&latest, &id)),
                    );
                    // HS2-K6KG1T: an edit that ends a claim says so.
                    warnings.extend(ops::claim_released_by_edit_notice(&t, &latest));
                    if !warnings.is_empty() {
                        response["warnings"] = serde_json::json!(warnings);
                    }
                    Ok(response)
                }
                // Batch (HS2-86): apply the same update to many tickets, reusing PATCH so the
                // per-ticket behavior is identical. One bad id doesn't abort the rest.
                "POST" if path == "/batch" => {
                    let ids: Vec<String> = body
                        .get("ids")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut update = body.clone();
                    if let Some(o) = update.as_object_mut() {
                        o.remove("ids");
                    }
                    let mut updated = Vec::new();
                    let mut errors = Vec::new();
                    for id in ids {
                        match self.send("PATCH", &format!("/tickets/{id}"), &update) {
                            Ok(t) => {
                                if let Some(slug) = t.get("slug").and_then(Value::as_str) {
                                    updated.push(Value::from(slug));
                                }
                            }
                            Err(e) => {
                                errors.push(serde_json::json!({ "id": id, "message": e.message }))
                            }
                        }
                    }
                    Ok(serde_json::json!({ "updated": updated, "errors": errors }))
                }
                // HS2-0M383C: serverless parity for `POST /claim-conflicts`.
                "POST" if path == "/claim-conflicts" => Ok(crate::lost_claim_notices::take(
                    std::slice::from_ref(&self.store),
                    &self.machine_home(),
                    body,
                )),
                // Coordination: claim next or one exact ticket / release / renew.
                "POST" if path == "/claim-next" => {
                    if body.get("start").and_then(Value::as_bool) == Some(false) {
                        return Err(BackendError {
                            status: Some(400),
                            message: "start: false is only for an exact claim; claim-next always starts the ticket it selects".into(),
                        });
                    }
                    let scope = claim_next_scope(body, self.store.root())?
                        .with_focus(self.milestone_focus()?);
                    let now = (self.now)();
                    let lease = now.plus_minutes(lease_minutes(body)?);
                    let worker = claim_worker(body)?;
                    let label = str_field(body, "label");
                    let eta = claim_eta(body, &now)?;
                    let actor = claim_note_actor(body)?;
                    let claimed = ops::claim_next_for(
                        &self.store,
                        &now,
                        lease,
                        &worker,
                        label,
                        eta,
                        &scope,
                        actor.as_ref(),
                    )
                    .map_err(store_err)?;
                    Ok(match claimed {
                        Some(t) => self.with_provisional(self.api(&t)?, &t),
                        None => Value::Null,
                    })
                }
                "POST" if claim_id(path).is_some() => {
                    let t = self.resolve(claim_id(path).unwrap())?;
                    let now = (self.now)();
                    let lease = now.plus_minutes(lease_minutes(body)?);
                    let worker = claim_worker(body)?;
                    let label = str_field(body, "label");
                    let eta = claim_eta(body, &now)?;
                    // HS2-QZVKDV: `start: false` leases without starting, as over HTTP.
                    let start =
                        ops::ClaimStart::from_flag(body.get("start").and_then(Value::as_bool));
                    let actor = claim_note_actor(body)?;
                    let focus = if start.requires_focus(actor.as_ref()) {
                        self.milestone_focus()?
                    } else {
                        Default::default()
                    };
                    let claimed = ops::claim_with_options_in_focus(
                        &self.store,
                        &t.id,
                        &now,
                        lease,
                        &worker,
                        label,
                        eta,
                        start,
                        actor.as_ref(),
                        &focus,
                    )
                    .map_err(op_err)?;
                    Ok(self.with_provisional(self.api(&claimed)?, &claimed))
                }
                "POST"
                    if matches!(
                        path,
                        "/provider-transfers/copy" | "/provider-transfers/move"
                    ) =>
                {
                    if path.ends_with("/move")
                        && !body
                            .get("confirm")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                    {
                        return Err(bad_request("provider move requires confirm=true"));
                    }
                    let source = body
                        .get("source")
                        .ok_or_else(|| bad_request("source is required"))?;
                    let source_connection = str_field(source, "connection_id")
                        .ok_or_else(|| bad_request("source.connection_id is required"))?;
                    let source_id = str_field(source, "native_id")
                        .ok_or_else(|| bad_request("source.native_id is required"))?;
                    let destination_connection = str_field(body, "destination_connection")
                        .ok_or_else(|| bad_request("destination_connection is required"))?;
                    let operation_id = str_field(body, "operation_id")
                        .ok_or_else(|| bad_request("operation_id is required"))?;
                    let locator = str_field(body, "destination_locator").ok_or_else(|| {
                        bad_request("destination_locator is required in serverless mode")
                    })?;
                    let destination_store = open_source(Path::new(&locator))?;
                    let registry = ProviderRegistry::default();
                    registry
                        .register(Arc::new(self.own_provider(source_connection.clone())?))
                        .map_err(|e| bad_request(e.to_string()))?;
                    registry
                        .register(Arc::new(GitProvider::new(
                            destination_connection.clone(),
                            destination_store,
                        )))
                        .map_err(|e| bad_request(e.to_string()))?;
                    let source = TicketRef {
                        connection_id: source_connection,
                        native_id: source_id,
                    };
                    let outcome = if path.ends_with("/move") {
                        move_between(
                            &registry,
                            source,
                            &destination_connection,
                            &operation_id,
                            (self.now)(),
                        )
                    } else {
                        copy_between(
                            &registry,
                            source,
                            &destination_connection,
                            &operation_id,
                            (self.now)(),
                        )
                    }
                    .map_err(|error| {
                        if error.managed_lifecycle_code().is_some() {
                            BackendError {
                                status: Some(409),
                                message: error.to_string(),
                            }
                        } else {
                            bad_request(error.to_string())
                        }
                    })?;
                    Ok(to_value(&outcome))
                }
                "POST" if release_id(path).is_some() => {
                    let t = self.resolve(release_id(path).unwrap())?;
                    let worker = claim_worker(body)?;
                    let force = body.get("force").and_then(Value::as_bool).unwrap_or(false);
                    let released = ops::release(&self.store, &t.id, (self.now)(), &worker, force)
                        .map_err(op_err)?;
                    if !force
                        && t.claimed_by.as_deref() == Some(worker.as_str())
                        && let Err(error) =
                            hotsheet_ticketing::metrics::codex_work::capture_current_session(
                                &self.store,
                                &worker,
                            )
                    {
                        tracing::warn!(error = %error, "Codex Work usage capture failed");
                    }
                    self.api(&released)
                }
                "POST" if renew_id(path).is_some() => {
                    let t = self.resolve(renew_id(path).unwrap())?;
                    let now = (self.now)();
                    let lease = now.plus_minutes(lease_minutes(body)?);
                    let worker = claim_worker(body)?;
                    let eta = claim_eta(body, &now)?;
                    let renewed =
                        ops::renew_with_eta(&self.store, &t.id, now.clone(), lease, &worker, eta)
                            .map_err(op_err)?;
                    if let Err(error) =
                        hotsheet_ticketing::metrics::codex_work::capture_current_session(
                            &self.store,
                            &worker,
                        )
                    {
                        tracing::warn!(error = %error, "Codex Work usage capture failed");
                    }
                    let mut result = self.api(&renewed)?;
                    if let Some(object) = result.as_object_mut() {
                        object.insert(
                            "eta_expired".into(),
                            Value::Bool(ops::claim_eta_expired(&renewed, &now)),
                        );
                    }
                    Ok(self.with_provisional(result, &renewed))
                }
                // Cross-store copy (HS2-60 / HS2-S4H2AM): serverless, `to` is the
                // destination store's path. New ULID + `copied_from`; source untouched.
                "POST" if copy_id(path).is_some() => {
                    let t = self.resolve(copy_id(path).unwrap())?;
                    let dest = self.open_dest(body)?;
                    let new =
                        ops::copy_ticket(&self.store, &dest, &t.id, (self.mint)(), (self.now)())
                            .map_err(op_err)?;
                    Ok(with_store(
                        api_for(&dest, &new)?,
                        &[("store", StoreRegistry::store_id(&dest))],
                    ))
                }
                // Cross-store move (HS2-60 / HS2-S4H2AM): same ULID + source tombstone.
                // Requires confirm=true (the git-retention caveat, docs/02 §2.13).
                "POST" if move_id(path).is_some() => {
                    if !body
                        .get("confirm")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        return Err(bad_request(
                            "move requires confirm=true: the source store's git history keeps \
                             the ticket (and any attachments) even after the move — docs/02 §2.13",
                        ));
                    }
                    let t = self.resolve(move_id(path).unwrap())?;
                    let dest = self.open_dest(body)?;
                    // HS2-TM3JDS: the tombstone names the destination's instance id.
                    let outcome = ops::move_ticket(&self.store, &dest, &t.id, (self.now)())
                        .map_err(op_err)?;
                    Ok(with_store(
                        api_for(&dest, &outcome.moved)?,
                        &[
                            ("store", StoreRegistry::store_id(&dest)),
                            ("source_store", StoreRegistry::store_id(&self.store)),
                            ("tombstone", outcome.tombstone.slug.clone()),
                        ],
                    ))
                }
                // Announce (HS2-HHDNTH) is a live WS broadcast — there's no bus in the
                // serverless direct-to-disk mode, so guide the caller to a server.
                "POST" if path == "/announce" => Err(bad_request(
                    "announce needs a running server (a live WebSocket broadcast); \
                     run the MCP shim with --server, or start `hotsheet-cli serve`",
                )),
                _ => Err(bad_request(format!("unsupported {method} {path}"))),
            }
        }
    }

    /// The lease length from a request body (minutes): the shared default and bounds
    /// (HS2-1D5NM4). A present value that is not an integer is refused, not defaulted.
    fn lease_minutes(body: &Value) -> Result<i64, BackendError> {
        let requested = match body.get("lease_minutes") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_i64()
                    .ok_or_else(|| bad_request("lease_minutes must be an integer"))?,
            ),
        };
        ops::claim_lease_minutes(requested).map_err(op_err)
    }

    /// The caller's worker id from a request body; required (HS2-1D5NM4).
    fn claim_worker(body: &Value) -> Result<String, BackendError> {
        ops::claim_worker(str_field(body, "worker").as_deref()).map_err(op_err)
    }

    fn default_now() -> Timestamp {
        Timestamp::from_datetime(OffsetDateTime::now_utc())
    }

    /// `/tickets/{id}` (and nothing more) → the id.
    fn ticket_id(path: &str) -> Option<&str> {
        let rest = path.strip_prefix("/tickets/")?;
        (!rest.is_empty() && !rest.contains('/')).then_some(rest)
    }

    /// `/tickets/{id}/close` → the id.
    fn close_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/close")
    }

    /// `/tickets/{id}/restore` → the id.
    fn restore_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/restore")
    }

    fn provider_ticket_suffix(path: &str) -> Option<(&str, &str)> {
        let rest = path.strip_prefix("/providers/")?;
        let (connection, suffix) = rest.split_once("/tickets/")?;
        (!connection.is_empty() && !suffix.is_empty()).then_some((connection, suffix))
    }

    fn note_ids(path: &str) -> Option<(&str, &str)> {
        let rest = path.strip_prefix("/tickets/")?;
        let (id, note_id) = rest.split_once("/notes/")?;
        (!id.is_empty() && !note_id.is_empty()).then_some((id, note_id))
    }

    fn attachment_metadata_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?
            .strip_suffix("/attachments")
            .filter(|id| !id.is_empty())
    }

    fn checkout_attachment_store(
        stores: Vec<FsStore>,
        id: &str,
    ) -> Result<(FsStore, String), BackendError> {
        let (connection, native_id) = match id.split_once(':') {
            Some((connection, native_id)) => (Some(connection), native_id),
            None => (None, id),
        };
        let mut matched = Vec::new();
        for store in stores {
            if connection.is_some_and(|connection| {
                connection != hotsheet_ticketing::git_connection_id(&store)
            }) {
                continue;
            }
            if ops::resolve(&store, native_id)
                .map_err(store_err)?
                .is_some()
            {
                matched.push(store);
            }
        }
        match matched.as_slice() {
            [store] => Ok((store.clone(), native_id.to_string())),
            [] if connection.is_some() => Err(BackendError {
                status: Some(409),
                message: format!(
                    "provider connection '{}' does not support git-backed attachment editing in the serverless MCP backend",
                    connection.unwrap()
                ),
            }),
            [] => Err(not_found(id)),
            _ => Err(BackendError {
                status: Some(409),
                message: format!("ticket {id} is ambiguous across checkout stores"),
            }),
        }
    }

    fn attachment_item_ids(path: &str) -> Option<(&str, &str)> {
        let rest = path.strip_prefix("/tickets/")?;
        let (id, attachment_id) = rest.split_once("/attachments/")?;
        (!id.is_empty() && !attachment_id.is_empty()).then_some((id, attachment_id))
    }

    fn not_working_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?
            .strip_suffix("/not-working-json")
            .filter(|id| !id.is_empty())
    }

    fn assign_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/assign")
    }

    /// `/tickets/{id}/claim` → the id.
    fn claim_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/claim")
    }

    /// `/tickets/{id}/release` → the id.
    fn release_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/release")
    }

    /// `/tickets/{id}/renew` → the id.
    fn renew_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/renew")
    }

    /// `/tickets/{id}/copy` → the id.
    fn copy_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/copy")
    }

    /// `/tickets/{id}/move` → the id.
    fn move_id(path: &str) -> Option<&str> {
        path.strip_prefix("/tickets/")?.strip_suffix("/move")
    }

    /// Flatten extra string fields onto an `ApiTicket` value object (the `store` /
    /// `source_store` / `tombstone` copy/move envelope; matches the server's flattened DTO).
    fn with_store(mut ticket: Value, extra: &[(&str, String)]) -> Value {
        if let Some(o) = ticket.as_object_mut() {
            for (k, v) in extra {
                o.insert((*k).to_string(), Value::from(v.clone()));
            }
        }
        ticket
    }

    fn build_query(
        pairs: &[(String, String)],
        store_root: &std::path::Path,
    ) -> Result<TicketQuery, BackendError> {
        let get = |k: &str| {
            pairs
                .iter()
                .find(|(kk, _)| kk == k)
                .map(|(_, v)| v.as_str())
        };
        let sort = match get("sort") {
            Some(s) => s.parse::<SortKey>().map_err(bad_request)?,
            None => SortKey::default(),
        };
        let descending = match get("direction") {
            None | Some("ascending") => false,
            Some("descending") => true,
            Some(other) => return Err(bad_request(format!("invalid direction '{other}'"))),
        };
        // `me` → the store's git user.email; an unresolvable `me` is an error, not a silent
        // match-everyone (HS2-TCDTCH, docs/10 §10.3).
        let resolve_person = |v: Option<&str>| -> Result<Option<String>, BackendError> {
            match v {
                None => Ok(None),
                Some(raw) if raw.eq_ignore_ascii_case(hotsheet_ticketing::ME) => {
                    hotsheet_ticketing::current_user_email(store_root)
                        .map(Some)
                        .ok_or_else(|| {
                            bad_request("cannot resolve 'me': no git user.email configured")
                        })
                }
                Some(raw) => Ok(Some(raw.to_string())),
            }
        };
        let page_after = match get("page_after") {
            Some(s) => Some(
                hotsheet_model::Ulid::from_string(s)
                    .map_err(|_| bad_request(format!("invalid page_after cursor '{s}'")))?,
            ),
            None => None,
        };
        Ok(TicketQuery {
            status: opt_enum_str(get("status"))?,
            priority: opt_enum_str(get("priority"))?,
            category: get("category").map(str::to_string),
            tags: get("tags")
                .map(|t| {
                    t.split(',')
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            text: get("text").map(str::to_string),
            up_next_only: get("up_next") == Some("true"),
            // HS2-GSM9AG: the server's `is=` contract; an unsupported state is a 400.
            lifecycles: get("is")
                .map(hotsheet_ticketing::parse_lifecycle_list)
                .transpose()
                .map_err(bad_request)?
                .unwrap_or_default(),
            open_only: get("open") == Some("true"),
            close_reason: opt_enum_str(get("close_reason"))?,
            closed: get("closed").map(|v| v == "true"),
            assignee: resolve_person(get("assignee"))?,
            claimed: get("claimed").map(|v| v == "true"),
            review_requested: resolve_person(get("review_requested"))?,
            review_by: resolve_person(get("review_by"))?,
            blocked: get("blocked").map(|v| v == "true"),
            group: get("group").map(str::to_string),
            has_group: get("has_group").map(|v| v == "true"),
            // HS2-A820C1: the raw text, resolved through the checkout's registry by
            // `resolve_milestone_filter`; an id matches as given.
            milestone_ids: get("milestone").map(|input| vec![input.trim().to_string()]),
            has_milestone: get("has_milestone").map(|v| v == "true"),
            due_before: get("due_before")
                .map(|date| {
                    hotsheet_model::validate_due_on(date).map_err(|error| BackendError {
                        status: Some(400),
                        message: error.to_string(),
                    })
                })
                .transpose()?,
            min_confidence: confidence_bound(get("min_confidence"), "min_confidence")?,
            max_confidence: confidence_bound(get("max_confidence"), "max_confidence")?,
            // Inclusive lexical RFC 3339 bounds, passed through unvalidated exactly as the
            // server's `ListParams` does, so both backends match the same rows (HS2-DXD7DZ).
            created_after: get("created_after").map(str::to_string),
            created_before: get("created_before").map(str::to_string),
            updated_after: get("updated_after").map(str::to_string),
            updated_before: get("updated_before").map(str::to_string),
            completed_after: get("completed_after").map(str::to_string),
            completed_before: get("completed_before").map(str::to_string),
            verified_after: get("verified_after").map(str::to_string),
            verified_before: get("verified_before").map(str::to_string),
            sort,
            descending,
            limit: match get("limit") {
                Some(s) => Some(
                    s.parse::<usize>()
                        .map_err(|_| bad_request(format!("invalid limit '{s}'")))?,
                ),
                None => None,
            },
            page_after,
            ..Default::default()
        })
    }

    /// Parse an optional 0-100 confidence bound with the server's contract (HS2-RD4M29).
    fn confidence_bound(value: Option<&str>, name: &str) -> Result<Option<u8>, BackendError> {
        value
            .map(|raw| {
                raw.parse::<u8>()
                    .ok()
                    .filter(|score| *score <= hotsheet_model::Confidence::MAX)
                    .ok_or_else(|| bad_request(format!("{name} must be an integer from 0 to 100")))
            })
            .transpose()
    }

    /// The `fields=` allow-list for a leaner list projection (comma-separated; HS2-GY3GWT).
    /// Names are trimmed and an unknown name is refused like the server does (HS2-Q2JEGK).
    fn query_fields(pairs: &[(String, String)]) -> Result<Vec<String>, BackendError> {
        pairs
            .iter()
            .find(|(k, _)| k == "fields")
            .map(|(_, v)| hotsheet_ticketing::wire::parse_field_list(v))
            .transpose()
            .map(Option::unwrap_or_default)
            .map_err(|error| bad_request(error.to_string()))
    }

    /// A list is compact (no Markdown body) unless `compact=false` is passed.
    fn wants_compact(pairs: &[(String, String)]) -> bool {
        pairs
            .iter()
            .find(|(k, _)| k == "compact")
            .map(|(_, v)| v != "false")
            .unwrap_or(true)
    }

    // ---- small conversions + errors ----------------------------------------------

    fn to_value<T: serde::Serialize>(v: &T) -> Value {
        serde_json::to_value(v).unwrap_or(Value::Null)
    }

    fn checkout_registry() -> hotsheet_ticketing::checkouts::CheckoutRegistry {
        let home = hotsheet_ticketing::machine_home::hotsheet_home();
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
    }

    fn checkout_err(e: hotsheet_ticketing::checkouts::CheckoutError) -> BackendError {
        use hotsheet_ticketing::checkouts::CheckoutError;
        BackendError {
            status: Some(match e {
                CheckoutError::NotFound(_) => 404,
                CheckoutError::Ambiguous(_) => 409,
                _ => 400,
            }),
            message: e.to_string(),
        }
    }

    fn api_for(store: &FsStore, ticket: &Ticket) -> Result<Value, BackendError> {
        api_for_settings(store, ticket, &Settings::new(store.root()))
    }

    fn api_for_settings(
        store: &FsStore,
        ticket: &Ticket,
        settings: &Settings,
    ) -> Result<Value, BackendError> {
        let contexts = auto_context::effective(settings).map_err(|e| bad_request(e.to_string()))?;
        Ok(to_value(&ApiTicket::with_provider_auto_context(
            ticket,
            &hotsheet_ticketing::git_connection_id(store),
            None,
            &contexts,
        )))
    }

    fn str_field(body: &Value, key: &str) -> Option<String> {
        body.get(key).and_then(Value::as_str).map(str::to_string)
    }

    /// Read `key` as a string array, tolerating a single comma-joined string.
    fn str_vec(body: &Value, key: &str) -> Vec<String> {
        match body.get(key) {
            Some(Value::Array(a)) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            Some(Value::String(s)) => s
                .split(',')
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        }
    }

    /// Parse an enum from a body string field via serde (matches serialization).
    fn opt_enum<T: serde::de::DeserializeOwned>(
        body: &Value,
        key: &str,
    ) -> Result<Option<T>, BackendError> {
        match body.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => opt_enum_str(Some(s)),
            Some(_) => Err(bad_request(format!("{key} must be a string"))),
        }
    }

    /// Validate `note_confidence` with the server's exact contract (HS2-DWTJ43,
    /// HS2-CY4CWC): a JSON integer from 0 to 100. Appending needs a non-empty note and
    /// treats null as "no score"; editing (`note_id`) treats absent as unchanged and null
    /// as clear, and the note text may be omitted.
    fn note_confidence_change(
        body: &Value,
        editing_note: bool,
    ) -> Result<Option<Option<hotsheet_model::Confidence>>, BackendError> {
        let Some(value) = body.get("note_confidence") else {
            return Ok(None);
        };
        if value.is_null() {
            return Ok(editing_note.then_some(None));
        }
        if !editing_note && str_field(body, "note").is_none_or(|note| note.is_empty()) {
            return Err(bad_request("note_confidence requires a non-empty note"));
        }
        value
            .as_u64()
            .ok_or_else(|| hotsheet_model::ConfidenceError(value.to_string()))
            .and_then(hotsheet_model::Confidence::new)
            .map(|confidence| Some(Some(confidence)))
            .map_err(|error| bad_request(format!("note_confidence: {error}")))
    }

    fn opt_enum_str<T: serde::de::DeserializeOwned>(
        s: Option<&str>,
    ) -> Result<Option<T>, BackendError> {
        match s {
            None => Ok(None),
            Some(s) => serde_json::from_value(Value::String(s.to_string()))
                .map(Some)
                .map_err(|_| bad_request(format!("invalid value '{s}'"))),
        }
    }

    fn not_found(id: &str) -> BackendError {
        BackendError {
            status: Some(404),
            message: format!("no ticket matching '{id}'"),
        }
    }

    /// HS2-0YMSNB: the note authorship of a claim body's `actor`, which attributes the
    /// activity a starting claim writes, as `POST .../claim` does on the server.
    fn claim_note_actor(body: &Value) -> Result<Option<hotsheet_model::NoteActor>, BackendError> {
        Ok(hotsheet_ticketing::actor::note_actor(
            body_actor(body)?.as_ref(),
        ))
    }

    /// The optional `actor` object of a mutating body, with the server's contract.
    fn body_actor(
        body: &Value,
    ) -> Result<Option<hotsheet_ticketing::actor::MutationActor>, BackendError> {
        let Some(actor) = body.get("actor").filter(|value| !value.is_null()) else {
            return Ok(None);
        };
        let role = actor
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(|| bad_request("actor: role is required (human, ai, or system)"))?;
        let id = actor.get("id").and_then(Value::as_str).map(str::to_owned);
        hotsheet_ticketing::actor::MutationActor::parse(role, id)
            .map(Some)
            .map_err(|error| bad_request(format!("actor: {error}")))
    }

    /// The commit claim an AI completion carries: `commits` (SHAs) or `no_commit`.
    fn commit_claim(
        body: &Value,
    ) -> Result<hotsheet_ticketing::completion_remote::CommitClaim, BackendError> {
        let commits = match body.get("commits") {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| {
                    item.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| bad_request("commits must be an array of strings"))
                })
                .collect::<Result<_, _>>()?,
            Some(_) => return Err(bad_request("commits must be an array of strings")),
        };
        let no_commit = match body.get("no_commit") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(value)) => *value,
            Some(_) => return Err(bad_request("no_commit must be a boolean")),
        };
        Ok(hotsheet_ticketing::completion_remote::CommitClaim { commits, no_commit })
    }

    /// A role rule refusal maps to the server's 422 so both backends read the same.
    fn rule_err(violation: hotsheet_ticketing::actor::RuleViolation) -> BackendError {
        BackendError {
            status: Some(422),
            message: violation.message,
        }
    }

    fn bad_request(message: impl Into<String>) -> BackendError {
        BackendError {
            status: Some(400),
            message: message.into(),
        }
    }

    fn worker_coordination_error(error: CoordinationError) -> BackendError {
        BackendError {
            status: Some(error.status()),
            message: error.to_string(),
        }
    }

    /// Why a serverless assignment wrote nothing (HS2-6PDA6C).
    enum AssignRefusal {
        Changed(String),
        Store(StoreError),
    }
    impl From<StoreError> for AssignRefusal {
        fn from(error: StoreError) -> Self {
            Self::Store(error)
        }
    }

    fn store_err(e: StoreError) -> BackendError {
        let status = match &e {
            StoreError::InvalidAnnotations(_)
            | StoreError::InvalidFeedbackResponse(_)
            | StoreError::StartedPhaseRequiresStarted { .. }
            | StoreError::InvalidGroupName(_)
            | StoreError::GroupRegistryRequired(_)
            | StoreError::MilestoneLink(_)
            | StoreError::InvalidNoteKindEdit => 400,
            StoreError::Admission(_) | StoreError::ClaimLostAfterSync { .. } => 409,
            error if error.managed_lifecycle_code().is_some() => 409,
            error if error.is_io_kind(std::io::ErrorKind::NotFound) => 404,
            _ => 500,
        };
        BackendError {
            status: Some(status),
            message: e.to_string(),
        }
    }

    /// The optional `eta` of a claim or renew body, parsed and validated (HS2-DQQ0AX).
    /// HS2-NHEJ10: the claim-next human-assignment scope, `me` resolved against
    /// `identity_root` exactly as `POST /claim-next` does.
    fn focus_error(error: hotsheet_ticketing::SettingsError) -> BackendError {
        BackendError {
            status: Some(409),
            message: error.to_string(),
        }
    }

    fn claim_next_scope(
        body: &Value,
        identity_root: &Path,
    ) -> Result<ops::ClaimNextAssignee, BackendError> {
        let unassigned = match body.get("unassigned") {
            None | Some(Value::Null) => false,
            Some(value) => value
                .as_bool()
                .ok_or_else(|| bad_request("unassigned must be a boolean"))?,
        };
        ops::ClaimNextAssignee::from_request(
            str_field(body, "assignee").as_deref(),
            unassigned,
            identity_root,
        )
        .map_err(op_err)
    }

    fn claim_eta(body: &Value, now: &Timestamp) -> Result<Option<Timestamp>, BackendError> {
        str_field(body, "eta")
            .map(|raw| ops::parse_claim_eta(now, &raw))
            .transpose()
            .map_err(op_err)
    }

    /// The server's group error statuses: 400 invalid name, a name without a registry,
    /// or a bad merge; 404 unknown; 409 taken or ambiguous.
    /// A milestone refusal with the server's status; the message names its code.
    fn milestone_err(error: hotsheet_ticketing::milestones::MilestoneError) -> BackendError {
        use hotsheet_ticketing::milestones::MilestoneError;
        let status = match &error {
            MilestoneError::Io { .. } => 500,
            MilestoneError::InvalidTitle(_)
            | MilestoneError::InvalidDueOn(_)
            | MilestoneError::InvalidBranch
            | MilestoneError::InvalidCloseReason(_)
            | MilestoneError::RegistryRequired => 400,
            MilestoneError::NotFound(_) => 404,
            MilestoneError::Ambiguous(_)
            | MilestoneError::TitleTaken { .. }
            | MilestoneError::Conflict { .. } => 409,
        };
        BackendError {
            status: Some(status),
            message: error.to_string(),
        }
    }

    fn group_err(error: hotsheet_ticketing::groups::GroupError) -> BackendError {
        use hotsheet_ticketing::groups::{GroupError, GroupRegistryError};
        let status = match &error {
            GroupError::Store(_) => 500,
            GroupError::Registry(
                GroupRegistryError::InvalidName(_) | GroupRegistryError::EmptyName,
            )
            | GroupError::InvalidName(_)
            | GroupError::EmptyName
            | GroupError::RegistryRequired(_)
            | GroupError::InvalidMerge(_) => 400,
            GroupError::Registry(_) => 500,
            GroupError::UnknownGroup(_) | GroupError::UnregisteredId(_) => 404,
            GroupError::NameTaken(_) | GroupError::Ambiguous(_) => 409,
        };
        match error {
            GroupError::Store(error) => store_err(error),
            other => BackendError {
                status: Some(status),
                message: other.to_string(),
            },
        }
    }

    /// One group namespace over `stores` (HS2-PDSHNN).
    fn group_directory(
        stores: &[FsStore],
    ) -> Result<hotsheet_ticketing::groups::GroupDirectory, BackendError> {
        let mut merged = hotsheet_ticketing::groups::GroupDirectory::default();
        for store in stores {
            merged
                .merge(hotsheet_ticketing::groups::GroupDirectory::scan(store).map_err(store_err)?);
        }
        Ok(merged)
    }

    fn op_err(e: OpError) -> BackendError {
        match e {
            OpError::Store(s) => store_err(s),
            e @ (OpError::DuplicateNeedsTarget
            | OpError::SelfBlock(_)
            | OpError::BlockerCycle { .. }
            | OpError::InvalidEta(_)
            | OpError::InvalidLease(_)
            | OpError::WorkerRequired
            | OpError::InvalidAssigneeFilter(_)) => bad_request(e.to_string()),
            e @ OpError::UnknownTicket(_) => not_found(&e.to_string()),
            other => BackendError {
                status: Some(409),
                message: other.to_string(),
            },
        }
    }
}

pub use core_backend::CoreBackend;

// ---- HTTP backend ----------------------------------------------------------------

/// Proxies to a running server over HTTP with the shared secret.
pub struct HttpBackend {
    base: String,
    secret: hotsheet_sync::secret::SecretString,
    agent: ureq::Agent,
}

impl HttpBackend {
    pub fn new(base: impl Into<String>, secret: impl Into<String>) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            secret: hotsheet_sync::secret::SecretString::new(secret),
            // HS2-0BTSX8: ureq's standard auth filtering does not cover our custom bearer.
            // HS2-9ABVDW: error statuses are read here, with their bodies.
            agent: hotsheet_http::build(
                hotsheet_http::config()
                    .max_redirects(0)
                    .http_status_as_error(false),
            ),
        }
    }
}

impl Backend for HttpBackend {
    fn machine_local(&self) -> bool {
        hotsheet_ticketing::remote_servers::remote_registry_origin_is_loopback(&self.base)
    }
    fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, BackendError> {
        self.guard_registry_origin(path)?;
        let agent = self.remote_registry_agent(path);
        let mut req = agent
            .get(&format!("{}{path}", self.base))
            .header("X-Hotsheet-Secret", self.secret.expose());
        for (k, v) in query {
            req = req.query(k, v);
        }
        self.exec(path, req.call())
    }

    fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, BackendError> {
        self.guard_registry_origin(path)?;
        let agent = self.remote_registry_agent(path);
        let payload = serde_json::to_string(body).unwrap_or_else(|_| "{}".to_string());
        let req = ureq::http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.base))
            .header("X-Hotsheet-Secret", self.secret.expose())
            .header("Content-Type", "application/json")
            .body(payload)
            .map_err(ureq::Error::from);
        self.exec(path, req.and_then(|req| agent.run(req)))
    }
}

impl HttpBackend {
    fn guard_registry_origin(&self, path: &str) -> Result<(), BackendError> {
        if (remote_tools::is_registry_path(path) || is_machine_path(path)) && !self.machine_local()
        {
            return Err(BackendError {
                status: Some(403),
                message: if is_machine_path(path) {
                    "target binding administration requires a machine-local backend".into()
                } else {
                    "remote registry administration requires a machine-local backend".into()
                },
            });
        }
        Ok(())
    }
    fn remote_registry_agent(&self, path: &str) -> ureq::Agent {
        if remote_tools::is_registry_path(path) || is_machine_path(path) {
            // HS2-1Y45MZ: enrollment must not leave its explicitly selected local service.
            hotsheet_http::build(
                hotsheet_http::config()
                    .max_redirects(0)
                    .http_status_as_error(false)
                    .timeout_global(Some(std::time::Duration::from_secs(60))),
            )
        } else {
            self.agent.clone()
        }
    }
    fn exec(
        &self,
        path: &str,
        res: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Result<Value, BackendError> {
        match res {
            Ok(resp) if resp.status().is_redirection() => Err(BackendError {
                status: Some(resp.status().as_u16()),
                message: "Hot Sheet server returned a redirect; configure --server with its trusted final address".into(),
            }),
            Ok(mut resp) if resp.status().as_u16() < 400 => {
                let partial = hotsheet_http::header(&resp, "x-hotsheet-partial") == Some("true");
                let truncated =
                    hotsheet_http::header(&resp, "x-hotsheet-truncated") == Some("true");
                // HS2-2MHFEB: the server names an unpaged read's failed sources in a
                // header; an older server or a malformed value leaves them unnamed.
                let source_errors = hotsheet_http::header(
                    &resp,
                    hotsheet_ticketing::checkout_page::SOURCE_ERRORS_HEADER,
                )
                .and_then(hotsheet_ticketing::checkout_page::decode_source_errors_header)
                .unwrap_or_default();
                let text = resp.body_mut().read_to_string().unwrap_or_default();
                let value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if path.starts_with("/checkouts/") && path.ends_with("/tickets") {
                    Ok(checkout_array_result(
                        value,
                        source_errors,
                        partial,
                        truncated,
                    ))
                } else {
                    Ok(value)
                }
            }
            Ok(mut resp) => {
                let code = resp.status().as_u16();
                let text = resp.body_mut().read_to_string().unwrap_or_default();
                let body = serde_json::from_str::<Value>(&text).ok();
                // HS2-APSPVP: a coded 403 (`permission_required` with its `request_id`,
                // `decision_required`, `policy_denied`) is a refusal the caller acts on,
                // not a wrong secret; it passes through whole.
                let coded = code == 403
                    && body
                        .as_ref()
                        .is_some_and(|v| v.get("code").and_then(Value::as_str).is_some());
                let fallback = body
                    .as_ref()
                    .and_then(|v| v.get("error").and_then(Value::as_str).map(String::from))
                    .unwrap_or_else(|| text.clone());
                let message = if coded {
                    text
                } else if matches!(code, 401 | 403) {
                    let health = self
                        .agent
                        .get(&format!("{}/health", self.base))
                        .call()
                        .ok()
                        .filter(|response| response.status().is_success())
                        .and_then(|mut r| r.body_mut().read_to_string().ok())
                        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
                    auth_mismatch_message(&self.base, health.as_ref(), &fallback)
                } else if code == 404
                    && fallback.trim().is_empty()
                    && path.starts_with("/checkouts/")
                {
                    "checkout route returned an empty 404; this server may not support the shim's checkout-scoped routes. Check the checkout ID with hotsheet_checkouts, then run a matching Hot Sheet server or explicitly use --path <store> for a linked Git ticket store. No other ticket source was queried".into()
                } else {
                    fallback
                };
                Err(BackendError {
                    status: Some(code),
                    message,
                })
            }
            Err(e) => Err(BackendError {
                status: None,
                message: e.to_string(),
            }),
        }
    }
}

fn auth_mismatch_message(base: &str, health: Option<&Value>, fallback: &str) -> String {
    match health {
        Some(h) if h.get("generation").and_then(Value::as_str) == Some("hs2") => {
            let prefix = h
                .get("ticket_prefix")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let schema = h
                .get("store_schema")
                .and_then(Value::as_u64)
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unknown".to_string());
            format!(
                "Hot Sheet 2 server at {base} rejected the configured secret (store prefix {prefix}, schema {schema}); update --secret for this HS2 instance"
            )
        }
        Some(_) => format!(
            "endpoint {base} does not identify as Hot Sheet 2; it may be an HS1 or unrelated instance. Configure hotsheet-mcp with --path <HS2-store> or the correct HS2 --server. Original response: {fallback}"
        ),
        None => fallback.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-BKKQ7W: read one whole HTTP/1.1 request (headers and a `Content-Length`
    /// body) before a synthetic server answers and closes. Closing a socket with
    /// request bytes still unread resets the connection, and the client then saw a
    /// transport error instead of the answer whenever the request arrived in more
    /// than one segment.
    fn read_whole_request(stream: &mut std::net::TcpStream) -> Vec<u8> {
        use std::io::Read;

        let mut request = Vec::new();
        let mut chunk = [0_u8; 2048];
        loop {
            if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                let length = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length:"))
                    .and_then(|value| value.trim().parse::<usize>().ok())
                    .unwrap_or(0);
                if request.len() >= end + 4 + length {
                    return request;
                }
            }
            let read = stream.read(&mut chunk).unwrap();
            assert!(
                read > 0,
                "the client closed before its request was complete"
            );
            request.extend_from_slice(&chunk[..read]);
        }
    }

    thread_local! {
        /// The actor environment `call_actor` sees in unit tests; empty unless a test sets it.
        pub(super) static FAKE_ACTOR_ENV: RefCell<std::collections::HashMap<String, String>> =
            RefCell::new(std::collections::HashMap::new());
    }

    fn with_fake_actor_env<T>(vars: &[(&str, &str)], body: impl FnOnce() -> T) -> T {
        FAKE_ACTOR_ENV.with(|env| {
            *env.borrow_mut() = vars
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect();
        });
        let result = body();
        FAKE_ACTOR_ENV.with(|env| env.borrow_mut().clear());
        result
    }

    /// The actor body sent by a `hotsheet_create` call under the given fake environment.
    fn sent_actor(vars: &[(&str, &str)], arguments: Value) -> Result<Option<Value>, String> {
        with_fake_actor_env(vars, || {
            let backend = FakeBackend::default();
            let r = handle_message(
                &req(
                    "tools/call",
                    json!({ "name": "hotsheet_create", "arguments": arguments }),
                ),
                &backend,
            )
            .unwrap();
            if r["result"]["isError"] == Value::Bool(true) {
                return Err(r["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .to_owned());
            }
            let call = backend.calls.borrow()[0].clone();
            let json_start = call.find('{').unwrap();
            let body: Value = serde_json::from_str(&call[json_start..]).unwrap();
            Ok(body.get("actor").cloned())
        })
    }

    #[test]
    fn actor_defaults_come_from_the_shim_environment_and_arguments_win() {
        // HS2-8JT960: the env defaults are injected, so this holds whatever the real process
        // environment of the test run contains.
        assert_eq!(sent_actor(&[], json!({ "title": "t" })), Ok(None));
        assert_eq!(
            sent_actor(
                &[
                    ("HOTSHEET_ACTOR_ROLE", "ai"),
                    ("HOTSHEET_ACTOR_ID", "launched-1")
                ],
                json!({ "title": "t" })
            ),
            Ok(Some(json!({ "role": "ai", "id": "launched-1" })))
        );
        assert_eq!(
            sent_actor(
                &[("HOTSHEET_ACTOR_ROLE", " ai "), ("HOTSHEET_ACTOR_ID", "  ")],
                json!({ "title": "t" })
            ),
            Ok(Some(json!({ "role": "ai" })))
        );
        assert_eq!(
            sent_actor(
                &[
                    ("HOTSHEET_ACTOR_ROLE", "ai"),
                    ("HOTSHEET_ACTOR_ID", "launched-1")
                ],
                json!({ "title": "t", "actor_role": "human", "actor_id": "me" })
            ),
            Ok(Some(json!({ "role": "human", "id": "me" })))
        );
        let orphan_id = sent_actor(
            &[("HOTSHEET_ACTOR_ID", "launched-1")],
            json!({ "title": "t" }),
        );
        assert!(
            orphan_id
                .as_ref()
                .is_err_and(|message| message.contains("actor_id requires actor_role")),
            "{orphan_id:?}"
        );
    }
    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeBackend {
        calls: RefCell<Vec<String>>,
    }
    impl Backend for FakeBackend {
        fn get(&self, path: &str, query: &[(String, String)]) -> Result<Value, BackendError> {
            self.calls
                .borrow_mut()
                .push(format!("GET {path} {query:?}"));
            Ok(json!([{ "slug": "HS-AAA111", "title": "t" }]))
        }
        fn send(&self, method: &str, path: &str, body: &Value) -> Result<Value, BackendError> {
            self.calls
                .borrow_mut()
                .push(format!("{method} {path} {body}"));
            Ok(json!({ "slug": "HS-NEW999", "title": body.get("title") }))
        }
    }

    fn req(method: &str, params: Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params })
    }

    /// HS2-4BG2QN: a backend's post-call notices follow the tool's own result as extra
    /// text items and never turn a success into a failure (or the reverse).
    #[test]
    fn hs2_4bg2qn_post_call_notices_append_without_changing_the_outcome() {
        struct Noticing {
            fail: bool,
        }
        impl Backend for Noticing {
            fn get(&self, _: &str, _: &[(String, String)]) -> Result<Value, BackendError> {
                Ok(json!({ "slug": "HS-AAA111" }))
            }
            fn send(&self, _: &str, _: &str, _: &Value) -> Result<Value, BackendError> {
                if self.fail {
                    return Err(BackendError {
                        status: Some(409),
                        message: "synthetic refusal".into(),
                    });
                }
                Ok(json!({ "slug": "HS-NEW999" }))
            }
            fn after_tool_call(&self) -> Vec<String> {
                vec!["note: synthetic local-only notice".into()]
            }
        }
        let call = req(
            "tools/call",
            json!({ "name": "hotsheet_create", "arguments": { "title": "t" } }),
        );
        let ok = handle_message(&call, &Noticing { fail: false }).unwrap();
        assert_eq!(ok["result"]["isError"], false, "{ok}");
        let content = ok["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "{ok}");
        assert!(content[0]["text"].as_str().unwrap().contains("HS-NEW999"));
        assert_eq!(content[1]["type"], "text");
        assert_eq!(content[1]["text"], "note: synthetic local-only notice");

        let failed = handle_message(&call, &Noticing { fail: true }).unwrap();
        assert_eq!(failed["result"]["isError"], true, "{failed}");
        assert_eq!(failed["result"]["content"].as_array().unwrap().len(), 2);

        // The default hook adds nothing.
        let plain = handle_message(&call, &FakeBackend::default()).unwrap();
        assert_eq!(plain["result"]["content"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn initialize_advertises_tools() {
        let r = handle_message(&req("initialize", json!({})), &FakeBackend::default()).unwrap();
        assert_eq!(r["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert_eq!(r["result"]["serverInfo"]["name"], "hotsheet-mcp");
        assert!(r["result"]["capabilities"]["tools"].is_object());
    }

    #[test]
    fn auth_feedback_distinguishes_hs2_secret_from_wrong_generation() {
        let hs2 = json!({
            "status": "ok",
            "generation": "hs2",
            "api_version": 1,
            "ticket_prefix": "ACME",
            "store_schema": 1
        });
        let wrong_secret = auth_mismatch_message("http://localhost:8787", Some(&hs2), "denied");
        assert!(wrong_secret.contains("Hot Sheet 2 server"));
        assert!(wrong_secret.contains("store prefix ACME, schema 1"));
        assert!(wrong_secret.contains("update --secret"));

        let hs1 = json!({ "status": "ok", "app": "Hot Sheet" });
        let wrong_generation =
            auth_mismatch_message("http://localhost:4174", Some(&hs1), "Secret mismatch");
        assert!(wrong_generation.contains("does not identify as Hot Sheet 2"));
        assert!(wrong_generation.contains("HS1 or unrelated instance"));
        assert!(wrong_generation.contains("--path <HS2-store>"));

        assert_eq!(
            auth_mismatch_message("http://offline", None, "original error"),
            "original error",
            "an unreachable health endpoint preserves the original diagnosis"
        );
    }

    #[test]
    fn http_backend_probes_health_after_an_auth_failure() {
        use std::io::Write;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let responses = [
                (403, r#"{"error":"Secret mismatch"}"#),
                (
                    200,
                    r#"{"status":"ok","generation":"hs2","api_version":1,"ticket_prefix":"ACME","store_schema":1}"#,
                ),
            ];
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().unwrap();
                read_whole_request(&mut stream);
                let reason = if status == 200 { "OK" } else { "Forbidden" };
                write!(
                    stream,
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        });

        let backend = HttpBackend::new(format!("http://{addr}"), "wrong-secret");
        let err = backend.get("/tickets", &[]).unwrap_err();
        assert_eq!(err.status, Some(403));
        assert!(err.message.contains("Hot Sheet 2 server"));
        assert!(err.message.contains("store prefix ACME, schema 1"));
        server.join().unwrap();
    }

    #[test]
    fn hs2_apspvp_a_coded_403_is_a_refusal_not_a_wrong_secret() {
        use std::io::Write;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        // One response only: a coded refusal must not probe /health.
        let server = std::thread::spawn(move || {
            let body = r#"{"error":"a person must allow this","code":"permission_required","request_id":"01SYNTHETICREQUEST000000000"}"#;
            let (mut stream, _) = listener.accept().unwrap();
            read_whole_request(&mut stream);
            write!(
                stream,
                "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        });

        let backend = HttpBackend::new(format!("http://{addr}"), "synthetic-secret");
        let error = backend
            .send(
                "POST",
                "/checkouts/synthetic/orchestration/runs",
                &json!({}),
            )
            .unwrap_err();
        assert_eq!(error.status, Some(403));
        let refusal: Value = serde_json::from_str(&error.message).unwrap();
        assert_eq!(refusal["code"], "permission_required");
        assert_eq!(refusal["request_id"], "01SYNTHETICREQUEST000000000");
        assert!(!error.message.contains("update --secret"));
        server.join().unwrap();
    }

    #[test]
    fn hs2_vhwwa6_empty_checkout_route_404_explains_server_mismatch() {
        use std::io::Write;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            read_whole_request(&mut stream);
            stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        });

        let backend = HttpBackend::new(format!("http://{addr}"), "synthetic-secret");
        let error = backend
            .get("/checkouts/synthetic/tickets", &[])
            .unwrap_err();
        assert_eq!(error.status, Some(404));
        assert!(error.message.contains("checkout-scoped routes"));
        assert!(error.message.contains("No other ticket source was queried"));
        server.join().unwrap();
    }

    /// HS2-9DV32Q: the HTTP shim must carry checkout array headers into the
    /// tool result while preserving the legacy shape for a complete response.
    #[test]
    fn hs2_9dv32q_http_checkout_query_reports_partial_and_truncated() {
        use std::io::Write;

        for (partial, truncated) in [(false, false), (true, false), (false, true), (true, true)] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                read_whole_request(&mut stream);
                let body = r#"[{"slug":"HS-ONE"}]"#;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nx-hotsheet-partial: {partial}\r\nx-hotsheet-truncated: {truncated}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            });
            let backend = HttpBackend::new(format!("http://{addr}"), "synthetic-secret");
            let result = call(
                &backend,
                "hotsheet_query",
                json!({ "checkout": "synthetic" }),
            );
            if partial || truncated {
                assert_eq!(result["items"][0]["slug"], "HS-ONE");
                assert_eq!(result["partial"], partial);
                assert_eq!(result["truncated"], truncated);
                let warnings = result["warnings"].as_array().unwrap();
                assert_eq!(
                    warnings.len(),
                    usize::from(partial) + usize::from(truncated)
                );
            } else {
                assert_eq!(result[0]["slug"], "HS-ONE");
            }
            server.join().unwrap();
        }
    }

    /// HS2-2MHFEB: the HTTP backend copies the server's `x-hotsheet-source-errors`
    /// header into the partial envelope, in the shape the serverless backend returns;
    /// an absent or malformed header leaves a partial read unnamed, and the header alone
    /// marks the result partial.
    #[test]
    fn hs2_2mhfeb_http_checkout_query_names_failed_sources() {
        use std::io::Write;

        let named = vec![
            "github-synthetic: GitHub rate limited the request".to_owned(),
            "jira-synthetic: Zeitüberschreitung".to_owned(),
        ];
        let encoded = hotsheet_ticketing::checkout_page::encode_source_errors_header(&named);
        for (partial_header, source_errors_header, expected) in [
            (true, Some(encoded.clone()), Some(json!(named))),
            (false, Some(encoded.clone()), Some(json!(named))),
            (true, None, None),
            (true, Some("not json".to_owned()), None),
        ] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let header = source_errors_header
                .as_ref()
                .map(|value| {
                    format!(
                        "{}: {value}\r\n",
                        hotsheet_ticketing::checkout_page::SOURCE_ERRORS_HEADER
                    )
                })
                .unwrap_or_default();
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                read_whole_request(&mut stream);
                let body = r#"[{"slug":"HS-ONE"}]"#;
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nx-hotsheet-partial: {partial_header}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            });
            let backend = HttpBackend::new(format!("http://{addr}"), "synthetic-secret");
            let result = call(
                &backend,
                "hotsheet_query",
                json!({ "checkout": "synthetic" }),
            );
            assert_eq!(result["items"][0]["slug"], "HS-ONE", "{result}");
            assert_eq!(result["partial"], true, "{result}");
            assert_eq!(result["truncated"], false);
            match expected {
                Some(errors) => assert_eq!(result["source_errors"], errors),
                None => assert!(result.get("source_errors").is_none(), "{result}"),
            }
            server.join().unwrap();
        }
    }

    /// HS2-Z0VYZ5: `hotsheet_update` and `hotsheet_close` declare `commits`/`no_commit`,
    /// and forward them to a provider connection's routes; an omitted claim sends no
    /// field rather than a null the server cannot read as a list or a boolean.
    #[test]
    fn hs2_z0vyz5_provider_completions_forward_the_commit_claim() {
        let tools = tools_list();
        for name in ["hotsheet_update", "hotsheet_close"] {
            let tool = tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["name"] == name)
                .unwrap();
            let properties = &tool["inputSchema"]["properties"];
            assert_eq!(properties["commits"]["type"], "array", "{name}");
            assert_eq!(properties["no_commit"]["type"], "boolean", "{name}");
            assert!(properties.get("connection").is_some(), "{name}");
        }
        let backend = FakeBackend::default();
        for (name, arguments) in [
            (
                "hotsheet_update",
                json!({ "connection": "github-main", "id": "7", "status": "completed",
                        "no_commit": true, "actor_role": "ai" }),
            ),
            (
                "hotsheet_close",
                json!({ "connection": "jira-main", "id": "APP-7", "reason": "completed",
                        "commits": ["abc123"], "actor_role": "ai" }),
            ),
            (
                "hotsheet_close",
                json!({ "connection": "jira-main", "id": "APP-8", "reason": "completed" }),
            ),
        ] {
            let reply = handle_message(
                &req(
                    "tools/call",
                    json!({ "name": name, "arguments": arguments }),
                ),
                &backend,
            )
            .unwrap();
            assert_eq!(reply["result"]["isError"], false, "{reply}");
        }
        let calls = backend.calls.borrow();
        assert!(
            calls[0].starts_with("PATCH /providers/github-main/tickets/7 ")
                && calls[0].contains(r#""no_commit":true"#),
            "{calls:?}"
        );
        assert!(
            calls[1].starts_with("POST /providers/jira-main/tickets/APP-7/close ")
                && calls[1].contains(r#""commits":["abc123"]"#)
                && calls[1].contains(r#""role":"ai""#),
            "{calls:?}"
        );
        assert!(
            calls[2].starts_with("POST /providers/jira-main/tickets/APP-8/close ")
                && !calls[2].contains("commits")
                && !calls[2].contains("no_commit"),
            "{calls:?}"
        );
    }

    #[test]
    fn tools_list_has_the_hotsheet_tools() {
        let r = handle_message(&req("tools/list", json!({})), &FakeBackend::default()).unwrap();
        let names: Vec<&str> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        for want in [
            "hotsheet_provider_usage",
            "hotsheet_providers",
            "hotsheet_query",
            "hotsheet_get",
            "hotsheet_create",
            "hotsheet_link_follow_up",
            "hotsheet_update",
            "hotsheet_close",
            "hotsheet_restore",
            "hotsheet_claim",
        ] {
            assert!(names.contains(&want), "missing {want}");
        }
    }

    #[test]
    fn hs2_jeznsm_mcp_tool_catalog_matches_the_registry() {
        let guide = include_str!("../../../docs/05-ai-tool-plugins.md");
        let (_, inventory) = guide
            .split_once("### 5.8.1 MCP tool inventory\n")
            .expect("MCP tool inventory heading");
        let (table, _) = inventory
            .split_once("\n## 5.9 ")
            .expect("heading after the MCP tool inventory");
        let mut documented: Vec<_> = table
            .lines()
            .filter_map(|line| {
                let name = line.strip_prefix('|')?.split('|').next()?.trim();
                name.strip_prefix('`')?.strip_suffix('`')
            })
            .collect();

        let response = handle_message(&req("tools/list", json!({})), &FakeBackend::default())
            .expect("tools/list response");
        let mut registered: Vec<_> = response["result"]["tools"]
            .as_array()
            .expect("registered MCP tools")
            .iter()
            .map(|tool| tool["name"].as_str().expect("registered tool name"))
            .collect();

        documented.sort_unstable();
        registered.sort_unstable();
        assert_eq!(documented, registered);
    }

    #[test]
    fn hs2_81bstr_mcp_reads_the_host_snapshot_without_project_routing() {
        let backend = FakeBackend::default();
        dispatch(
            "hotsheet_provider_usage",
            &json!({"checkout":"synthetic-project"}),
            &backend,
        )
        .unwrap();
        assert_eq!(
            backend.calls.into_inner(),
            ["GET /host-health/provider-usage []"]
        );

        let (_dir, offline) = core();
        let result = dispatch("hotsheet_provider_usage", &json!({}), &offline);
        assert!(
            result
                .unwrap_err()
                .contains("needs a running Hot Sheet host")
        );
    }

    #[test]
    fn hs2_fgm2k4_outbox_tool_calls_the_inspector_routes() {
        let backend = FakeBackend::default();
        for (action, operation) in [
            ("list", None),
            ("retry", Some("v2:1:a/b")),
            ("discard", Some("op")),
        ] {
            let mut args = json!({"connection":"jira eng","action":action});
            if let Some(operation) = operation {
                args["operation_id"] = operation.into();
            }
            dispatch("hotsheet_provider_outbox", &args, &backend).unwrap();
        }
        assert_eq!(
            backend.calls.into_inner(),
            [
                "GET /providers/jira%20eng/outbox []",
                "POST /providers/jira%20eng/outbox/v2%3A1%3Aa%2Fb {}",
                "DELETE /providers/jira%20eng/outbox/op {}",
            ]
        );
        let backend = FakeBackend::default();
        for args in [
            json!({"connection":"jira","action":"retry"}),
            json!({"connection":"jira","action":"resend","operation_id":"op"}),
            json!({"action":"list"}),
        ] {
            assert!(
                dispatch("hotsheet_provider_outbox", &args, &backend).is_err(),
                "{args}"
            );
        }
        assert!(backend.calls.into_inner().is_empty());
    }

    #[test]
    fn hs2_fgm2k4_serverless_outbox_needs_a_running_host() {
        let (_dir, offline) = core();
        for args in [
            json!({"connection":"jira","action":"list"}),
            json!({"connection":"jira","action":"retry","operation_id":"op"}),
            json!({"connection":"jira","action":"discard","operation_id":"op"}),
        ] {
            let error = dispatch("hotsheet_provider_outbox", &args, &offline).unwrap_err();
            assert!(error.contains("need a running Hot Sheet host"), "{error}");
        }
        assert!(is_provider_outbox_path("/providers/jira/outbox"));
        assert!(is_provider_outbox_path("/providers/jira/outbox/op%2F1"));
        for path in [
            "/providers//outbox",
            "/providers/jira/outbox/",
            "/providers/jira/outbox/a/b",
            "/providers/jira/tickets/outbox",
            "/providers/jira/outboxes",
        ] {
            assert!(!is_provider_outbox_path(path), "{path}");
        }
    }

    #[test]
    fn corebackend_reports_default_git_provider_and_qualified_ticket_identity() {
        let (_d, backend) = core();
        let providers = call(&backend, "hotsheet_providers", json!({}));
        assert_eq!(providers.as_array().unwrap().len(), 1);
        assert_eq!(providers[0]["provider"], "git");
        assert_eq!(providers[0]["default"], true);
        assert_eq!(providers[0]["capabilities"]["offline_mutation"], true);
        let connection = providers[0]["connection_id"].as_str().unwrap();

        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"provider-aware"}),
        );
        assert_eq!(created["connection_id"], connection);
        assert_eq!(created["native_id"], created["id"]);
        assert_eq!(
            created["qualified_id"],
            format!("{connection}:{}", created["id"].as_str().unwrap())
        );
    }

    #[test]
    fn hs2_9fphwy_corebackend_create_records_the_calling_actor() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"agent filed", "actor_role":"ai", "actor_id":"claude-1"}),
        );
        assert_eq!(created["created_by"], json!({"role":"ai","id":"claude-1"}));
        let fetched = call(
            &backend,
            "hotsheet_get",
            json!({"id": created["slug"].clone()}),
        );
        assert_eq!(fetched["created_by"], created["created_by"]);
        let rows = call(&backend, "hotsheet_query", json!({}));
        let row = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["slug"] == created["slug"])
            .unwrap();
        assert_eq!(row["created_by"], created["created_by"]);
    }

    #[test]
    fn hs2_bzq5v6_corebackend_create_records_ai_for_human_and_refuses_other_roles() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"requested in chat", "actor_role":"ai", "actor_id":"claude-1",
                   "on_behalf_of":"human"}),
        );
        assert_eq!(
            created["created_by"],
            json!({"role":"ai","id":"claude-1","on_behalf_of":"human"})
        );
        let fetched = call(
            &backend,
            "hotsheet_get",
            json!({"id": created["slug"].clone()}),
        );
        assert_eq!(fetched["created_by"], created["created_by"]);
        for role in ["human", "system"] {
            let refused = call(
                &backend,
                "hotsheet_create",
                json!({"title":"refused", "actor_role": role, "on_behalf_of":"human"}),
            );
            let message = refused["error"].as_str().unwrap_or_default();
            assert!(message.contains("on_behalf_of is only valid"), "{refused}");
        }
        let rows = call(&backend, "hotsheet_query", json!({}));
        assert!(
            rows.as_array()
                .unwrap()
                .iter()
                .all(|row| row["title"] != "refused")
        );
    }

    #[test]
    fn hs2_bzq5v6_create_tool_forwards_on_behalf_of_and_documents_it() {
        let backend = FakeBackend::default();
        handle_message(
            &req(
                "tools/call",
                json!({ "name": "hotsheet_create", "arguments": {
                    "title": "Fix it", "actor_role": "ai", "on_behalf_of": "human" } }),
            ),
            &backend,
        )
        .unwrap();
        assert!(backend.calls.borrow()[0].contains(r#""on_behalf_of":"human""#));
        let tools = handle_message(&req("tools/list", json!({})), &backend).unwrap();
        let create = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "hotsheet_create")
            .unwrap()
            .clone();
        assert_eq!(
            create["inputSchema"]["properties"]["on_behalf_of"]["enum"],
            json!(["human"])
        );
        let description = create["description"].as_str().unwrap();
        assert!(description.contains("on_behalf_of \"human\""));
        assert!(description.contains("on your own initiative"));
    }

    #[test]
    fn a_notification_gets_no_reply() {
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        assert!(handle_message(&note, &FakeBackend::default()).is_none());
    }

    #[test]
    fn unknown_method_is_an_rpc_error() {
        let r = handle_message(&req("nope", json!({})), &FakeBackend::default()).unwrap();
        assert_eq!(r["error"]["code"], -32601);
    }

    #[test]
    fn create_tool_proxies_a_post() {
        let backend = FakeBackend::default();
        let r = handle_message(
            &req(
                "tools/call",
                json!({ "name": "hotsheet_create", "arguments": { "title": "Fix it" } }),
            ),
            &backend,
        )
        .unwrap();
        assert_eq!(r["result"]["isError"], false);
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("HS-NEW999")
        );
        assert!(backend.calls.borrow()[0].starts_with("POST /tickets"));
        assert!(backend.calls.borrow()[0].contains("Fix it"));
    }

    #[test]
    fn query_tool_forwards_filters() {
        let backend = FakeBackend::default();
        handle_message(
            &req(
                "tools/call",
                json!({ "name": "hotsheet_query", "arguments": { "status": "started", "text": "x" } }),
            ),
            &backend,
        );
        let call = backend.calls.borrow()[0].clone();
        assert!(call.starts_with("GET /tickets"));
        assert!(call.contains("status"));
        assert!(call.contains("started"));
    }

    /// HS2-85XD8S: `hotsheet_query` declared and forwarded only the created/updated
    /// bounds, so completed/verified bounds were silently dropped on every backend.
    #[test]
    fn hs2_85xd8s_query_tool_forwards_and_declares_completed_and_verified_bounds() {
        let bounds = [
            "completed_after",
            "completed_before",
            "verified_after",
            "verified_before",
        ];
        let tools = tools_list();
        let query = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "hotsheet_query")
            .unwrap();
        for bound in bounds {
            assert_eq!(
                query["inputSchema"]["properties"][bound]["type"], "string",
                "{bound} is declared"
            );
            let backend = FakeBackend::default();
            handle_message(
                &req(
                    "tools/call",
                    json!({ "name": "hotsheet_query",
                            "arguments": { bound: "2026-12-01T00:00:00Z" } }),
                ),
                &backend,
            );
            let call = backend.calls.borrow()[0].clone();
            assert!(call.starts_with("GET /tickets"), "{call}");
            assert!(call.contains(bound), "{bound} is forwarded: {call}");
            assert!(call.contains("2026-12-01"), "{bound} value: {call}");
        }
    }

    #[test]
    fn query_tool_forwards_checkout_paging_to_the_server() {
        let backend = FakeBackend::default();
        handle_message(
            &req(
                "tools/call",
                json!({ "name": "hotsheet_query", "arguments": {
                    "checkout": "web", "page_size": 50, "cursor": "v3.abc",
                    "sort": "updated", "direction": "descending"
                } }),
            ),
            &backend,
        );
        let call = backend.calls.borrow()[0].clone();
        assert!(call.starts_with("GET /checkouts/web/tickets"), "{call}");
        assert!(call.contains("page_size") && call.contains("50"), "{call}");
        assert!(call.contains("cursor") && call.contains("v3.abc"), "{call}");
        assert!(
            call.contains("direction") && call.contains("descending"),
            "{call}"
        );
    }

    // HS2-Z1NY93: list reads need canonical ticket files, not the per-ticket
    // writer's migration and atomic-update checks during synthetic setup.
    fn seed_bounded_ticket_store(store: &FsStore) {
        let now = hotsheet_model::Timestamp::new("2026-09-25T00:00:00Z");
        for index in 0..501 {
            let id = hotsheet_model::Ulid::new();
            let ticket = hotsheet_model::Ticket::new(
                id,
                hotsheet_model::derive_slug(&id, "BIG"),
                format!("ticket {index:03}"),
                "",
                now.clone(),
                now.clone(),
            );
            let path = store.ticket_path(&id);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, hotsheet_model::to_file_string(&ticket)).unwrap();
        }
    }

    /// HS2-CYXS0N: the serverless checkout query applies the server's 500-row bound and
    /// rejects cursor paging it cannot serve instead of silently returning everything.
    #[test]
    fn corebackend_checkout_query_is_bounded_like_the_server() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let store_root = root.path().join("BIG.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("BIG")).unwrap();
        seed_bounded_ticket_store(&store);
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &checkout_root,
                Some("project"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let backend =
            CoreBackend::new(FsStore::open(&store_root).unwrap()).with_checkout_registry(registry);
        let path = format!("/checkouts/{}/tickets", checkout.id);
        let get = |pairs: &[(&str, &str)]| {
            let pairs = pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<Vec<_>>();
            backend.get(&path, &pairs)
        };
        let implicit = get(&[]).unwrap_err();
        assert_eq!(implicit.status, Some(400));
        assert!(implicit.message.contains("more than 500 tickets match"));
        assert_eq!(get(&[("limit", "501")]).unwrap_err().status, Some(400));
        // HS2-JVF20F: page_size pages serverlessly; a bare cursor still needs page_size.
        let paged = get(&[("page_size", "10")]).unwrap();
        assert_eq!(paged["items"].as_array().unwrap().len(), 10);
        assert_eq!(paged["counts"]["total"], 501);
        let bare = get(&[("cursor", "v2.00")]).unwrap_err();
        assert_eq!(bare.status, Some(400));
        assert_eq!(bare.message, "cursor requires page_size");
        let capped = get(&[("limit", "500"), ("sort", "title")]).unwrap();
        assert_eq!(capped["truncated"], true);
        let capped = capped["items"].as_array().unwrap();
        assert_eq!(capped.len(), 500);
        assert_eq!(capped[0]["title"], "ticket 000");
        assert_eq!(
            get(&[("text", "ticket 007")])
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    /// HS2-9DV32Q: a serverless checkout cannot read hosted sources, so the
    /// available Git rows carry the same partial warning as the HTTP backend.
    #[test]
    fn hs2_9dv32q_serverless_checkout_query_reports_partial_and_truncated() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let store_root = root.path().join("HS.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        for title in ["Alpha", "Bravo"] {
            ops::create(
                &store,
                hotsheet_model::Ulid::new(),
                "HS",
                hotsheet_model::Timestamp::new("2026-10-01T00:00:00Z"),
                hotsheet_ticketing::NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &checkout_root,
                Some("project"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let backend = CoreBackend::new(FsStore::open(&store_root).unwrap()).with_checkout_registry(
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(
                root.path().join("home/checkouts.json"),
            ),
        );
        let query = |backend: &dyn Backend, limit: usize| {
            call(
                backend,
                "hotsheet_query",
                json!({ "checkout": checkout.id, "sort": "title", "limit": limit }),
            )
        };
        let complete = query(&backend, 2);
        assert!(complete.is_array(), "{complete}");
        let truncated = query(&backend, 1);
        assert_eq!(truncated["items"].as_array().unwrap().len(), 1);
        assert_eq!(truncated["partial"], false);
        assert_eq!(truncated["truncated"], true);
        assert!(
            truncated["warnings"][0]
                .as_str()
                .unwrap()
                .contains("requested limit")
        );

        let providers = hotsheet_ticketing::ProviderConfigRegistry::new(
            root.path().join("home/providers.json"),
        );
        let connection = hotsheet_ticketing::ProviderConnection {
            id: "github-synthetic".into(),
            provider: "github".into(),
            locator: "synthetic/project".into(),
            name: None,
            default: false,
            settings: json!({"credential":{"secret":"synthetic-key"}}),
            disabled: false,
        };
        providers.save(std::slice::from_ref(&connection)).unwrap();
        registry
            .add_registered_connection(&providers, &checkout.id, &connection, false)
            .unwrap();
        let partial = query(&backend, 2);
        assert_eq!(partial["items"].as_array().unwrap().len(), 2);
        assert_eq!(partial["partial"], true);
        assert_eq!(partial["truncated"], false);
        assert!(
            partial["warnings"][0]
                .as_str()
                .unwrap()
                .contains("sources were omitted")
        );
    }

    /// HS2-DX78E7: a serverless checkout page keeps the server's source set, names each
    /// enabled hosted source it cannot read in `source_errors`, and counts only the git
    /// rows it read; a disabled connection is left out as on the server. An external-only
    /// checkout answers with no rows and the omitted sources instead of failing.
    #[test]
    fn hs2_dx78e7_serverless_checkout_pages_name_omitted_hosted_sources() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let store_root = root.path().join("HS.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        for title in ["Alpha", "Bravo", "Charlie"] {
            ops::create(
                &store,
                hotsheet_model::Ulid::new(),
                "HS",
                hotsheet_model::Timestamp::new("2026-10-01T00:00:00Z"),
                hotsheet_ticketing::NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &checkout_root,
                Some("project"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let backend = CoreBackend::new(FsStore::open(&store_root).unwrap()).with_checkout_registry(
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(
                root.path().join("home/checkouts.json"),
            ),
        );
        let query = |checkout: &str, args: Value| {
            let mut args = args;
            args["checkout"] = Value::from(checkout);
            call(&backend, "hotsheet_query", args)
        };
        let list = |checkout: &str, params: &[(&str, &str)]| {
            backend.get(
                &format!("/checkouts/{checkout}/tickets"),
                &params
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect::<Vec<_>>(),
            )
        };
        let git_only = list(&checkout.id, &[("sort", "title"), ("page_size", "2")]).unwrap();
        assert!(git_only.get("source_errors").is_none(), "{git_only}");
        let git_cursor = git_only["next_cursor"].as_str().unwrap().to_owned();

        // Synthetic connections in the store's own registry: one enabled, one disabled.
        let providers = hotsheet_ticketing::ProviderConfigRegistry::for_store_in(
            &root.path().join("home"),
            &store_root,
        )
        .unwrap();
        let connection =
            |id: &str, provider: &str, disabled: bool| hotsheet_ticketing::ProviderConnection {
                id: id.into(),
                provider: provider.into(),
                locator: format!("synthetic/{id}"),
                name: None,
                default: false,
                settings: json!({"credential":{"secret":"synthetic-key"}}),
                disabled,
            };
        let enabled = connection("github-synthetic", "github", false);
        let off = connection("jira-synthetic", "jira", true);
        providers.save(&[enabled.clone(), off.clone()]).unwrap();
        for linked in [&enabled, &off] {
            registry
                .add_registered_connection(&providers, &checkout.id, linked, false)
                .unwrap();
        }
        let expected_error = format!("github-synthetic: {SERVERLESS_HOSTED_SOURCE_UNAVAILABLE}");
        let titles = |page: &Value| {
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        let first = query(&checkout.id, json!({"sort": "title", "page_size": 2}));
        assert_eq!(titles(&first), ["Alpha", "Bravo"], "{first}");
        assert_eq!(first["source_errors"], json!([expected_error]));
        assert_eq!(first["counts"]["total"], 3);
        // The cursor carries the server's source set, with the hosted source exhausted.
        let cursor = first["next_cursor"].as_str().unwrap().to_owned();
        let hex = cursor.strip_prefix("v3.").unwrap();
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let decoded: Value = serde_json::from_slice(&bytes).unwrap();
        let git_key = hotsheet_ticketing::checkout_page::git_source_key(
            &hotsheet_ticketing::git_connection_id(&store),
        );
        assert_eq!(decoded["sources"].as_array().unwrap().len(), 2, "{decoded}");
        assert_eq!(decoded["sources"][0]["key"], git_key.as_str());
        assert_eq!(decoded["sources"][1]["key"], "provider:github-synthetic");
        assert_eq!(decoded["sources"][1]["exhausted"], true);

        let rest = query(
            &checkout.id,
            json!({"sort": "title", "page_size": 2, "cursor": cursor, "counts": false}),
        );
        assert_eq!(titles(&rest), ["Charlie"], "{rest}");
        assert!(rest.get("next_cursor").is_none_or(Value::is_null));
        assert_eq!(rest["counts"], Value::Null);
        assert_eq!(rest["source_errors"], json!([expected_error]));
        // A cursor computed for the git-only source set is stale, not reinterpreted.
        let stale = list(
            &checkout.id,
            &[
                ("sort", "title"),
                ("page_size", "2"),
                ("cursor", &git_cursor),
            ],
        );
        assert!(stale.unwrap_err().message.contains("stale"));
        // `source=git` restricts the read to git, as on the server, so nothing is omitted.
        let git_rows = list(
            &checkout.id,
            &[("sort", "title"), ("page_size", "5"), ("source", "git")],
        )
        .unwrap();
        assert_eq!(titles(&git_rows), ["Alpha", "Bravo", "Charlie"]);
        assert!(git_rows.get("source_errors").is_none(), "{git_rows}");
        assert!(
            list(&checkout.id, &[("source", "github")])
                .unwrap_err()
                .message
                .contains("source must be git")
        );

        // An external-only checkout reads as empty and partial rather than failing.
        let external_root = root.path().join("external");
        std::fs::create_dir(&external_root).unwrap();
        let external = registry
            .register(&external_root, Some("external"), None, Vec::new())
            .unwrap();
        registry
            .add_registered_connection(&providers, &external.id, &enabled, false)
            .unwrap();
        let page = query(&external.id, json!({"page_size": 5}));
        assert_eq!(page["items"], json!([]), "{page}");
        assert_eq!(page["source_errors"], json!([expected_error]));
        assert_eq!(page["counts"]["total"], 0);
        let unpaged = query(&external.id, json!({}));
        assert_eq!(unpaged["items"], json!([]), "{unpaged}");
        assert_eq!(unpaged["partial"], true);
        assert_eq!(unpaged["source_errors"], json!([expected_error]));
        // Ticket reads by id still need a linked git store.
        assert!(
            backend
                .get(&format!("/checkouts/{}/tickets/HS-1", external.id), &[])
                .unwrap_err()
                .message
                .contains("no linked ticket stores")
        );
    }

    /// HS2-C1E8Q4: the partial envelope names each omitted source when the backend
    /// knows it, and naming one marks the result partial even without a header.
    #[test]
    fn hs2_c1e8q4_checkout_array_result_names_omitted_sources() {
        let rows = json!([{"title": "Alpha"}]);
        assert_eq!(
            checkout_array_result(rows.clone(), Vec::new(), false, false),
            rows
        );
        let named = checkout_array_result(rows.clone(), vec!["gh: offline".into()], false, false);
        assert_eq!(named["items"], rows);
        assert_eq!(named["partial"], true);
        assert_eq!(named["truncated"], false);
        assert_eq!(named["source_errors"], json!(["gh: offline"]));
        assert!(
            named["warnings"][0]
                .as_str()
                .unwrap()
                .contains("sources were omitted")
        );
        // A partial read whose failed sources are unknown (an older server) stays unnamed.
        let unnamed = checkout_array_result(rows.clone(), Vec::new(), true, true);
        assert_eq!(unnamed["partial"], true);
        assert_eq!(unnamed["truncated"], true);
        assert!(unnamed.get("source_errors").is_none(), "{unnamed}");
        // A non-array value (an error body) passes through untouched.
        let error = json!({"error": "nope"});
        assert_eq!(
            checkout_array_result(error.clone(), vec!["gh: offline".into()], true, true),
            error
        );
    }

    /// HS2-C1E8Q4: serverless `hotsheet_query` checkout reads never come back silently
    /// incomplete. With a local store plus enabled GitHub and GitLab sources (and a
    /// disabled Jira one), unpaged arrays and `page_size` pages alike return the local
    /// rows, name both enabled hosted sources in `source_errors` in link order, and
    /// keep the server's `provider:{connection id}` cursor keys; `source=git` and a
    /// disabled source are not reported as omitted.
    #[test]
    fn hs2_c1e8q4_serverless_checkout_reads_name_skipped_hosted_sources() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let store_root = root.path().join("HS.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        for title in ["Alpha", "Bravo", "Charlie"] {
            ops::create(
                &store,
                hotsheet_model::Ulid::new(),
                "HS",
                hotsheet_model::Timestamp::new("2026-10-01T00:00:00Z"),
                hotsheet_ticketing::NewTicket {
                    title: title.into(),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &checkout_root,
                Some("project"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let providers = hotsheet_ticketing::ProviderConfigRegistry::for_store_in(
            &root.path().join("home"),
            &store_root,
        )
        .unwrap();
        let connection =
            |id: &str, provider: &str, disabled: bool| hotsheet_ticketing::ProviderConnection {
                id: id.into(),
                provider: provider.into(),
                locator: format!("synthetic/{id}"),
                name: None,
                default: false,
                settings: json!({"credential":{"secret":"synthetic-key"}}),
                disabled,
            };
        let linked = [
            connection("github-synthetic", "github", false),
            connection("gitlab-synthetic", "gitlab", false),
            connection("jira-synthetic", "jira", true),
        ];
        providers.save(&linked).unwrap();
        for source in &linked {
            registry
                .add_registered_connection(&providers, &checkout.id, source, false)
                .unwrap();
        }
        let backend = CoreBackend::new(FsStore::open(&store_root).unwrap()).with_checkout_registry(
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(
                root.path().join("home/checkouts.json"),
            ),
        );
        let query = |args: Value| {
            let mut args = args;
            args["checkout"] = Value::from(checkout.id.as_str());
            args["sort"] = Value::from("title");
            call(&backend, "hotsheet_query", args)
        };
        let titles = |rows: &Value| {
            rows.as_array()
                .unwrap_or_else(|| panic!("not an array: {rows}"))
                .iter()
                .map(|item| item["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let expected = json!([
            format!("github-synthetic: {SERVERLESS_HOSTED_SOURCE_UNAVAILABLE}"),
            format!("gitlab-synthetic: {SERVERLESS_HOSTED_SOURCE_UNAVAILABLE}"),
        ]);

        // Unpaged: every local row, flagged partial, both enabled sources named.
        let unpaged = query(json!({}));
        assert_eq!(titles(&unpaged["items"]), ["Alpha", "Bravo", "Charlie"]);
        assert_eq!(unpaged["partial"], true, "{unpaged}");
        assert_eq!(unpaged["truncated"], false);
        assert_eq!(unpaged["source_errors"], expected);
        // Unpaged with a limit: truncated as well, still naming the omitted sources.
        let limited = query(json!({"limit": 1}));
        assert_eq!(titles(&limited["items"]), ["Alpha"]);
        assert_eq!(limited["partial"], true);
        assert_eq!(limited["truncated"], true);
        assert_eq!(limited["source_errors"], expected);
        assert_eq!(limited["warnings"].as_array().unwrap().len(), 2);

        // `page_size` pages: the same names on every page, and a cursor over the
        // server's source set (one local key, then both provider keys, exhausted).
        let first = query(json!({"page_size": 2}));
        assert_eq!(titles(&first["items"]), ["Alpha", "Bravo"], "{first}");
        assert_eq!(first["source_errors"], expected);
        assert_eq!(first["counts"]["total"], 3);
        let cursor = first["next_cursor"].as_str().unwrap().to_owned();
        let hex = cursor.strip_prefix("v3.").unwrap();
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let decoded: Value = serde_json::from_slice(&bytes).unwrap();
        let keys = decoded["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|source| source["key"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            keys,
            [
                hotsheet_ticketing::checkout_page::git_source_key(
                    &hotsheet_ticketing::git_connection_id(&store),
                ),
                "provider:github-synthetic".to_owned(),
                "provider:gitlab-synthetic".to_owned(),
            ]
        );
        assert_eq!(decoded["sources"][1]["exhausted"], true);
        assert_eq!(decoded["sources"][2]["exhausted"], true);
        let rest = query(json!({"page_size": 2, "cursor": cursor}));
        assert_eq!(titles(&rest["items"]), ["Charlie"], "{rest}");
        assert!(rest.get("next_cursor").is_none_or(Value::is_null));
        assert_eq!(rest["source_errors"], expected);

        // `source=git` (a route parameter, not a `hotsheet_query` argument) restricts the
        // read, so nothing is omitted and the unpaged result stays a plain array.
        let local_only = backend
            .get(
                &format!("/checkouts/{}/tickets", checkout.id),
                &[
                    ("sort".to_owned(), "title".to_owned()),
                    ("source".to_owned(), "git".to_owned()),
                ],
            )
            .unwrap();
        assert_eq!(
            titles(&local_only),
            ["Alpha", "Bravo", "Charlie"],
            "{local_only}"
        );
    }

    #[test]
    fn hs2_2z11a5_serverless_create_links_only_successful_follow_ups() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let store_root = root.path().join("tickets.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&checkout_root, Some("project"), None, vec![store_root])
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let path = format!("/checkouts/{}/tickets", checkout.id);
        let source = backend
            .send("POST", &path, &json!({"title":"Source"}))
            .unwrap();
        let source_id = source["id"].as_str().unwrap();
        let source_ref = format!(
            "@{}/{}",
            checkout.id,
            source["qualified_id"].as_str().unwrap()
        );
        assert!(
            backend
                .send(
                    "POST",
                    &path,
                    &json!({
                        "title": "Rejected",
                        "status": "verified",
                        "follow_up_to": source_ref
                    })
                )
                .is_err()
        );
        let before = backend.get(&format!("{path}/{source_id}"), &[]).unwrap();
        assert!(before["follow_ups"].as_array().is_none_or(Vec::is_empty));
        let target = backend
            .send(
                "POST",
                &path,
                &json!({
                    "title": "Next work",
                    "follow_up_to": source_ref
                }),
            )
            .unwrap();
        let after = backend.get(&format!("{path}/{source_id}"), &[]).unwrap();
        assert_eq!(after["follow_ups"][0]["project_id"], checkout.id);
        assert_eq!(
            after["follow_ups"][0]["connection_id"],
            target["connection_id"]
        );
        assert_eq!(after["follow_ups"][0]["native_id"], target["native_id"]);
        let repaired = backend.send(
            "POST",
            &format!("/checkouts/{}/follow-up-links", checkout.id),
            &json!({
                "source": source_ref,
                "target": format!("@{}/{}", checkout.id, target["qualified_id"].as_str().unwrap())
            }),
        ).unwrap();
        assert_eq!(repaired["linked"], true);
        let after_retry = backend.get(&format!("{path}/{source_id}"), &[]).unwrap();
        assert_eq!(after_retry["follow_ups"].as_array().unwrap().len(), 1);
    }

    /// HS2-JVF20F: the serverless backend pages a multi-store checkout with the shared
    /// value-keyset merge, so a whole checkout is reachable without a running server.
    #[test]
    fn corebackend_pages_a_multi_store_checkout_through_the_query_tool() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let mut stores = Vec::new();
        for (prefix, titles) in [
            ("AAA", ["delta", "Alpha", "golf", "echo"].as_slice()),
            ("BBB", ["charlie", "Bravo", "foxtrot"].as_slice()),
        ] {
            let store_root = root.path().join(format!("{prefix}.hs2"));
            let store = FsStore::init_git(&store_root, &StoreMetadata::new(prefix)).unwrap();
            for title in titles {
                ops::create(
                    &store,
                    hotsheet_model::Ulid::new(),
                    prefix,
                    hotsheet_model::Timestamp::new("2026-09-25T00:00:00Z"),
                    hotsheet_ticketing::NewTicket {
                        title: (*title).into(),
                        tags: vec!["t".into()],
                        ..Default::default()
                    },
                )
                .unwrap();
            }
            stores.push(store_root);
        }
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&checkout_root, Some("project"), None, stores.clone())
            .unwrap();
        let backend =
            CoreBackend::new(FsStore::open(&stores[0]).unwrap()).with_checkout_registry(registry);
        let by_path = call(
            &backend,
            "hotsheet_query",
            json!({"checkout": checkout_root, "fields": "title", "limit": 1}),
        );
        assert_eq!(by_path["items"].as_array().unwrap().len(), 1, "{by_path}");
        assert_eq!(by_path["truncated"], true);
        let resolved = call(
            &backend,
            "hotsheet_resolve_checkout",
            json!({"reference": checkout_root}),
        );
        assert_eq!(resolved["id"], checkout.id);
        let query = |args: Value| -> Value {
            let mut args = args;
            args["checkout"] = Value::from(checkout.id.clone());
            let response = handle_message(
                &req(
                    "tools/call",
                    json!({ "name": "hotsheet_query", "arguments": args }),
                ),
                &backend,
            )
            .unwrap();
            let text = response["result"]["content"][0]["text"].as_str().unwrap();
            serde_json::from_str(text).unwrap_or_else(|_| json!({ "error": text }))
        };

        // Walk the whole checkout two rows at a time in global title order.
        let mut titles = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            let mut args = json!({ "sort": "title", "page_size": 2, "fields": "title" });
            if let Some(cursor) = &cursor {
                args["cursor"] = Value::from(cursor.clone());
            }
            let page = query(args);
            assert_eq!(page["counts"]["total"], 7, "{page}");
            for item in page["items"].as_array().unwrap() {
                assert!(item["store"].as_str().unwrap().ends_with(".hs2"));
                titles.push(item["title"].as_str().unwrap().to_owned());
            }
            pages += 1;
            match page["next_cursor"].as_str() {
                Some(next) => cursor = Some(next.to_owned()),
                None => break,
            }
        }
        assert_eq!(
            titles,
            [
                "Alpha", "Bravo", "charlie", "delta", "echo", "foxtrot", "golf"
            ]
        );
        assert_eq!(pages, 4);

        // Mutating the last emitted row between pages neither skips nor repeats rows.
        let first = query(json!({ "sort": "title", "page_size": 3 }));
        let cursor = first["next_cursor"].as_str().unwrap().to_owned();
        let last = first["items"][2]["id"].as_str().unwrap().to_owned();
        let store = FsStore::open(std::path::Path::new(
            first["items"][2]["store"].as_str().unwrap(),
        ))
        .unwrap();
        let mut ticket = ops::resolve(&store, &last).unwrap().unwrap();
        ticket.title = "zulu".into();
        store.write_ticket(&ticket).unwrap();
        let rest = query(json!({ "sort": "title", "page_size": 10, "cursor": cursor }));
        let rest = rest["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["title"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(rest, ["delta", "echo", "foxtrot", "golf", "zulu"]);

        // HS2-VPEAM4: counts=false returns an explicit null and still pages.
        let uncounted = query(json!({ "sort": "title", "page_size": 4, "counts": false }));
        assert!(uncounted["counts"].is_null(), "{uncounted}");
        assert_eq!(uncounted["items"].as_array().unwrap().len(), 4);
        let rest = query(json!({
            "sort": "title", "page_size": 4, "counts": false,
            "cursor": uncounted["next_cursor"].as_str().unwrap()
        }));
        assert_eq!(rest["items"].as_array().unwrap().len(), 3);
        assert!(rest["counts"].is_null());
        let bad = backend
            .get(
                &format!("/checkouts/{}/tickets", checkout.id),
                &[
                    ("page_size".to_owned(), "2".to_owned()),
                    ("counts".to_owned(), "maybe".to_owned()),
                ],
            )
            .unwrap_err();
        assert_eq!(bad.status, Some(400));
        assert_eq!(bad.message, "counts must be true or false");

        // A cursor is bound to its filters, sort, and size bounds.
        let stale =
            query(json!({ "sort": "title", "page_size": 2, "tags": "t", "cursor": cursor }));
        assert!(
            stale["error"]
                .as_str()
                .unwrap()
                .contains("stale checkout ticket cursor")
        );
        let resorted = query(json!({ "sort": "id", "page_size": 2, "cursor": cursor }));
        assert!(
            resorted["error"]
                .as_str()
                .unwrap()
                .contains("stale checkout ticket cursor")
        );
        for size in [0, 501] {
            let invalid = query(json!({ "page_size": size }));
            assert!(
                invalid["error"]
                    .as_str()
                    .unwrap()
                    .contains("page_size must be between 1 and 500"),
                "{invalid}"
            );
        }
        let garbage = query(json!({ "page_size": 2, "cursor": "v2.zz" }));
        assert!(
            garbage["error"]
                .as_str()
                .unwrap()
                .contains("invalid checkout ticket cursor")
        );
    }

    /// HS2-3JEFQT: the serverless store-level query applies the same 500-row bound as the
    /// server and pages with page_after.
    #[test]
    fn corebackend_store_query_is_bounded_and_pages_with_page_after() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(root.path(), &StoreMetadata::new("BIG")).unwrap();
        seed_bounded_ticket_store(&store);
        let backend = CoreBackend::new(store);
        let get = |pairs: &[(&str, &str)]| {
            let pairs = pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<Vec<_>>();
            backend.get("/tickets", &pairs)
        };
        let implicit = get(&[]).unwrap_err();
        assert_eq!(implicit.status, Some(400));
        assert!(implicit.message.contains("more than 500 tickets match"));
        assert!(implicit.message.contains("page_after"));
        assert_eq!(get(&[("limit", "501")]).unwrap_err().status, Some(400));
        assert_eq!(
            get(&[("text", "ticket 007")])
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let first = get(&[("limit", "500"), ("sort", "id"), ("fields", "id")]).unwrap();
        let first = first.as_array().unwrap();
        assert_eq!(first.len(), 500);
        let last = first[499]["id"].as_str().unwrap();
        let rest = get(&[("limit", "500"), ("sort", "id"), ("page_after", last)]).unwrap();
        assert_eq!(rest.as_array().unwrap().len(), 1);

        // Through the MCP tool, an uncapped store query fails explicitly instead of
        // returning every row.
        let response = handle_message(
            &req(
                "tools/call",
                json!({ "name": "hotsheet_query", "arguments": {} }),
            ),
            &backend,
        )
        .unwrap();
        assert_eq!(response["result"]["isError"], true);
        assert!(
            response["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("more than 500 tickets match")
        );
    }

    #[test]
    fn missing_required_argument_is_a_tool_error() {
        let r = handle_message(
            &req(
                "tools/call",
                json!({ "name": "hotsheet_get", "arguments": {} }),
            ),
            &FakeBackend::default(),
        )
        .unwrap();
        assert_eq!(r["result"]["isError"], true);
        assert!(
            r["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("missing required argument 'id'")
        );
    }

    // ---- CoreBackend: the whole loop, serverless, straight to disk ----------------

    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{FsStore, StoreMetadata, ops};

    /// A CoreBackend over a fresh temp store (real ops, no server).
    fn core() -> (tempfile::TempDir, CoreBackend) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path(), &StoreMetadata::new("HS")).unwrap();
        (dir, CoreBackend::new(store))
    }

    /// HS2-0M383C: an MCP worker with no live terminal is told once, on its next call that
    /// names it, that a sync gave its claim to another machine: as a notice text item after
    /// the tool's own result, and as `claim_conflicts` on an object result. Another worker is
    /// never told, and a refused renew names the loss every time.
    #[test]
    fn hs2_0m383c_an_mcp_worker_is_told_once_of_a_claim_lost_after_sync() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let backend = CoreBackend::new(store.clone());
        let created = call(&backend, "hotsheet_create", json!({"title": "synthetic"}));
        let id = created["id"].as_str().unwrap().to_owned();
        let native = Ulid::from_string(&id).unwrap();
        let base = store.read_ticket(&native).unwrap();
        call(
            &backend,
            "hotsheet_claim",
            json!({"id": id, "worker": "worker-a"}),
        );
        // A pull merges another machine's newer claim over this host's.
        let ours = store.read_ticket(&native).unwrap();
        let mut theirs = base.clone();
        let later = Timestamp::from_datetime(time::OffsetDateTime::now_utc()).plus_minutes(1);
        theirs.claimed_by = Some("worker-b".into());
        theirs.claim_lease_expires_at = Some(later.plus_minutes(30));
        theirs.claim_host = Some("SYNTHETICOTHERHOST".into());
        theirs.claim_history.push(hotsheet_model::ClaimEvent {
            id: Ulid::new(),
            kind: hotsheet_model::ClaimEventKind::Claim,
            worker: "worker-b".into(),
            at: later.clone(),
            lease_expires_at: theirs.claim_lease_expires_at.clone(),
            eta_at: None,
            worker_label: None,
            host: Some("SYNTHETICOTHERHOST".into()),
            reason: None,
            holder: None,
        });
        theirs.updated_at = later;
        let merged = hotsheet_ticketing::merge::merge_tickets(&base, &ours, &theirs).ticket;
        store.write_ticket_committing(&merged).unwrap();
        let now = Timestamp::from_datetime(time::OffsetDateTime::now_utc());
        let reconciled = hotsheet_ticketing::claim_gate::reconcile(&store, &now).unwrap();
        assert_eq!(reconciled.conflicts.len(), 1);

        let raw = |name: &str, args: Value| {
            handle_message(
                &req("tools/call", json!({ "name": name, "arguments": args })),
                &backend,
            )
            .unwrap()["result"]
                .clone()
        };
        // Another worker's call leaves the notice pending.
        let other = raw("hotsheet_get", json!({"id": id, "worker": "worker-z"}));
        assert_eq!(other["content"].as_array().unwrap().len(), 1, "{other}");

        let renew = || raw("hotsheet_renew", json!({"id": id, "worker": "worker-a"}));
        let told = renew();
        assert_eq!(told["isError"], json!(true), "{told}");
        let content = told["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "{told}");
        let refusal = content[0]["text"].as_str().unwrap();
        assert!(
            refusal.contains("lost to 'worker-b' on another machine after a sync"),
            "{refusal}"
        );
        let notice = content[1]["text"].as_str().unwrap();
        assert!(
            notice.contains(&format!("your claim on {} was lost", base.slug))
                && notice.contains("(worker-b)"),
            "{notice}"
        );
        // Told once; the refusal itself still names the loss.
        let again = renew();
        let content = again["content"].as_array().unwrap();
        assert_eq!(content.len(), 1, "{again}");
        assert!(
            content[0]["text"]
                .as_str()
                .unwrap()
                .contains("after a sync")
        );
        assert!(hotsheet_ticketing::claim_gate::pending_conflicts(&store).is_empty());

        // HS2-NMZX5D: the durable loss also refuses progress after the notice was read.
        let refused = raw(
            "hotsheet_update",
            json!({
                "id": id, "started_phase": "working", "actor_role": "ai", "actor_id": "worker-a"
            }),
        );
        assert_eq!(refused["isError"], json!(true), "{refused}");
        let content = refused["content"].as_array().unwrap();
        assert_eq!(content.len(), 1, "{refused}");
        assert!(
            content[0]["text"]
                .as_str()
                .unwrap()
                .contains("your claim was lost to 'worker-b'")
        );

        // Empty, then refill: a newer loss reaches an AI actor's object result as a field.
        let conflict = reconciled.conflicts[0].clone();
        let path = store.root().join(".git/hotsheet-claim-conflicts.json");
        std::fs::write(&path, serde_json::to_string(&[&conflict]).unwrap()).unwrap();
        let updated = raw(
            "hotsheet_update",
            json!({"id": id, "tags": ["synthetic"], "actor_role": "ai", "actor_id": "worker-a"}),
        );
        let content = updated["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "{updated}");
        let result: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["claim_conflicts"][0]["worker"], json!("worker-a"));
        assert_eq!(result["claim_conflicts"][0]["holder"], json!("worker-b"));
        assert!(hotsheet_ticketing::claim_gate::pending_conflicts(&store).is_empty());
    }

    #[test]
    fn hs2_rz7db9_managed_completion_is_a_serverless_conflict_before_writes() {
        use hotsheet_ticketing::{MANAGED_COMPLETION_REQUIRED, ManagedCompletionMode};

        let dir = tempfile::tempdir().unwrap();
        let mut metadata = StoreMetadata::new("HS");
        metadata.managed_completion = Some(ManagedCompletionMode::CooperativeGit);
        let store = FsStore::init_git(dir.path(), &metadata).unwrap();
        let backend = CoreBackend::new(store.clone());
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title": "synthetic ticket"}),
        );
        let id = created["id"].as_str().unwrap();
        let native_id = Ulid::from_string(id).unwrap();
        let before = store.read_ticket(&native_id).unwrap();
        for (method, tail, body) in [
            (
                "PATCH",
                "",
                json!({"status": "verified", "note": "do not append this note"}),
            ),
            ("POST", "/close", json!({"reason": "obsolete"})),
        ] {
            let error = backend
                .send(method, &format!("/tickets/{id}{tail}"), &body)
                .unwrap_err();
            assert_eq!(error.status, Some(409));
            assert!(error.message.contains(MANAGED_COMPLETION_REQUIRED));
        }
        assert_eq!(store.read_ticket(&native_id).unwrap(), before);
    }

    #[test]
    fn hs2_mrcxpx_managed_lifecycle_and_move_are_serverless_conflicts_before_writes() {
        let source_root = tempfile::tempdir().unwrap();
        let mut metadata = StoreMetadata::new("HS");
        metadata.managed_completion =
            Some(hotsheet_ticketing::ManagedCompletionMode::CooperativeGit);
        let source = FsStore::init_git(source_root.path(), &metadata).unwrap();
        let backend = CoreBackend::new(source.clone());
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title": "Synthetic managed ticket"}),
        );
        let id = created["id"].as_str().unwrap();
        let native_id = Ulid::from_string(id).unwrap();
        let before = source.read_ticket(&native_id).unwrap();
        let destination_root = tempfile::tempdir().unwrap();
        let destination =
            FsStore::init_git(destination_root.path(), &StoreMetadata::new("DS")).unwrap();
        for (method, path, body) in [
            (
                "PATCH",
                format!("/tickets/{id}"),
                json!({"status": "deleted"}),
            ),
            (
                "POST",
                "/provider-transfers/move".into(),
                json!({
                    "source": {"connection_id": hotsheet_ticketing::git_connection_id(&source), "native_id": id},
                    "destination_connection": hotsheet_ticketing::git_connection_id(&destination),
                    "destination_locator": destination.root(),
                    "operation_id": "synthetic-managed-move",
                    "confirm": true,
                }),
            ),
        ] {
            let error = backend.send(method, &path, &body).unwrap_err();
            assert_eq!(error.status, Some(409));
            assert!(error.message.contains("managed_lifecycle_unsupported"));
        }
        assert_eq!(source.read_ticket(&native_id).unwrap(), before);
        assert!(destination.list_tickets().unwrap().is_empty());
    }

    /// A renew reports `eta_expired` against the backend's own clock (HS2-DQQ0AX): false
    /// before the estimate, true once it has passed, false again after re-estimating.
    #[test]
    fn corebackend_renew_reports_an_expired_eta_by_its_clock() {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path(), &StoreMetadata::new("HS")).unwrap();
        let clock = std::rc::Rc::new(std::cell::RefCell::new(Timestamp::new(
            "2026-08-19T00:00:00Z",
        )));
        let reading = clock.clone();
        let backend =
            CoreBackend::new(store).with_mint(move || reading.borrow().clone(), Ulid::new);
        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "estimate me" }),
        );
        let slug = created["slug"].as_str().unwrap().to_string();
        let claimed = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": slug, "worker": "agent-1", "lease_minutes": 120, "eta": "30m" }),
        );
        assert_eq!(claimed["claim_eta_at"], "2026-08-19T00:30:00Z");
        let renew = |eta: Option<&str>| {
            let mut args = json!({ "id": slug, "worker": "agent-1", "lease_minutes": 120 });
            if let Some(eta) = eta {
                args["eta"] = eta.into();
            }
            call(&backend, "hotsheet_renew", args)
        };
        *clock.borrow_mut() = Timestamp::new("2026-08-19T00:20:00Z");
        assert_eq!(renew(None)["eta_expired"], false);
        *clock.borrow_mut() = Timestamp::new("2026-08-19T00:31:00Z");
        let late = renew(None);
        assert_eq!(late["eta_expired"], true);
        assert_eq!(
            late["claim_eta_at"], "2026-08-19T00:30:00Z",
            "kept until re-estimated"
        );
        let re_estimated = renew(Some("15m"));
        assert_eq!(re_estimated["eta_expired"], false);
        assert_eq!(re_estimated["claim_eta_at"], "2026-08-19T00:46:00Z");
    }

    #[test]
    fn corebackend_checkout_routes_isolate_auto_context_for_a_shared_store() {
        let root = tempfile::tempdir().unwrap();
        let store_root = root.path().join("tickets.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        let first_root = root.path().join("first");
        let second_root = root.path().join("second");
        std::fs::create_dir(&first_root).unwrap();
        std::fs::create_dir(&second_root).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let first = registry
            .register(&first_root, Some("first"), None, vec![store_root.clone()])
            .unwrap();
        let second = registry
            .register(&second_root, Some("second"), None, vec![store_root])
            .unwrap();
        for (checkout, text) in [(&first, "first project"), (&second, "second project")] {
            checkout
                .settings()
                .set(
                    "auto_context",
                    json!([{"type":"category","key":"issue","text":text}]),
                    hotsheet_ticketing::Scope::Shared,
                )
                .unwrap();
        }
        hotsheet_ticketing::Settings::new(store.root())
            .set(
                "auto_context",
                json!([{"type":"category","key":"issue","text":"legacy store"}]),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
        let ticket = ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::new("2026-09-11T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: "shared".into(),
                category: "issue".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);

        let first_ticket = backend
            .get(
                &format!("/checkouts/{}/tickets/{}", first.id, ticket.slug),
                &[],
            )
            .unwrap();
        let second_ticket = backend
            .send(
                "PATCH",
                &format!("/checkouts/{}/tickets/{}", second.id, ticket.slug),
                &json!({"up_next":true}),
            )
            .unwrap();
        let store_ticket = backend
            .get(&format!("/tickets/{}", ticket.slug), &[])
            .unwrap();

        assert_eq!(
            first_ticket["auto_context"][0]["text"], "first project",
            "{first_ticket}"
        );
        assert_eq!(second_ticket["auto_context"][0]["text"], "second project");
        assert_eq!(store_ticket["auto_context"][0]["text"], "legacy store");
    }

    #[test]
    fn hs2_3pkm43_checkout_query_rechecks_each_designated_store() {
        use hotsheet_ticketing::checkouts::CheckoutRegistry;
        use hotsheet_ticketing::git::run_at;
        use hotsheet_ticketing::store_git::StoreRole;

        let fixture = tempfile::tempdir().unwrap();
        let project = fixture.path().join("project");
        std::fs::create_dir(&project).unwrap();
        run_at(&project, &["init", "--quiet", "--template="]).unwrap();
        let first = project.join("first");
        let second = project.join("second[1]");
        let primary = FsStore::init(&first, &StoreMetadata::new("AA")).unwrap();
        FsStore::init(&second, &StoreMetadata::new("BB")).unwrap();
        let second_metadata = "second[1]/hotsheet-store.json";
        let track = || {
            run_at(
                &project,
                &[
                    "--literal-pathspecs",
                    "add",
                    "--",
                    "first/hotsheet-store.json",
                    second_metadata,
                ],
            )
            .unwrap();
        };
        track();
        let registry = CheckoutRegistry::new(fixture.path().join("checkouts.json"));
        let checkout = registry
            .register(&project, Some("project"), None, vec![first, second.clone()])
            .unwrap();
        let backend = CoreBackend::new(primary).with_checkout_registry(registry);
        let query = || call(&backend, "hotsheet_query", json!({"checkout": checkout.id}));
        assert!(query().get("error").is_none());

        // The second source's metadata and location remain intact. A warm hint must
        // still use the new index and preserve the ordinary source-specific refusal.
        run_at(
            &project,
            &["update-index", "--force-remove", "--", second_metadata],
        )
        .unwrap();
        let direct =
            FsStore::open_admitted(&checkout.stores[1], StoreRole::TicketSource).unwrap_err();
        let refused = query();
        assert_eq!(refused["error"], format!("error 409: {direct}"));
        assert!(second.join("hotsheet-store.json").is_file());
        track();
        assert!(query().get("error").is_none());
    }

    #[test]
    fn corebackend_multi_store_checkout_query_merges_globally_before_limit_and_fields() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let mut store_roots = Vec::new();
        for (prefix, titles) in [("AA", ["Bravo", "Delta"]), ("BB", ["Alpha", "Charlie"])] {
            let store_root = root.path().join(format!("{prefix}.hs2"));
            let store = FsStore::init_git(&store_root, &StoreMetadata::new(prefix)).unwrap();
            for title in titles {
                ops::create(
                    &store,
                    hotsheet_model::Ulid::new(),
                    prefix,
                    hotsheet_model::Timestamp::new("2026-09-11T00:00:00Z"),
                    hotsheet_ticketing::NewTicket {
                        title: title.into(),
                        ..Default::default()
                    },
                )
                .unwrap();
            }
            store_roots.push(store_root);
        }
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&checkout_root, Some("project"), None, store_roots.clone())
            .unwrap();
        let backend = CoreBackend::new(FsStore::open(&store_roots[0]).unwrap())
            .with_checkout_registry(registry);
        let titles = |query: &[(&str, &str)]| {
            let pairs = query
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                .collect::<Vec<_>>();
            let rows = backend
                .get(&format!("/checkouts/{}/tickets", checkout.id), &pairs)
                .unwrap();
            let rows = rows
                .as_array()
                .or_else(|| rows["items"].as_array())
                .unwrap()
                .clone();
            assert!(rows.iter().all(|row| row["store"].is_string()), "{rows:?}");
            rows.iter()
                .map(|row| row["title"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };

        assert_eq!(
            titles(&[("sort", "title")]),
            ["Alpha", "Bravo", "Charlie", "Delta"]
        );
        assert_eq!(
            titles(&[("sort", "title"), ("limit", "3"), ("fields", "title")]),
            ["Alpha", "Bravo", "Charlie"],
            "limit caps the checkout-wide order, not each store"
        );
    }

    /// Call a tool and return the parsed JSON the agent would see (or the error text).
    fn call(backend: &dyn Backend, name: &str, mut args: Value) -> Value {
        // Keep fixture calls independent of the AI worker environment inherited by cargo test.
        // Tests that exercise another role supply it explicitly; the stable id also prevents
        // HOTSHEET_ACTOR_ID from leaking into their expected note authors.
        if MUTATING_TOOLS.contains(&name) {
            let object = args.as_object_mut().expect("tool arguments are an object");
            object.entry("actor_role").or_insert_with(|| json!("human"));
            object
                .entry("actor_id")
                .or_insert_with(|| json!("mcp-test"));
        }
        let r = handle_message(
            &req("tools/call", json!({ "name": name, "arguments": args })),
            backend,
        )
        .unwrap();
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        if r["result"]["isError"] == Value::Bool(true) {
            return json!({ "error": text });
        }
        serde_json::from_str(text).unwrap_or_else(|_| json!({ "raw": text }))
    }

    /// HS2-39CT3J: the serverless tool runs the shared attachment-name repair on the
    /// checkout source holding the named corrupt ticket, like the server route.
    #[cfg(unix)]
    #[test]
    fn hs2_39ct3j_repair_attachment_names_tool_repairs_the_named_corrupt_ticket() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("code");
        let store_root = root.path().join("store");
        std::fs::create_dir_all(&checkout_root).unwrap();
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("TST")).unwrap();
        let ticket = ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "TST",
            hotsheet_model::Timestamp::new("2026-12-16T00:00:00Z"),
            ops::NewTicket {
                title: "Synthetic names".into(),
                ..ops::NewTicket::default()
            },
        )
        .unwrap();
        store
            .write_attachment(
                &ticket.id,
                hotsheet_model::Ulid::new(),
                hotsheet_model::Timestamp::new("2026-12-16T00:00:01Z"),
                "proof.txt",
                b"synthetic",
            )
            .unwrap();
        let path = store.ticket_path(&ticket.id);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replace("filename: proof.txt", "filename: shots\\proof.txt"),
        )
        .unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        registry
            .register(
                &checkout_root,
                Some("names"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let tools = tools_list();
        assert!(
            tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "hotsheet_repair_attachment_names")
        );

        let missing = call(
            &backend,
            "hotsheet_repair_attachment_names",
            json!({ "checkout": "names", "path": store_root.join("tickets/none.md") }),
        );
        assert!(
            missing["error"]
                .as_str()
                .unwrap()
                .contains("no longer present")
        );

        let repaired = call(
            &backend,
            "hotsheet_repair_attachment_names",
            json!({ "checkout": "names", "path": path }),
        );
        assert_eq!(repaired["refused"], json!([]), "{repaired}");
        assert_eq!(repaired["repaired"][0]["slug"], ticket.slug);
        assert_eq!(
            repaired["repaired"][0]["renames"],
            json!([{ "from": "shots\\proof.txt", "to": "proof.txt" }])
        );
        let reopened = FsStore::open(&store_root).unwrap();
        assert!(
            reopened
                .list_tickets_resilient()
                .unwrap()
                .corrupt
                .is_empty()
        );
    }

    #[test]
    fn hs2_f1qj03_note_doctor_uses_real_store_and_shared_report() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(root.path(), &StoreMetadata::new("TST")).unwrap();
        let mut ticket = ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "TST",
            hotsheet_model::Timestamp::new("2026-01-01T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: "Synthetic note diagnosis".into(),
                category: "issue".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let note_id = hotsheet_model::Ulid::new();
        ticket.notes.push(hotsheet_model::Note {
            id: note_id,
            kind: hotsheet_model::NoteKind::Activity,
            kind_explicit: true,
            created_at: hotsheet_model::Timestamp::new("2026-01-01T00:01:00Z"),
            edited_at: hotsheet_model::Timestamp::new("2026-01-01T00:01:00Z"),
            summary: None,
            confidence: None,
            feedback_for: None,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: "Progress".into(),
        });
        store.write_ticket(&ticket).unwrap();
        let backend = CoreBackend::new(store);
        let result = call(
            &backend,
            "hotsheet_note_doctor",
            json!({"id": ticket.slug, "note": note_id.to_string()}),
        );
        assert_eq!(result["ticket_id"], ticket.id.to_string());
        assert_eq!(result["findings"][0]["id"], "missing_summary");
        assert_eq!(result["findings"][0]["note_id"], note_id.to_string());
    }

    #[test]
    fn annotate_attachment_tool_uses_shared_store_and_attributed_activity() {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(root.path(), &StoreMetadata::new("HS")).unwrap();
        let ticket = ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::new("2026-10-08T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: "MCP annotations".into(),
                category: "issue".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let attachment_id = hotsheet_model::Ulid::new();
        store
            .write_attachment_with_metadata(
                &ticket.id,
                attachment_id,
                hotsheet_model::Timestamp::new("2026-10-08T00:01:00Z"),
                "proof.png",
                b"proof",
                hotsheet_model::AttachmentMetadata::default(),
            )
            .unwrap();
        let backend = CoreBackend::new(store.clone());
        let args = json!({
            "id": ticket.slug,
            "attachment": "proof.png",
            "annotations": [{"id":"a","x":10,"y":20,"width":30,"height":40}],
            "actor_role": "ai",
            "actor_id": "annotator"
        });
        let updated = call(&backend, "hotsheet_annotate_attachment", args.clone());
        assert_eq!(updated["attachments"][0]["annotations"][0]["id"], "a");
        let saved = store.read_ticket(&ticket.id).unwrap();
        assert_eq!(saved.notes.len(), 1);
        assert_eq!(
            saved.notes[0].actor.as_ref().unwrap().id.as_deref(),
            Some("annotator")
        );
        let unchanged = call(&backend, "hotsheet_annotate_attachment", args);
        assert!(unchanged.get("error").is_none());
        assert_eq!(store.read_ticket(&ticket.id).unwrap().notes.len(), 1);
        let shaped = call(
            &backend,
            "hotsheet_annotate_attachment",
            json!({
                "id": ticket.slug,
                "attachment": attachment_id.to_string(),
                "annotations": [{"id":"arrow","x":1000,"y":2000,"width":5000,"height":1,
                    "shape":{"type":"arrow","points":[{"x":1000,"y":2000},{"x":6000,"y":2000}]}}]
            }),
        );
        assert_eq!(
            shaped["attachments"][0]["annotations"][0]["shape"]["type"],
            "arrow"
        );
        let read = call(&backend, "hotsheet_get", json!({ "id": ticket.slug }));
        assert_eq!(
            read["attachments"][0]["annotations"][0]["shape"]["points"][1]["x"],
            6000
        );
        let intended = call(
            &backend,
            "hotsheet_annotate_attachment",
            json!({
                "id": ticket.slug,
                "attachment": attachment_id.to_string(),
                "annotations": [{"id":"intent","x":10,"y":20,"width":30,"height":40,
                    "intents":["comment","bug","future_focus"]}]
            }),
        );
        assert_eq!(intended["schema"], hotsheet_model::INTENT_SCHEMA_VERSION);
        let read = call(&backend, "hotsheet_get", json!({ "id": ticket.slug }));
        assert_eq!(
            read["attachments"][0]["annotations"][0]["intents"][2],
            "future_focus"
        );
        let invalid = call(
            &backend,
            "hotsheet_annotate_attachment",
            json!({
                "id": ticket.slug,
                "attachment": attachment_id.to_string(),
                "annotations": [{"id":"bad","x":9999,"y":0,"width":2,"height":1}]
            }),
        );
        assert!(
            invalid["error"]
                .as_str()
                .unwrap()
                .contains("valid shape geometry and bounding boxes")
        );
        assert_eq!(store.read_ticket(&ticket.id).unwrap().notes.len(), 3);
    }

    #[test]
    fn attachment_lifecycle_tools_use_checkout_and_persist_to_git_store() {
        let root = tempfile::tempdir().unwrap();
        let store_root = root.path().join("tickets.hs2");
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        let checkout_root = root.path().join("project");
        std::fs::create_dir(&checkout_root).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        registry
            .register(&checkout_root, Some("project"), None, vec![store_root])
            .unwrap();
        let ticket = ops::create(
            &store,
            Ulid::new(),
            "HS",
            Timestamp::new("2026-10-08T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: "Attachment lifecycle".into(),
                category: "issue".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let attachment_id = Ulid::new();
        store
            .write_attachment_with_metadata(
                &ticket.id,
                attachment_id,
                Timestamp::new("2026-10-08T00:01:00Z"),
                "proof.png",
                b"proof",
                hotsheet_model::AttachmentMetadata::default(),
            )
            .unwrap();
        let backend = CoreBackend::new(store.clone()).with_checkout_registry(registry);
        let base = json!({"checkout":"project","id":ticket.slug});
        let mut metadata = base.clone();
        metadata["attachments"] = json!([attachment_id.to_string()]);
        metadata["metadata"] =
            json!({"batch_id":"run-1","batch_label":"Evidence","purpose":"correctness_evidence"});
        let grouped = call(
            &backend,
            "hotsheet_set_attachment_metadata",
            metadata.clone(),
        );
        assert_eq!(grouped["attachments"][0]["batch_id"], "run-1");
        let unchanged = call(&backend, "hotsheet_set_attachment_metadata", metadata);
        assert_eq!(unchanged["updated_at"], grouped["updated_at"]);
        let mut invalid = base.clone();
        invalid["attachments"] = json!([attachment_id.to_string()]);
        invalid["metadata"] = json!({"batch_label":"missing id"});
        assert!(
            call(&backend, "hotsheet_set_attachment_metadata", invalid)["error"]
                .as_str()
                .unwrap()
                .contains("batch_label requires batch_id")
        );
        let mut rename = base.clone();
        rename["attachment"] = json!(attachment_id.to_string());
        rename["filename"] = json!("renamed.png");
        let renamed = call(&backend, "hotsheet_rename_attachment", rename.clone());
        assert_eq!(renamed["attachments"][0]["filename"], "renamed.png");
        let unchanged = call(&backend, "hotsheet_rename_attachment", rename.clone());
        assert_eq!(unchanged["updated_at"], renamed["updated_at"]);
        assert_eq!(
            store.read_attachment(&ticket.id, &attachment_id).unwrap().1,
            b"proof"
        );
        let mut delete = base;
        delete["attachment"] = json!(attachment_id.to_string());
        let deleted = call(&backend, "hotsheet_delete_attachment", delete.clone());
        assert!(deleted["attachments"].as_array().unwrap().is_empty());
        assert!(call(&backend, "hotsheet_delete_attachment", delete)["error"].is_string());
        let unsupported = call(
            &backend,
            "hotsheet_rename_attachment",
            json!({"checkout":"project","id":"external:42","attachment":attachment_id.to_string(),"filename":"x.png"}),
        );
        assert!(
            unsupported["error"]
                .as_str()
                .unwrap()
                .contains("does not support git-backed attachment editing")
        );
    }

    #[test]
    fn attachment_lifecycle_tools_forward_checkout_routes() {
        let backend = FakeBackend::default();
        let id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
        call(
            &backend,
            "hotsheet_rename_attachment",
            json!({
                "checkout":"project","id":"HS-1","attachment":id,"filename":"renamed.png"
            }),
        );
        call(
            &backend,
            "hotsheet_set_attachment_metadata",
            json!({
                "checkout":"project","id":"HS-1","attachments":[id],
                "metadata":{"batch_id":"run-1","purpose":"correctness_evidence"}
            }),
        );
        call(
            &backend,
            "hotsheet_delete_attachment",
            json!({
                "checkout":"project","id":"HS-1","attachment":id
            }),
        );
        let calls = backend.calls.borrow();
        assert!(calls[0].starts_with(&format!(
            "PATCH /checkouts/project/tickets/HS-1/attachments/{id} "
        )));
        assert!(calls[1].starts_with("PATCH /checkouts/project/tickets/HS-1/attachments "));
        assert!(calls[1].contains("\"attachment_ids\""));
        assert!(calls[2].starts_with(&format!(
            "DELETE /checkouts/project/tickets/HS-1/attachments/{id} "
        )));
    }

    #[test]
    fn render_result_switches_to_compact_above_the_threshold() {
        // A small result stays pretty (indented, multi-line) for readability.
        let small = render_result(&json!({ "a": 1, "b": 2 }));
        assert!(
            small.contains('\n'),
            "small result should be pretty-printed"
        );

        // A large result drops to compact (no indentation newlines) to save tokens.
        let big: Vec<Value> = (0..3000)
            .map(|i| json!({ "slug": format!("HS-{i:05}"), "title": "some title text" }))
            .collect();
        let out = render_result(&Value::Array(big));
        assert!(out.len() > PRETTY_MAX_BYTES);
        assert!(
            !out.contains('\n'),
            "a large result should be compact JSON, not pretty-printed"
        );
    }

    #[test]
    fn announce_is_a_tool_but_errors_serverless() {
        // It's advertised in the tool list.
        let tools = tools_list();
        let names: Vec<&str> = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"hotsheet_announce"));

        // Serverless (CoreBackend) has no WS bus → a clear "needs a server" error.
        let (_d, backend) = core();
        let r = call(&backend, "hotsheet_announce", json!({ "message": "hi" }));
        assert!(
            r["error"]
                .as_str()
                .unwrap_or("")
                .contains("needs a running server"),
            "expected a needs-a-server error, got {r}"
        );
    }

    #[test]
    fn checkout_targeting_routes_query_get_create_and_update() {
        let backend = FakeBackend::default();
        call(
            &backend,
            "hotsheet_query",
            json!({"checkout":"web","status":"started"}),
        );
        call(
            &backend,
            "hotsheet_get",
            json!({"checkout":"web","id":"HS-X"}),
        );
        call(
            &backend,
            "hotsheet_create",
            json!({"checkout":"web","store":"abc","title":"x"}),
        );
        call(
            &backend,
            "hotsheet_update",
            json!({"checkout":"web","id":"HS-X","title":"y"}),
        );
        call(
            &backend,
            "hotsheet_assign",
            json!({"checkout":"web","id":"HS-X","assignees":["dev@example.com"]}),
        );
        call(
            &backend,
            "hotsheet_restore",
            json!({"checkout":"web","id":"HS-X"}),
        );
        let calls = backend.calls.borrow();
        assert!(calls[0].starts_with("GET /checkouts/web/tickets"));
        assert!(calls[1].starts_with("GET /checkouts/web/tickets/HS-X"));
        assert!(calls[2].starts_with("POST /checkouts/web/tickets?store=abc"));
        assert!(!calls[2].contains("\"checkout\""));
        assert!(calls[3].starts_with("PATCH /checkouts/web/tickets/HS-X"));
        assert!(calls[4].starts_with("POST /checkouts/web/tickets/HS-X/assign"));
        assert!(calls[5].starts_with("POST /checkouts/web/tickets/HS-X/restore"));
    }

    #[test]
    fn hs2_vhwwa6_checkout_paths_are_one_http_route_segment() {
        let backend = FakeBackend::default();
        call(
            &backend,
            "hotsheet_query",
            json!({"checkout":"/tmp/synthetic project","open":true}),
        );
        call(
            &backend,
            "hotsheet_resolve_checkout",
            json!({"reference":"/tmp/synthetic project"}),
        );
        let calls = backend.calls.borrow();
        assert!(calls[0].starts_with("GET /checkouts/%2Ftmp%2Fsynthetic%20project/tickets"));
        assert_eq!(calls[1], "GET /checkouts/%2Ftmp%2Fsynthetic%20project []");
    }

    #[test]
    fn project_session_defaults_to_checkout_but_preserves_qualified_targets() {
        let backend = FakeBackend::default();
        for arguments in [
            json!({"id":"HS-X"}),
            json!({"checkout":"other","id":"HS-X"}),
            json!({"connection":"jira-work","id":"42"}),
        ] {
            let message = req(
                "tools/call",
                json!({"name":"hotsheet_get","arguments":arguments}),
            );
            handle_message_for_checkout(&message, &backend, Some("code-project"));
        }
        let calls = backend.calls.borrow();
        assert!(calls[0].starts_with("GET /checkouts/code-project/tickets/HS-X"));
        assert!(calls[1].starts_with("GET /checkouts/other/tickets/HS-X"));
        assert!(calls[2].starts_with("GET /providers/jira-work/tickets/42"));
    }

    /// HS2-JZ7RG9 (replaces the HS2-XA5ZCN refusal): claim, renew and release with a provider
    /// connection route to the checkout-qualified process-claim route with the native id, the
    /// worker, label and lease; the local checkout path is unchanged. Without a checkout, or with
    /// `force`, a provider lease is refused before any backend call.
    #[test]
    fn hs2_jz7rg9_provider_connection_lease_tools_route_to_the_process_claim_route() {
        let backend = FakeBackend::default();
        for (name, action) in [
            ("hotsheet_claim", "claim"),
            ("hotsheet_release", "release"),
            ("hotsheet_renew", "renew"),
        ] {
            let routed = handle_message_for_checkout(
                &req(
                    "tools/call",
                    json!({"name": name, "arguments": {"id": "DEMO 7", "connection": "jira-demo", "worker": "agent", "label": "Agent", "lease_minutes": 15}}),
                ),
                &backend,
                Some("code-project"),
            )
            .unwrap();
            assert_ne!(routed["result"]["isError"], true, "{name}: {routed}");
            let calls = lease_calls(&backend);
            let call = calls.last().unwrap();
            assert!(
                call.starts_with(&format!(
                    "POST /checkouts/code-project/providers/jira-demo/tickets/DEMO%207/process-claim/{action} "
                )),
                "{name}: {call}"
            );
            assert!(
                call.contains("\"worker\":\"agent\"")
                    && call.contains("\"label\":\"Agent\"")
                    && call.contains("\"lease_minutes\":15"),
                "{name}: {call}"
            );
            // The provider lease asks its checkout for lost claims, not a `/providers` route.
            assert!(
                backend
                    .calls
                    .borrow()
                    .iter()
                    .any(|call| call.starts_with("POST /checkouts/code-project/claim-conflicts ")),
                "{name}"
            );

            let before = lease_calls(&backend).len();
            let no_checkout = handle_message_for_checkout(
                &req(
                    "tools/call",
                    json!({"name": name, "arguments": {"id": "42", "connection": "github-issues", "worker": "agent"}}),
                ),
                &backend,
                None,
            )
            .unwrap();
            assert_eq!(no_checkout["result"]["isError"], true, "{name}");
            let text = no_checkout["result"]["content"][0]["text"]
                .as_str()
                .unwrap();
            assert!(text.contains("needs checkout"), "{name}: {text}");
            let forced = handle_message_for_checkout(
                &req(
                    "tools/call",
                    json!({"name": name, "arguments": {"id": "42", "connection": "github-issues", "worker": "agent", "force": true}}),
                ),
                &backend,
                Some("code-project"),
            )
            .unwrap();
            assert_eq!(forced["result"]["isError"], true, "{name}");
            assert_eq!(
                lease_calls(&backend).len(),
                before,
                "{name}: refused without a call"
            );

            let local = handle_message_for_checkout(
                &req(
                    "tools/call",
                    json!({"name": name, "arguments": {"id": "HS-1", "worker": "agent"}}),
                ),
                &backend,
                Some("code-project"),
            )
            .unwrap();
            assert_ne!(
                local["result"]["isError"], true,
                "{name}: a local ticket still claims through the launched checkout"
            );
            let calls = lease_calls(&backend);
            assert!(
                calls
                    .last()
                    .unwrap()
                    .starts_with("POST /checkouts/code-project/tickets/HS-1/"),
                "{calls:?}"
            );
        }
    }

    /// HS2-JZ7RG9: the serverless backend serves the provider process-claim routes through the
    /// same workflow as the server, reading the checkout's project binding, and returns a lost
    /// provider claim once through `/claim-conflicts`.
    #[test]
    fn hs2_jz7rg9_serverless_provider_process_claims_match_the_server() {
        use hotsheet_resource_claims::ticket_claims::{BoundSource, HolderKeying, TicketClaims};
        use hotsheet_resource_claims::{
            ClaimKey, LocalBackend, ManualClock, OfflinePolicy, StaticKeyProvider,
        };
        use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind, Scope};
        use std::sync::Arc;

        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let home = root.path().join("home");
        let store_root = root.path().join("S.hs2");
        FsStore::init_git(&store_root, &StoreMetadata::new("S")).unwrap();
        let registry =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
        let checkout = registry
            .register(&project, Some("project"), None, vec![store_root.clone()])
            .unwrap();
        let backend =
            CoreBackend::new(FsStore::open(&store_root).unwrap()).with_checkout_registry(registry);
        let lease = |name: &str, args: Value| {
            handle_message_for_checkout(
                &req("tools/call", json!({"name": name, "arguments": args})),
                &backend,
                Some(&checkout.id),
            )
            .unwrap()["result"]
                .clone()
        };
        let text = |result: &Value| result["content"][0]["text"].as_str().unwrap().to_owned();

        let unbound = lease(
            "hotsheet_claim",
            json!({"id": "42", "connection": "github-demo", "worker": "worker-a"}),
        );
        assert_eq!(unbound["isError"], true);
        assert!(text(&unbound).contains("resource source bind"), "{unbound}");

        Scope::Project {
            root: project.clone(),
        }
        .update(|registry| {
            registry.upsert_configuration(BackendConfiguration::new(
                "project-local",
                BackendKind::Local,
            )?)?;
            registry.bind_source("github-demo", "project-local");
            Ok(())
        })
        .unwrap();
        let claimed = lease(
            "hotsheet_claim",
            json!({"id": "42", "connection": "github-demo", "worker": "worker-a", "label": "Session A"}),
        );
        assert_ne!(claimed["isError"], true, "{claimed}");
        let status: Value = serde_json::from_str(&text(&claimed)).unwrap();
        assert_eq!(status["holder"]["holder"], "Session A");
        assert_eq!(status["configuration"], "project-local");
        let held = lease(
            "hotsheet_claim",
            json!({"id": "42", "connection": "github-demo", "worker": "worker-b"}),
        );
        assert_eq!(held["isError"], true);
        assert!(text(&held).contains("held_by"), "{held}");
        let path = format!(
            "/checkouts/{}/providers/github-demo/tickets/42/process-claim",
            checkout.id
        );
        let seen = backend
            .get(&path, &[("worker".into(), "worker-b".into())])
            .unwrap();
        assert_eq!(seen["holder"]["mine"], false);
        let renewed = lease(
            "hotsheet_renew",
            json!({"id": "42", "connection": "github-demo", "worker": "worker-a"}),
        );
        assert_ne!(renewed["isError"], true, "{renewed}");
        let released = lease(
            "hotsheet_release",
            json!({"id": "42", "connection": "github-demo", "worker": "worker-a"}),
        );
        let released: Value = serde_json::from_str(&text(&released)).unwrap();
        assert_eq!(released["released"], true);
        assert!(backend.get(&path, &[]).unwrap()["holder"].is_null());

        // A loss recorded under this machine home reaches its worker once.
        let clock = Arc::new(ManualClock::new(1_000_000_000_000));
        let source = BoundSource {
            configuration: "shared".into(),
            binding_scope: "machine",
            offline: OfflinePolicy::FailClosed,
            keying: HolderKeying::Required,
            backend: Arc::new(LocalBackend::new(
                root.path().join("backend"),
                clock.clone(),
                Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([2; 32]))),
            )),
        };
        let claims =
            TicketClaims::with_resolver(&home, Arc::new(move |_: &str| Ok(Some(source.clone()))));
        let minute = std::time::Duration::from_secs(60);
        claims
            .claim("jira-demo", "DEMO-7", "worker-x", None, minute)
            .unwrap();
        clock.advance_ms(61_000);
        claims
            .claim("jira-demo", "DEMO-7", "worker-y", Some("Session Y"), minute)
            .unwrap();
        claims.reconcile("jira-demo", "DEMO-7").unwrap();
        let take = || {
            backend
                .send(
                    "POST",
                    &format!("/checkouts/{}/claim-conflicts", checkout.id),
                    &json!({"workers": ["worker-x"]}),
                )
                .unwrap()
        };
        let told = take();
        assert_eq!(
            told["process_claim_conflicts"][0]["holder"], "Session Y",
            "{told}"
        );
        assert!(take().get("process_claim_conflicts").is_none());
    }

    #[test]
    fn hs2_av80c4_project_claim_next_targets_the_launched_checkout() {
        let backend = FakeBackend::default();
        let send = |arguments: Value, checkout: Option<&str>| {
            handle_message_for_checkout(
                &req(
                    "tools/call",
                    json!({"name":"hotsheet_claim_next","arguments":arguments}),
                ),
                &backend,
                checkout,
            )
            .unwrap()
        };
        send(
            json!({"worker":"agent","eta":"45m","actor_role":"ai","actor_id":"agent"}),
            Some("code-project"),
        );
        send(
            json!({"checkout":"other","worker":"agent"}),
            Some("code-project"),
        );
        send(json!({"worker":"agent"}), None);
        let refused = send(
            json!({"connection":"github-issues","worker":"agent"}),
            Some("code-project"),
        );
        assert_eq!(refused["result"]["isError"], true);
        assert!(
            refused["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("claim-next is unsupported for a provider connection")
        );
        let calls = lease_calls(&backend);
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert!(calls[0].starts_with("POST /checkouts/code-project/claim-next "));
        assert!(calls[0].contains("\"eta\":\"45m\""), "{}", calls[0]);
        assert!(!calls[0].contains("\"checkout\""), "{}", calls[0]);
        assert!(
            calls[0].contains("\"actor\":{\"id\":\"agent\",\"role\":\"ai\"}"),
            "{}",
            calls[0]
        );
        assert!(calls[1].starts_with("POST /checkouts/other/claim-next "));
        assert!(calls[2].starts_with("POST /claim-next "));
    }

    /// The tool requests a fake backend recorded, without the HS2-0M383C lost-claim reads that
    /// follow each call naming a worker.
    fn lease_calls(backend: &FakeBackend) -> Vec<String> {
        backend
            .calls
            .borrow()
            .iter()
            .filter(|call| !call.contains("/claim-conflicts "))
            .cloned()
            .collect()
    }

    #[test]
    fn hs2_em6ywp_project_claim_lifecycle_targets_the_ticket_checkout() {
        let backend = FakeBackend::default();
        for name in ["hotsheet_claim", "hotsheet_renew", "hotsheet_release"] {
            let message = req(
                "tools/call",
                json!({"name":name,"arguments":{"id":"TST-EXACT","worker":"agent","actor_role":"ai","actor_id":"agent"}}),
            );
            handle_message_for_checkout(&message, &backend, Some("code-project"));
        }
        handle_message_for_checkout(
            &req(
                "tools/call",
                json!({"name":"hotsheet_claim","arguments":{"checkout":"other","id":"TST-EXACT","worker":"agent"}}),
            ),
            &backend,
            Some("code-project"),
        );
        let calls = lease_calls(&backend);
        assert!(calls[0].starts_with("POST /checkouts/code-project/tickets/TST-EXACT/claim "));
        assert!(calls[1].starts_with("POST /checkouts/code-project/tickets/TST-EXACT/renew "));
        assert!(calls[2].starts_with("POST /checkouts/code-project/tickets/TST-EXACT/release "));
        assert!(calls[3].starts_with("POST /checkouts/other/tickets/TST-EXACT/claim "));
        assert!(
            calls[..3]
                .iter()
                .all(|call| call.contains("\"actor\":{\"id\":\"agent\",\"role\":\"ai\"}"))
        );
    }

    #[test]
    fn hs2_2mzwzt_advisory_tools_keep_checkout_and_provider_identity() {
        let backend = FakeBackend::default();
        let arguments = json!({
            "checkout": "/tmp/synthetic project",
            "connection_id": "jira-eng",
            "native_id": "ENG-9"
        });
        call(
            &backend,
            "hotsheet_advisory_claim_status",
            arguments.clone(),
        );
        call(
            &backend,
            "hotsheet_advisory_claim_event",
            json!({
                "checkout": "/tmp/synthetic project",
                "connection_id": "jira-eng",
                "native_id": "ENG-9",
                "worker": "synthetic-worker",
                "operation_id": "v2:2000000000000:synthetic-worker-0001",
                "kind": {"type":"claim","expires_unix_ms":2_000_000_300_000_i64},
                "provisional": true,
                "actor_role": "ai",
                "actor_id": "synthetic-worker"
            }),
        );
        let calls = backend.calls.borrow();
        let path = "/checkouts/%2Ftmp%2Fsynthetic%20project/providers/jira-eng/tickets/ENG-9/advisory-claim";
        assert_eq!(calls[0], format!("GET {path} []"));
        assert!(calls[1].starts_with(&format!("POST {path} ")));
        assert!(calls[1].contains("\"provisional\":true"));
        assert!(calls[1].contains("\"actor\":{\"id\":\"synthetic-worker\",\"role\":\"ai\"}"));
        assert!(!calls[1].contains("connection_id"));
    }

    #[test]
    fn hs2_2mzwzt_serverless_advisory_requests_fail_explicitly() {
        let (_dir, backend) = core();
        let path = "/checkouts/synthetic/providers/jira-eng/tickets/ENG-9/advisory-claim";
        for result in [
            backend.get(path, &[]),
            backend.send("POST", path, &json!({"worker":"synthetic"})),
        ] {
            let error = result.unwrap_err();
            assert_eq!(error.status, Some(409));
            assert!(error.message.contains("require a running Hot Sheet server"));
        }
    }

    #[test]
    fn hs2_2mzwzt_advisory_status_preserves_conflict_and_remote_error() {
        struct AdvisoryBackend {
            fail: bool,
        }
        impl Backend for AdvisoryBackend {
            fn get(&self, _: &str, _: &[(String, String)]) -> Result<Value, BackendError> {
                if self.fail {
                    return Err(BackendError {
                        status: Some(409),
                        message: "malformed remote advisory marker".into(),
                    });
                }
                Ok(json!({
                    "projection": {"claims": [
                        {"worker":"one","operation_id":"one","expires_unix_ms":2_000_000_300_000_i64},
                        {"worker":"two","operation_id":"two","expires_unix_ms":2_000_000_300_000_i64}
                    ],"conflicted":true,"invalid_markers":0},
                    "provisional":true,"remote_verified":true,"automatic_handoff_safe":false,
                    "pending_operation_ids":["one"],
                    "pending_operations":[{"operation_id":"one","state":"needs_attention"}]
                }))
            }
            fn send(&self, _: &str, _: &str, _: &Value) -> Result<Value, BackendError> {
                unreachable!()
            }
        }
        let args = json!({"checkout":"code","connection_id":"jira","native_id":"ENG-9"});
        let conflict = call(
            &AdvisoryBackend { fail: false },
            "hotsheet_advisory_claim_status",
            args.clone(),
        );
        assert_eq!(conflict["projection"]["conflicted"], true);
        assert_eq!(
            conflict["pending_operations"][0]["state"],
            "needs_attention"
        );
        let error = call(
            &AdvisoryBackend { fail: true },
            "hotsheet_advisory_claim_status",
            args,
        );
        assert!(
            error["error"]
                .as_str()
                .unwrap()
                .contains("malformed remote advisory marker")
        );
    }

    #[test]
    fn provider_targeting_routes_mcp_crud_to_the_selected_connection() {
        let backend = FakeBackend::default();
        call(
            &backend,
            "hotsheet_query",
            json!({"connection":"github-main"}),
        );
        call(
            &backend,
            "hotsheet_get",
            json!({"connection":"github-main","id":"42"}),
        );
        call(
            &backend,
            "hotsheet_create",
            json!({"connection":"github-main","title":"remote"}),
        );
        call(
            &backend,
            "hotsheet_close",
            json!({"connection":"github-main","id":"42","reason":"completed"}),
        );
        call(
            &backend,
            "hotsheet_delete_note",
            json!({"connection":"github-main","id":"42","note_id":"comment-7"}),
        );
        call(
            &backend,
            "hotsheet_report_not_working",
            json!({"connection":"github-main","id":"42","note":"broken","expected_token":"v1"}),
        );
        let calls = backend.calls.borrow();
        assert!(calls[0].starts_with("GET /providers/github-main/tickets"));
        assert!(calls[1].starts_with("GET /providers/github-main/tickets/42"));
        assert!(calls[2].starts_with("POST /providers/github-main/tickets"));
        assert!(!calls[2].contains("connection"));
        assert!(calls[3].starts_with("POST /providers/github-main/tickets/42/close"));
        assert!(calls[4].starts_with("DELETE /providers/github-main/tickets/42/notes/comment-7"));
        assert!(calls[5].starts_with("POST /providers/github-main/tickets/42/not-working-json"));
    }

    #[test]
    fn serverless_provider_lifecycle_deletes_note_and_reports_evidence_atomically() {
        let (_dir, backend) = core();
        let connection = call(&backend, "hotsheet_providers", json!({}))[0]["connection_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let created = call(&backend, "hotsheet_create", json!({"title":"Recheck"}));
        let id = created["id"].as_str().unwrap();
        let noted = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note":"temporary note"}),
        );
        let note_id = noted["notes"].as_array().unwrap().last().unwrap()["id"]
            .as_str()
            .unwrap();
        let deleted = call(
            &backend,
            "hotsheet_delete_note",
            json!({"connection":connection,"id":id,"note_id":note_id}),
        );
        assert!(!deleted["notes"].to_string().contains("temporary note"));
        let assigned = call(
            &backend,
            "hotsheet_assign",
            json!({"connection":connection,"id":id,"assignees":["dev@example.com"]}),
        );
        assert_eq!(assigned["assignees"][0], "dev@example.com");
        let completed = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"status":"completed"}),
        );
        let token = completed["updated_at"].as_str().unwrap();
        let reported = call(
            &backend,
            "hotsheet_report_not_working",
            json!({
                "connection":connection,
                "id":id,
                "note":"broken after restart",
                "expected_token":token,
                "evidence":[{"filename":"proof.txt","content_base64":"cHJvb2Y="}]
            }),
        );
        assert_eq!(reported["status"], "not_started");
        assert_eq!(reported["attachments"][0]["filename"], "proof.txt");
        let stale = call(
            &backend,
            "hotsheet_report_not_working",
            json!({"connection":connection,"id":id,"note":"stale","expected_token":token}),
        );
        assert!(stale["error"].as_str().unwrap().contains("changed"));
        let persisted = call(&backend, "hotsheet_get", json!({"id":id}));
        assert_eq!(persisted["attachments"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn restore_rejects_provider_connections_without_a_git_trash_capability() {
        let (_d, backend) = core();
        let result = call(
            &backend,
            "hotsheet_restore",
            json!({"connection":"github-main","id":"42"}),
        );
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .contains("does not support git-backed Hot Sheet Trash restore"),
            "{result}"
        );
    }

    /// HS2-G78TZ9: `hotsheet_get` over the backend's own connection reads the store like the
    /// server's provider route (full body, notes, qualified identity, no computed context);
    /// a foreign connection is an explicit 409 and an unknown id a 404.
    #[test]
    fn hs2_g78tz9_serverless_local_connection_get_reads_the_store() {
        let (_d, backend) = core();
        let connection = call(&backend, "hotsheet_providers", json!({}))[0]["connection_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"Qualified read","details":"synthetic body"}),
        );
        let id = created["id"].as_str().unwrap().to_owned();
        let slug = created["slug"].as_str().unwrap().to_owned();
        call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note":"synthetic note"}),
        );

        for needle in [&id, &slug] {
            let got = call(
                &backend,
                "hotsheet_get",
                json!({"connection":connection,"id":needle}),
            );
            assert_eq!(got["details"], "synthetic body", "{got}");
            assert_eq!(got["notes"][0]["text"], "synthetic note");
            assert_eq!(got["connection_id"], connection);
            assert_eq!(got["native_id"], id);
            assert_eq!(got["qualified_id"], format!("{connection}:{id}"));
            assert_eq!(got["auto_context"], json!([]));
        }

        let foreign = backend
            .get(&format!("/providers/github-main/tickets/{id}"), &[])
            .unwrap_err();
        assert_eq!(foreign.status, Some(409));
        assert_eq!(
            foreign.message,
            "provider connection 'github-main' is not available in the serverless MCP backend"
        );
        let tool = call(
            &backend,
            "hotsheet_get",
            json!({"connection":"github-main","id":id}),
        );
        assert!(
            tool["error"].as_str().unwrap().starts_with("error 409:"),
            "{tool}"
        );
        let missing = backend
            .get(&format!("/providers/{connection}/tickets/HS-404"), &[])
            .unwrap_err();
        assert_eq!(missing.status, Some(404));
        let nested = backend
            .get(&format!("/providers/{connection}/tickets/{id}/notes"), &[])
            .unwrap_err();
        assert!(nested.message.starts_with("unsupported GET"), "{nested:?}");
    }

    #[test]
    fn restore_tool_recovers_a_trashed_ticket_without_a_server() {
        let (_d, backend) = core();
        let providers = call(&backend, "hotsheet_providers", json!({}));
        let connection = providers[0]["connection_id"].as_str().unwrap();
        let created = call(&backend, "hotsheet_create", json!({"title":"Recover me"}));
        let id = created["id"].as_str().unwrap();
        call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"status":"started"}),
        );
        call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"status":"deleted"}),
        );

        let restored = call(
            &backend,
            "hotsheet_restore",
            json!({"connection":connection,"id":id}),
        );
        assert_eq!(restored["status"], "started", "{restored}");
        let again = call(&backend, "hotsheet_restore", json!({"id":id}));
        assert!(
            again["error"]
                .as_str()
                .unwrap()
                .contains("only a ticket in Trash can be restored"),
            "{again}"
        );
    }

    #[test]
    fn assign_tool_mutates_the_store_without_a_server() {
        let (_d, backend) = core();
        let created = call(&backend, "hotsheet_create", json!({"title":"Review me"}));
        let assigned = call(
            &backend,
            "hotsheet_assign",
            json!({
                "id": created["slug"],
                "assignees": ["dev@example.com"],
                "reviews": [{"who":"reviewer@example.com","kind":"review"}]
            }),
        );
        assert_eq!(assigned["assignees"][0], "dev@example.com");
        assert_eq!(
            assigned["review_requests"][0]["who"],
            "reviewer@example.com"
        );
    }

    /// HS2-GWT24J: `remove_reviews` clears review requests by email or id without a server,
    /// and the schema names the field.
    /// HS2-6PDA6C: the serverless assign tool refuses a stale token under the ticket
    /// transaction: the concurrent assignee survives and a stale removal removes nothing.
    #[test]
    fn hs2_6pda6c_serverless_assign_refuses_a_stale_token() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"Synthetic race"}),
        );
        let id = created["id"].as_str().unwrap();
        let base = call(
            &backend,
            "hotsheet_assign",
            json!({"id":id,"assignees":["dana@example.com"],
                "reviews":[{"who":"rev@example.com","kind":"review"}]}),
        );
        let read = base["updated_at"].as_str().unwrap();
        let first = call(
            &backend,
            "hotsheet_assign",
            json!({"id":id,"assignees":["dana@example.com","sam@example.com"],"expected_token":read}),
        );
        assert_eq!(first["assignees"].as_array().unwrap().len(), 2, "{first}");
        let stale = call(
            &backend,
            "hotsheet_assign",
            json!({"id":id,"assignees":["dana@example.com","alex@example.com"],"expected_token":read}),
        );
        assert!(
            stale["error"]
                .as_str()
                .unwrap()
                .contains("changed since it was read"),
            "{stale}"
        );
        let stale_removal = call(
            &backend,
            "hotsheet_assign",
            json!({"id":id,"remove_reviews":["rev@example.com"],"expected_token":read}),
        );
        assert!(stale_removal["error"].is_string(), "{stale_removal}");
        let now = call(&backend, "hotsheet_get", json!({"id":id}));
        assert_eq!(
            now["assignees"],
            json!(["dana@example.com", "sam@example.com"])
        );
        assert_eq!(now["review_requests"].as_array().unwrap().len(), 1);
        let removed = call(
            &backend,
            "hotsheet_assign",
            json!({"id":id,"remove_reviews":["rev@example.com"],"expected_token":now["updated_at"]}),
        );
        assert!(
            removed["review_requests"]
                .as_array()
                .is_none_or(Vec::is_empty),
            "{removed}"
        );
    }

    #[test]
    fn hs2_gwt24j_assign_tool_removes_review_requests() {
        let (_d, backend) = core();
        let created = call(&backend, "hotsheet_create", json!({"title":"Review me"}));
        let added = call(
            &backend,
            "hotsheet_assign",
            json!({
                "id": created["slug"],
                "reviews": [
                    {"who":"dana@example.com","kind":"feedback"},
                    {"who":"sam@example.com","kind":"review"}
                ]
            }),
        );
        assert_eq!(added["review_requests"].as_array().unwrap().len(), 2);
        let removed = call(
            &backend,
            "hotsheet_assign",
            json!({"id": created["slug"], "remove_reviews": ["dana@example.com"]}),
        );
        let left = removed["review_requests"].as_array().unwrap();
        assert_eq!(left.len(), 1, "{removed}");
        assert_eq!(left[0]["who"], "sam@example.com");
        let by = left[0]["by"].as_str().unwrap().to_owned();
        let cleared = call(
            &backend,
            "hotsheet_assign",
            json!({"id": created["slug"], "remove_reviews": [by]}),
        );
        assert!(
            cleared["review_requests"]
                .as_array()
                .is_none_or(Vec::is_empty),
            "{cleared}"
        );
        let schema = tools_list()["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "hotsheet_assign")
            .cloned()
            .unwrap();
        assert!(schema["inputSchema"]["properties"]["remove_reviews"].is_object());
        assert!(schema["inputSchema"]["properties"]["expected_token"].is_object());
    }

    #[test]
    fn query_supports_fields_projection_over_the_shim() {
        let (_d, backend) = core();
        call(
            &backend,
            "hotsheet_create",
            json!({ "title": "a", "category": "bug" }),
        );
        call(
            &backend,
            "hotsheet_create",
            json!({ "title": "b", "category": "task" }),
        );

        // fields=status keeps only status (+ slug, always) on every row.
        let rows = call(&backend, "hotsheet_query", json!({ "fields": "status" }));
        let arr = rows.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        for row in arr {
            let keys: std::collections::HashSet<&str> = row
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(keys, ["slug", "status"].into_iter().collect());
        }
    }

    #[test]
    fn hs2_q2jegk_mcp_fields_trim_names_and_refuse_unknown_keys() {
        let (_d, backend) = core();
        call(&backend, "hotsheet_create", json!({ "title": "a" }));
        let rows = call(
            &backend,
            "hotsheet_query",
            json!({ "fields": "status, title" }),
        );
        let keys: std::collections::HashSet<&str> = rows[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["slug", "status", "title"].into_iter().collect());
        let refused = call(
            &backend,
            "hotsheet_query",
            json!({ "fields": "title, titel" }),
        );
        let error = refused["error"].as_str().unwrap();
        assert!(error.contains("unknown fields: titel"), "{error}");
        let direct = backend
            .get("/tickets", &[("fields".into(), "bogus".into())])
            .unwrap_err();
        assert_eq!(direct.status, Some(400));
    }

    #[test]
    fn hs2_cv5nmc_mcp_explicit_intent_and_kind_correction() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"Synthetic explicit kind"}),
        );
        let id = created["id"].as_str().unwrap();
        let body = "FEEDBACK NEEDED: synthetic marker";
        let explicit = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note":body,"note_kind":"regular"}),
        );
        assert_eq!(explicit["feedback_needed"], false);
        // HS2-C1CFSH: the explicit regular note is written, and the result says it opened
        // no request.
        assert_eq!(
            explicit["warnings"],
            json!([ops::SUPPRESSED_FEEDBACK_MARKER_WARNING]),
            "{explicit}"
        );
        let legacy = call(&backend, "hotsheet_update", json!({"id":id,"note":body}));
        assert_eq!(legacy["feedback_needed"], true);
        assert!(legacy.get("warnings").is_none(), "{legacy}");
        let quoted = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note":"> FEEDBACK NEEDED quoted","note_kind":"regular"}),
        );
        assert!(quoted.get("warnings").is_none(), "{quoted}");
        let note = legacy["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["kind"] == "feedback_needed")
            .unwrap();
        let note_id = &note["id"];
        let corrected = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":note_id,"note_kind":"regular"}),
        );
        assert_eq!(corrected["feedback_needed"], false);
        let fixed = corrected["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == *note_id)
            .unwrap();
        for field in ["id", "text", "created_at"] {
            assert_eq!(fixed[field], note[field]);
        }
        let invalid = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":note_id,"note_kind":"invalid","title":"must not write"}),
        );
        assert!(invalid.get("error").is_some(), "{invalid}");
        let reread = call(&backend, "hotsheet_get", json!({"id":id}));
        assert_eq!(reread["title"], "Synthetic explicit kind");
    }

    /// HS2-4ZC8VT: an AI `hotsheet_update` note that asks a CHOICE under a heading labelled
    /// FEEDBACK NEEDED is written as regular, warns, and `hotsheet_note_doctor` flags it until
    /// the kind is corrected through `note_id`; an AI request citing a note id warns too.
    #[test]
    fn hs2_4zc8vt_mcp_ai_question_stored_as_regular_warns_until_corrected() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"Synthetic unflagged prompt"}),
        );
        let id = created["id"].as_str().unwrap();
        let ai = |mut args: Value| {
            args["actor_role"] = json!("ai");
            args["actor_id"] = json!("synthetic-worker");
            call(&backend, "hotsheet_update", args)
        };
        let question = "## Plan \u{2014} FEEDBACK NEEDED before building\n\n\
                        CHOICE 1: Which layout?\n- Wide\n- Narrow";
        let asked = ai(json!({"id":id,"note":question}));
        assert_eq!(asked["feedback_needed"], false, "{asked}");
        assert_eq!(
            asked["warnings"],
            json!([ops::UNFLAGGED_FEEDBACK_PROMPT_WARNING]),
            "{asked}"
        );
        let note_id = asked["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["text"] == question)
            .unwrap()["id"]
            .clone();
        assert_eq!(
            asked["notes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n["id"] == note_id)
                .unwrap()["kind"],
            "regular"
        );
        let doctor = call(&backend, "hotsheet_note_doctor", json!({"id": id}));
        assert_eq!(
            doctor["findings"],
            json!([{
                "id": "unflagged_feedback_prompt",
                "note_id": note_id,
                "description": doctor["findings"][0]["description"],
                "proposed_operation": doctor["findings"][0]["proposed_operation"],
            }]),
            "{doctor}"
        );
        let corrected = ai(json!({"id":id,"note_id":note_id,"note_kind":"feedback_needed"}));
        assert_eq!(corrected["feedback_needed"], true, "{corrected}");
        assert!(corrected.get("warnings").is_none(), "{corrected}");
        let doctor = call(&backend, "hotsheet_note_doctor", json!({"id": id}));
        assert_eq!(doctor["findings"], json!([]), "{doctor}");
        let cited = ai(json!({
            "id": id,
            "note": "FEEDBACK NEEDED: answer the choices from note 01M94BB8BA8WXZAC5235DYZTAV.",
        }));
        assert_eq!(
            cited["warnings"],
            json!([ops::FEEDBACK_REQUEST_CITES_ID_WARNING]),
            "{cited}"
        );
        // A person's note with the same question keeps its behavior: no warning.
        let human = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note":question}),
        );
        assert!(human.get("warnings").is_none(), "{human}");
    }

    /// HS2-AYSFZ1: `hotsheet_note_doctor` with `all: true` sweeps every open ticket of the
    /// serverless store, lists only tickets with findings, filters by `finding`, skips closed
    /// tickets, and refuses single-ticket arguments or an unknown finding id.
    #[test]
    fn hs2_aysfz1_mcp_note_doctor_all_sweeps_open_tickets() {
        let (_d, backend) = core();
        let create = |title: &str| {
            call(&backend, "hotsheet_create", json!({ "title": title }))["id"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let ai_note = |id: &str, note: &str| {
            call(
                &backend,
                "hotsheet_update",
                json!({"id":id,"note":note,"actor_role":"ai","actor_id":"synthetic-worker"}),
            )
        };
        let question = "CHOICE: Which layout?\n- Wide\n- Narrow";
        let unflagged = create("Synthetic unflagged question");
        ai_note(&unflagged, question);
        let cites = create("Synthetic cited note id");
        ai_note(
            &cites,
            "FEEDBACK NEEDED: answer the choices from note 01M94BB8BA8WXZAC5235DYZTAV.",
        );
        create("Synthetic clean ticket");
        let closed = create("Synthetic closed question");
        ai_note(&closed, question);
        call(
            &backend,
            "hotsheet_update",
            json!({"id":closed,"status":"completed"}),
        );
        let tickets = |sweep: &Value| -> Vec<(String, Vec<String>)> {
            let mut rows: Vec<_> = sweep["tickets"]
                .as_array()
                .unwrap_or_else(|| panic!("{sweep}"))
                .iter()
                .map(|ticket| {
                    (
                        ticket["ticket_id"].as_str().unwrap().to_owned(),
                        ticket["findings"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|finding| finding["id"].as_str().unwrap().to_owned())
                            .collect(),
                    )
                })
                .collect();
            rows.sort();
            rows
        };
        let all = call(&backend, "hotsheet_note_doctor", json!({"all": true}));
        assert_eq!(all["tickets_scanned"], 3, "{all}");
        let mut expected = vec![
            (
                unflagged.clone(),
                vec!["unflagged_feedback_prompt".to_owned()],
            ),
            (
                cites.clone(),
                vec!["feedback_request_cites_note_id".to_owned()],
            ),
        ];
        expected.sort();
        assert_eq!(tickets(&all), expected);
        let filtered = call(
            &backend,
            "hotsheet_note_doctor",
            json!({"all": true, "finding": "unflagged_feedback_prompt"}),
        );
        assert_eq!(filtered["finding"], "unflagged_feedback_prompt");
        assert_eq!(
            tickets(&filtered),
            [(
                unflagged.clone(),
                vec!["unflagged_feedback_prompt".to_owned()]
            )]
        );
        // The single-ticket form is unchanged and agrees with the sweep.
        let single = call(&backend, "hotsheet_note_doctor", json!({"id": unflagged}));
        assert_eq!(single["findings"], filtered["tickets"][0]["findings"]);
        for refused in [
            json!({"all": true, "finding": "unflagged"}),
            json!({"all": true, "id": unflagged}),
            json!({"all": true, "note": "01M94BB8BA8WXZAC5235DYZTAV"}),
            json!({}),
        ] {
            let result = call(&backend, "hotsheet_note_doctor", refused.clone());
            assert!(result.get("error").is_some(), "{refused} -> {result}");
        }
    }

    /// HS2-ZD72B0: `hotsheet_note_doctor` with `all: true` and `checkout` sweeps every Git
    /// store linked to the checkout through the serverless backend, labels each ticket with
    /// its connection and qualified id, lists the Jira source as unsupported, and filters by
    /// `finding`; `id` and `note` still cannot be combined with `all`.
    #[test]
    fn hs2_zd72b0_mcp_note_doctor_all_sweeps_checkout_linked_stores() {
        use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
        use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection};

        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let mut stores = Vec::new();
        let mut slugs = Vec::new();
        for (prefix, text) in [("AA", r"one\ntwo"), ("BB", "Plain progress.")] {
            let store = FsStore::init_git(
                root.path().join(format!("{prefix}.hs2")),
                &StoreMetadata::new(prefix),
            )
            .unwrap();
            let mut ticket = ops::create(
                &store,
                hotsheet_model::Ulid::new(),
                prefix,
                hotsheet_model::Timestamp::new("2026-09-11T00:00:00Z"),
                hotsheet_ticketing::NewTicket {
                    title: format!("Synthetic {prefix} ticket"),
                    ..Default::default()
                },
            )
            .unwrap();
            ticket.notes.push(hotsheet_model::Note {
                id: hotsheet_model::Ulid::new(),
                kind: hotsheet_model::NoteKind::Regular,
                kind_explicit: false,
                created_at: hotsheet_model::Timestamp::new("2026-09-11T00:01:00Z"),
                edited_at: hotsheet_model::Timestamp::new("2026-09-11T00:01:00Z"),
                summary: None,
                confidence: None,
                feedback_for: None,
                feedback_request: false,
                response_to: None,
                ai_feedback: None,
                human_edited: false,
                actor: None,
                text: text.into(),
            });
            store.write_ticket(&ticket).unwrap();
            slugs.push((ticket.id, ticket.slug.clone()));
            stores.push(store);
        }
        let config = ProviderConfigRegistry::for_machine(&home);
        let jira = ProviderConnection {
            id: "synthetic-jira".into(),
            provider: "jira".into(),
            locator: "https://jira.example.invalid/SYN".into(),
            name: None,
            default: false,
            settings: Value::Null,
            disabled: false,
        };
        config.save(std::slice::from_ref(&jira)).unwrap();
        let sources = vec![
            TicketSource::git(stores[0].root()),
            TicketSource {
                connection_id: jira.id.clone(),
                provider: jira.provider.clone(),
                locator: jira.locator.clone(),
            },
            TicketSource::git(stores[1].root()),
        ];
        let first = sources[0].connection_id.clone();
        let registry = CheckoutRegistry::new(home.join("checkouts.json"));
        let checkout = registry
            .register_registered_sources(&config, &project, Some("pair"), None, sources, None)
            .unwrap();
        let backend = CoreBackend::new(stores[0].clone()).with_checkout_registry(registry);

        let sweep = call(
            &backend,
            "hotsheet_note_doctor",
            json!({"all": true, "checkout": "pair"}),
        );
        assert_eq!(sweep["checkout_id"], checkout.id.as_str(), "{sweep}");
        assert_eq!(sweep["tickets_scanned"], 2, "{sweep}");
        let tickets = sweep["tickets"].as_array().unwrap();
        assert_eq!(tickets.len(), 1, "{sweep}");
        assert_eq!(tickets[0]["slug"], slugs[0].1.as_str());
        assert_eq!(tickets[0]["connection_id"], first.as_str());
        assert_eq!(
            tickets[0]["qualified_id"],
            format!("{first}:{}", slugs[0].0).as_str()
        );
        assert_eq!(tickets[0]["findings"][0]["id"], "literal_backslash_n");
        let statuses: Vec<_> = sweep["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["connection_id"].as_str().unwrap().to_owned(),
                    row["status"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        // One row per linked source, in the registry's source order.
        let expected: Vec<_> = checkout
            .sources
            .iter()
            .map(|source| {
                let status = if source.provider == "git" {
                    "swept"
                } else {
                    "unsupported"
                };
                (source.connection_id.clone(), status.to_owned())
            })
            .collect();
        assert_eq!(statuses, expected);
        let jira_row = sweep["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["connection_id"] == "synthetic-jira")
            .unwrap();
        assert!(jira_row["reason"].as_str().unwrap().contains("jira"));

        let filtered = call(
            &backend,
            "hotsheet_note_doctor",
            json!({"all": true, "checkout": "pair", "finding": "unparsed_choice"}),
        );
        assert_eq!(filtered["finding"], "unparsed_choice", "{filtered}");
        assert!(filtered["tickets"].as_array().unwrap().is_empty());
        for refused in [
            json!({"all": true, "checkout": "pair", "finding": "unflagged"}),
            json!({"all": true, "checkout": "pair", "id": slugs[0].1}),
            json!({"all": true, "checkout": "no-such-project"}),
        ] {
            let result = call(&backend, "hotsheet_note_doctor", refused.clone());
            assert!(result.get("error").is_some(), "{refused} -> {result}");
        }
    }

    /// HS2-J4G9GB: `hotsheet_update` with `note_id` links, relinks, and clears an existing
    /// note's response, honors the optimistic token, and refuses an invalid link atomically.
    #[test]
    fn hs2_j4g9gb_mcp_links_an_existing_note_as_a_response() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"Synthetic response link"}),
        );
        let id = created["id"].as_str().unwrap();
        let mut last = Value::Null;
        for (text, kind) in [
            (
                "FEEDBACK NEEDED: first synthetic question",
                "feedback_needed",
            ),
            (
                "FEEDBACK NEEDED: second synthetic question",
                "feedback_needed",
            ),
            ("Synthetic decision: option A", "regular"),
        ] {
            last = call(
                &backend,
                "hotsheet_update",
                json!({"id":id,"note":text,"note_kind":kind}),
            );
        }
        let notes = last["notes"].as_array().unwrap().clone();
        let (first, second, decision) = (&notes[0]["id"], &notes[1]["id"], &notes[2]["id"]);
        let link_of = |ticket: &Value| ticket["notes"][2].get("response_to").cloned();
        let token = last["concurrency_token"].clone();

        let linked = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":decision,"response_to":first,"expected_token":token}),
        );
        assert_eq!(link_of(&linked), Some(first.clone()), "{linked}");
        assert_eq!(linked["notes"].as_array().unwrap().len(), 3);
        let repeat = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":decision,"response_to":first}),
        );
        assert_eq!(repeat["updated_at"], linked["updated_at"], "idempotent");
        // The pre-link token is stale now.
        let stale = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":decision,"response_to":second,"expected_token":token}),
        );
        assert!(stale.get("error").is_some(), "{stale}");
        let relinked = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":decision,"response_to":second}),
        );
        assert_eq!(link_of(&relinked), Some(second.clone()));
        let invalid = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":first,"response_to":second,"title":"must not write"}),
        );
        assert!(invalid.get("error").is_some(), "{invalid}");
        let reread = call(&backend, "hotsheet_get", json!({"id":id}));
        assert_eq!(reread["title"], "Synthetic response link");
        let cleared = call(
            &backend,
            "hotsheet_update",
            json!({"id":id,"note_id":decision,"response_to":null}),
        );
        assert_eq!(link_of(&cleared), None);
    }

    #[test]
    fn corebackend_runs_the_full_loop_with_no_server() {
        let (_d, backend) = core();

        // create
        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "Fix flicker", "category": "bug", "priority": "high", "up_next": true }),
        );
        let id = created["id"].as_str().unwrap().to_string();
        let slug = created["slug"].as_str().unwrap().to_string();
        assert!(slug.starts_with("HS-"));
        assert_eq!(created["priority"], "high");
        assert_eq!(created["status"], "not_started");

        let created_updated_at = created["updated_at"].clone();
        let unqueued = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "up_next": false }),
        );
        assert_eq!(unqueued["up_next"], false);
        assert_eq!(unqueued["updated_at"], created_updated_at);
        let mixed = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "up_next": true, "category": "task" }),
        );
        assert_eq!(mixed["up_next"], true);
        assert_ne!(mixed["updated_at"], created_updated_at);

        // get by slug (resolve is case-insensitive)
        let got = call(
            &backend,
            "hotsheet_get",
            json!({ "id": slug.to_lowercase() }),
        );
        assert_eq!(got["id"], id);
        assert_eq!(got["title"], "Fix flicker");

        // query: up_next + text filter finds it (row shape: enum-as-string)
        let rows = call(
            &backend,
            "hotsheet_query",
            json!({ "up_next": true, "text": "flick" }),
        );
        let arr = rows.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["slug"], slug);
        assert_eq!(arr[0]["priority"], "high");

        let orphan_summary = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_summary": "Missing body" }),
        );
        assert!(
            orphan_summary["error"]
                .as_str()
                .unwrap()
                .contains("requires a non-empty note")
        );

        let warned = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note": "Upload follows: attachment:proof.png." }),
        );
        assert!(
            warned["warnings"][0]
                .as_str()
                .unwrap()
                .contains("attachment:proof.png")
        );
        assert!(
            warned["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| note["text"] == "Upload follows: attachment:proof.png.")
        );

        // update → started, with a progress note appended in the same call
        let updated = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "status": "started", "tags": ["ui", "urgent"], "note": "picked this up", "note_kind": "activity", "note_summary": "Started urgent UI work" }),
        );
        assert_eq!(updated["status"], "started");
        assert_eq!(updated["tags"], json!(["ui", "urgent"]));
        let progress_note = updated["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["text"] == "picked this up")
            .unwrap();
        assert_eq!(progress_note["kind"], "activity");
        assert_eq!(progress_note["summary"], "Started urgent UI work");
        let note_id = progress_note["id"].as_str().unwrap();
        let created_at = progress_note["created_at"].clone();
        let edited = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note": "investigation complete" }),
        );
        let edited_note = edited["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["id"] == note_id)
            .unwrap();
        assert_eq!(edited_note["created_at"], created_at);
        assert_eq!(edited_note["text"], "investigation complete");

        // close → records the outcome AND settles status: a close_reason may never sit on
        // an active status, so closing the `started` ticket moves it to `completed`
        // (HS2-3XHT9P). It drops from an open query and its completed_at is stamped.
        let closed = call(
            &backend,
            "hotsheet_close",
            json!({ "id": id, "reason": "completed" }),
        );
        assert_eq!(closed["close_reason"], "completed");
        assert!(closed["closed_at"].is_string());
        assert_eq!(
            closed["status"], "completed",
            "close settles active → completed"
        );
        assert!(closed["completed_at"].is_string());
        let open = call(&backend, "hotsheet_query", json!({ "open": true }));
        assert!(open.as_array().unwrap().is_empty());

        // Reopening (status → started) clears the close annotation — the inverse half of
        // the invariant, so the two can never disagree.
        let reopened = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "status": "started" }),
        );
        assert_eq!(reopened["status"], "started");
        assert!(
            reopened["close_reason"].is_null(),
            "reopen clears close_reason"
        );
        let open = call(&backend, "hotsheet_query", json!({ "open": true }));
        assert_eq!(open.as_array().unwrap().len(), 1);
    }

    /// HS2-DWTJ43: the direct-core `hotsheet_update` accepts `note_confidence` with the
    /// server's exact validation and returns the per-note and derived scores.
    #[test]
    fn corebackend_update_records_note_confidence() {
        let (_d, backend) = core();
        let created = call(&backend, "hotsheet_create", json!({ "title": "Scored" }));
        let id = created["id"].as_str().unwrap().to_string();
        for (args, message) in [
            (
                json!({ "id": id, "note": "x", "note_confidence": 101 }),
                "integer from 0 to 100",
            ),
            (
                json!({ "id": id, "note": "x", "note_confidence": 8.5 }),
                "integer from 0 to 100",
            ),
            (
                json!({ "id": id, "note": "x", "note_confidence": "82" }),
                "integer from 0 to 100",
            ),
            (
                json!({ "id": id, "status": "completed", "note_confidence": 82 }),
                "requires a non-empty note",
            ),
        ] {
            let error = call(&backend, "hotsheet_update", args.clone());
            assert!(
                error["error"]
                    .as_str()
                    .unwrap_or_default()
                    .contains(message),
                "{args}: {error}"
            );
        }
        let completed = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "status": "completed", "note": "## Confidence\n90", "note_confidence": 90 }),
        );
        assert_eq!(completed["status"], "completed");
        assert_eq!(completed["latest_confidence"], 90);
        let scored = completed["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["confidence"] == 90)
            .unwrap();
        // HS2-CY4CWC: an edit corrects the score with or without new text, rejects an
        // invalid score, and clears it with null; absent keeps it.
        let note_id = scored["id"].clone();
        let scored_note = |ticket: &Value| {
            ticket["notes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|note| note["id"] == note_id)
                .unwrap()
                .clone()
        };
        let edited = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note": "y", "note_confidence": 5 }),
        );
        assert_eq!(scored_note(&edited)["confidence"], 5);
        assert_eq!(scored_note(&edited)["text"], "y");
        assert_eq!(edited["latest_confidence"], 5);
        let invalid = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note_confidence": 101 }),
        );
        assert!(
            invalid["error"]
                .as_str()
                .unwrap()
                .contains("integer from 0 to 100")
        );
        let corrected = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note_confidence": 77 }),
        );
        assert_eq!(scored_note(&corrected)["confidence"], 77);
        assert_eq!(scored_note(&corrected)["text"], "y");
        let text_only = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note": "z" }),
        );
        assert_eq!(scored_note(&text_only)["confidence"], 77);
        let cleared = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note_confidence": null }),
        );
        assert!(scored_note(&cleared).get("confidence").is_none());
        assert!(cleared.get("latest_confidence").is_none());
        // Appending with null still means "no score" for older callers.
        let appended = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note": "plain", "note_confidence": null }),
        );
        let newest = appended["notes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(newest["text"], "plain");
        assert!(newest.get("confidence").is_none());
        // HS2-RD4M29: query rows carry the derived score and filter/sort by it.
        call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note_id": note_id, "note_confidence": 64 }),
        );
        call(&backend, "hotsheet_create", json!({ "title": "Unscored" }));
        let low = call(&backend, "hotsheet_query", json!({ "max_confidence": 70 }));
        assert_eq!(low.as_array().unwrap().len(), 1);
        assert_eq!(low[0]["latest_confidence"], 64);
        let high = call(&backend, "hotsheet_query", json!({ "min_confidence": 65 }));
        // HS2-GSM9AG: `is` takes the web search states, all of which must hold.
        let ai_open = call(&backend, "hotsheet_query", json!({ "is": "open" }));
        assert_eq!(ai_open.as_array().unwrap().len(), 1, "{ai_open}");
        assert_eq!(ai_open[0]["title"], "Unscored");
        let none = call(
            &backend,
            "hotsheet_query",
            json!({ "is": "open,completed" }),
        );
        assert!(none.as_array().unwrap().is_empty());
        assert!(high.as_array().unwrap().is_empty());
        let sorted = call(&backend, "hotsheet_query", json!({ "sort": "confidence" }));
        assert_eq!(sorted[0]["latest_confidence"], 64, "scored first");
        let invalid = call(&backend, "hotsheet_query", json!({ "min_confidence": 101 }));
        assert!(
            invalid["error"]
                .as_str()
                .unwrap()
                .contains("min_confidence must be an integer from 0 to 100")
        );
        let tools = handle_message(&req("tools/list", json!({})), &backend).unwrap();
        let update = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == "hotsheet_update")
            .unwrap();
        assert_eq!(
            update["inputSchema"]["properties"]["note_confidence"]["maximum"],
            100
        );
    }

    /// HS2-R8ZH4K: through MCP, an AI completion of a ticket whose slug-first commit is
    /// only local is refused with `commit_not_on_remote` and changes nothing; once pushed it
    /// completes; with no commits it needs `no_commit`, which is recorded in history; and
    /// `hotsheet_close` takes the same explicit `commits`.
    #[test]
    fn hs2_r8zh4k_ai_completion_requires_commits_on_the_remote_through_mcp() {
        fn git(dir: &std::path::Path, args: &[&str]) -> String {
            let output = hotsheet_ticketing::git::command()
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}");
            String::from_utf8(output.stdout).unwrap()
        }
        let (dir, backend) = core();
        let root = tempfile::tempdir().unwrap();
        let remote = root.path().join("remote.git");
        let code = root.path().join("code");
        std::fs::create_dir(&remote).unwrap();
        git(&remote, &["init", "--quiet", "--bare"]);
        git(
            root.path(),
            &["clone", "--quiet", remote.to_str().unwrap(), "code"],
        );
        std::fs::write(code.join("base.txt"), "base").unwrap();
        git(&code, &["add", "."]);
        git(&code, &["commit", "--quiet", "-m", "base"]);
        git(&code, &["push", "--quiet", "origin", "HEAD:main"]);
        let registry = root.path().join("checkouts.json");
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry)
            .register(&code, None, None, vec![dir.path().to_path_buf()])
            .unwrap();
        let backend = backend.with_checkout_registry(
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(registry),
        );
        let ticket = call(&backend, "hotsheet_create", json!({ "title": "Coded" }));
        let (id, slug) = (
            ticket["id"].as_str().unwrap().to_owned(),
            ticket["slug"].as_str().unwrap().to_owned(),
        );
        let complete = |extra: Value| {
            let mut args = json!({ "id": id, "status": "completed", "note": "## Confidence\n80",
                "note_confidence": 80, "actor_role": "ai", "actor_id": "codex-1" });
            for (key, value) in extra.as_object().unwrap() {
                args[key] = value.clone();
            }
            call(&backend, "hotsheet_update", args)
        };
        let refused = complete(json!({}));
        assert!(
            refused["error"]
                .as_str()
                .unwrap()
                .contains("error 422: commits_not_found"),
            "{refused}"
        );
        std::fs::write(code.join("work.txt"), "work").unwrap();
        git(&code, &["add", "."]);
        git(
            &code,
            &["commit", "--quiet", "-m", &format!("{slug} the work")],
        );
        let refused = complete(json!({}));
        let message = refused["error"].as_str().unwrap();
        assert!(
            message.contains("error 422: commit_not_on_remote"),
            "{message}"
        );
        assert!(
            message.contains(&format!("merge-pending/{slug}")),
            "{message}"
        );
        assert_eq!(
            call(&backend, "hotsheet_get", json!({ "id": id }))["status"],
            "not_started"
        );
        git(
            &code,
            &[
                "push",
                "--quiet",
                "origin",
                &format!("HEAD:merge-pending/{slug}"),
            ],
        );
        assert_eq!(complete(json!({}))["status"], "completed");

        let docs = call(&backend, "hotsheet_create", json!({ "title": "Decision" }));
        let docs_id = docs["id"].as_str().unwrap().to_owned();
        let opted = call(
            &backend,
            "hotsheet_update",
            json!({ "id": docs_id, "status": "completed", "note": "## Confidence\n90",
                "note_confidence": 90, "actor_role": "ai", "no_commit": true }),
        );
        assert_eq!(opted["status"], "completed");
        assert!(
            opted["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| note["summary"] == "Completed without code commits"),
            "{opted}"
        );

        let closing = call(&backend, "hotsheet_create", json!({ "title": "Closed" }));
        let closing_id = closing["id"].as_str().unwrap().to_owned();
        call(
            &backend,
            "hotsheet_update",
            json!({ "id": closing_id, "note": "## Confidence\n75", "note_confidence": 75,
                "actor_role": "ai" }),
        );
        let pushed = git(&code, &["rev-parse", "HEAD"]).trim().to_owned();
        let closed = call(
            &backend,
            "hotsheet_close",
            json!({ "id": closing_id, "reason": "completed", "actor_role": "ai",
                "commits": [pushed] }),
        );
        assert_eq!(closed["close_reason"], "completed", "{closed}");
    }

    /// HS2-RD4M29: mutating tools accept `actor_role`/`actor_id`; an `ai` completion without
    /// a score is refused (update and close) with the AI-actionable message, while humans
    /// and unspecified callers are unaffected.
    #[test]
    fn ai_actor_completion_requires_a_score_through_mcp() {
        let (_d, backend) = core();
        let id = call(&backend, "hotsheet_create", json!({ "title": "AI work" }))["id"]
            .as_str()
            .unwrap()
            .to_string();
        for (tool, args) in [
            (
                "hotsheet_update",
                json!({ "id": id, "status": "completed", "actor_role": "ai", "actor_id": "codex-1" }),
            ),
            (
                "hotsheet_close",
                json!({ "id": id, "reason": "completed", "actor_role": "ai" }),
            ),
        ] {
            let refused = call(&backend, tool, args);
            let message = refused["error"].as_str().unwrap();
            assert!(
                message.contains("error 422: confidence_required"),
                "{message}"
            );
            assert!(message.contains("note_confidence"), "{message}");
        }
        assert_eq!(
            call(&backend, "hotsheet_get", json!({ "id": id }))["status"],
            "not_started"
        );
        let completed = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "status": "completed", "note": "## Confidence\n70", "note_confidence": 70, "actor_role": "ai" }),
        );
        assert_eq!(completed["latest_confidence"], 70);
        // HS2-32QDZ3: the scored note records its AI author.
        let scored = completed["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["confidence"] == 70)
            .unwrap()
            .clone();
        assert_eq!(scored["actor"], json!({ "role": "ai", "id": "mcp-test" }));
        for actor in [json!({ "actor_role": "human" }), json!({})] {
            let other = call(&backend, "hotsheet_create", json!({ "title": "Human" }))["id"]
                .as_str()
                .unwrap()
                .to_string();
            let mut args = json!({ "id": other, "status": "completed" });
            args.as_object_mut()
                .unwrap()
                .extend(actor.as_object().unwrap().clone());
            assert_eq!(
                call(&backend, "hotsheet_update", args)["status"],
                "completed"
            );
        }
        let invalid = call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "title": "x", "actor_role": "robot" }),
        );
        assert!(
            invalid["error"]
                .as_str()
                .unwrap()
                .contains("expected human, ai, or system")
        );
        // Every mutating tool advertises the actor arguments; read tools do not.
        let tools = handle_message(&req("tools/list", json!({})), &backend).unwrap();
        for tool in tools["result"]["tools"].as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            let has = tool["inputSchema"]["properties"]
                .get("actor_role")
                .is_some();
            assert_eq!(has, MUTATING_TOOLS.contains(&name), "{name}");
        }
    }

    /// HS2-Q1WCCY: `hotsheet_confidence_report` serves the calibration report serverless.
    #[test]
    fn confidence_report_tool_reports_per_band_outcomes() {
        let (_d, backend) = core();
        let id = call(&backend, "hotsheet_create", json!({ "title": "Calibrate" }))["id"]
            .as_str()
            .unwrap()
            .to_string();
        for args in [
            json!({ "id": id, "status": "completed", "note": "## Confidence\n30", "note_confidence": 30 }),
            json!({ "id": id, "status": "started" }),
        ] {
            call(&backend, "hotsheet_update", args);
        }
        let report = call(&backend, "hotsheet_confidence_report", json!({}));
        assert_eq!(report["completions"], 1);
        let unverified = report["bands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|band| band["band"] == "unverified")
            .unwrap()
            .clone();
        assert_eq!(unverified["reopened"], 1);
        assert_eq!(unverified["mean_confidence"], 30.0);
        let refused = call(
            &backend,
            "hotsheet_confidence_report",
            json!({ "connection": "github-main" }),
        );
        assert!(refused["error"].as_str().unwrap().contains("pass checkout"));
    }

    /// HS2-8N7QZ2: `hotsheet_phase_report` serves the CLI's phase report serverless, with the
    /// server's `since`/`until` bounds, and refuses a provider connection.
    #[test]
    fn phase_report_tool_matches_the_cli_report_and_bounds() {
        let (_d, backend) = core();
        let id = call(&backend, "hotsheet_create", json!({ "title": "Measure" }))["id"]
            .as_str()
            .unwrap()
            .to_string();
        for args in [
            json!({ "id": id, "status": "started" }),
            json!({ "id": id, "started_phase": "working" }),
            json!({ "id": id, "started_phase": "initial_testing" }),
            json!({ "id": id, "status": "completed" }),
        ] {
            call(&backend, "hotsheet_update", args);
        }
        let report = call(&backend, "hotsheet_phase_report", json!({}));
        assert_eq!(report["completed_tickets"], 1, "{report}");
        assert_eq!(report["tickets_with_phases"], 1, "{report}");
        let phases: Vec<&str> = report["phases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["phase"].as_str().unwrap())
            .collect();
        assert_eq!(phases, ["analyzing", "working", "initial_testing"]);
        // A range that ends before any completion is empty; a bad bound names its parameter.
        let empty = call(
            &backend,
            "hotsheet_phase_report",
            json!({ "since": "2000-01-01", "until": "2000-01-02" }),
        );
        assert_eq!(empty["completed_tickets"], 0, "{empty}");
        assert_eq!(empty["since"], "2000-01-01T00:00:00Z");
        let bad = call(
            &backend,
            "hotsheet_phase_report",
            json!({ "since": "soon" }),
        );
        let expected = "since must be YYYY-MM-DD or an RFC 3339 timestamp, got 'soon'";
        assert_eq!(bad["error"], format!("error 400: {expected}"), "{bad}");
        let backend_error = backend
            .get("/phase-report", &[("since".into(), "soon".into())])
            .unwrap_err();
        assert_eq!(backend_error.status, Some(400));
        assert_eq!(backend_error.message, expected);
        let refused = call(
            &backend,
            "hotsheet_phase_report",
            json!({ "connection": "github-main" }),
        );
        assert!(refused["error"].as_str().unwrap().contains("pass checkout"));
    }

    /// HS2-8N7QZ2: completing through `hotsheet_update` or `hotsheet_close` after skipping
    /// `working`/`initial_testing` returns the CLI's reminder in `warnings`; a whole phase
    /// history, a ticket that never recorded a phase, and a non-completing edit stay quiet.
    #[test]
    fn mcp_completions_warn_when_core_phases_were_skipped() {
        let (_d, backend) = core();
        let started = |title: &str, phases: &[&str]| {
            let id = call(&backend, "hotsheet_create", json!({ "title": title }))["id"]
                .as_str()
                .unwrap()
                .to_string();
            call(
                &backend,
                "hotsheet_update",
                json!({ "id": id, "status": "started" }),
            );
            for phase in phases {
                call(
                    &backend,
                    "hotsheet_update",
                    json!({ "id": id, "started_phase": phase }),
                );
            }
            id
        };
        let skipped = started("Skipped", &["analyzing", "integrating"]);
        let renamed = call(
            &backend,
            "hotsheet_update",
            json!({ "id": skipped, "title": "Skipped still" }),
        );
        assert!(renamed.get("warnings").is_none(), "{renamed}");
        let done = call(
            &backend,
            "hotsheet_update",
            json!({ "id": skipped, "status": "completed" }),
        );
        let warning = done["warnings"][0].as_str().unwrap();
        assert!(
            warning.contains("completed without recording working or initial_testing"),
            "{done}"
        );
        assert_eq!(done["status"], "completed");

        let closed_id = started("Closed", &["working"]);
        let closed = call(
            &backend,
            "hotsheet_close",
            json!({ "id": closed_id, "reason": "completed" }),
        );
        assert!(
            closed["warnings"][0]
                .as_str()
                .unwrap()
                .contains("without recording initial_testing."),
            "{closed}"
        );
        let dropped_id = started("Dropped", &["analyzing"]);
        let dropped = call(
            &backend,
            "hotsheet_close",
            json!({ "id": dropped_id, "reason": "not_planned" }),
        );
        assert!(dropped.get("warnings").is_none(), "{dropped}");

        // Starting records `analyzing`, so only a ticket completed without ever starting is
        // unphased.
        let whole = started("Whole", &["working", "initial_testing"]);
        let unphased = call(&backend, "hotsheet_create", json!({ "title": "Unphased" }))["id"]
            .as_str()
            .unwrap()
            .to_string();
        for (title, id) in [("Whole", whole), ("Unphased", unphased)] {
            let done = call(
                &backend,
                "hotsheet_update",
                json!({ "id": id, "status": "completed" }),
            );
            assert!(done.get("warnings").is_none(), "{title}: {done}");
        }
    }

    /// HS2-BAK4BC: the notice reads a flat ticket or a checkout `{ticket, store}` result,
    /// and leaves unblocked, blank-reason and non-ticket responses unchanged.
    #[test]
    fn hs2_bak4bc_blocked_notice_covers_both_claim_shapes() {
        let flat = with_blocked_notice(json!({"slug": "HS-1", "blocked_reason": " Waiting "}));
        assert!(
            flat["blocked_notice"]
                .as_str()
                .unwrap()
                .starts_with("Blocked: Waiting.")
        );
        let nested = with_blocked_notice(
            json!({"ticket": {"slug": "HS-1", "blocked_reason": "Waiting"}, "store": {}}),
        );
        assert!(nested["blocked_notice"].is_string());
        for unchanged in [
            json!({"slug": "HS-1", "blocked_reason": null}),
            json!({"slug": "HS-1", "blocked_reason": "  "}),
            json!({"ticket": {"slug": "HS-1"}}),
            Value::Null,
        ] {
            assert_eq!(with_blocked_notice(unchanged.clone()), unchanged);
        }
    }

    #[test]
    fn completion_phase_reminder_keeps_existing_warnings() {
        let (_d, backend) = core();
        let mut response = call(&backend, "hotsheet_create", json!({ "title": "Wire" }));
        response["status"] = json!("completed");
        response["slug"] = json!("HS-1");
        response["warnings"] = json!(["attachment missing"]);
        response["notes"] = json!([{
            "id": "n", "kind": "activity", "created_at": "2026-10-16T08:00:00Z",
            "edited_at": "2026-10-16T08:00:00Z", "human_edited": false,
            "text": "Started phase changed from Unspecified to Analyzing"
        }]);
        let warned = with_completion_phase_reminder(response.clone(), true);
        assert_eq!(warned["warnings"][0], "attachment missing");
        assert!(
            warned["warnings"][1]
                .as_str()
                .unwrap()
                .contains("HS-1 completed")
        );
        assert_eq!(
            with_completion_phase_reminder(response.clone(), false),
            response
        );
        assert_eq!(
            with_completion_phase_reminder(json!({ "error": "x" }), true),
            json!({ "error": "x" })
        );
    }

    #[test]
    fn hs2_vscvzq_feature_settings_route_is_machine_wide_and_keeps_actor_out_of_put() {
        let backend = FakeBackend::default();
        let project_call = |arguments| {
            let reply = handle_message_for_checkout(
                &req(
                    "tools/call",
                    json!({ "name": feature_tools::NAME, "arguments": arguments }),
                ),
                &backend,
                Some("synthetic-project"),
            )
            .unwrap();
            reply["result"]["isError"].as_bool().unwrap()
        };
        assert!(!project_call(json!({ "action": "get" })));
        for choice in ["on", "off", "default"] {
            assert!(!project_call(json!({
                "action": "set", "feature": "drive", "choice": choice,
                "actor_role": "ai", "actor_id": "synthetic-agent"
            })));
        }
        for invalid in [
            json!({ "action": "get", "checkout": "other" }),
            json!({ "action": "get", "feature": "drive" }),
            json!({ "action": "set", "feature": "unknown", "choice": "on" }),
            json!({ "action": "set", "feature": "drive", "choice": "maybe" }),
            json!({ "action": "set", "feature": "drive" }),
            json!({ "action": "set", "feature": "drive", "choice": "on", "actor_role": "unknown" }),
        ] {
            assert!(project_call(invalid));
        }
        assert_eq!(
            *backend.calls.borrow(),
            [
                "GET /feature-settings []",
                r#"PUT /feature-settings {"drive":true}"#,
                r#"PUT /feature-settings {"drive":false}"#,
                r#"PUT /feature-settings {"drive":null}"#,
            ]
        );
    }

    #[test]
    fn hs2_vscvzq_feature_settings_share_global_choices_across_serverless_stores() {
        use hotsheet_ticketing::{Scope, Settings, checkouts::CheckoutRegistry};

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("machine");
        let registry = CheckoutRegistry::new(home.join("checkouts.json"));
        let store = |name| FsStore::init(dir.path().join(name), &StoreMetadata::new("HS")).unwrap();
        let first = store("first");
        let settings = Settings::with_global_home(first.root(), &home);
        settings
            .set("features.drive", json!(true), Scope::Local)
            .unwrap();
        let alpha = CoreBackend::new(first).with_checkout_registry(registry.clone());
        let beta = CoreBackend::new(store("second")).with_checkout_registry(registry);
        let get =
            |backend: &CoreBackend| call(backend, feature_tools::NAME, json!({"action": "get"}));
        let set = |backend: &CoreBackend, feature, choice| {
            call(
                backend,
                feature_tools::NAME,
                json!({"action": "set", "feature": feature, "choice": choice}),
            )
        };

        let initial = get(&alpha);
        assert_eq!(initial["defaults"]["drive"], false);
        assert_eq!(initial["effective"]["drive"], false);
        assert!(initial["configured"]["drive"].is_null());
        assert_eq!(set(&alpha, "drive", "on")["configured"]["drive"], true);
        let saved = set(&beta, "standby", "off");
        assert_eq!(saved["effective"]["drive"], true);
        assert_eq!(saved["effective"]["standby"], false);
        assert_eq!(set(&beta, "standby", "off"), saved);
        assert_eq!(get(&alpha), saved);
        let cleared = set(&alpha, "drive", "default");
        assert_eq!(cleared["effective"]["drive"], false);
        assert_eq!(cleared["configured"]["standby"], false);
        assert!(cleared["configured"]["drive"].is_null());
        assert_eq!(get(&beta), cleared);
        assert_eq!(settings.get("features.drive", Scope::Global).unwrap(), None);
        assert_eq!(
            settings.get("features.drive", Scope::Local).unwrap(),
            Some(json!(true))
        );
        assert!(cleared.get("warnings").is_none());
    }

    #[test]
    fn hs2_vscvzq_feature_settings_announce_to_the_host_after_saving() {
        use hotsheet_launch::external_launch::instance_path;
        use hotsheet_ticketing::checkouts::CheckoutRegistry;
        use std::{io::Write, net::TcpListener};

        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let home = dir.path().join("machine");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let instance = instance_path(&home, store.root());
        std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
        std::fs::write(
            instance,
            json!({
                "pid": std::process::id(), "store_path": store.root(),
                "url": format!("http://{addr}"), "secret": "synthetic-feature-secret"
            })
            .to_string(),
        )
        .unwrap();
        let path = home.join("settings.json");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let request = String::from_utf8(read_whole_request(&mut stream)).unwrap();
            assert!(request.starts_with("POST /feature-settings/changed HTTP/1.1\r\n"));
            assert!(
                request
                    .to_ascii_lowercase()
                    .contains("x-hotsheet-secret: synthetic-feature-secret\r\n")
            );
            let stored: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            assert_eq!(stored["features.drive"], true);
            stream.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let backend = CoreBackend::new(store)
            .with_checkout_registry(CheckoutRegistry::new(home.join("checkouts.json")));
        let saved = call(
            &backend,
            feature_tools::NAME,
            json!({"action": "set", "feature": "drive", "choice": "on"}),
        );
        assert_eq!(saved["effective"]["drive"], true);
        assert_eq!(
            saved["warnings"],
            json!(["Saved the feature choice, but could not notify every running client."])
        );
        server.join().unwrap();
    }

    /// HS2-G7RTP4: `hotsheet_sync_health` returns the same JSON as the server's
    /// `GET /checkouts/{id}/repository/sync` serverless, and routes to that endpoint over HTTP.
    #[test]
    fn sync_health_tool_matches_the_checkout_report() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("code");
        let store_root = root.path().join("store");
        std::fs::create_dir_all(&checkout_root).unwrap();
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &checkout_root,
                Some("synced"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let expected = serde_json::to_value(hotsheet_ticketing::sync_health::checkout_report(
            &registry.describe("synced").unwrap(),
        ))
        .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        for reference in ["synced", checkout.id.as_str()] {
            let report = call(
                &backend,
                "hotsheet_sync_health",
                json!({ "checkout": reference }),
            );
            assert_eq!(report, expected);
        }
        assert_eq!(expected["checkout_id"], checkout.id.as_str());
        assert_eq!(expected["stores"].as_array().unwrap().len(), 1);
        // A store without a remote reports that state rather than failing.
        assert_eq!(expected["stores"][0]["health"]["state"], "no_remote");
        let missing = call(
            &backend,
            "hotsheet_sync_health",
            json!({ "checkout": "no-such" }),
        );
        assert!(
            missing["error"].as_str().unwrap().contains("error 404"),
            "{missing}"
        );
        let unnamed = call(&backend, "hotsheet_sync_health", json!({}));
        assert!(unnamed["error"].as_str().unwrap().contains("checkout"));
        // Over HTTP the tool reads the server endpoint.
        let fake = FakeBackend::default();
        call(&fake, "hotsheet_sync_health", json!({ "checkout": "web" }));
        assert!(
            fake.calls.borrow()[0].starts_with("GET /checkouts/web/repository/sync"),
            "{:?}",
            fake.calls.borrow()
        );
    }

    /// HS2-R0131R: `hotsheet_repository_size` returns the same JSON as
    /// `checkout repo-size --json` serverless, and routes to the server endpoint over HTTP.
    #[test]
    fn repository_size_tool_matches_the_cli_report() {
        let root = tempfile::tempdir().unwrap();
        let checkout_root = root.path().join("code");
        let store_root = root.path().join("store");
        std::fs::create_dir_all(&checkout_root).unwrap();
        let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
        let run = |dir: &std::path::Path, args: &[&str]| {
            let status = hotsheet_ticketing::git::command()
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success());
        };
        run(&checkout_root, &["init", "-q"]);
        std::fs::write(checkout_root.join("code.txt"), "code\n").unwrap();
        run(&checkout_root, &["add", "code.txt"]);
        run(&checkout_root, &["commit", "-qm", "initial"]);
        run(&store_root, &["init", "-q"]);
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &checkout_root,
                Some("sized"),
                None,
                vec![store_root.clone()],
            )
            .unwrap();
        let expected = serde_json::to_value(hotsheet_ticketing::repository_size::report(
            &registry.describe("sized").unwrap(),
        ))
        .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        for reference in ["sized", checkout.id.as_str()] {
            let report = call(
                &backend,
                "hotsheet_repository_size",
                json!({ "checkout": reference }),
            );
            assert_eq!(report, expected);
        }
        assert_eq!(expected["level"], "ok");
        assert!(!expected["entries"].as_array().unwrap().is_empty());
        let missing = call(
            &backend,
            "hotsheet_repository_size",
            json!({ "checkout": "no-such" }),
        );
        assert!(
            missing["error"].as_str().unwrap().contains("error 404"),
            "{missing}"
        );
        let unnamed = call(&backend, "hotsheet_repository_size", json!({}));
        assert!(unnamed["error"].as_str().unwrap().contains("checkout"));
        // Over HTTP the tool reads the server endpoint.
        let fake = FakeBackend::default();
        call(
            &fake,
            "hotsheet_repository_size",
            json!({ "checkout": "web" }),
        );
        assert!(
            fake.calls.borrow()[0].starts_with("GET /checkouts/web/repository/size"),
            "{:?}",
            fake.calls.borrow()
        );
    }

    /// HS2-7R945V: `include_past` lists past workers (expired sessions that hold nothing) that the
    /// default view only counts, serverless and over HTTP.
    #[test]
    fn hs2_7r945v_worker_tool_lists_past_workers_on_request() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("code");
        let source = root.path().join("tickets");
        std::fs::create_dir(&project).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&project)
                .status()
                .unwrap()
                .success()
        );
        let store = FsStore::init_git(&source, &StoreMetadata::new("HS")).unwrap();
        let registry_path = root.path().join("home/checkouts.json");
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
        registry
            .register(&project, Some("workers"), None, vec![source.clone()])
            .unwrap();
        let coordinator = hotsheet_coordination::Coordinator::open_with_registry_home(
            &project,
            &source,
            registry_path.parent().unwrap().to_path_buf(),
        )
        .unwrap();
        // A worker whose availability lease ended an hour ago and that holds nothing.
        coordinator
            .register(
                hotsheet_coordination::Role::Worker,
                "worker-past",
                "generation-a",
                time::OffsetDateTime::now_utc().unix_timestamp() - 3600,
                60,
                hotsheet_coordination::ReturnRoute::HumanRelay,
            )
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let ids = |view: &Value| {
            view["workers"]
                .as_array()
                .unwrap()
                .iter()
                .map(|worker| worker["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        let default = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert!(
            !ids(&default).contains(&"worker-past".to_owned()),
            "{default}"
        );
        assert_eq!(default["past_workers"], 1, "{default}");
        let off = call(
            &backend,
            "hotsheet_workers",
            json!({"checkout":"workers", "include_past": false}),
        );
        assert_eq!(ids(&off), ids(&default));
        let past = call(
            &backend,
            "hotsheet_workers",
            json!({"checkout":"workers", "include_past": true}),
        );
        assert!(ids(&past).contains(&"worker-past".to_owned()), "{past}");
        let invalid = call(
            &backend,
            "hotsheet_workers",
            json!({"checkout":"workers", "include_past": "yes"}),
        );
        assert!(
            invalid["error"]
                .as_str()
                .unwrap()
                .contains("include_past must be a boolean"),
            "{invalid}"
        );
        // Over HTTP the flag becomes the route's query parameter, and only when true.
        let fake = FakeBackend::default();
        call(
            &fake,
            "hotsheet_workers",
            json!({"checkout":"web", "include_past": true}),
        );
        call(
            &fake,
            "hotsheet_workers",
            json!({"checkout":"web", "include_past": false}),
        );
        let calls = fake.calls.borrow();
        assert!(
            calls[0].contains(r#"("include_past", "true")"#),
            "{calls:?}"
        );
        assert!(!calls[1].contains("include_past"), "{calls:?}");
    }

    #[test]
    fn hs2_jxqjkr_worker_tool_reports_mature_starvation_without_writing_the_ledger() {
        use hotsheet_coordination::{
            Coordinator, PreferenceRequest, ReturnRoute, Role, WaitRequest, WorkerPreferences,
        };
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("code");
        let source = root.path().join("tickets");
        let home = root.path().join("home");
        std::fs::create_dir(&project).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&project)
                .status()
                .unwrap()
                .success()
        );
        let store = FsStore::init_git(&source, &StoreMetadata::new("HS")).unwrap();
        let registry =
            hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
        registry
            .register(&project, Some("workers"), None, vec![source.clone()])
            .unwrap();
        hotsheet_ticketing::Settings::for_project_with_global_home(project.clone(), home.clone())
            .set(
                hotsheet_ticketing::settings::STARVATION_DELAY_SETTING,
                json!(1),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
        let ticket = hotsheet_ticketing::ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            hotsheet_ticketing::NewTicket {
                title: "Synthetic unmatched item".into(),
                up_next: true,
                ..Default::default()
            },
        )
        .unwrap();
        let coordinator = Coordinator::open_with_registry_home(&project, &source, home).unwrap();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        coordinator
            .register_full(
                Role::Worker,
                "strict",
                "generation-a",
                now,
                120,
                ReturnRoute::HumanRelay,
                Default::default(),
                PreferenceRequest::replace(
                    WorkerPreferences::stated(
                        Vec::new(),
                        vec!["tag:glance".parse().unwrap()],
                        Vec::new(),
                        None,
                    )
                    .unwrap(),
                    true,
                ),
            )
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let path = coordinator
            .git_common_dir()
            .join("hotsheet-coordination/starvation.json");
        let before = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert_eq!(before["unmatched_tickets"], json!([ticket.slug]));
        assert!(before.get("starving_tickets").is_none() && !path.exists());
        let mut request = WaitRequest {
            role: Role::Integrator,
            id: "integrator".into(),
            generation: "generation-a".into(),
            lease_seconds: 120,
            return_route: ReturnRoute::HumanRelay,
            after: None,
            strategy: Default::default(),
            preferences: PreferenceRequest::keep(),
        };
        let initial = coordinator.next(&request).unwrap();
        request.after = Some(initial.cursor);
        let (sent, received) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || sent.send(coordinator.next(&request)).unwrap());
        let mature = received
            .recv_timeout(std::time::Duration::from_secs(60))
            .unwrap()
            .unwrap();
        waiter.join().unwrap();
        assert_eq!(mature.starving_tickets.len(), 1);
        let bytes = std::fs::read(&path).unwrap();
        let view = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert_eq!(view["starving_tickets"][0]["slug"], ticket.slug);
        assert_eq!(
            view["starving_tickets"][0]["unmatched_since"],
            mature.starving_tickets[0].unmatched_since
        );
        assert!(view["starving_tickets"][0]["age_seconds"].as_u64().unwrap() >= 1);
        assert_eq!(
            view["starving_tickets"][0]["strict_filters"]["strict"],
            "only tag:glance"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn hs2_7j2zse_the_speculation_tool_answers_without_a_server() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("code");
        let source = root.path().join("tickets");
        std::fs::create_dir(&project).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&project)
                .status()
                .unwrap()
                .success()
        );
        let store = FsStore::init_git(&source, &StoreMetadata::new("HS")).unwrap();
        let registry_path = root.path().join("home/checkouts.json");
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
        registry
            .register(&project, Some("spec"), None, vec![source.clone()])
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let shown = call(
            &backend,
            "hotsheet_speculation",
            json!({"checkout":"spec","action":"policy_show"}),
        );
        assert_eq!(shown["enabled"], false);
        let set = call(
            &backend,
            "hotsheet_speculation",
            json!({"checkout":"spec","action":"policy_set","enabled":true,"integration":"parked"}),
        );
        assert_eq!(
            (set["enabled"].clone(), set["integration"].clone()),
            (json!(true), json!("parked"))
        );
        let status = call(
            &backend,
            "hotsheet_speculation",
            json!({"checkout":"spec","action":"status"}),
        );
        assert_eq!(status["policy"]["enabled"], true);
        let synced = call(
            &backend,
            "hotsheet_speculation",
            json!({"checkout":"spec","action":"sync","wait_ms":0}),
        );
        assert_eq!(synced["event_source"], "none");
        // An unknown action never reaches the backend.
        let refused = dispatch_tool(
            "hotsheet_speculation",
            &json!({"checkout":"spec","action":"branch"}),
            &backend,
        );
        assert!(refused.is_err());
    }

    #[test]
    fn hs2_dbecd0_worker_tool_matches_registered_headless_projection() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("code");
        let source = root.path().join("tickets");
        std::fs::create_dir(&project).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&project)
                .status()
                .unwrap()
                .success()
        );
        let store = FsStore::init_git(&source, &StoreMetadata::new("HS")).unwrap();
        let registry_path = root.path().join("home/checkouts.json");
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
        let checkout = registry
            .register(&project, Some("workers"), None, vec![source.clone()])
            .unwrap();
        let coordinator = hotsheet_coordination::Coordinator::open_with_registry_home(
            &project,
            &source,
            registry_path.parent().unwrap().to_path_buf(),
        )
        .unwrap();
        coordinator
            .register(
                hotsheet_coordination::Role::Worker,
                "worker-a",
                "generation-a",
                time::OffsetDateTime::now_utc().unix_timestamp(),
                120,
                hotsheet_coordination::ReturnRoute::HumanRelay,
            )
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let view = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert_eq!(view["project_id"], checkout.id);
        assert_eq!(view["workers"][0]["id"], "worker-a");
        assert_eq!(view["workers"][0]["process_busy"], Value::Null);
        let unchanged = call(
            &backend,
            "hotsheet_workers",
            json!({"checkout":"workers", "after":view["cursor"], "wait_ms":0}),
        );
        assert_eq!(unchanged["cursor"], view["cursor"]);
        coordinator
            .register(
                hotsheet_coordination::Role::Integrator,
                "integrator",
                "generation-a",
                time::OffsetDateTime::now_utc().unix_timestamp(),
                120,
                hotsheet_coordination::ReturnRoute::HumanRelay,
            )
            .unwrap();
        let source_store = FsStore::open(&source).unwrap();
        let created = hotsheet_ticketing::ops::create(
            &source_store,
            hotsheet_model::Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            hotsheet_ticketing::NewTicket {
                title: "Synthetic MCP plan".into(),
                up_next: true,
                ..hotsheet_ticketing::NewTicket::default()
            },
        )
        .unwrap();
        let connection_id = hotsheet_ticketing::git_connection_id(&source_store);
        let replacement = call(
            &backend,
            "hotsheet_worker_plan_replace",
            json!({
                "checkout":"workers", "connection_id":connection_id,
                "authority":"integrator", "generation":"generation-a", "expected_revision":0,
                "all_participants_upgraded":true,
                "entries":[{"operation":"mcp-next","worker":"worker-a","generation":"generation-a","ticket":{"connection_id":connection_id,"native_id":created.id.to_string()},"slug":created.slug,"scope":[]}]
            }),
        );
        assert_eq!(replacement["plan_revision"], 1, "{replacement}");
        let planned = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert_eq!(
            planned["workers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == "worker-a")
                .unwrap()["planned"][0]["entry"]["operation"],
            "mcp-next"
        );
        // HS2-NEY1QH: the live integrator's strategy is visible to MCP consumers.
        assert_eq!(planned["integration_strategy"], "serial");
        assert_eq!(
            planned["workers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["id"] == "integrator")
                .unwrap()["integration_strategy"],
            "serial"
        );
        // HS2-6WFCZR: a worker's stated preferences, candidates and idle reason reach MCP.
        coordinator
            .register_full(
                hotsheet_coordination::Role::Worker,
                "worker-b",
                "generation-b",
                time::OffsetDateTime::now_utc().unix_timestamp(),
                120,
                hotsheet_coordination::ReturnRoute::HumanRelay,
                Default::default(),
                hotsheet_coordination::PreferenceRequest::replace(
                    hotsheet_coordination::WorkerPreferences::stated(
                        Vec::new(),
                        vec!["tag:glance".parse().unwrap()],
                        Vec::new(),
                        Some(created.slug.clone()),
                    )
                    .unwrap(),
                    true,
                ),
            )
            .unwrap();
        let preferring = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        let row = preferring["workers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "worker-b")
            .unwrap()
            .clone();
        assert_eq!(row["preferences"]["only"], json!(["tag:glance"]), "{row}");
        assert_eq!(row["preferences"]["request"], created.slug);
        assert_eq!(
            row["matching"]["request"]["reasons"],
            json!(["filtered"]),
            "{row}"
        );
        assert!(
            row["matching"]["idle_reason"]
                .as_str()
                .unwrap()
                .contains("only tag:glance"),
            "{row}"
        );
        let events = call(
            &backend,
            "hotsheet_worker_plan_events",
            json!({"checkout":"workers","connection_id":connection_id,"after_revision":0}),
        );
        assert_eq!(events[0]["kind"], "replaced");
        let assignment = call(
            &backend,
            "hotsheet_worker_plan_dispatch",
            json!({"checkout":"workers","connection_id":connection_id,"authority":"integrator","generation":"generation-a","expected_revision":1,"operation":"mcp-next","base":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}),
        );
        assert_eq!(assignment["id"], "mcp-next", "{assignment}");
        let fake = FakeBackend::default();
        call(
            &fake,
            "hotsheet_workers",
            json!({"checkout":"workers", "connection_id":"source-a"}),
        );
        assert!(
            fake.calls.borrow()[0].starts_with("GET /checkouts/workers/workers"),
            "{:?}",
            fake.calls.borrow()
        );

        // HS2-F6JFZ3: exercise the serverless worker transport on the same persisted pool.
        let invalid = json!({
            "connection_id":connection_id, "authority":"integrator", "generation":"generation-a",
            "expected_revision":2,
            "entries":[{"operation":"","worker":"worker-a","generation":"generation-a","ticket":{"connection_id":connection_id,"native_id":created.id.to_string()},"slug":created.slug,"scope":[]}]
        });
        let error = backend
            .send("PUT", "/checkouts/workers/worker-plan", &invalid)
            .unwrap_err();
        assert_eq!(error.status, Some(400), "{error:?}");
        assert_eq!(
            error.message,
            "next plan requires operation, worker generation, and qualified ticket"
        );
        let error = backend
            .get(
                "/checkouts/workers/worker-plan/events",
                &[
                    ("connection_id".into(), connection_id),
                    ("after_revision".into(), "999".into()),
                ],
            )
            .unwrap_err();
        assert_eq!(error.status, Some(409), "{error:?}");
        assert_eq!(error.message, "future plan revision");
        let error = backend
            .get(
                "/checkouts/workers/workers",
                &[("connection_id".into(), "synthetic-missing".into())],
            )
            .unwrap_err();
        assert_eq!(error.status, Some(404), "{error:?}");

        let state_path = project.join(".git/hotsheet-coordination/state.json");
        let mut newer: Value =
            serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
        newer["version"] = json!(999);
        std::fs::write(&state_path, newer.to_string()).unwrap();
        let error = backend.get("/checkouts/workers/workers", &[]).unwrap_err();
        assert_eq!(error.status, Some(426), "{error:?}");
        std::fs::write(&state_path, "{").unwrap();
        let error = backend.get("/checkouts/workers/workers", &[]).unwrap_err();
        assert_eq!(error.status, Some(500), "{error:?}");
        std::fs::remove_file(&state_path).unwrap();
        std::fs::create_dir(&state_path).unwrap();
        let error = backend.get("/checkouts/workers/workers", &[]).unwrap_err();
        assert_eq!(error.status, Some(503), "{error:?}");
    }

    #[test]
    fn hs2_2sjpch_worker_tool_shows_provisional_base_and_gate_and_update_opts_out() {
        use hotsheet_coordination::speculation::PendingGate;
        use hotsheet_ticketing::provisional::{GateResult, IntegrationRule, opted_out};
        const BASE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("code");
        let source = root.path().join("tickets");
        std::fs::create_dir(&project).unwrap();
        assert!(
            hotsheet_ticketing::git::launch("git")
                .args(["init", "-q"])
                .arg(&project)
                .status()
                .unwrap()
                .success()
        );
        let store = FsStore::init_git(&source, &StoreMetadata::new("HS")).unwrap();
        let connection_id = hotsheet_ticketing::git_connection_id(&store);
        let registry_path = root.path().join("home/checkouts.json");
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
        registry
            .register(&project, Some("workers"), None, vec![source.clone()])
            .unwrap();
        let coordinator = hotsheet_coordination::Coordinator::open_with_registry_home(
            &project,
            &source,
            registry_path.parent().unwrap().to_path_buf(),
        )
        .unwrap();
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        for (role, id) in [
            (hotsheet_coordination::Role::Integrator, "integrator"),
            (hotsheet_coordination::Role::Worker, "worker-a"),
        ] {
            coordinator
                .register(
                    role,
                    id,
                    "generation-a",
                    now,
                    120,
                    hotsheet_coordination::ReturnRoute::HumanRelay,
                )
                .unwrap();
        }
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let blocker = call(
            &backend,
            "hotsheet_create",
            json!({"title": "Prerequisite"}),
        );
        let dependent = call(&backend, "hotsheet_create", json!({"title": "Dependent"}));
        // The default view has no speculation at all.
        let before = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert!(before.get("speculation").is_none(), "{before}");
        coordinator
            .assign(
                "integrator",
                "generation-a",
                now,
                hotsheet_coordination::Assignment {
                    id: "mcp-provisional".into(),
                    worker: "worker-a".into(),
                    generation: "generation-a".into(),
                    ticket: hotsheet_ticketing::TicketRef {
                        connection_id,
                        native_id: dependent["id"].as_str().unwrap().into(),
                    },
                    slug: dependent["slug"].as_str().unwrap().into(),
                    base: BASE.into(),
                    phase: hotsheet_coordination::Phase::Offered,
                    commit: None,
                    handoff: None,
                    return_route: hotsheet_coordination::ReturnRoute::HumanRelay,
                    recovery_note: None,
                    suspension: None,
                    suspension_history: Vec::new(),
                    scope: Vec::new(),
                    transitions: Vec::new(),
                    retirement_note: None,
                    worktree: None,
                },
            )
            .unwrap();
        coordinator
            .speculation_record(
                "mcp-provisional",
                1,
                IntegrationRule::PushPerTicket,
                vec![PendingGate {
                    blocker: blocker["id"].as_str().unwrap().into(),
                    slug: blocker["slug"].as_str().unwrap().into(),
                    commit: BASE.into(),
                    result: GateResult::Pending,
                    run: Some("77.1".into()),
                    qualified_basis: None,
                    red_needs_verification: false,
                }],
                now,
            )
            .unwrap();
        let view = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert_ne!(view["cursor"], before["cursor"]);
        let row = &view["speculation"]["records"][0];
        assert_eq!(row["assignment"], "mcp-provisional");
        assert_eq!(row["state"], "provisional");
        assert_eq!(row["base"], BASE);
        assert_eq!(row["gates"][0]["commit"], BASE);
        assert_eq!(row["gates"][0]["result"], "pending");
        assert_eq!(
            row["explain"],
            format!(
                "provisional on {} CI 77.1",
                blocker["slug"].as_str().unwrap()
            )
        );
        // A red result reaches the same read, with the repair named first.
        coordinator
            .speculation_apply(
                &[(
                    BASE.into(),
                    hotsheet_ticketing::provisional::GateObservation::with_run(
                        GateResult::Red,
                        "77.1",
                    ),
                )],
                now,
            )
            .unwrap();
        let red = call(&backend, "hotsheet_workers", json!({"checkout":"workers"}));
        assert_eq!(red["speculation"]["records"][0]["state"], "at_risk");
        assert_eq!(
            red["speculation"]["records"][0]["recovery"],
            "rebase_onto_fix"
        );
        assert_eq!(red["speculation"]["repair_first"][0], blocker["slug"]);
        // Opting a ticket out is an ordinary tag update.
        let updated = call(
            &backend,
            "hotsheet_update",
            json!({"id": dependent["slug"], "tags": ["speculate:never"]}),
        );
        assert_eq!(updated["tags"], json!(["speculate:never"]));
        let stored = FsStore::open_without_maintenance(&source)
            .unwrap()
            .read_ticket(&dependent["id"].as_str().unwrap().parse().unwrap())
            .unwrap();
        assert!(opted_out(&stored));
    }

    #[test]
    fn corebackend_create_preserves_backlog_and_rejects_terminal_initial_status() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "Deferred", "status": "backlog", "up_next": true }),
        );
        assert_eq!(created["status"], "backlog");
        assert_eq!(created["up_next"], false);

        let error = backend
            .send(
                "POST",
                "/tickets",
                &json!({ "title": "Already done", "status": "completed" }),
            )
            .unwrap_err();
        assert_eq!(error.status, Some(400));
    }

    #[test]
    fn corebackend_cross_store_copy_and_move_over_mcp() {
        let (_srcd, backend) = core(); // source store, prefix HS
        let destd = tempfile::tempdir().unwrap();
        let dest = FsStore::init_git(destd.path(), &StoreMetadata::new("DS")).unwrap();
        let to = destd.path().display().to_string();

        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "Portable idea", "up_next": true }),
        );
        let id = created["id"].as_str().unwrap().to_string();
        let src_slug = created["slug"].as_str().unwrap().to_string();

        // copy → NEW ULID, destination prefix, copied_from provenance; source untouched.
        let copied = call(&backend, "hotsheet_copy", json!({ "id": id, "to": to }));
        assert_ne!(copied["id"], created["id"], "copy mints a new ULID");
        assert!(copied["slug"].as_str().unwrap().starts_with("DS-"));
        assert_eq!(copied["copied_from"], created["id"]);
        assert_eq!(copied["status"], "not_started");
        assert!(
            copied["up_next"].as_bool() == Some(false),
            "copy resets up_next"
        );
        // The source still resolves to the original (a copy leaves it be).
        assert_eq!(
            call(&backend, "hotsheet_get", json!({ "id": id }))["id"],
            created["id"]
        );

        // move without confirm → a tool error naming the caveat; source unchanged.
        let denied = call(&backend, "hotsheet_move", json!({ "id": id, "to": to }));
        assert!(denied["error"].as_str().unwrap().contains("confirm"));
        assert_eq!(
            call(&backend, "hotsheet_get", json!({ "id": id }))["status"],
            "not_started",
            "a denied move changes nothing"
        );

        // move with confirm → same ULID lives in dest; source becomes a `moved` tombstone.
        let moved = call(
            &backend,
            "hotsheet_move",
            json!({ "id": id, "to": to, "confirm": true }),
        );
        assert_eq!(moved["id"], created["id"], "move keeps the ULID");
        assert!(moved["slug"].as_str().unwrap().starts_with("DS-"));
        assert_eq!(
            moved["tombstone"], src_slug,
            "tombstone keeps the source slug"
        );
        assert!(!moved["source_store"].as_str().unwrap().is_empty());
        // Source now holds a moved tombstone redirecting to the destination store.
        let tomb = call(&backend, "hotsheet_get", json!({ "id": id }));
        assert_eq!(tomb["status"], "moved");
        assert!(tomb["moved_to_store"].is_string());
        // The live instance is really in the destination store.
        let live = ops::resolve(&dest, &id).unwrap().expect("live in dest");
        assert_eq!(live.status, hotsheet_model::Status::NotStarted);
    }

    #[test]
    fn corebackend_provider_copy_retries_resolve_one_destination_over_mcp() {
        let (_srcd, backend) = core();
        let destd = tempfile::tempdir().unwrap();
        let dest = FsStore::init_git(destd.path(), &StoreMetadata::new("DS")).unwrap();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({"title":"provider copy"}),
        );
        let source_connection = call(&backend, "hotsheet_providers", json!({}))[0]["connection_id"]
            .as_str()
            .unwrap()
            .to_string();
        let destination_connection = hotsheet_ticketing::git_connection_id(&dest);
        let args = json!({
            "source_connection": source_connection,
            "source_id": created["id"],
            "destination_connection": destination_connection,
            "destination_locator": destd.path().display().to_string(),
            "operation_id": "mcp-provider-op-1"
        });
        let first = call(&backend, "hotsheet_provider_copy", args.clone());
        let retry = call(&backend, "hotsheet_provider_copy", args);
        assert_eq!(first["destination"], retry["destination"]);
        assert_eq!(dest.list_tickets().unwrap().len(), 1);
    }

    #[test]
    fn hs2_cm8tp8_corebackend_keeps_outcome_closed_backlog_out_of_open_work() {
        let (_d, backend) = core();
        let create = |title, status| {
            call(
                &backend,
                "hotsheet_create",
                json!({ "title": title, "status": status }),
            )
        };
        let duplicate = create("A synthetic duplicate", "backlog");
        let ordinary = create("B synthetic ordinary Backlog", "backlog");
        let active = create("C synthetic active ticket", "not_started");
        let duplicate = duplicate["id"].as_str().unwrap();
        let ordinary = ordinary["id"].as_str().unwrap();
        let active = active["id"].as_str().unwrap();
        let closed = call(
            &backend,
            "hotsheet_close",
            json!({ "id": duplicate, "reason": "duplicate", "duplicate_of": ordinary }),
        );
        assert_eq!(closed["status"], "backlog");
        assert_eq!(closed["close_reason"], "duplicate");

        for (args, expected) in [
            (
                json!({ "open": true, "sort": "title", "limit": 1 }),
                vec![ordinary],
            ),
            (json!({ "open": true, "closed": true }), vec![]),
            (json!({ "is": "open" }), vec![active]),
            (json!({ "is": "closed" }), vec![duplicate]),
        ] {
            let rows = call(&backend, "hotsheet_query", args);
            let ids: Vec<_> = rows
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].as_str().unwrap())
                .collect();
            assert_eq!(ids, expected);
        }

        let before = call(&backend, "hotsheet_get", json!({ "id": duplicate }));
        let refused = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": duplicate, "worker": "w" }),
        );
        assert!(
            refused["error"]
                .as_str()
                .unwrap()
                .contains("ticket is not open")
        );
        assert_eq!(
            call(&backend, "hotsheet_get", json!({ "id": duplicate })),
            before
        );
    }

    /// HS2-QZVKDV: serverless MCP `hotsheet_claim` with `start: false` leases without
    /// starting, Backlog included (HS2-GC7T9C); claim-next refuses the opt-out.
    #[test]
    fn hs2_qzvkdv_corebackend_claim_can_keep_the_status() {
        let (_d, backend) = core();
        let created = call(&backend, "hotsheet_create", json!({ "title": "prepare" }));
        let slug = created["slug"].as_str().unwrap().to_string();
        let kept = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": slug, "worker": "rule", "start": false }),
        );
        assert_eq!(kept["status"], "not_started", "{kept}");
        assert_eq!(kept["claimed_by"], "rule");
        let parked = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "parked", "status": "backlog" }),
        );
        let parked_kept = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": parked["slug"], "worker": "rule", "start": false }),
        );
        assert_eq!(parked_kept["status"], "backlog", "{parked_kept}");
        assert_eq!(parked_kept["claimed_by"], "rule");
        let edited = call(
            &backend,
            "hotsheet_update",
            json!({ "id": parked["slug"], "priority": "high" }),
        );
        assert_eq!(edited["status"], "backlog", "{edited}");
        assert_eq!(
            edited["claimed_by"], "rule",
            "an edit keeps the Backlog claim"
        );
        let next = call(
            &backend,
            "hotsheet_claim_next",
            json!({ "worker": "auto", "start": false }),
        );
        assert!(
            next["error"].as_str().unwrap().contains("exact claim"),
            "{next}"
        );
        let started = call(
            &backend,
            "hotsheet_update",
            json!({ "id": slug, "started_phase": "planning" }),
        );
        assert_eq!(started["status"], "started", "{started}");
        assert_eq!(started["claimed_by"], "rule");
    }

    /// HS2-K6Q8TW: serverless MCP claim-next skips a parked Backlog ticket; an exact claim
    /// takes and starts it.
    #[test]
    fn hs2_k6q8tw_corebackend_claim_next_skips_backlog() {
        let (_d, backend) = core();
        let parked = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "parked", "status": "backlog", "priority": "highest" }),
        );
        let slug = parked["slug"].as_str().unwrap().to_string();
        let next = call(&backend, "hotsheet_claim_next", json!({ "worker": "auto" }));
        assert!(next.is_null(), "{next}");
        let claimed = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": slug, "worker": "auto" }),
        );
        assert_eq!(claimed["status"], "started");
    }

    /// HS2-0YMSNB: serverless `hotsheet_claim` and `hotsheet_claim_next` attribute the
    /// Started and Analyzing activity their claim writes to the call's actor.
    #[test]
    fn hs2_0ymsnb_corebackend_claim_activity_names_the_actor() {
        let (_d, backend) = core();
        let ai = json!({ "role": "ai", "id": "synthetic-worker" });
        // The durable notes, read back from the store rather than the claim's answer.
        let activity = |ticket: &Value| {
            let stored = call(&backend, "hotsheet_get", json!({ "id": ticket["slug"] }));
            stored["notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|note| (note["text"].clone(), note["actor"].clone()))
                .collect::<Vec<_>>()
        };
        let expected = vec![
            (
                json!("Status changed from Not Started to Started"),
                ai.clone(),
            ),
            (
                json!("Started phase changed from Unspecified to Analyzing"),
                ai.clone(),
            ),
        ];
        let exact = call(&backend, "hotsheet_create", json!({ "title": "exact" }));
        let claimed = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": exact["slug"], "worker": "synthetic-worker",
                    "actor_role": "ai", "actor_id": "synthetic-worker" }),
        );
        assert_eq!(claimed["status"], "started", "{claimed}");
        assert_eq!(activity(&claimed), expected);
        let next = call(&backend, "hotsheet_create", json!({ "title": "next" }));
        let claimed = call(
            &backend,
            "hotsheet_claim_next",
            json!({ "worker": "synthetic-worker",
                    "actor_role": "ai", "actor_id": "synthetic-worker" }),
        );
        assert_eq!(claimed["slug"], next["slug"], "{claimed}");
        assert_eq!(activity(&claimed), expected);
    }

    /// HS2-K6KG1T: over serverless MCP, a claim starts a Backlog ticket, a phase update keeps
    /// the claim, a phase on closed work is refused, and an update that ends a claim says so.
    #[test]
    fn hs2_k6kg1t_corebackend_claim_starts_backlog_and_names_a_released_claim() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "shelved work", "status": "backlog" }),
        );
        let slug = created["slug"].as_str().unwrap().to_string();
        // HS2-QZVKDV: a phase alone starts open work, so closed work carries the refusal.
        let finished = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "finished work" }),
        );
        call(
            &backend,
            "hotsheet_update",
            json!({ "id": finished["slug"], "status": "completed" }),
        );
        let refused = call(
            &backend,
            "hotsheet_update",
            json!({ "id": finished["slug"], "started_phase": "working" }),
        );
        assert!(
            refused["error"].as_str().unwrap().contains("not Started"),
            "{refused}"
        );
        let claimed = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": slug, "worker": "w1" }),
        );
        assert_eq!(claimed["status"], "started");
        assert_eq!(claimed["started_phase"], "analyzing");
        let working = call(
            &backend,
            "hotsheet_update",
            json!({ "id": slug, "started_phase": "working" }),
        );
        assert_eq!(working["claimed_by"], "w1");
        assert_eq!(working["started_phase"], "working");
        assert!(working.get("warnings").is_none(), "{working}");
        let shelved = call(
            &backend,
            "hotsheet_update",
            json!({ "id": slug, "status": "backlog" }),
        );
        assert!(shelved["claimed_by"].is_null());
        assert!(
            shelved["warnings"][0]
                .as_str()
                .unwrap()
                .starts_with(&format!("Released w1's claim on {slug}")),
            "{shelved}"
        );
    }

    #[test]
    fn corebackend_claim_release_renew_over_mcp() {
        let (_d, backend) = core();
        let assigned = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "assigned exact" }),
        );
        let assigned_slug = assigned["slug"].as_str().unwrap().to_string();
        let assigned_id = assigned["id"].as_str().unwrap().to_string();
        let exact = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": assigned_slug.clone(), "worker": "orchestrator", "label": "Codex" }),
        );
        assert_eq!(exact["claimed_by"], "orchestrator");
        assert_eq!(exact["worker_label"], "Codex");
        assert_eq!(exact["status"], "started");
        assert_eq!(exact["claim_count"], 1);
        assert_eq!(exact["claim_history"][0]["kind"], "claim");
        let retry = call(
            &backend,
            "hotsheet_claim",
            json!({ "id": assigned_id.clone(), "worker": "orchestrator", "lease_minutes": 60 }),
        );
        assert_eq!(retry["claim_count"], 1);
        assert_eq!(retry["claim_history"][1]["kind"], "renew");
        let released = call(
            &backend,
            "hotsheet_release",
            json!({ "id": assigned_slug, "worker": "orchestrator" }),
        );
        assert_eq!(released["claim_history"][2]["kind"], "release");
        call(
            &backend,
            "hotsheet_update",
            json!({ "id": assigned_id, "status": "completed" }),
        );

        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "drain me", "up_next": true }),
        );
        let slug = created["slug"].as_str().unwrap().to_string();

        // Claim the next available ticket for a worker.
        let claimed = call(
            &backend,
            "hotsheet_claim_next",
            json!({ "worker": "agent-1" }),
        );
        assert_eq!(claimed["slug"], slug);
        assert_eq!(claimed["claimed_by"], "agent-1");
        assert_eq!(claimed["status"], "started");
        assert_eq!(claimed["auto_context"][0]["key"], "issue");

        // Renew extends the lease (holder only).
        let renewed = call(
            &backend,
            "hotsheet_renew",
            json!({ "id": slug, "worker": "agent-1", "lease_minutes": 60 }),
        );
        assert_eq!(renewed["claimed_by"], "agent-1");
        assert_eq!(
            renewed["eta_expired"], false,
            "no estimate, nothing expired"
        );

        // ETA (HS2-DQQ0AX): renew records an estimate, rejects nonsense, and reports a passed
        // estimate so the agent re-estimates.
        let estimated = call(
            &backend,
            "hotsheet_renew",
            json!({ "id": slug, "worker": "agent-1", "eta": "1h" }),
        );
        assert!(estimated["claim_eta_at"].as_str().is_some(), "{estimated}");
        assert_eq!(estimated["eta_expired"], false);
        let rejected = call(
            &backend,
            "hotsheet_renew",
            json!({ "id": slug, "worker": "agent-1", "eta": "whenever" }),
        );
        assert!(rejected["error"].as_str().unwrap().contains("invalid ETA"));

        // A wrong worker can't release without force → tool error.
        let denied = call(
            &backend,
            "hotsheet_release",
            json!({ "id": slug, "worker": "someone-else" }),
        );
        assert!(denied["error"].as_str().unwrap().contains("claimed by"));

        // The holder releases it.
        let released = call(
            &backend,
            "hotsheet_release",
            json!({ "id": slug, "worker": "agent-1" }),
        );
        assert!(released["claimed_by"].is_null());

        // Nothing left to claim → null.
        let none = call(
            &backend,
            "hotsheet_claim_next",
            json!({ "worker": "agent-1" }),
        );
        // ... after releasing, the ticket is claimable again, so claim it, then complete it.
        assert_eq!(none["slug"], slug, "released ticket is claimable again");
        let completed = call(
            &backend,
            "hotsheet_update",
            json!({ "id": slug, "status": "completed" }),
        );
        assert!(completed["claimed_by"].is_null());
        assert!(completed["claim_lease_expires_at"].is_null());
        assert!(completed["worker_label"].is_null());
        let empty = call(
            &backend,
            "hotsheet_claim_next",
            json!({ "worker": "agent-1" }),
        );
        assert!(empty.is_null(), "no claimable tickets → null");
    }

    /// HS2-AV80C4: a project-launched agent self-serves from its checkout's sources. The
    /// unscoped call against the machine default store returns null (the reported defect);
    /// the checkout call claims the sibling ticket first, then the default store's.
    #[test]
    fn hs2_av80c4_corebackend_claim_next_serves_the_launched_checkout_sources() {
        let root = tempfile::tempdir().unwrap();
        let primary_root = root.path().join("primary.hs2");
        let default_root = root.path().join("project.hs2");
        let sibling_root = root.path().join("sibling.hs2");
        let project_root = root.path().join("project");
        std::fs::create_dir(&project_root).unwrap();
        let primary = FsStore::init_git(&primary_root, &StoreMetadata::new("PRI")).unwrap();
        let default = FsStore::init_git(&default_root, &StoreMetadata::new("DEF")).unwrap();
        let sibling = FsStore::init_git(&sibling_root, &StoreMetadata::new("SIB")).unwrap();
        let default_ticket = call(
            &CoreBackend::new(default.clone()),
            "hotsheet_create",
            json!({"title":"Synthetic default ticket","up_next":true}),
        );
        let sibling_ticket = call(
            &CoreBackend::new(sibling.clone()),
            "hotsheet_create",
            json!({"title":"Synthetic sibling ticket","up_next":true,"priority":"high"}),
        );
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &project_root,
                Some("project"),
                None,
                vec![default_root, sibling_root],
            )
            .unwrap();
        let backend = CoreBackend::new(primary).with_checkout_registry(registry);
        let claim_next = |checkout: Option<&str>, worker: &str| {
            let message = req(
                "tools/call",
                json!({"name":"hotsheet_claim_next","arguments":{
                    "worker":worker,"actor_role":"ai","actor_id":worker
                }}),
            );
            let reply = handle_message_for_checkout(&message, &backend, checkout).unwrap();
            assert_ne!(reply["result"]["isError"], true, "{reply}");
            serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap()
        };
        assert!(
            claim_next(None, "agent").is_null(),
            "unscoped default store"
        );
        let first = claim_next(Some(&checkout.id), "agent");
        assert_eq!(first["slug"], sibling_ticket["slug"]);
        assert_eq!(first["claimed_by"], "agent");
        assert_eq!(first["status"], "started");
        let second = claim_next(Some(&checkout.id), "other");
        assert_eq!(second["slug"], default_ticket["slug"]);
        assert_eq!(second["claimed_by"], "other");
        assert!(claim_next(Some(&checkout.id), "third").is_null());
        let held = call(
            &backend,
            "hotsheet_get",
            json!({"checkout":checkout.id,"id":first["slug"]}),
        );
        assert_eq!(held["claimed_by"], "agent");
        assert_eq!(held["claim_count"], 1);
        // HS2-0YMSNB: the checkout claim's start activity names the claiming actor.
        let notes = held["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2, "{held}");
        assert!(
            notes
                .iter()
                .all(|note| note["actor"] == json!({"role":"ai","id":"agent"})),
            "{held}"
        );
    }

    #[test]
    fn hs2_p3jfzw_corebackend_claims_respect_project_milestone_focus() {
        use hotsheet_ticketing::milestones::MilestoneRegistry;
        use hotsheet_ticketing::settings::{FOCUSED_MILESTONES_SETTING, Scope, Settings};
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        let store_path = root.path().join("tickets.hs2");
        std::fs::create_dir(&project).unwrap();
        let store = FsStore::init_git(&store_path, &StoreMetadata::new("HS")).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&project, Some("focus"), None, vec![store_path])
            .unwrap();
        let beta = MilestoneRegistry::for_checkout(&project)
            .create("Beta", None, None)
            .unwrap();
        let create = |title: &str, milestone: Option<&str>| {
            hotsheet_ticketing::ops::create(
                &store,
                hotsheet_model::Ulid::new(),
                "HS",
                hotsheet_model::Timestamp::new("2026-12-01T00:00:00Z"),
                hotsheet_ticketing::NewTicket {
                    title: title.into(),
                    up_next: true,
                    milestone: milestone.map(str::to_owned),
                    ..Default::default()
                },
            )
            .unwrap()
            .slug
        };
        let outside = create("Outside focus", None);
        let inside = create("Inside focus", Some(&beta.id));
        let settings = Settings::for_project(&project);
        settings
            .set(FOCUSED_MILESTONES_SETTING, json!([beta.id]), Scope::Shared)
            .unwrap();
        let backend = CoreBackend::new(store).with_checkout_registry(registry);
        let invoke = |name: &str, args: Value, checkout: Option<&str>| {
            let message = req("tools/call", json!({"name":name,"arguments":args}));
            handle_message_for_checkout(&message, &backend, checkout).unwrap()
        };
        for target in [None, Some(checkout.id.as_str())] {
            let refused = invoke(
                "hotsheet_claim",
                json!({"id":outside,"worker":"agent"}),
                target,
            );
            assert_eq!(refused["result"]["isError"], true, "{refused}");
            assert!(
                refused["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap()
                    .contains("outside focused milestones")
            );
        }
        let result = invoke(
            "hotsheet_claim_next",
            json!({"worker":"agent"}),
            Some(checkout.id.as_str()),
        );
        let claimed: Value =
            serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(claimed["slug"], inside);
        let result = invoke("hotsheet_claim_next", json!({"worker":"agent"}), None);
        assert_eq!(result["result"]["content"][0]["text"], "null");
        settings
            .set(FOCUSED_MILESTONES_SETTING, json!([]), Scope::Shared)
            .unwrap();
        let result = invoke(
            "hotsheet_claim",
            json!({"id":outside,"worker":"agent"}),
            None,
        );
        assert_ne!(result["result"]["isError"], true, "{result}");
    }

    /// HS2-NHEJ10: serverless `hotsheet_claim_next` takes the same `assignee` (`me`
    /// included) / `unassigned` scope as `POST /claim-next`, on the default store and on a
    /// launched checkout, and refuses both at once.
    #[test]
    fn hs2_nhej10_corebackend_claim_next_scopes_by_human_assignment() {
        const ME: &str = "dana@example.invalid";
        const OTHER: &str = "sam@example.invalid";
        let root = tempfile::tempdir().unwrap();
        let primary_root = root.path().join("primary.hs2");
        let sibling_root = root.path().join("sibling.hs2");
        let project_root = root.path().join("project");
        std::fs::create_dir(&project_root).unwrap();
        let primary = FsStore::init_git(&primary_root, &StoreMetadata::new("PRI")).unwrap();
        let sibling = FsStore::init_git(&sibling_root, &StoreMetadata::new("SIB")).unwrap();
        assert!(
            hotsheet_ticketing::git::command_in(&primary_root)
                .args(["config", "user.email", ME])
                .status()
                .unwrap()
                .success()
        );
        let create = |backend: &CoreBackend, title: &str, assignee: Option<&str>| {
            let created = call(
                backend,
                "hotsheet_create",
                json!({"title":title,"up_next":true}),
            );
            let slug = created["slug"].as_str().unwrap().to_owned();
            if let Some(assignee) = assignee {
                let assigned = call(
                    backend,
                    "hotsheet_assign",
                    json!({"id":slug,"assignees":[assignee]}),
                );
                assert_eq!(assigned["assignees"][0], assignee, "{assigned}");
            }
            slug
        };
        let local = CoreBackend::new(primary.clone());
        let other = create(&local, "Synthetic other", Some(OTHER));
        let mine = create(&local, "Synthetic mine", Some(ME));
        let nobody = create(&local, "Synthetic nobody", None);
        let sibling_backend = CoreBackend::new(sibling);
        let sibling_other = create(&sibling_backend, "Synthetic sibling other", Some(OTHER));
        let sibling_mine = create(&sibling_backend, "Synthetic sibling mine", Some(ME));

        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&project_root, Some("project"), None, vec![sibling_root])
            .unwrap();
        let backend = CoreBackend::new(primary).with_checkout_registry(registry);
        let claim_next = |checkout: Option<&str>, scope: Value| {
            let mut arguments = json!({"worker":"agent","actor_role":"ai","actor_id":"agent"});
            arguments
                .as_object_mut()
                .unwrap()
                .extend(scope.as_object().unwrap().clone());
            let message = req(
                "tools/call",
                json!({"name":"hotsheet_claim_next","arguments":arguments}),
            );
            let reply = handle_message_for_checkout(&message, &backend, checkout).unwrap();
            if reply["result"]["isError"] == true {
                return json!({"error": reply["result"]["content"][0]["text"]});
            }
            serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap()
        };

        for target in [None, Some(checkout.id.as_str())] {
            let refused = claim_next(target, json!({"assignee":ME,"unassigned":true}));
            assert!(
                refused["error"]
                    .as_str()
                    .is_some_and(|error| error.contains("not both")),
                "{refused}"
            );
        }
        assert_eq!(claim_next(None, json!({"assignee":"me"}))["slug"], mine);
        assert!(claim_next(None, json!({"assignee":"me"})).is_null());
        assert_eq!(claim_next(None, json!({"unassigned":true}))["slug"], nobody);
        assert_eq!(claim_next(None, json!({}))["slug"], other);

        let checkout_id = Some(checkout.id.as_str());
        assert_eq!(
            claim_next(checkout_id, json!({"assignee":ME}))["slug"],
            sibling_mine
        );
        assert!(claim_next(checkout_id, json!({"unassigned":true})).is_null());
        assert_eq!(claim_next(checkout_id, json!({}))["slug"], sibling_other);
    }

    #[test]
    fn hs2_av80c4_corebackend_claim_next_rejects_provider_only_projects() {
        let root = tempfile::tempdir().unwrap();
        let project_root = root.path().join("project");
        std::fs::create_dir(&project_root).unwrap();
        let primary =
            FsStore::init_git(root.path().join("primary.hs2"), &StoreMetadata::new("PRI")).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let providers = hotsheet_ticketing::provider::ProviderConfigRegistry::new(
            root.path().join("home/providers.json"),
        );
        providers
            .save(&[hotsheet_ticketing::provider::ProviderConnection {
                id: "issues".into(),
                provider: "github".into(),
                locator: "example/repo".into(),
                name: None,
                default: false,
                settings: Value::Null,
                disabled: false,
            }])
            .unwrap();
        let checkout = registry
            .register(&project_root, Some("project"), None, Vec::new())
            .unwrap();
        registry
            .add_registered_source(
                &providers,
                &checkout.id,
                hotsheet_ticketing::checkouts::TicketSource {
                    connection_id: "issues".into(),
                    provider: "github".into(),
                    locator: "example/repo".into(),
                },
                false,
            )
            .unwrap();
        let backend = CoreBackend::new(primary).with_checkout_registry(registry);
        let refused = call(
            &backend,
            "hotsheet_claim_next",
            json!({"checkout":checkout.id,"worker":"agent"}),
        );
        assert!(
            refused["error"]
                .as_str()
                .unwrap()
                .contains("claim-next is unsupported by github ticket sources"),
            "{refused}"
        );
    }

    #[test]
    /// HS2-726EXJ: the serverless backend admits only owned or designated Git stores. A
    /// repository-less store is refused at `CoreBackend::open`, and a linked source whose
    /// repository disappeared is refused at the next checkout-scoped call with a 409
    /// carrying the recovery step.
    fn hs2_726exj_serverless_mcp_refuses_unowned_ticket_stores() {
        let root = tempfile::tempdir().unwrap();
        let loose = root.path().join("loose.hs2");
        FsStore::init(&loose, &StoreMetadata::new("LO")).unwrap();
        let refused = CoreBackend::open(&loose).err().expect("refused");
        assert!(
            matches!(refused, hotsheet_ticketing::StoreError::Admission(_)),
            "{refused:?}"
        );
        assert!(refused.to_string().contains("git -C"), "{refused}");

        let primary =
            FsStore::init_git(root.path().join("primary.hs2"), &StoreMetadata::new("PRI")).unwrap();
        let source_root = root.path().join("project.hs2");
        FsStore::init_git(&source_root, &StoreMetadata::new("TST")).unwrap();
        let project_root = root.path().join("project");
        std::fs::create_dir(&project_root).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(
                &project_root,
                Some("project"),
                None,
                vec![source_root.clone()],
            )
            .unwrap();
        let backend = CoreBackend::open(primary.root())
            .unwrap()
            .with_checkout_registry(registry);
        let query = json!({"checkout": checkout.id});
        assert!(call(&backend, "hotsheet_query", query.clone())["error"].is_null());
        std::fs::remove_dir_all(source_root.join(".git")).unwrap();
        let error = call(&backend, "hotsheet_query", query)["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(error.contains("is not a Git repository"), "{error}");
    }

    #[test]
    fn hs2_em6ywp_corebackend_claims_the_linked_sibling_store() {
        let root = tempfile::tempdir().unwrap();
        let primary_root = root.path().join("primary.hs2");
        let sibling_root = root.path().join("project.hs2");
        let project_root = root.path().join("project");
        std::fs::create_dir(&project_root).unwrap();
        let primary = FsStore::init_git(&primary_root, &StoreMetadata::new("PRI")).unwrap();
        let sibling = FsStore::init_git(&sibling_root, &StoreMetadata::new("TST")).unwrap();
        let created = call(
            &CoreBackend::new(sibling.clone()),
            "hotsheet_create",
            json!({"title":"Synthetic sibling ticket"}),
        );
        let slug = created["slug"].as_str().unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&project_root, Some("project"), None, vec![sibling_root])
            .unwrap();
        let backend = CoreBackend::new(primary).with_checkout_registry(registry);
        let target = json!({"checkout":checkout.id,"id":slug});
        assert_eq!(call(&backend, "hotsheet_get", target.clone())["slug"], slug);
        assert!(
            call(
                &backend,
                "hotsheet_claim",
                json!({"id":slug,"worker":"agent"})
            )["error"]
                .as_str()
                .unwrap()
                .contains("no ticket matching")
        );
        let claimed = call(
            &backend,
            "hotsheet_claim",
            json!({"checkout":checkout.id,"id":slug,"worker":"agent","actor_role":"ai","actor_id":"agent"}),
        );
        assert_eq!(claimed["claimed_by"], "agent");
        assert_eq!(claimed["claim_count"], 1);
        let renewed = call(
            &backend,
            "hotsheet_renew",
            json!({"checkout":checkout.id,"id":slug,"worker":"agent","actor_role":"ai","actor_id":"agent"}),
        );
        assert_eq!(renewed["claimed_by"], "agent");
        let released = call(
            &backend,
            "hotsheet_release",
            json!({"checkout":checkout.id,"id":slug,"worker":"agent","actor_role":"ai","actor_id":"agent"}),
        );
        assert!(released["claimed_by"].is_null());
        assert_eq!(released["claim_history"][2]["kind"], "release");
    }

    #[test]
    fn corebackend_batch_updates_many_and_reports_bad_ids() {
        let (_d, backend) = core();
        let a = call(&backend, "hotsheet_create", json!({ "title": "one" }));
        let b = call(&backend, "hotsheet_create", json!({ "title": "two" }));
        let a_slug = a["slug"].as_str().unwrap().to_string();
        let b_slug = b["slug"].as_str().unwrap().to_string();

        // Batch: mark both started + up_next, plus one bad id that must not abort the rest.
        let res = call(
            &backend,
            "hotsheet_batch",
            json!({ "ids": [a_slug, b_slug, "HS-NOPE00"], "status": "started", "up_next": true }),
        );
        let updated = res["updated"].as_array().unwrap();
        assert_eq!(updated.len(), 2, "both good ids updated");
        assert_eq!(
            res["errors"].as_array().unwrap().len(),
            1,
            "the bad id is reported"
        );
        assert_eq!(res["errors"][0]["id"], "HS-NOPE00");

        // The updates actually applied.
        let started = call(
            &backend,
            "hotsheet_query",
            json!({ "status": "started", "up_next": true }),
        );
        assert_eq!(started.as_array().unwrap().len(), 2);
    }

    /// HS2-0ADMDX: a project-launched session's default checkout names a store other than
    /// the backend's own. `hotsheet_batch` resolves each slug there exactly as
    /// `hotsheet_update` does, reports bad ids per id, and an explicit checkout still wins.
    #[test]
    fn hs2_0admdx_batch_resolves_slugs_in_the_default_checkout_like_update() {
        let root = tempfile::tempdir().unwrap();
        // The backend's own store (a machine server's bootstrap store) holds no tickets.
        let own =
            FsStore::init_git(root.path().join("own.hs2"), &StoreMetadata::new("HS")).unwrap();
        let project_store_root = root.path().join("project.hs2");
        let project_store =
            FsStore::init_git(&project_store_root, &StoreMetadata::new("PR")).unwrap();
        let other_store_root = root.path().join("other.hs2");
        let other_store = FsStore::init_git(&other_store_root, &StoreMetadata::new("OT")).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let mut checkouts = Vec::new();
        for (name, store) in [
            ("project", &project_store_root),
            ("other", &other_store_root),
        ] {
            let dir = root.path().join(name);
            std::fs::create_dir(&dir).unwrap();
            checkouts.push(
                registry
                    .register(&dir, Some(name), None, vec![store.clone()])
                    .unwrap(),
            );
        }
        let create = |store: &FsStore, prefix: &str, title: &str| {
            ops::create(
                store,
                hotsheet_model::Ulid::new(),
                prefix,
                hotsheet_model::Timestamp::new("2026-11-06T00:00:00Z"),
                hotsheet_ticketing::NewTicket {
                    title: title.into(),
                    category: "bug".into(),
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let first = create(&project_store, "PR", "first");
        let second = create(&project_store, "PR", "second");
        let elsewhere = create(&other_store, "OT", "elsewhere");
        let backend = CoreBackend::new(own).with_checkout_registry(registry);
        let session = |name: &str, args: Value| {
            let mut args = args;
            let object = args.as_object_mut().unwrap();
            object.insert("actor_role".into(), json!("human"));
            object.insert("actor_id".into(), json!("mcp-test"));
            let reply = handle_message_for_checkout(
                &req("tools/call", json!({ "name": name, "arguments": args })),
                &backend,
                Some(checkouts[0].id.as_str()),
            )
            .unwrap();
            let text = reply["result"]["content"][0]["text"].as_str().unwrap();
            assert_ne!(reply["result"]["isError"], json!(true), "{name}: {text}");
            serde_json::from_str::<Value>(text).unwrap()
        };

        let batch = session(
            "hotsheet_batch",
            json!({
                "ids": [first.slug, first.id.to_string(), "PR-NOPE00", second.slug],
                "tags": ["batched"],
            }),
        );
        assert_eq!(
            batch["updated"],
            json!([first.slug, first.slug, second.slug]),
            "{batch}"
        );
        let errors = batch["errors"].as_array().unwrap();
        assert_eq!(errors.len(), 1, "{batch}");
        assert_eq!(errors[0]["id"], "PR-NOPE00");
        assert!(
            errors[0]["message"]
                .as_str()
                .unwrap()
                .contains("no ticket matching"),
            "{batch}"
        );
        for ticket in [&first, &second] {
            let stored = ops::resolve(&project_store, &ticket.slug).unwrap().unwrap();
            assert_eq!(stored.tags, ["batched"]);
        }

        // The single-ticket tool resolves the same slug the same way.
        let updated = session(
            "hotsheet_update",
            json!({"id": first.slug, "tags": ["updated"]}),
        );
        assert_eq!(updated["slug"], first.slug);

        // An explicit checkout still overrides the session default.
        let explicit = session(
            "hotsheet_batch",
            json!({"ids": [elsewhere.slug, first.slug], "checkout": "other", "up_next": true}),
        );
        assert_eq!(explicit["updated"], json!([elsewhere.slug]), "{explicit}");
        assert_eq!(explicit["errors"][0]["id"], json!(first.slug));
        assert!(
            ops::resolve(&other_store, &elsewhere.slug)
                .unwrap()
                .unwrap()
                .up_next
        );
    }

    #[test]
    fn corebackend_reports_not_found_and_bad_input_as_tool_errors() {
        let (_d, backend) = core();

        let missing = call(&backend, "hotsheet_get", json!({ "id": "HS-NOPE00" }));
        assert!(
            missing["error"]
                .as_str()
                .unwrap()
                .contains("no ticket matching 'HS-NOPE00'")
        );

        // close as duplicate without a target is rejected by ops, surfaced as a tool error
        let created = call(&backend, "hotsheet_create", json!({ "title": "t" }));
        let id = created["id"].as_str().unwrap();
        let dup = call(
            &backend,
            "hotsheet_close",
            json!({ "id": id, "reason": "duplicate" }),
        );
        assert!(
            dup["error"]
                .as_str()
                .unwrap()
                .contains("duplicate target is required")
        );
    }

    #[test]
    fn query_is_compact_by_default_and_full_on_request() {
        let (_d, backend) = core();
        call(
            &backend,
            "hotsheet_create",
            json!({ "title": "with a body", "details": "a long markdown body here" }),
        );

        // Default list omits the Markdown body entirely (the big field): the key is
        // absent, not just empty.
        let compact = call(&backend, "hotsheet_query", json!({}));
        let row = &compact.as_array().unwrap()[0];
        assert_eq!(row["title"], "with a body");
        assert!(row.get("details").is_none(), "compact row omits details");

        // Opt in to bodies with compact=false.
        let full = call(&backend, "hotsheet_query", json!({ "compact": false }));
        assert_eq!(
            full.as_array().unwrap()[0]["details"],
            "a long markdown body here"
        );
    }

    /// HS2-DXD7DZ: a qualified-connection query reaches a provider list, whose HTTP
    /// default is the full ticket, so the shim sends the tool's compact default and passes
    /// an explicit `compact` and the `fields` allow-list through unchanged.
    #[test]
    fn hs2_dxd7dz_connection_query_forwards_compact_default_and_fields() {
        let backend = FakeBackend::default();
        for arguments in [
            json!({"connection":"git-local","fields":"slug,title,status,priority,up_next"}),
            json!({"connection":"git-local","compact":false}),
            json!({"connection":"git-local","compact":true,"limit":2}),
            json!({"checkout":"code-project"}),
        ] {
            call(&backend, "hotsheet_query", arguments);
        }
        let calls = backend.calls.borrow();
        assert_eq!(
            calls[0],
            r#"GET /providers/git-local/tickets [("fields", "slug,title,status,priority,up_next"), ("compact", "true")]"#
        );
        assert_eq!(
            calls[1],
            r#"GET /providers/git-local/tickets [("compact", "false")]"#
        );
        assert_eq!(
            calls[2],
            r#"GET /providers/git-local/tickets [("limit", "2"), ("compact", "true")]"#
        );
        // A checkout list already defaults to compact rows on both backends.
        assert_eq!(calls[3], "GET /checkouts/code-project/tickets []");
    }

    /// HS2-DXD7DZ: the serverless backend answers its own connection's list with the same
    /// projection as the server, and refuses another connection explicitly.
    #[test]
    fn hs2_dxd7dz_serverless_local_connection_query_projects_like_the_server() {
        let (_d, backend) = core();
        let created = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "projected", "details": "a long markdown body here" }),
        );
        let id = created["id"].as_str().unwrap();
        call(
            &backend,
            "hotsheet_update",
            json!({ "id": id, "note": "a synthetic note" }),
        );
        let connection = created["connection_id"].as_str().unwrap().to_owned();

        let projected = call(
            &backend,
            "hotsheet_query",
            json!({ "connection": connection, "fields": "slug,title,status,priority,up_next" }),
        );
        let keys: std::collections::BTreeSet<&str> = projected[0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["priority", "slug", "status", "title", "up_next"].into()
        );

        let compact = call(
            &backend,
            "hotsheet_query",
            json!({ "connection": connection }),
        );
        let row = compact[0].as_object().unwrap();
        for omitted in ["details", "notes", "attachments", "claim_history"] {
            assert!(!row.contains_key(omitted), "compact row omits {omitted}");
        }
        assert_eq!(row["qualified_id"], format!("{connection}:{id}"));

        let full = call(
            &backend,
            "hotsheet_query",
            json!({ "connection": connection, "compact": false }),
        );
        assert_eq!(full[0]["details"], "a long markdown body here");
        assert!(
            full[0]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| note["text"] == "a synthetic note"),
            "a full row keeps its notes"
        );

        let other = call(
            &backend,
            "hotsheet_query",
            json!({ "connection": "github-elsewhere" }),
        );
        assert!(
            other["error"]
                .as_str()
                .unwrap()
                .contains("not available in the serverless MCP backend"),
            "{other}"
        );
    }

    #[test]
    fn blocked_by_set_clear_and_reject_through_the_full_stack() {
        let (_d, backend) = core();
        let a = call(&backend, "hotsheet_create", json!({ "title": "blocker" }));
        let a_slug = a["slug"].as_str().unwrap().to_string();
        let a_id = a["id"].as_str().unwrap().to_string();

        // create with a blocker by slug
        let b = call(
            &backend,
            "hotsheet_create",
            json!({ "title": "blocked", "blocked_by": [a_slug] }),
        );
        let b_id = b["id"].as_str().unwrap().to_string();
        assert_eq!(b["blocked_by"], json!([a_id]));

        let reason_set = call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "blocked_reason": "  Waiting for review  " }),
        );
        assert_eq!(reason_set["blocked_reason"], "Waiting for review");

        // update: clearing with [] empties the set
        let cleared = call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "blocked_by": [] }),
        );
        assert_eq!(cleared["blocked_by"], json!([]));

        // update: omitting blocked_by leaves it unchanged (re-set first, then touch title)
        call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "blocked_by": [a_id] }),
        );
        let touched = call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "title": "blocked v2" }),
        );
        assert_eq!(touched["blocked_by"], json!([a_id]), "absent leaves it");
        assert_eq!(touched["blocked_reason"], "Waiting for review");

        let reason_cleared = call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "blocked_reason": null }),
        );
        assert_eq!(reason_cleared["blocked_reason"], serde_json::Value::Null);

        // unknown blocker and self-reference are tool errors
        let unknown = call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "blocked_by": ["HS-NOPE00"] }),
        );
        assert!(
            unknown["error"]
                .as_str()
                .unwrap()
                .contains("no ticket matching")
        );
        let selfblock = call(
            &backend,
            "hotsheet_update",
            json!({ "id": b_id, "blocked_by": [b_id] }),
        );
        assert!(
            selfblock["error"]
                .as_str()
                .unwrap()
                .contains("cannot block itself")
        );
    }

    #[test]
    fn query_limit_caps_rows_and_rejects_garbage() {
        let (_d, backend) = core();
        for i in 0..5 {
            call(
                &backend,
                "hotsheet_create",
                json!({ "title": format!("t{i}") }),
            );
        }
        let all = call(&backend, "hotsheet_query", json!({}));
        assert_eq!(all.as_array().unwrap().len(), 5);

        let two = call(&backend, "hotsheet_query", json!({ "limit": 2 }));
        assert_eq!(two.as_array().unwrap().len(), 2);

        // A non-numeric limit is a tool error, not a silent full scan.
        let bad = call(&backend, "hotsheet_query", json!({ "limit": "lots" }));
        assert!(bad["error"].as_str().unwrap().contains("invalid limit"));
    }
}
