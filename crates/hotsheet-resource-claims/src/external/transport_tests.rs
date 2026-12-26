//! HS2-DRMG92: a v1 answer carried through the bridge (v1 JSON to typed) and back on the
//! host (typed to the v1 shape) must read exactly as the answer read in process, including
//! the malformed answers the host refuses and the claim ids it withdraws.

use serde_json::{Value, json};

use super::exchange::{Reply, WireClaim, WireListed};
use super::{bridge, supervised};

fn reply(line: Value) -> Reply {
    serde_json::from_value(line).expect("a v1 reply line")
}

fn claim() -> Value {
    json!({
        "claim_id": "01ARZ3NDEKTSV4RRFFQ69G5FAV",
        "fencing_token": 7,
        "acquired_at_ms": 1_000,
        "expires_at_ms": 61_000,
        "metadata": { "owner": "plain:build" },
    })
}

/// What `ExternalBackend` reads from a reply: ok, the error's code, message and holder,
/// and the result.
fn read(reply: &Reply) -> Value {
    json!({
        "ok": reply.ok,
        "result": reply.result,
        "error": reply.error.as_ref().map(|e| json!({
            "code": e.code,
            "message": e.message,
            "holder": e.holder.as_ref().map(|h| serde_json::to_value(h).unwrap()),
        })),
    })
}

fn through_claim(line: Value) -> Reply {
    supervised::claim_reply(bridge::claim_reply(reply(line)))
}

#[test]
fn hs2_drmg92_claim_answers_read_the_same_after_the_bridge() {
    for line in [
        json!({ "ok": true, "result": { "claim": claim() } }),
        json!({ "ok": true, "result": { "claim": null } }),
        json!({ "ok": true, "result": {} }),
        json!({ "ok": false, "error": { "code": "held_by", "message": "held", "holder": claim() } }),
        json!({ "ok": false, "error": { "code": "held_by", "message": "no holder" } }),
        json!({ "ok": false, "error": { "code": "token_invalid", "message": "digest" } }),
        json!({ "ok": false, "error": { "code": "weird", "message": "x" } }),
    ] {
        let direct = reply(line.clone());
        let carried = through_claim(line.clone());
        let normalize = |r: &Reply| {
            let mut read = read(r);
            // An absent claim and a null claim read the same (`get` is free, others refuse).
            if read["result"].get("claim").is_none() && read["ok"] == true {
                read["result"] = json!({ "claim": null });
            }
            read
        };
        assert_eq!(normalize(&carried), normalize(&direct), "{line}");
    }
}

#[test]
fn hs2_drmg92_a_failure_without_details_keeps_the_default_text() {
    let carried = through_claim(json!({ "ok": false }));
    let error = carried.error.expect("a failure");
    assert_eq!(error.code, "unknown");
    assert_eq!(error.message, "the plugin reported a failure");
}

#[test]
fn hs2_drmg92_a_malformed_claim_is_refused_with_its_reported_id_kept() {
    let mut bad = claim();
    bad["claim_id"] = json!("01BX5ZZKBKACTAV9WEVGEMMVRZ");
    bad["fencing_token"] = json!("not a number");
    let carried = through_claim(json!({ "ok": true, "result": { "claim": bad } }));
    assert!(carried.ok);
    let raw = carried.result.get("claim").cloned().unwrap();
    assert!(
        serde_json::from_value::<WireClaim>(raw.clone()).is_err(),
        "the host cannot read it, so it refuses the grant"
    );
    assert_eq!(
        raw["claim_id"], "01BX5ZZKBKACTAV9WEVGEMMVRZ",
        "and withdraws this id"
    );

    // Without a claim id there is nothing extra to withdraw, and it is still refused.
    let carried = through_claim(json!({ "ok": true, "result": { "claim": 5 } }));
    let raw = carried.result.get("claim").cloned().unwrap();
    assert!(serde_json::from_value::<WireClaim>(raw.clone()).is_err());
    assert!(raw.get("claim_id").is_none());
}

#[test]
fn hs2_drmg92_list_namespace_wait_and_verify_answers_survive_the_bridge() {
    let mut listed = claim();
    listed["resource"] = json!("mac-1");
    let carried = supervised::list_reply(bridge::list_reply(reply(
        json!({ "ok": true, "result": { "claims": [listed] } }),
    )));
    let entries: Vec<WireListed> =
        serde_json::from_value(carried.result["claims"].clone()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].resource, "mac-1");
    assert_eq!(entries[0].claim.fencing_token, 7);
    let malformed = supervised::list_reply(bridge::list_reply(reply(
        json!({ "ok": true, "result": { "claims": [{ "resource": "x" }] } }),
    )));
    assert!(serde_json::from_value::<Vec<WireListed>>(malformed.result["claims"].clone()).is_err());

    let names = supervised::namespaces_reply(bridge::namespaces_reply(reply(
        json!({ "ok": true, "result": { "namespaces": ["vms", "builds"] } }),
    )));
    assert_eq!(names.result["namespaces"], json!(["vms", "builds"]));
    let malformed = supervised::namespaces_reply(bridge::namespaces_reply(reply(
        json!({ "ok": true, "result": { "namespaces": "vms" } }),
    )));
    assert!(serde_json::from_value::<Vec<String>>(malformed.result["namespaces"].clone()).is_err());

    let free = supervised::wait_reply(bridge::wait_outcome(reply(
        json!({ "ok": true, "result": { "free": true } }),
    )));
    assert_eq!(free.result["free"], true);
    let held = supervised::wait_reply(bridge::wait_outcome(reply(
        json!({ "ok": true, "result": { "free": false, "holder": claim() } }),
    )));
    assert_eq!(held.result["free"], false);
    assert_eq!(
        serde_json::from_value::<WireClaim>(held.result["holder"].clone())
            .unwrap()
            .fencing_token,
        7
    );
    let neither = supervised::wait_reply(bridge::wait_outcome(reply(
        json!({ "ok": true, "result": {} }),
    )));
    assert_ne!(neither.result["free"], true);
    assert!(serde_json::from_value::<WireClaim>(neither.result["holder"].clone()).is_err());
    let refused = supervised::wait_reply(bridge::wait_outcome(reply(
        json!({ "ok": false, "error": { "code": "unsupported", "message": "no wait" } }),
    )));
    assert_eq!(refused.error.unwrap().code, "unsupported");

    let live = supervised::verify_reply(bridge::verify_reply(reply(
        json!({ "ok": true, "result": {} }),
    )));
    assert!(live.ok);
    let later = supervised::verify_reply(bridge::verify_reply(reply(
        json!({ "ok": false, "error": { "code": "not_holder", "message": "later" } }),
    )));
    assert_eq!(later.error.unwrap().code, "not_holder");
}
