//! Telling an MCP worker that a sync gave its claim to another machine (HS2-0M383C,
//! `docs/36-resource-claims.md` §36.14).
//!
//! A live terminal session hears of a lost claim from the server's push (HS2-1639Q0). An MCP
//! worker may have no terminal, so after each tool call that names a worker (its `worker`
//! argument, the shim's `HOTSHEET_WORKER_ID`, or an AI actor id) the shim asks
//! `POST [/checkouts/{reference}]/claim-conflicts` for that worker's pending conflicts. Each
//! one is returned once and acknowledged; the call's result carries it as a notice text item
//! and, for an object result, a `claim_conflicts` field.

use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::claim_gate::{LostClaimNotice, take_worker_notices};
use serde_json::{Value, json};

use crate::Backend;

/// The ticket and claim tools a worker uses on its own work; only they read lost claims, so
/// orchestration, job, resource, remote and machine-wide tools make no extra request.
const TICKET_TOOLS: &[&str] = &[
    "hotsheet_claim",
    "hotsheet_claim_next",
    "hotsheet_renew",
    "hotsheet_release",
    "hotsheet_get",
    "hotsheet_query",
    "hotsheet_update",
    "hotsheet_batch",
    "hotsheet_create",
    "hotsheet_close",
    "hotsheet_restore",
    "hotsheet_assign",
    "hotsheet_link_follow_up",
    "hotsheet_delete_note",
    "hotsheet_report_not_working",
    "hotsheet_annotate_attachment",
    "hotsheet_rename_attachment",
    "hotsheet_delete_attachment",
    "hotsheet_set_attachment_metadata",
];

/// The worker ids a tool call names: `worker`, else `HOTSHEET_WORKER_ID`, plus an AI actor's
/// id (agents use their worker id). Blank ids are dropped and each id appears once.
pub(crate) fn named_workers(args: &Value) -> Vec<String> {
    let worker = args
        .get("worker")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| crate::actor_env_var("HOTSHEET_WORKER_ID"));
    let actor = crate::call_actor(args)
        .ok()
        .flatten()
        .filter(|actor| actor["role"] == "ai")
        .and_then(|actor| actor["id"].as_str().map(str::to_owned));
    let mut workers = Vec::new();
    for id in [worker, actor].into_iter().flatten() {
        let id = id.trim().to_owned();
        if !id.is_empty() && !workers.contains(&id) {
            workers.push(id);
        }
    }
    workers
}

/// After a tool call: the named workers' lost claims, acknowledged by the backend. A provider
/// connection, a tool outside [`TICKET_TOOLS`], or a backend without the route (an older
/// server) has none.
pub(crate) fn after_call(name: &str, args: &Value, backend: &dyn Backend) -> Vec<LostClaimNotice> {
    let provider = args
        .get("connection")
        .and_then(Value::as_str)
        .is_some_and(|connection| !connection.is_empty());
    if provider || !TICKET_TOOLS.contains(&name) {
        return Vec::new();
    }
    let workers = named_workers(args);
    if workers.is_empty() {
        return Vec::new();
    }
    let path = crate::checkout_route(args, "/claim-conflicts");
    backend
        .send("POST", &path, &json!({ "workers": workers }))
        .ok()
        .and_then(|answer| serde_json::from_value(answer["claim_conflicts"].clone()).ok())
        .unwrap_or_default()
}

/// Add `claim_conflicts` to an object result when there are any.
pub(crate) fn attach(mut value: Value, notices: &[LostClaimNotice]) -> Value {
    if let (false, Some(object)) = (notices.is_empty(), value.as_object_mut()) {
        object.insert("claim_conflicts".into(), json!(notices));
    }
    value
}

/// The serverless answer to `POST /claim-conflicts`: `body.workers`' notices from `stores`.
pub(crate) fn take(stores: &[FsStore], body: &Value) -> Value {
    let workers: Vec<&str> = body["workers"]
        .as_array()
        .map(|workers| {
            workers
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|worker| !worker.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let notices: Vec<LostClaimNotice> = stores
        .iter()
        .flat_map(|store| take_worker_notices(store, &workers))
        .collect();
    json!({ "claim_conflicts": notices })
}
