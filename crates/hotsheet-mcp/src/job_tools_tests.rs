use super::*;
use crate::CoreBackend;
use hotsheet_ticketing::{FsStore, StoreMetadata};

struct Fixture {
    _root: tempfile::TempDir,
    checkout: String,
    backend: CoreBackend,
}

impl Fixture {
    fn new() -> Self {
        Self::with_name("code")
    }

    fn with_name(name: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let code = root.path().join(name);
        std::fs::create_dir(&code).unwrap();
        let store =
            FsStore::init_git(root.path().join("tickets"), &StoreMetadata::new("SYN")).unwrap();
        let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(
            root.path().join("home/checkouts.json"),
        );
        let checkout = registry
            .register(&code, Some("synthetic"), None, vec![store.root().into()])
            .unwrap()
            .id;
        Self {
            _root: root,
            checkout,
            backend: CoreBackend::new(store).with_checkout_registry(registry),
        }
    }
    fn call(&self, action: &str, args: Value) -> Value {
        let reply = crate::handle_message_for_checkout(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":format!("hotsheet_job_{action}"),"arguments":args}}), &self.backend, Some(&self.checkout)).unwrap();
        assert_ne!(reply["result"]["isError"], true, "{reply}");
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

#[test]
fn hs2_b2pavj_serverless_reports_preserve_steps_fence_tokens_and_read_feed() {
    let fx = Fixture::new();
    let job = fx.call("start", json!({"title":"Synthetic test run","job_key":"synthetic-tests","ticket":{"connection_id":"synthetic-source","native_id":"synthetic-ticket"}}));
    let id = &job["id"];
    let token = &job["producer_token"];
    assert_eq!(job["ticket"]["native_id"], "synthetic-ticket");
    assert!(job.get("cancel_hook").is_none());
    for (index, step) in ["a", "b"].iter().enumerate() {
        fx.call("step", json!({"id":id,"producer_token":token,"report_seq":index+1,"step":{"id":step,"label":"Synthetic step","status":"active","weight":1,"total":10}}));
    }
    let progress = fx.call(
        "progress",
        json!({"id":id,"producer_token":token,"step":"a","done":4,"report_seq":3}),
    );
    assert_eq!(progress["steps"][0]["done"], 4);
    assert_eq!(progress["steps"][0]["total"], 10);
    assert_eq!(progress["steps"].as_array().unwrap().len(), 2);
    assert!(dispatch("hotsheet_job_progress", &json!({"checkout":fx.checkout,"id":id,"producer_token":token,"step":"a","done":5,"report_seq":3}), &fx.backend).is_err());
    assert!(dispatch("hotsheet_job_finish", &json!({"checkout":fx.checkout,"id":id,"producer_token":{"owner":"wrong","generation":0},"status":"succeeded"}), &fx.backend).is_err());
    fx.call("feed", json!({"id":id,"producer_token":token,"text":"synthetic one\nsynthetic two","stream":"info","report_seq":4}));
    let read = fx.call("get", json!({"id":id,"after":0,"limit":1}));
    assert_eq!(read["feed"]["entries"].as_array().unwrap().len(), 1);
    let next = fx.call(
        "get",
        json!({"id":id,"after":read["feed"]["cursor"],"limit":1}),
    );
    assert_eq!(next["feed"]["entries"][0]["text"], "synthetic two");
    fx.call("progress", json!({"id":id,"producer_token":token,"step":"a","done":4,"clear_total":true,"report_seq":5}));
    let finished = fx.call(
        "finish",
        json!({"id":id,"producer_token":token,"status":"succeeded","summary":"2 synthetic steps"}),
    );
    assert_eq!(finished["status"], "succeeded");
    assert!(finished["steps"][0]["total"].is_null());
    assert_eq!(
        fx.call("list", json!({}))["jobs"].as_array().unwrap().len(),
        1
    );
    assert!(dispatch("hotsheet_job_feed", &json!({"checkout":fx.checkout,"id":id,"producer_token":token,"text":"late","stream":"info"}), &fx.backend).is_err());
}

#[test]
fn hs2_v9jf3z_mcp_preserves_long_registered_checkout_identity() {
    let fx = Fixture::with_name(&"x".repeat(116));
    assert_eq!(fx.checkout.len(), 129);
    let job = fx.call(
        "start",
        json!({"title":"Synthetic report","job_key":"synthetic"}),
    );
    let (id, token) = (&job["id"], &job["producer_token"]);
    assert_eq!(job["checkout_id"], fx.checkout);
    let finished = fx.call(
        "finish",
        json!({"id":id,"producer_token":token,"status":"succeeded"}),
    );
    assert_eq!(finished["checkout_id"], fx.checkout);
    assert_eq!(fx.call("get", json!({"id":id}))["checkout_id"], fx.checkout);
    assert_eq!(
        fx.call("list", json!({}))["jobs"][0]["checkout_id"],
        fx.checkout
    );
}

/// HS2-3HV327: the tool's 1 MiB contract holds past the store's 256-line update batch, and an
/// oversized report appends nothing.
#[test]
fn hs2_3hv327_serverless_feed_takes_300_lines_and_refuses_over_1_mib_whole() {
    let fx = Fixture::new();
    let job = fx.call(
        "start",
        json!({"title":"Synthetic long output","job_key":"synthetic-feed"}),
    );
    let (id, token) = (&job["id"], &job["producer_token"]);
    let text: String = (1..=300)
        .map(|line| format!("synthetic {line}\n"))
        .collect();
    fx.call(
        "feed",
        json!({"id":id,"producer_token":token,"text":text,"stream":"out","report_seq":1}),
    );
    let read = fx.call("get", json!({"id":id,"after":0,"limit":1000}));
    let entries = read["feed"]["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 300);
    assert_eq!(entries[0]["text"], "synthetic 1");
    assert_eq!(entries[299]["text"], "synthetic 300");
    assert!(
        dispatch(
            "hotsheet_job_feed",
            &json!({"checkout":fx.checkout,"id":id,"producer_token":token,"text":"y".repeat(1_048_577),"stream":"out"}),
            &fx.backend
        )
        .is_err()
    );
    assert_eq!(fx.call("get", json!({"id":id}))["feed"]["next_seq"], 301);
}

#[test]
fn hs2_b2pavj_invalid_registration_creates_nothing_and_tools_are_discoverable() {
    let fx = Fixture::new();
    for fields in [
        json!({"pid":0}),
        json!({"cancel_hook":[]}),
        json!({"launch_id":"missing"}),
        json!({"ticket":{"connection_id":"","native_id":"x"}}),
    ] {
        let mut args = json!({"checkout":fx.checkout,"title":"Synthetic","job_key":"synthetic"});
        args.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        assert!(dispatch("hotsheet_job_start", &args, &fx.backend).is_err());
    }
    assert!(
        fx.call("list", json!({}))["jobs"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let tools = crate::tools_list();
    for action in ACTIONS {
        let name = format!("hotsheet_job_{action}");
        let tool = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == name)
            .unwrap();
        assert!(tool["inputSchema"]["properties"]["checkout"].is_object());
        assert_eq!(
            tool["inputSchema"]["properties"]
                .get("actor_role")
                .is_some(),
            !matches!(*action, "list" | "get")
        );
    }
    assert!(dispatch("hotsheet_job_list", &json!({}), &fx.backend).is_err());
}

#[cfg(unix)]
#[test]
fn hs2_b2pavj_serverless_cancel_uses_private_hook_in_hosting_checkout_once() {
    let fx = Fixture::new();
    let job = fx.call("start",json!({"title":"Synthetic","job_key":"cancel","cancel_hook":["sh","-c","printf synthetic >> hook-result"]}));
    for _ in 0..2 {
        let answer = fx.call("cancel", json!({"id":job["id"]}));
        assert_eq!(answer["status"], "cancelled");
        assert!(!answer.to_string().contains("hook-result"));
    }
    assert_eq!(
        std::fs::read_to_string(fx._root.path().join("code/hook-result")).unwrap(),
        "synthetic"
    );
}

/// HS2-R31A38: `hotsheet_job_stop_watching` ends a watch Job without its `cancel` capability,
/// answers a repeat with the same Job, and refuses a reported Job.
#[test]
fn hs2_r31a38_serverless_stop_watching_ends_a_watch_job_and_refuses_others() {
    let fx = Fixture::new();
    let store = hotsheet_jobs::JobStore::at(fx._root.path().join("home"));
    let watch = store
        .create(hotsheet_jobs::NewJob {
            checkout_id: fx.checkout.clone(),
            title: "Synthetic watch".into(),
            job_key: "synthetic-watch".into(),
            kind: hotsheet_jobs::JobKind {
                family: hotsheet_jobs::ProducerFamily::Watch,
                name: "synthetic".into(),
            },
            capabilities: hotsheet_jobs::Capabilities::default(),
            ticket: None,
            external: None,
            retry_of: None,
            url: None,
        })
        .unwrap();
    assert!(
        dispatch(
            "hotsheet_job_cancel",
            &json!({"checkout":fx.checkout,"id":watch.id}),
            &fx.backend
        )
        .is_err(),
        "a watch Job without the cancel capability cannot be cancelled"
    );
    for _ in 0..2 {
        let stopped = fx.call("stop_watching", json!({"id":watch.id}));
        assert_eq!(stopped["status"], "cancelled");
        assert_eq!(stopped["outcome"]["refs"]["cancel"], "stopped_watching");
    }
    let reported = fx.call("start", json!({"title":"Synthetic","job_key":"synthetic"}));
    assert!(
        dispatch(
            "hotsheet_job_stop_watching",
            &json!({"checkout":fx.checkout,"id":reported["id"]}),
            &fx.backend
        )
        .is_err()
    );
}
