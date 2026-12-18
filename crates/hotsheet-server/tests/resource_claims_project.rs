//! HS2-DJY6D4: project-scoped claim namespaces on every surface. A namespace bound in a
//! checkout's project registry (`.hotsheet2/resource-claims.json`) is served by the project's
//! backend through `/checkouts/{reference}/resource-claims/...` on a real server socket, through
//! the MCP tool's `checkout` argument (over HTTP and serverless), and through
//! `hotsheet-cli resource --project`; all three reach the one claim. Synthetic names only.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hotsheet_mcp::{Backend, CoreBackend, HttpBackend, handle_message};
use hotsheet_resource_claims::project_state_root;
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind, Scope};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const SECRET: &str = "test-secret";
const PROMPT: Duration = Duration::from_secs(30);

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    store: PathBuf,
    /// The checkout root, which is the project.
    project: PathBuf,
    /// The checkout's id, as `/checkouts/{reference}` takes it.
    checkout: String,
    base: String,
}

/// A server whose machine home has one registered checkout. The checkout's project binds the
/// `vm` namespace to its own local configuration; the machine binds nothing.
async fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store_root = root.path().join("demo.hs2");
    let project = root.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, Some("proj"), None, vec![store_root.clone()])
        .unwrap();
    let local = BackendConfiguration::new("box", BackendKind::Local).unwrap();
    Scope::Project {
        root: project.clone(),
    }
    .update(|registry| {
        registry.upsert_configuration(local.clone())?;
        registry.bind_namespace("vm", "box");
        Ok(())
    })
    .unwrap();
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(&home)
        .with_default_codex_home(root.path().join("no-codex-home"));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    Fixture {
        project: PathBuf::from(&checkout.root),
        checkout: checkout.id,
        _root: root,
        home,
        store: store_root,
        base,
    }
}

fn http(method: &str, url: &str, headers: &[(&str, &str)], body: Option<Value>) -> (u16, Value) {
    let body = body.map(|body| body.to_string());
    let mut headers = headers.to_vec();
    if body.is_some() {
        headers.push(("content-type", "application/json"));
    }
    let mut response = hotsheet_http::run(
        &hotsheet_http::build(hotsheet_http::config().http_status_as_error(false)),
        method,
        url,
        &headers,
        body.as_deref().map(str::as_bytes),
    )
    .unwrap_or_else(|error| panic!("{error}"));
    let status = response.status().as_u16();
    let text = response.body_mut().read_to_string().unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn with_secret(method: &str, url: &str, body: Option<Value>) -> (u16, Value) {
    http(method, url, &[("x-hotsheet-secret", SECRET)], body)
}

fn tool(backend: &dyn Backend, arguments: Value) -> Result<Value, String> {
    let reply = handle_message(
        &json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"hotsheet_resource_claim","arguments":arguments}}),
        backend,
    )
    .unwrap();
    let text = reply["result"]["content"][0]["text"].as_str().unwrap();
    if reply["result"]["isError"] == true {
        Err(text.to_owned())
    } else {
        Ok(serde_json::from_str(text).unwrap())
    }
}

/// `hotsheet-cli resource <args>` on the fixture's machine home; the parsed JSON it printed.
fn cli(home: &Path, args: &[&str]) -> Value {
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("resource")
        .args(args)
        .env("HOTSHEET_HOME", home)
        .env_remove("HOTSHEET_RESOURCE_CLAIM_TOKEN")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "resource {args:?} printed no JSON: {}",
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn until_waiters(root: &Path, count: usize) {
    let waiters = root.join("namespaces/vm/waiters");
    let started = Instant::now();
    while std::fs::read_dir(&waiters).map_or(0, Iterator::count) != count {
        assert!(started.elapsed() < PROMPT, "never saw {count} waiters");
        std::thread::yield_now();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_djy6d4_checkout_routes_serve_the_project_bound_namespace() {
    let f = fixture().await;
    let (base, checkout, project) = (f.base.clone(), f.checkout.clone(), f.project.clone());
    tokio::task::spawn_blocking(move || {
        let scoped = format!("{base}/checkouts/{checkout}/resource-claims");
        let (status, grant) = with_secret(
            "POST",
            &format!("{scoped}/vm/runner/acquire"),
            Some(json!({"duration_ms": 600_000, "metadata": {"purpose": "synthetic"}})),
        );
        assert_eq!(status, 200, "{grant}");
        assert_eq!(grant["acquired"], true);
        assert_eq!(grant["fencing_token"], 1);
        let token = grant["renewal_token"].as_str().unwrap().to_owned();

        // The checkout route reads the project's backend and names its configuration.
        let (status, shown) = with_secret("GET", &format!("{scoped}/vm/runner"), None);
        assert_eq!(status, 200, "{shown}");
        assert_eq!(shown["held"], true);
        assert_eq!(shown["claim"]["claim_id"], grant["claim_id"]);
        assert_eq!(shown["configuration"], "box");
        let (status, listed) = with_secret("GET", &format!("{scoped}/vm"), None);
        assert_eq!(status, 200, "{listed}");
        assert_eq!(listed["configuration"], "box");
        assert_eq!(listed["claims"].as_array().unwrap().len(), 1);
        assert!(!shown.to_string().contains(&token) && !listed.to_string().contains(&token));

        // A second acquire through the project is refused, naming the holder.
        let (_, refused) = with_secret(
            "POST",
            &format!("{scoped}/vm/runner/acquire"),
            Some(json!({"duration_ms": 1_000})),
        );
        assert_eq!(refused["code"], "held_by");
        assert_eq!(refused["holder"]["claim_id"], grant["claim_id"]);

        // The machine route keeps the machine's namespace of the same name: never shared.
        let machine = format!("{base}/resource-claims");
        let (status, free) = with_secret("GET", &format!("{machine}/vm/runner"), None);
        assert_eq!(status, 200);
        assert_eq!(free["held"], false);
        assert_eq!(free["configuration"], Value::Null);
        let (_, other) = with_secret(
            "POST",
            &format!("{machine}/vm/runner/acquire"),
            Some(json!({"duration_ms": 600_000})),
        );
        assert_eq!(other["acquired"], true);

        // The same checkout by its percent-encoded root path reaches the same claim.
        let by_path = format!(
            "{base}/checkouts/{}/resource-claims/vm/runner",
            percent_encoding::utf8_percent_encode(
                &project.to_string_lossy(),
                percent_encoding::NON_ALPHANUMERIC
            )
        );
        let (status, same) = with_secret("GET", &by_path, None);
        assert_eq!(status, 200, "{same}");
        assert_eq!(same["claim"]["claim_id"], grant["claim_id"]);

        // A project token is checked by the project's backend: the machine route refuses it.
        let (status, wrong) = with_secret(
            "POST",
            &format!("{machine}/vm/runner/renew"),
            Some(json!({"renewal_token": token, "duration_ms": 900_000})),
        );
        assert_ne!(status, 200, "{wrong}");
        let (status, renewed) = with_secret(
            "POST",
            &format!("{scoped}/vm/runner/renew"),
            Some(json!({"renewal_token": token, "duration_ms": 900_000})),
        );
        assert_eq!(status, 200, "{renewed}");
        assert!(renewed["claim"]["expires_at_ms"].as_u64() > grant["expires_at_ms"].as_u64());
        let (status, released) = with_secret(
            "POST",
            &format!("{scoped}/vm/runner/release"),
            Some(json!({"renewal_token": token})),
        );
        assert_eq!((status, released["released"].as_bool()), (200, Some(true)));
        let (_, after) = with_secret("GET", &format!("{scoped}/vm/runner"), None);
        assert_eq!(after["held"], false);
        // The machine's own claim was untouched by the project's release.
        let (_, machine_still) = with_secret("GET", &format!("{machine}/vm/runner"), None);
        assert_eq!(machine_still["claim"]["claim_id"], other["claim_id"]);

        // Unknown checkouts and unauthenticated requests are refused before any claim work.
        let (status, _) = with_secret(
            "GET",
            &format!("{base}/checkouts/no-such-checkout/resource-claims/vm/runner"),
            None,
        );
        assert_eq!(status, 404);
        for (method, path, body) in [
            ("GET", format!("{scoped}/vm"), None),
            ("GET", format!("{scoped}/vm/runner"), None),
            (
                "POST",
                format!("{scoped}/vm/runner/acquire"),
                Some(json!({"duration_ms": 1_000})),
            ),
            (
                "POST",
                format!("{scoped}/vm/runner/wait"),
                Some(json!({"wait_ms": 1})),
            ),
            (
                "POST",
                format!("{scoped}/vm/runner/release"),
                Some(json!({"renewal_token": token})),
            ),
        ] {
            let (status, _) = http(method, &path, &[], body);
            assert_eq!(status, 401, "{method} {path}");
        }
        let (status, bad) = with_secret("GET", &format!("{scoped}/VM/runner"), None);
        assert_eq!((status, bad["code"].as_str()), (400, Some("invalid")));
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_djy6d4_a_checkout_long_poll_parks_on_the_project_backend() {
    let f = fixture().await;
    let (base, checkout) = (f.base.clone(), f.checkout.clone());
    let state_root = project_state_root(&f.home, &f.project);
    tokio::task::spawn_blocking(move || {
        let scoped = format!("{base}/checkouts/{checkout}/resource-claims/vm/runner");
        let (_, held) = with_secret(
            "POST",
            &format!("{scoped}/acquire"),
            Some(json!({"duration_ms": 600_000})),
        );
        assert_eq!(held["acquired"], true);
        let waiter_url = format!("{scoped}/acquire");
        let started = Instant::now();
        let waiter = std::thread::spawn(move || {
            with_secret(
                "POST",
                &waiter_url,
                Some(json!({"duration_ms": 600_000, "wait_ms": 50_000})),
            )
        });
        // The waiter registers with the project's backend, not the machine's.
        until_waiters(&state_root, 1);
        let (status, _) = with_secret(
            "POST",
            &format!("{scoped}/release"),
            Some(json!({"renewal_token": held["renewal_token"]})),
        );
        assert_eq!(status, 200);
        let (status, second) = waiter.join().unwrap();
        assert_eq!(status, 200, "{second}");
        assert!(started.elapsed() < PROMPT, "woken by the release");
        assert_eq!(second["acquired"], true);
        assert_eq!(second["fencing_token"], 2);

        // `wait` answers with the holder when the wait passes.
        let (status, still) = with_secret(
            "POST",
            &format!("{scoped}/wait"),
            Some(json!({"wait_ms": 200})),
        );
        assert_eq!((status, still["held"].as_bool()), (200, Some(true)));
        assert_eq!(still["claim"]["claim_id"], second["claim_id"]);
    })
    .await
    .unwrap();
}

/// The CLI, the server and the MCP tool (over HTTP and serverless) agree on one project-bound
/// claim: each sees the others' holder, refuses with `held_by`, and releases it for the rest.
#[tokio::test(flavor = "multi_thread")]
async fn hs2_djy6d4_cli_http_and_mcp_share_one_project_claim() {
    let f = fixture().await;
    let (base, checkout, project, home, store) = (
        f.base.clone(),
        f.checkout.clone(),
        f.project.clone(),
        f.home.clone(),
        f.store.clone(),
    );
    tokio::task::spawn_blocking(move || {
        let project_arg = project.to_string_lossy().into_owned();
        let http_mcp = HttpBackend::new(base.clone(), SECRET);
        let serverless = CoreBackend::new(FsStore::open(&store).unwrap())
            .with_checkout_registry(CheckoutRegistry::new(home.join("checkouts.json")));

        // The CLI acquires with --project.
        let grant = cli(
            &home,
            &[
                "acquire",
                "vm/runner",
                "--duration",
                "10m",
                "--project",
                &project_arg,
            ],
        );
        assert_eq!(grant["acquired"], true, "{grant}");
        let claim_id = grant["claim_id"].clone();
        let token = grant["renewal_token"].as_str().unwrap().to_owned();

        // The server's checkout route and both MCP backends see that holder.
        let scoped = format!("{base}/checkouts/{checkout}/resource-claims/vm/runner");
        let (_, shown) = with_secret("GET", &scoped, None);
        assert_eq!(shown["claim"]["claim_id"], claim_id);
        for backend in [&http_mcp as &dyn Backend, &serverless] {
            let shown = tool(
                backend,
                json!({"action": "show", "target": "vm/runner", "checkout": checkout}),
            )
            .unwrap();
            assert_eq!(shown["claim"]["claim_id"], claim_id, "{shown}");
            assert_eq!(shown["configuration"], "box");
            let refused = tool(
                backend,
                json!({"action": "acquire", "target": "vm/runner", "duration": "1m",
                       "checkout": checkout}),
            )
            .unwrap();
            assert_eq!(refused["code"], "held_by", "{refused}");
            assert_eq!(refused["holder"]["claim_id"], claim_id);
            let listed = tool(
                backend,
                json!({"action": "list", "namespace": "vm", "checkout": checkout}),
            )
            .unwrap();
            assert_eq!(listed["claims"].as_array().unwrap().len(), 1, "{listed}");
            // Without the checkout, the machine's namespace of that name is free.
            let machine = tool(backend, json!({"action": "show", "target": "vm/runner"})).unwrap();
            assert_eq!(machine["held"], false, "{machine}");
        }

        // MCP renews and releases the CLI's claim through the checkout; the CLI sees it free.
        let renewed = tool(
            &http_mcp,
            json!({"action": "renew", "renewal_token": token, "duration": "20m",
                   "checkout": checkout}),
        )
        .unwrap();
        assert_eq!(renewed["claim"]["claim_id"], claim_id);
        let released = tool(
            &serverless,
            json!({"action": "release", "renewal_token": token, "checkout": checkout}),
        )
        .unwrap();
        assert_eq!(released["released"], true, "{released}");
        let after = cli(&home, &["show", "vm/runner", "--project", &project_arg]);
        assert_eq!(after["held"], false, "{after}");

        // The serverless shim serves a checkout claim path before other checkout routes, so a
        // namespace named like one of them (`jobs`) still reaches the claim workflow.
        let jobs = tool(
            &serverless,
            json!({"action": "acquire", "target": "jobs/runner", "duration": "1m",
                   "checkout": checkout}),
        )
        .unwrap();
        assert_eq!(jobs["acquired"], true, "{jobs}");
        let (_, seen) = with_secret(
            "GET",
            &format!("{base}/checkouts/{checkout}/resource-claims/jobs/runner"),
            None,
        );
        assert_eq!(seen["claim"]["claim_id"], jobs["claim_id"]);

        // An unknown checkout is an error on every MCP backend, never the machine's namespace.
        for backend in [&http_mcp as &dyn Backend, &serverless] {
            let error = tool(
                backend,
                json!({"action": "show", "target": "vm/runner", "checkout": "no-such-checkout"}),
            )
            .unwrap_err();
            assert!(error.contains("404"), "{error}");
        }
    })
    .await
    .unwrap();
}
