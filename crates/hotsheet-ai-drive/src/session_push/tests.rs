//! Unit tests for session push: the manifest wiring and the OpenCode adapter's state
//! machine (session unknown → listed/created → cached → deleted → re-resolved) over a
//! scripted fake HTTP port.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use hotsheet_sync::secret::SecretString;
use serde_json::json;

use super::*;

/// A fake port: answers each request from a per-route queue (`"POST /tui/show-toast"`) and
/// records every request it saw.
/// One route's scripted answers, in order.
type Script = VecDeque<Result<HttpResponse, String>>;

#[derive(Default)]
struct FakeHttp {
    routes: Mutex<Vec<(String, Script)>>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl FakeHttp {
    fn on(&self, route: &str, status: u16, body: &str) -> &Self {
        self.push(
            route,
            Ok(HttpResponse {
                status,
                body: body.into(),
            }),
        )
    }

    fn fail(&self, route: &str, error: &str) -> &Self {
        self.push(route, Err(error.into()))
    }

    fn push(&self, route: &str, answer: Result<HttpResponse, String>) -> &Self {
        let mut routes = self.routes.lock().unwrap();
        match routes.iter_mut().find(|(key, _)| key == route) {
            Some((_, queue)) => queue.push_back(answer),
            None => routes.push((route.into(), VecDeque::from([answer]))),
        }
        self
    }

    fn seen(&self) -> Vec<HttpRequest> {
        self.seen.lock().unwrap().clone()
    }

    fn routes_seen(&self) -> Vec<String> {
        self.seen().iter().map(route_of).collect()
    }
}

fn route_of(request: &HttpRequest) -> String {
    let path = request
        .url
        .trim_start_matches("http://127.0.0.1:4100")
        .split('?')
        .next()
        .unwrap_or_default()
        .to_string();
    format!("{} {path}", request.method)
}

impl HttpPort for FakeHttp {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, String> {
        self.seen.lock().unwrap().push(request.clone());
        let route = route_of(request);
        let mut routes = self.routes.lock().unwrap();
        let queue = routes
            .iter_mut()
            .find(|(key, _)| *key == route)
            .map(|(_, queue)| queue);
        match queue {
            // The last scripted answer repeats so a test scripts only what changes.
            Some(queue) if queue.len() > 1 => queue.pop_front().unwrap(),
            Some(queue) => queue.front().cloned().unwrap(),
            None => Ok(HttpResponse {
                status: 599,
                body: format!("unscripted {route}"),
            }),
        }
    }
}

const DIR: &str = "/work/my project";
const LAUNCHED: u64 = 1_000_000;

fn launch(model: Option<&str>) -> PushLaunch {
    PushLaunch {
        port: 4100,
        password: "pw-1".into(),
        directory: DIR.into(),
        model: model.map(str::to_string),
        launched_at_ms: LAUNCHED,
    }
}

fn adapter(http: &Arc<FakeHttp>, model: Option<&str>) -> OpenCodeHttpPush {
    OpenCodeHttpPush::new(launch(model), http.clone())
}

fn prompt(text: &str, banner: Option<&str>) -> PushMessage {
    PushMessage::Prompt {
        text: text.into(),
        banner: banner.map(str::to_string),
    }
}

fn session(id: &str, directory: &str, created: u64, updated: u64) -> serde_json::Value {
    json!({ "id": id, "directory": directory, "time": { "created": created, "updated": updated } })
}

fn spec(mechanism: &str) -> hotsheet_plugins::SessionPushSpec {
    hotsheet_plugins::SessionPushSpec {
        mechanism: mechanism.into(),
        port_args: vec!["--port".into(), "{port}".into()],
        password_env: Some("OPENCODE_SERVER_PASSWORD".into()),
    }
}

#[test]
fn the_bundled_opencode_manifest_declares_a_supported_mechanism_and_antigravity_none() {
    let plugins = hotsheet_plugins::builtin_plugins();
    let push = |id: &str| {
        plugins
            .iter()
            .find(|plugin| plugin.id() == id)
            .and_then(|plugin| plugin.manifest.session_push.clone())
    };
    let opencode = push("opencode").expect("opencode declares session push");
    assert!(is_supported(&opencode));
    assert_eq!(opencode.mechanism, OPENCODE_HTTP);
    assert!(
        push("antigravity").is_none(),
        "antigravity has no attach point"
    );
}

#[test]
fn launch_wiring_substitutes_the_port_and_exports_the_password() {
    let wiring = launch_wiring(&spec(OPENCODE_HTTP), &launch(None)).unwrap();
    assert_eq!(wiring.args, ["--port", "4100"]);
    assert_eq!(
        wiring.env,
        [("OPENCODE_SERVER_PASSWORD".to_string(), "pw-1".to_string())]
    );
}

#[test]
fn an_unknown_mechanism_has_no_wiring_and_no_adapter() {
    let unknown = spec("carrier-pigeon");
    assert!(!is_supported(&unknown));
    assert!(launch_wiring(&unknown, &launch(None)).is_none());
    assert!(adapter_for(&unknown, launch(None), Arc::new(FakeHttp::default())).is_none());
    let known = adapter_for(
        &spec(OPENCODE_HTTP),
        launch(None),
        Arc::new(FakeHttp::default()),
    );
    assert_eq!(known.unwrap().mechanism(), OPENCODE_HTTP);
}

/// HS2-1EWG1G: the host's tool-neutral registry answers exactly as this crate's direct
/// selection does for every mechanism `install()` registers, so routing the server and
/// CLI through it changes nothing a user sees.
#[test]
fn hs2_1ewg1g_the_host_registry_selects_exactly_what_this_crate_does() {
    use hotsheet_aitools::session_push as host;
    crate::install();
    for name in [OPENCODE_HTTP, OPENCODE_V2_HTTP, CODEX_QUEUE, CLAUDE_INBOX] {
        assert!(host::registered().contains(&name), "{name} is registered");
    }
    let reported = ReportedSession {
        session_id: Some("thread-1".into()),
        fields: [
            (
                CODEX_HOME_FIELD.to_owned(),
                "/tmp/hs2-1ewg1g-home".to_owned(),
            ),
            (
                CLAUDE_SOCKET_FIELD.to_owned(),
                "/tmp/hs2-1ewg1g.sock".to_owned(),
            ),
            (
                CLAUDE_VERSION_FIELD.to_owned(),
                CLAUDE_VERIFIED_INBOX_VERSION.to_owned(),
            ),
        ]
        .into(),
        token: Some("token-1".to_string().into()),
    };
    let program = std::path::Path::new("hs2-1ewg1g-tool");
    for name in [
        OPENCODE_HTTP,
        OPENCODE_V2_HTTP,
        CODEX_QUEUE,
        CLAUDE_INBOX,
        "carrier-pigeon",
    ] {
        let declared = spec(name);
        assert_eq!(
            host::is_supported(&declared),
            is_supported(&declared),
            "{name}"
        );
        assert_eq!(
            host::is_reported(&declared),
            is_reported(&declared),
            "{name}"
        );
        assert_eq!(
            host::is_reported_mechanism(name),
            is_reported_mechanism(name),
            "{name}"
        );
        assert_eq!(
            host::reported_needs_program(name),
            reported_needs_program(name),
            "{name}"
        );
        assert_eq!(
            host::launch_wiring(&declared, &launch(None)),
            launch_wiring(&declared, &launch(None)),
            "{name}"
        );
        let direct = adapter_for(&declared, launch(None), Arc::new(FakeHttp::default()));
        let routed = host::adapter_for(&declared, launch(None));
        assert_eq!(
            routed.map(|adapter| adapter.mechanism()),
            direct.map(|adapter| adapter.mechanism()),
            "{name}"
        );
        let direct = adapter_for_reported(&declared, &reported, program);
        let routed = host::adapter_for_reported(&declared, &reported, program);
        assert_eq!(
            routed
                .as_ref()
                .map(|adapter| (adapter.mechanism(), adapter.session_id())),
            direct
                .as_ref()
                .map(|adapter| (adapter.mechanism(), adapter.session_id())),
            "{name}"
        );
        assert_eq!(
            routed.as_ref().and_then(|adapter| adapter.queue_home()),
            direct.as_ref().and_then(|adapter| adapter.queue_home()),
            "{name}"
        );
    }
    // Only the OpenCode HTTP adapter learns its session on first delivery (the host then
    // records it beside the detached terminal).
    assert!(host::learns_session_id(OPENCODE_HTTP));
    for name in [OPENCODE_V2_HTTP, CODEX_QUEUE, CLAUDE_INBOX] {
        assert!(!host::learns_session_id(name), "{name}");
    }
    // A detached terminal's state restores both OpenCode adapters; v2 needs its session id.
    let restored = host::restore(OPENCODE_HTTP, launch(None), Some("ses_1".into())).unwrap();
    assert_eq!(
        (restored.mechanism(), restored.session_id()),
        (OPENCODE_HTTP, Some("ses_1".into()))
    );
    let restored = host::restore(OPENCODE_V2_HTTP, launch(None), Some("ses_2".into())).unwrap();
    assert_eq!(
        (restored.mechanism(), restored.session_id()),
        (OPENCODE_V2_HTTP, Some("ses_2".into()))
    );
    assert!(host::restore(OPENCODE_V2_HTTP, launch(None), None).is_none());
    assert!(host::restore(CODEX_QUEUE, launch(None), Some("thread-1".into())).is_none());
    // The Codex queue formats a structured question reply; other adapters take prose.
    let codex = host::adapter_for_reported(&spec(CODEX_QUEUE), &reported, program).unwrap();
    assert_eq!(
        codex.question_reply("item_1", &[("Question", "Answer")]),
        codex_question_reply("item_1", [("Question", "Answer")])
    );
    let claude = host::adapter_for_reported(&spec(CLAUDE_INBOX), &reported, program).unwrap();
    assert_eq!(
        claude.question_reply("item_1", &[("Question", "Answer")]),
        None
    );
}

/// A stand-in tool that prints `version` for `--version`.
#[cfg(unix)]
fn versioned_tool(dir: &std::path::Path, version: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let program = dir.join(format!("tool-{}", version.replace([' ', '.'], "-")));
    std::fs::write(&program, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    program
}

/// HS2-THVXSE: the host registry reaches this crate's supervised launch, startup adapter
/// and session reports exactly as the server and CLI chose them before: an OpenCode v2
/// program runs through the `--opencode-v2-terminal` supervisor and v1 runs directly, only
/// the Codex queue gives a fresh TUI the `codex-pty-bootstrap` adapter, and the Codex and
/// Claude hooks report the same fields.
#[cfg(unix)]
#[test]
fn hs2_thvxse_the_registry_reaches_this_crates_launch_startup_and_report_choices() {
    use hotsheet_aitools::session_push as host;
    crate::install();
    let dir = tempfile::tempdir().unwrap();

    let opencode = spec(OPENCODE_HTTP);
    let v2 = host::supervised_launch(&opencode, &versioned_tool(dir.path(), "opencode v2.4.1"))
        .unwrap()
        .unwrap();
    assert_eq!(
        (v2.mechanism, v2.flag),
        (OPENCODE_V2_HTTP, "--opencode-v2-terminal")
    );
    assert!(v2.session_id.starts_with("ses_"));
    assert_eq!(
        host::supervised_launch(&opencode, &versioned_tool(dir.path(), "opencode 1.17.18")),
        Ok(None)
    );
    assert_eq!(
        host::supervised_launch(&opencode, &versioned_tool(dir.path(), "opencode 3.0.0")),
        Err("unsupported OpenCode CLI version: opencode 3.0.0".into())
    );
    assert!(
        host::supervised_launch(&opencode, &dir.path().join("missing"))
            .unwrap_err()
            .starts_with("checking the OpenCode CLI version: ")
    );
    // Only OpenCode's launch is supervised; the others never probe their program.
    for name in [
        OPENCODE_V2_HTTP,
        CODEX_QUEUE,
        CLAUDE_INBOX,
        "carrier-pigeon",
    ] {
        assert_eq!(
            host::supervised_launch(&spec(name), &dir.path().join("missing")),
            Ok(None),
            "{name}"
        );
    }
    // The supervisor's flag runs the wrapper, which refuses incomplete arguments.
    let error = host::run_supervisor(["--opencode-v2-terminal".into()].into_iter())
        .unwrap()
        .unwrap_err();
    assert!(error.to_string().contains("OpenCode v2 launch"), "{error}");
    assert!(host::run_supervisor(["--opencode-v1-terminal".into()].into_iter()).is_none());

    // Only the Codex queue gives a fresh TUI the startup adapter.
    assert!(host::has_startup_adapter(&spec(CODEX_QUEUE)));
    for name in [
        OPENCODE_HTTP,
        OPENCODE_V2_HTTP,
        CLAUDE_INBOX,
        "carrier-pigeon",
    ] {
        assert!(!host::has_startup_adapter(&spec(name)), "{name}");
    }
    assert!(host::is_startup_mechanism(CODEX_STARTUP));
    assert!(!host::is_startup_mechanism(CODEX_QUEUE));
    let startup = host::startup_adapter(
        &spec(CODEX_QUEUE),
        host::StartupTerminal {
            write: Box::new(|_| Ok(())),
            now_ms: Box::new(|| 0),
            hold: std::time::Duration::from_secs(60),
        },
    )
    .unwrap();
    assert_eq!(startup.mechanism(), CODEX_STARTUP);
    assert!(!startup.observe(b"Ask Codex to do anything"));
    assert!(startup.message(&prompt("go", None)).is_ok());
    assert_eq!(startup.delivered_prompt().as_deref(), Some("go"));

    // The hook reports: the Codex home, and the Claude inbox, token and version.
    let env = |key: &str| {
        match key {
            "CODEX_HOME" => Some("/synthetic/codex-home"),
            "CLAUDE_CODE_MESSAGING_SOCKET" => Some("/synthetic/inbox.sock"),
            "CLAUDE_CODE_MESSAGING_TOKEN" => Some("synthetic-token"),
            "AI_AGENT" => Some("claude-code_2-1-302_agent"),
            _ => None,
        }
        .map(str::to_string)
    };
    assert_eq!(
        host::report_fields(Some("codex"), &env),
        [(CODEX_HOME_FIELD, "/synthetic/codex-home".to_string())]
    );
    assert_eq!(
        host::report_fields(Some("claude"), &env),
        [
            (CLAUDE_SOCKET_FIELD, "/synthetic/inbox.sock".to_string()),
            ("messaging_token", "synthetic-token".to_string()),
            (CLAUDE_VERSION_FIELD, "2.1.302".to_string()),
        ]
    );
    assert!(host::report_fields(Some("opencode"), &env).is_empty());
}

#[test]
fn allocate_loopback_port_returns_a_bindable_port() {
    let port = allocate_loopback_port().unwrap();
    assert!(port > 0);
    std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
}

#[test]
fn basic_auth_and_query_escape_match_the_wire_format() {
    // `opencode:spikepw` is what the spike's curl sent.
    assert_eq!(
        basic_auth_header("opencode", "spikepw"),
        "Basic b3BlbmNvZGU6c3Bpa2Vwdw=="
    );
    assert_eq!(basic_auth_header("a", "b"), "Basic YTpi");
    assert_eq!(basic_auth_header("ab", "c"), "Basic YWI6Yw==");
    assert_eq!(
        query_escape("/work/my project&x=1"),
        "/work/my%20project%26x%3D1"
    );
}

#[test]
fn the_first_prompt_uses_the_users_session_from_this_launch_and_caches_it() {
    let http = Arc::new(FakeHttp::default());
    let sessions = json!([
        // Another directory, an earlier launch, and a child session never qualify.
        session("ses_other_dir", "/elsewhere", LAUNCHED + 10, LAUNCHED + 900),
        session("ses_before_launch", DIR, LAUNCHED - 60_000, LAUNCHED + 800),
        { "id": "ses_child", "parentID": "ses_users", "directory": DIR,
          "time": { "created": LAUNCHED + 30, "updated": LAUNCHED + 700 } },
        session("ses_users", DIR, LAUNCHED + 20, LAUNCHED + 500),
        session("ses_older_users", DIR, LAUNCHED + 5, LAUNCHED + 100),
    ]);
    http.on("GET /session", 200, &sessions.to_string()).on(
        "POST /session/ses_users/prompt_async",
        204,
        "",
    );
    let push = adapter(&http, None);
    assert_eq!(push.session_id(), None);

    let receipt = push.message(&prompt("New note on HS2-1", None)).unwrap();
    assert_eq!(
        receipt,
        PushReceipt {
            mechanism: OPENCODE_HTTP,
            session_id: Some("ses_users".into()),
            confirmed: true
        }
    );
    // Second message: no second lookup.
    push.message(&prompt("again", None)).unwrap();
    assert_eq!(
        http.routes_seen(),
        [
            "GET /session",
            "POST /session/ses_users/prompt_async",
            "POST /session/ses_users/prompt_async"
        ]
    );
    let first = &http.seen()[0];
    assert!(
        first
            .url
            .ends_with("roots=true&directory=/work/my%20project"),
        "{}",
        first.url
    );
    assert_eq!(
        first.authorization.as_ref().map(SecretString::expose),
        Some(basic_auth_header("opencode", "pw-1").as_str())
    );
    // HS2-DGMK06: a recorded or logged request never prints the header value.
    let printed = format!("{first:?}");
    assert!(
        !printed.contains(&basic_auth_header("opencode", "pw-1")),
        "{printed}"
    );
    assert!(
        printed.contains("authorization: Some(<redacted>)"),
        "{printed}"
    );
    assert_eq!(push.session_id().as_deref(), Some("ses_users"));
}

#[test]
fn with_no_session_yet_the_adapter_creates_one_and_shows_it_in_the_tui() {
    let http = Arc::new(FakeHttp::default());
    http.on("GET /session", 200, "[]")
        .on(
            "POST /session",
            200,
            r#"{"id":"ses_new","directory":"/work/my project"}"#,
        )
        .on("POST /tui/select-session", 200, "true")
        .on("POST /session/ses_new/prompt_async", 204, "");
    let receipt = adapter(&http, None)
        .message(&prompt("hello", None))
        .unwrap();
    assert_eq!(receipt.session_id.as_deref(), Some("ses_new"));
    assert_eq!(
        http.routes_seen(),
        [
            "GET /session",
            "POST /session",
            "POST /tui/select-session",
            "POST /session/ses_new/prompt_async"
        ]
    );
    let seen = http.seen();
    assert_eq!(seen[1].body, Some(json!({ "title": "Hot Sheet" })));
    assert_eq!(seen[2].body, Some(json!({ "sessionID": "ses_new" })));
}

#[test]
fn a_failed_tui_select_does_not_block_delivery() {
    let http = Arc::new(FakeHttp::default());
    http.on("GET /session", 200, "[]")
        .on("POST /session", 200, r#"{"id":"ses_new"}"#)
        .fail("POST /tui/select-session", "connection reset")
        .on("POST /session/ses_new/prompt_async", 204, "");
    assert!(adapter(&http, None).message(&prompt("hello", None)).is_ok());
}

#[test]
fn a_created_session_without_an_id_is_rejected() {
    let http = Arc::new(FakeHttp::default());
    http.on("GET /session", 200, "[]")
        .on("POST /session", 200, "{}");
    let error = adapter(&http, None)
        .message(&prompt("hello", None))
        .unwrap_err();
    assert!(
        matches!(error, PushError::Rejected { status: 200, .. }),
        "{error:?}"
    );
}

#[test]
fn an_unreadable_session_list_is_rejected() {
    let http = Arc::new(FakeHttp::default());
    http.on("GET /session", 200, "<html>");
    let error = adapter(&http, None)
        .message(&prompt("hello", None))
        .unwrap_err();
    assert!(
        error.to_string().contains("unreadable session list"),
        "{error}"
    );
}

#[test]
fn the_launch_model_rides_every_prompt_and_a_bare_model_is_ignored() {
    let http = Arc::new(FakeHttp::default());
    http.on(
        "GET /session",
        200,
        &json!([session("ses_a", DIR, LAUNCHED, LAUNCHED)]).to_string(),
    )
    .on("POST /session/ses_a/prompt_async", 204, "");
    adapter(&http, Some("opencode/big-pickle"))
        .message(&prompt("hi", None))
        .unwrap();
    assert_eq!(
        http.seen()[1].body,
        Some(json!({
            "parts": [{ "type": "text", "text": "hi" }],
            "model": { "providerID": "opencode", "modelID": "big-pickle" }
        }))
    );

    let bare = Arc::new(FakeHttp::default());
    bare.on(
        "GET /session",
        200,
        &json!([session("ses_a", DIR, LAUNCHED, LAUNCHED)]).to_string(),
    )
    .on("POST /session/ses_a/prompt_async", 204, "");
    adapter(&bare, Some("big-pickle"))
        .message(&prompt("hi", None))
        .unwrap();
    assert_eq!(
        bare.seen()[1].body,
        Some(json!({ "parts": [{ "type": "text", "text": "hi" }] }))
    );
}

#[test]
fn a_banner_shows_a_toast_before_the_prompt_and_its_failure_is_tolerated() {
    let http = Arc::new(FakeHttp::default());
    http.on(
        "GET /session",
        200,
        &json!([session("ses_a", DIR, LAUNCHED, LAUNCHED)]).to_string(),
    )
    .on("POST /tui/show-toast", 500, "boom")
    .on("POST /session/ses_a/prompt_async", 204, "");
    adapter(&http, None)
        .message(&prompt("details", Some("New note on HS2-1")))
        .unwrap();
    assert_eq!(
        http.routes_seen(),
        [
            "GET /session",
            "POST /tui/show-toast",
            "POST /session/ses_a/prompt_async"
        ]
    );
    assert_eq!(
        http.seen()[1].body,
        Some(json!({ "title": "Hot Sheet", "message": "New note on HS2-1", "variant": "info" }))
    );

    // A blank banner shows no toast.
    let quiet = Arc::new(FakeHttp::default());
    quiet
        .on(
            "GET /session",
            200,
            &json!([session("ses_a", DIR, LAUNCHED, LAUNCHED)]).to_string(),
        )
        .on("POST /session/ses_a/prompt_async", 204, "");
    adapter(&quiet, None)
        .message(&prompt("details", Some("  ")))
        .unwrap();
    assert!(
        !quiet
            .routes_seen()
            .contains(&"POST /tui/show-toast".to_string())
    );
}

#[test]
fn a_deleted_session_is_re_resolved_once_then_cached_again() {
    let http = Arc::new(FakeHttp::default());
    http.on(
        "GET /session",
        200,
        &json!([session("ses_old", DIR, LAUNCHED, LAUNCHED)]).to_string(),
    )
    .on(
        "GET /session",
        200,
        &json!([session("ses_fresh", DIR, LAUNCHED + 5, LAUNCHED + 9)]).to_string(),
    )
    .on("POST /session/ses_old/prompt_async", 204, "")
    .on(
        "POST /session/ses_old/prompt_async",
        404,
        r#"{"name":"NotFoundError"}"#,
    )
    .on("POST /session/ses_fresh/prompt_async", 204, "");
    let push = adapter(&http, None);
    push.message(&prompt("one", None)).unwrap();
    let receipt = push.message(&prompt("two", None)).unwrap();
    assert_eq!(receipt.session_id.as_deref(), Some("ses_fresh"));
    push.message(&prompt("three", None)).unwrap();
    assert_eq!(
        http.routes_seen(),
        [
            "GET /session",
            "POST /session/ses_old/prompt_async",
            "POST /session/ses_old/prompt_async",
            "GET /session",
            "POST /session/ses_fresh/prompt_async",
            "POST /session/ses_fresh/prompt_async",
        ]
    );
}

#[test]
fn a_second_404_after_re_resolving_is_reported() {
    let http = Arc::new(FakeHttp::default());
    http.on(
        "GET /session",
        200,
        &json!([session("ses_a", DIR, LAUNCHED, LAUNCHED)]).to_string(),
    )
    .on("POST /session/ses_a/prompt_async", 404, "gone");
    let error = adapter(&http, None)
        .message(&prompt("x", None))
        .unwrap_err();
    assert_eq!(
        error,
        PushError::Rejected {
            status: 404,
            body: "gone".into()
        }
    );
}

#[test]
fn auth_failures_and_unreachable_sessions_are_distinct_errors() {
    let denied = Arc::new(FakeHttp::default());
    denied.on("GET /session", 401, "");
    let error = adapter(&denied, None)
        .message(&prompt("x", None))
        .unwrap_err();
    assert_eq!(
        error,
        PushError::Rejected {
            status: 401,
            body: String::new()
        }
    );

    let gone = Arc::new(FakeHttp::default());
    gone.fail("GET /session", "Connection refused");
    let error = adapter(&gone, None)
        .message(&prompt("x", None))
        .unwrap_err();
    assert_eq!(error, PushError::Unreachable("Connection refused".into()));
    assert!(error.to_string().starts_with("session unreachable"));
}

#[test]
fn empty_messages_are_invalid_without_any_request() {
    let http = Arc::new(FakeHttp::default());
    let push = adapter(&http, None);
    assert!(matches!(
        push.message(&prompt("  ", None)),
        Err(PushError::Invalid(_))
    ));
    assert!(matches!(
        push.message(&PushMessage::Command { command: "".into() }),
        Err(PushError::Invalid(_))
    ));
    assert!(http.seen().is_empty());
}

#[test]
fn a_command_runs_in_the_tui_unconfirmed_and_needs_no_session() {
    let http = Arc::new(FakeHttp::default());
    http.on("POST /tui/execute-command", 200, "true");
    let push = adapter(&http, None);
    let receipt = push
        .message(&PushMessage::Command {
            command: " agent_cycle ".into(),
        })
        .unwrap();
    assert_eq!(
        receipt,
        PushReceipt {
            mechanism: OPENCODE_HTTP,
            session_id: None,
            confirmed: false
        }
    );
    assert_eq!(
        http.seen()[0].body,
        Some(json!({ "command": "agent_cycle" }))
    );

    let failing = Arc::new(FakeHttp::default());
    failing.on("POST /tui/execute-command", 400, "bad");
    assert!(matches!(
        adapter(&failing, None).message(&PushMessage::Command {
            command: "x".into()
        }),
        Err(PushError::Rejected { status: 400, .. })
    ));
}

#[test]
fn hs2_a8t481_push_launch_redacts_its_password() {
    let printed = format!("{:?}", launch(None));
    assert!(!printed.contains("pw-1"), "{printed}");
    assert!(printed.contains("password: <redacted>"), "{printed}");
}
