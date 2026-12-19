//! Telling an MCP worker that a sync gave its claim to another machine (HS2-0M383C,
//! `docs/36-resource-claims.md` §36.14).
//!
//! A live terminal session hears of a lost claim from the server's push (HS2-1639Q0). An MCP
//! worker may have no terminal, so after each tool call that names a worker (its `worker`
//! argument, the shim's `HOTSHEET_WORKER_ID`, or an AI actor id) the shim asks
//! `POST [/checkouts/{reference}]/claim-conflicts` for that worker's pending conflicts. Each
//! one is returned once and acknowledged; the call's result carries it as a notice text item
//! and, for an object result, a `claim_conflicts` field.
//!
//! HS2-JZ7RG9: the same answer carries the worker's lost provider process claims as
//! `process_claim_conflicts`, attached under that name.

use std::path::Path;

use hotsheet_resource_claims::ticket_claims::{ProcessClaimNotice, TicketClaims};
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::claim_gate::{LostClaimNotice, take_worker_notices};
use serde_json::{Value, json};

/// The lost claims one call reports.
#[derive(Debug, Default)]
pub(crate) struct Notices {
    pub(crate) lost: Vec<LostClaimNotice>,
    pub(crate) process: Vec<ProcessClaimNotice>,
}

impl Notices {
    /// Every notice's words, local-store claims first.
    pub(crate) fn messages(&self) -> impl Iterator<Item = &str> {
        self.lost
            .iter()
            .map(|notice| notice.message.as_str())
            .chain(self.process.iter().map(|notice| notice.message.as_str()))
    }
}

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

/// After a tool call: the named workers' lost claims, acknowledged by the backend. A tool
/// outside [`TICKET_TOOLS`], a provider connection without a checkout (no lease route), or a
/// backend without the route (an older server) has none. A provider lease call (HS2-JZ7RG9)
/// asks its checkout, so it hears of local and provider losses alike.
pub(crate) fn after_call(name: &str, args: &Value, backend: &dyn Backend) -> Notices {
    let provider = args
        .get("connection")
        .and_then(Value::as_str)
        .is_some_and(|connection| !connection.is_empty());
    let checkout = args
        .get("checkout")
        .and_then(Value::as_str)
        .filter(|checkout| !checkout.is_empty());
    if (provider && checkout.is_none()) || !TICKET_TOOLS.contains(&name) {
        return Notices::default();
    }
    let workers = named_workers(args);
    if workers.is_empty() {
        return Notices::default();
    }
    let path = checkout.map_or_else(
        || "/claim-conflicts".to_owned(),
        |checkout| {
            format!(
                "/checkouts/{}/claim-conflicts",
                crate::encode_checkout_reference(checkout)
            )
        },
    );
    let Ok(answer) = backend.send("POST", &path, &json!({ "workers": workers })) else {
        return Notices::default();
    };
    Notices {
        lost: serde_json::from_value(answer["claim_conflicts"].clone()).unwrap_or_default(),
        process: serde_json::from_value(answer["process_claim_conflicts"].clone())
            .unwrap_or_default(),
    }
}

/// Add `claim_conflicts` and `process_claim_conflicts` to an object result when there are any.
pub(crate) fn attach(mut value: Value, notices: &Notices) -> Value {
    if let Some(object) = value.as_object_mut() {
        if !notices.lost.is_empty() {
            object.insert("claim_conflicts".into(), json!(notices.lost));
        }
        if !notices.process.is_empty() {
            object.insert("process_claim_conflicts".into(), json!(notices.process));
        }
    }
    value
}

/// The serverless answer to `POST /claim-conflicts`: `body.workers`' notices from `stores`,
/// plus their lost provider process claims recorded under `home` (HS2-JZ7RG9).
pub(crate) fn take(stores: &[FsStore], home: &Path, body: &Value) -> Value {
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
    let process = if workers.is_empty() {
        Vec::new()
    } else {
        TicketClaims::open(home, None)
            .take_notices(&workers)
            .unwrap_or_default()
    };
    let mut answer = json!({ "claim_conflicts": notices });
    if !process.is_empty() {
        answer["process_claim_conflicts"] = json!(process);
    }
    answer
}
