//! A committed MCP entry resolves the code project, including from a nested directory.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

use hotsheet_ticketing::{FsStore, StoreMetadata};

#[test]
fn portable_project_entry_opens_its_linked_store_and_lists_tools() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("ticket-store");
    FsStore::init_git(&store, &StoreMetadata::new("HS")).unwrap();
    let project = root.path().join("project");
    let nested = project.join("src");
    std::fs::create_dir_all(project.join(".hotsheet2")).unwrap();
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(
        project.join(".hotsheet2/store"),
        format!("{}\n", store.display()),
    )
    .unwrap();

    let mut child = Command::new(workspace_bin::path("hotsheet-mcp"))
        .arg("--path")
        .arg(".")
        .current_dir(&nested)
        .env("HOTSHEET_HOME", root.path().join("home"))
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{{}}}}"#
    )
    .unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["id"], 1);
    assert!(reply["result"]["tools"].as_array().is_some());
}

/// Answer one HTTP request per body with that JSON body; returns the raw requests.
fn serve_project(listener: std::net::TcpListener, bodies: &[&str]) -> Vec<String> {
    let mut paths = Vec::new();
    let mut bodies = bodies.iter();
    let mut body = bodies.next();
    while let Some(scripted) = body {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            let count = stream.read(&mut buffer).unwrap();
            assert!(count > 0, "client closed before sending the request");
            request.extend_from_slice(&buffer[..count]);
            let Some(header_end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") else {
                continue;
            };
            let headers = String::from_utf8_lossy(&request[..header_end]);
            let length = headers
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if request.len() >= header_end + 4 + length {
                break;
            }
        }
        let request = String::from_utf8_lossy(&request).into_owned();
        // HS2-0M383C: the lost-claim read after a call naming a worker finds nothing and is
        // not part of the scripted exchange.
        let answer = if request
            .lines()
            .next()
            .is_some_and(|line| line.contains("/claim-conflicts "))
        {
            r#"{"claim_conflicts":[]}"#
        } else {
            paths.push(request);
            body = bodies.next();
            scripted
        };
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", answer.len(), answer).unwrap();
    }
    paths
}

#[test]
fn project_entry_opens_source_free_checkout_and_reopens_after_relink_and_restart() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let bootstrap = home.join("server-bootstrap.hs2");
    FsStore::init_git(&bootstrap, &StoreMetadata::new("HS")).unwrap();
    let project = root.path().join("project");
    let nested = project.join("src");
    std::fs::create_dir_all(&nested).unwrap();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    registry
        .register_sources(&project, None, None, vec![], None)
        .unwrap();
    hotsheet_launch::setup::run_setup_in(&bootstrap, &project, Some("codex"), false, &[]).unwrap();
    let config: toml::Value = std::fs::read_to_string(project.join(".codex/config.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let entry = &config["mcp_servers"]["hotsheet"];
    assert_eq!(entry["command"].as_str(), Some("hotsheet-mcp"));
    let args: Vec<&str> = entry["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    assert_eq!(
        args,
        [
            "--project",
            hotsheet_sync::paths::canonicalize(&project)
                .unwrap()
                .to_str()
                .unwrap()
        ]
    );
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let instance = hotsheet_launch::external_launch::instance_path(&home, &bootstrap);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        &instance,
        serde_json::json!({
            "pid":std::process::id(),
            "url":format!("http://{address}"),
            "secret":"synthetic-secret",
            "store_path":hotsheet_sync::paths::canonicalize(&bootstrap).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        serve_project(
            listener,
            &[
                r#"{"checkout":{"id":"code-project"}}"#,
                "[]",
                r#"{"checkout":{"id":"code-project"}}"#,
                r#"{"store":"sibling","ticket":{"slug":"TST-EXACT","claimed_by":"agent"}}"#,
                r#"{"store":"sibling","slug":"TST-NEXT","claimed_by":"agent"}"#,
                "[]",
            ],
        )
    });
    let mut child = Command::new(workspace_bin::path("hotsheet-mcp"))
        .args(&args)
        .current_dir(&nested)
        .env("HOTSHEET_HOME", &home)
        // HS2-JFE7JJ: not a launched session, even when the suite runs in a Hot Sheet
        // terminal, so the shim never routes to that terminal's own server.
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .env_remove("HOTSHEET_TERMINAL_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let query = |id| {
        serde_json::json!({
            "jsonrpc":"2.0", "id":id, "method":"tools/call",
            "params":{"name":"hotsheet_query","arguments":{}}
        })
    };
    writeln!(stdin, "{}", query(1)).unwrap();
    let mut first = String::new();
    stdout.read_line(&mut first).unwrap();
    if first.is_empty() {
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        panic!(
            "project MCP exited before replying: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let first: serde_json::Value = serde_json::from_str(&first).unwrap();
    assert_eq!(first["id"], 1);
    assert_ne!(first["result"]["isError"], true);

    let linked_store = root.path().join("linked.hs2");
    FsStore::init_git(&linked_store, &StoreMetadata::new("HS")).unwrap();
    registry
        .add_source(
            project.to_str().unwrap(),
            hotsheet_ticketing::checkouts::TicketSource::git(&linked_store),
            true,
        )
        .unwrap();
    // HS2-EM6YWP: exercise claim through the generated project MCP entry after
    // linking a sibling source. The server HTTP regression checks persistence.
    writeln!(
        stdin,
        "{}",
        serde_json::json!({
            "jsonrpc":"2.0", "id":4, "method":"tools/call",
            "params":{"name":"hotsheet_claim","arguments":{
                "id":"TST-EXACT", "worker":"agent", "actor_role":"ai", "actor_id":"agent"
            }}
        })
    )
    .unwrap();
    let mut claimed = String::new();
    stdout.read_line(&mut claimed).unwrap();
    let claimed: serde_json::Value = serde_json::from_str(&claimed).unwrap();
    assert_eq!(claimed["id"], 4);
    assert_ne!(claimed["result"]["isError"], true, "{claimed}");
    let claimed_ticket: serde_json::Value =
        serde_json::from_str(claimed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(claimed_ticket["ticket"]["claimed_by"], "agent");
    // HS2-AV80C4: self-serve claim-next uses the same launched checkout.
    writeln!(
        stdin,
        "{}",
        serde_json::json!({
            "jsonrpc":"2.0", "id":5, "method":"tools/call",
            "params":{"name":"hotsheet_claim_next","arguments":{
                "worker":"agent", "actor_role":"ai", "actor_id":"agent"
            }}
        })
    )
    .unwrap();
    let mut next = String::new();
    stdout.read_line(&mut next).unwrap();
    let next: serde_json::Value = serde_json::from_str(&next).unwrap();
    assert_eq!(next["id"], 5);
    assert_ne!(next["result"]["isError"], true, "{next}");
    let next_ticket: serde_json::Value =
        serde_json::from_str(next["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(next_ticket["slug"], "TST-NEXT");
    writeln!(stdin, "{}", query(2)).unwrap();
    let mut relinked = String::new();
    stdout.read_line(&mut relinked).unwrap();
    let relinked: serde_json::Value = serde_json::from_str(&relinked).unwrap();
    assert_eq!(relinked["id"], 2);
    assert_ne!(relinked["result"]["isError"], true, "{relinked}");

    let replacement = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let replacement_address = replacement.local_addr().unwrap();
    let replacement_server = std::thread::spawn(move || {
        serve_project(
            replacement,
            &[r#"{"checkout":{"id":"code-project"}}"#, "[]"],
        )
    });
    std::fs::write(
        &instance,
        serde_json::json!({
            "pid":std::process::id(),
            "url":format!("http://{replacement_address}"),
            "secret":"replacement-secret",
            "store_path":hotsheet_sync::paths::canonicalize(&bootstrap).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    writeln!(stdin, "{}", query(3)).unwrap();
    let mut second = String::new();
    stdout.read_line(&mut second).unwrap();
    let second: serde_json::Value = serde_json::from_str(&second).unwrap();
    assert_eq!(second["id"], 3);
    assert_ne!(second["result"]["isError"], true, "{second}");
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let paths = server.join().unwrap();
    assert_eq!(
        paths[0].lines().next(),
        Some("POST /projects/open HTTP/1.1")
    );
    assert!(
        paths[1].starts_with("GET /checkouts/code-project/tickets"),
        "{:?}",
        paths
    );
    assert_eq!(
        paths[2].lines().next(),
        Some("POST /projects/open HTTP/1.1")
    );
    assert_eq!(
        paths[3].lines().next(),
        Some("POST /checkouts/code-project/tickets/TST-EXACT/claim HTTP/1.1")
    );
    assert!(paths[3].contains("\"worker\":\"agent\""), "{}", paths[3]);
    assert!(
        paths[3].contains("\"actor\":{\"id\":\"agent\",\"role\":\"ai\"}"),
        "{}",
        paths[3]
    );
    assert_eq!(
        paths[4].lines().next(),
        Some("POST /checkouts/code-project/claim-next HTTP/1.1")
    );
    assert!(
        paths[4].contains("\"actor\":{\"id\":\"agent\",\"role\":\"ai\"}"),
        "{}",
        paths[4]
    );
    assert!(!paths[4].contains("\"checkout\""), "{}", paths[4]);
    assert!(paths[5].starts_with("GET /checkouts/code-project/tickets"));
    let replacement_paths = replacement_server.join().unwrap();
    assert_eq!(
        replacement_paths[0].lines().next(),
        Some("POST /projects/open HTTP/1.1")
    );
    assert!(replacement_paths[1].starts_with("GET /checkouts/code-project/tickets"));
}

/// HS2-PN848F: a GUI-launched client gets launchd's minimal PATH and may start the server
/// outside the checkout. With a shared `.mcp.json`, setup's Claude local-scope override
/// carries absolute paths, so it still opens this checkout through the machine server; the
/// portable shared command alone is not found on that PATH.
#[test]
fn hs2_pn848f_claude_local_override_launches_under_a_gui_path_from_another_directory() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let bootstrap = home.join("server-bootstrap.hs2");
    FsStore::init_git(&bootstrap, &StoreMetadata::new("HS")).unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
        .register_sources(&project, None, None, vec![], None)
        .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"other":{"command":"other-mcp"}}}"#,
    )
    .unwrap();
    let claude_config = root.path().join("claude/.claude.json");
    // SAFETY: nextest runs each test in its own process, and no other thread is running.
    unsafe {
        std::env::set_var("HOTSHEET_CLAUDE_USER_CONFIG", &claude_config);
        std::env::set_var("HOTSHEET_MCP_BIN", workspace_bin::path("hotsheet-mcp"));
    }
    hotsheet_launch::setup::run_setup_in(&bootstrap, &project, Some("claude"), false, &[]).unwrap();

    let shared: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(project.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(shared["mcpServers"]["hotsheet"]["command"], "hotsheet-mcp");
    assert_eq!(
        shared["mcpServers"]["hotsheet"]["args"],
        serde_json::json!(["--project", "."])
    );
    let user: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&claude_config).unwrap()).unwrap();
    let project_abs = hotsheet_sync::paths::canonicalize(&project).unwrap();
    let entry = &user["projects"][project_abs.to_str().unwrap()]["mcpServers"]["hotsheet"];
    let command = entry["command"].as_str().unwrap();
    assert_eq!(
        std::path::Path::new(command),
        workspace_bin::path("hotsheet-mcp")
    );
    let args: Vec<&str> = entry["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|arg| arg.as_str().unwrap())
        .collect();
    assert_eq!(args, ["--project", project_abs.to_str().unwrap()]);

    let gui_path = "/usr/bin:/bin:/usr/sbin:/sbin";
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    // A minimal GUI PATH is a macOS/Linux launch condition. On Windows, Rust's program
    // lookup also searches the parent's PATH, which Cargo extends with `target/debug`, so
    // the bare command would resolve and leak a server child (HS2-AMAQSV).
    #[cfg(unix)]
    {
        let portable = Command::new("hotsheet-mcp")
            .args(["--project", "."])
            .current_dir(&elsewhere)
            .env_clear()
            .env("PATH", gui_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        assert!(
            portable.is_err(),
            "the bare shared command must not resolve on a GUI PATH"
        );
    }

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let instance = hotsheet_launch::external_launch::instance_path(&home, &bootstrap);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        &instance,
        serde_json::json!({
            "pid":std::process::id(),
            "url":format!("http://{address}"),
            "secret":"synthetic-secret",
            "store_path":hotsheet_sync::paths::canonicalize(&bootstrap).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        serve_project(listener, &[r#"{"checkout":{"id":"code-project"}}"#, "[]"])
    });
    let mut launch = Command::new(command);
    launch
        .args(&args)
        .current_dir(&elsewhere)
        .env_clear()
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(root.path().join("portable-mcp-%p-%m.profraw")),
        )
        .env("PATH", gui_path)
        .env("HOTSHEET_HOME", &home);
    // Windows sockets need SystemRoot even in a minimal environment (HS2-AMAQSV).
    #[cfg(windows)]
    if let Some(root) = std::env::var_os("SystemRoot") {
        launch.env("SystemRoot", root);
    }
    for (name, value) in entry["env"].as_object().unwrap() {
        launch.env(name, value.as_str().unwrap());
    }
    let mut child = launch
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        serde_json::json!({
            "jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":"hotsheet_query","arguments":{}}
        })
    )
    .unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["id"], 1);
    assert_ne!(reply["result"]["isError"], true, "{reply}");
    let requests = server.join().unwrap();
    assert_eq!(
        requests[0].lines().next(),
        Some("POST /projects/open HTTP/1.1")
    );
    assert!(
        requests[0].contains(&serde_json::to_string(project_abs.to_str().unwrap()).unwrap()),
        "the server opens the checkout, not the launch directory: {}",
        requests[0]
    );
    assert!(requests[1].starts_with("GET /checkouts/code-project/tickets"));
}
