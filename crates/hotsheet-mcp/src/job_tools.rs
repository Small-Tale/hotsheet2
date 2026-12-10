//! Checkout-hosted Job reporting tools (HS2-B2PAVJ).
use serde_json::{Value, json};

use crate::{Backend, BackendError, be_msg, encode_checkout_reference};

const ACTIONS: &[&str] = &[
    "start",
    "step",
    "progress",
    "feed",
    "finish",
    "list",
    "get",
    "cancel",
    "stop_watching",
];

pub(crate) fn definitions() -> Vec<Value> {
    ACTIONS.iter().map(|action| {
        let mut properties = json!({
            "checkout": {"type":"string","description":"Hosting checkout id, alias or path; defaults to the launched checkout."}
        });
        let mut required = Vec::new();
        let description = match *action {
            "start" => {
                properties["title"] = json!({"type":"string"});
                properties["job_key"] = json!({"type":"string","description":"Stable key grouping comparable runs."});
                properties["ticket"] = json!({"type":"object","required":["connection_id","native_id"],"properties":{"connection_id":{"type":"string"},"native_id":{"type":"string"}}});
                properties["pid"] = json!({"type":"integer","minimum":1,"description":"Informational hosting-machine PID; never ownership evidence."});
                properties["launch_id"] = json!({"type":"string","description":"Existing unended hosting-machine process-journal launch identity."});
                properties["cancel_hook"] = json!({"type":"array","minItems":1,"maxItems":128,"items":{"type":"string"},"description":"Explicit private cancellation argv, run in the hosting checkout. Register only a command that confirms cancellation when it succeeds."});
                properties["cancel_timeout_seconds"] = json!({"type":"integer","minimum":1,"maximum":300,"default":30});
                required.extend(["title", "job_key"]);
                "Start a reported Job on the hosting machine. Returns producer_token for later reports. Never include customer content."
            }
            "step" => {
                properties["step"] = json!({"type":"object","required":["id","label","status","weight"],"properties":{
                    "id":{"type":"string"},"label":{"type":"string"},"parent":{"type":["string","null"]},
                    "status":{"type":"string","enum":["pending","active","succeeded","failed","cancelled","skipped"]},
                    "done":{"type":["integer","null"],"minimum":0},"total":{"type":["integer","null"],"minimum":0},
                    "unit":{"type":["string","null"]},"weight":{"type":"integer","minimum":1}
                }});
                required.push("step");
                "Add or update one Job step atomically, preserving its children and sibling steps."
            }
            "progress" => {
                properties["step"] = json!({"type":"string"});
                properties["done"] = json!({"type":"integer","minimum":0});
                properties["total"] = json!({"type":"integer","minimum":0});
                properties["clear_total"] = json!({"type":"boolean","default":false});
                properties["unit"] = json!({"type":"string"});
                required.extend(["step","done"]);
                "Report step progress atomically. Omitted total/unit preserve existing values; clear_total removes the total."
            }
            "feed" => {
                properties["text"] = json!({"type":"string","description":"At most 1 MiB, split into bounded feed lines; no customer content."});
                properties["stream"] = json!({"type":"string","enum":["out","err","info"]});
                required.extend(["text","stream"]);
                "Append bounded detail to a reported Job feed. Read retained feed pages with hotsheet_job_get."
            }
            "finish" => {
                properties["status"] = json!({"type":"string","enum":["succeeded","failed","cancelled"]});
                properties["summary"] = json!({"type":"string"});
                required.push("status");
                "Finish a reported Job with an immutable outcome. cancelled requires an existing cancel request."
            }
            "get" => {
                properties["after"] = json!({"type":"integer","minimum":0,"description":"When present, also return a retained feed page after this sequence."});
                properties["limit"] = json!({"type":"integer","minimum":1,"maximum":1000,"default":200});
                "Read a Job snapshot, optionally with a bounded feed page and compaction gap."
            }
            "list" => "List Jobs on the hosting checkout, with derived liveness, progress, ETA and unreadable records.",
            // HS2-R31A38 (docs/33 §33.7).
            "stop_watching" => "Stop watching a watch Job without cancelling what it watches: the Job ends as cancelled with stopped_watching and the CI run or other external operation keeps going. Refused for other Job kinds.",
            _ => "Request capability-aware Job cancellation; a request is not proof the producer has stopped.",
        };
        if !matches!(*action, "start" | "list") {
            properties["id"] = json!({"type":"string","description":"Job ULID."});
            required.push("id");
        }
        if matches!(*action, "step" | "progress" | "feed" | "finish") {
            properties["producer_token"] = json!({"type":"object","required":["owner","generation"],"properties":{"owner":{"type":"string"},"generation":{"type":"integer","minimum":0}}});
            required.push("producer_token");
        }
        if matches!(*action, "step" | "progress" | "feed") {
            properties["report_seq"] = json!({"type":"integer","minimum":0,"description":"Optional strictly increasing producer counter; stale reports are refused."});
        }
        json!({"name":format!("hotsheet_job_{action}"),"description":description,"inputSchema":{"type":"object","properties":properties,"required":required}})
    }).collect()
}

pub(crate) fn dispatch(name: &str, args: &Value, backend: &dyn Backend) -> Result<Value, String> {
    let action = name
        .strip_prefix("hotsheet_job_")
        .filter(|action| ACTIONS.contains(action))
        .ok_or("Unknown Job tool")?;
    let checkout = args
        .get("checkout")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or("checkout is required; use a launched checkout or supply its id, alias or path")?;
    let base = format!("/checkouts/{}/jobs", encode_checkout_reference(checkout));
    if action == "list" {
        return backend.get(&base, &[]).map_err(be_msg);
    }
    if matches!(action, "get" | "cancel" | "stop_watching") {
        let id = args
            .get("id")
            .and_then(Value::as_str)
            .ok_or("id is required")?;
        let path = format!("{base}/{}", encode_checkout_reference(id));
        if action == "cancel" {
            return backend
                .send("POST", &format!("{path}/cancel"), &json!({}))
                .map_err(be_msg);
        }
        if action == "stop_watching" {
            return backend
                .send("POST", &format!("{path}/stop-watching"), &json!({}))
                .map_err(be_msg);
        }
        let job = backend.get(&path, &[]).map_err(be_msg)?;
        if let Some(after) = args.get("after") {
            let after = after
                .as_u64()
                .ok_or("after must be a nonnegative integer")?;
            let limit = args
                .get("limit")
                .map_or(Some(200), Value::as_u64)
                .filter(|limit| (1..=1000).contains(limit))
                .ok_or("limit must be 1–1000")?;
            let feed = backend
                .get(
                    &format!("{path}/feed"),
                    &[
                        ("after".into(), after.to_string()),
                        ("limit".into(), limit.to_string()),
                    ],
                )
                .map_err(be_msg)?;
            return Ok(json!({"job":job,"feed":feed}));
        }
        return Ok(job);
    }
    let mut body = args.clone();
    let object = body.as_object_mut().ok_or("arguments must be an object")?;
    object.remove("checkout");
    object.insert("action".into(), action.into());
    backend
        .send("POST", &format!("{base}/report"), &body)
        .map_err(be_msg)
}

fn error(message: &str) -> BackendError {
    BackendError {
        status: Some(400),
        message: message.into(),
    }
}

/// Serverless calls preserve the HTTP route's hosting checkout and never sync Job files.
pub(crate) fn local_request(
    registry: &hotsheet_ticketing::checkouts::CheckoutRegistry,
    method: &str,
    path: &str,
    query: &[(String, String)],
    body: &Value,
) -> Option<Result<Value, BackendError>> {
    let rest = path.strip_prefix("/checkouts/")?;
    let (reference, suffix) = rest.split_once("/jobs")?;
    if !suffix.is_empty() && !suffix.starts_with('/') {
        return None;
    }
    Some((|| {
        let reference = crate::decode_checkout_reference(reference)?;
        let checkout = registry
            .resolve(&reference)
            .map_err(|_| error("Checkout not found"))?;
        let home = registry
            .path()
            .parent()
            .ok_or_else(|| error("Hosting home unavailable"))?;
        let mut body = body.clone();
        if let Some(object) = body.as_object_mut() {
            object.remove("actor");
        }
        hotsheet_launch::job_reporting::request(
            home,
            &checkout.id,
            std::path::Path::new(&checkout.root),
            method,
            suffix,
            query,
            body,
        )
        .map_err(|_| {
            error("Job request rejected; check the Job, producer token and requested action")
        })
    })())
}

#[cfg(test)]
#[path = "job_tools_tests.rs"]
mod tests;
