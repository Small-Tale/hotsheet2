//! Exercise the real server binary's internal OpenCode v2 terminal entry with synthetic inputs.

use std::path::Path;
use std::process::Command;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

fn wrapper(home: &Path) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-server"));
    command
        .current_dir(home)
        .env("HOTSHEET_HOME", home)
        .env_remove("OPENCODE_SERVER_PASSWORD")
        .arg("--opencode-v2-terminal");
    command
}

#[test]
fn hs2_yy8s7k_invalid_startup_inputs_fail_before_launch() {
    let directory = tempfile::tempdir().unwrap();
    let program = directory.path().join("must-not-start");
    for (arguments, diagnostic) in [
        (["65536", "ses_fixture"], "invalid OpenCode v2 port"),
        (
            ["0", "invalid-session"],
            "invalid OpenCode v2 launch arguments",
        ),
        (
            ["0", "ses_fixture"],
            "OpenCode v2 launch has no session server password",
        ),
    ] {
        let output = wrapper(directory.path())
            .arg(&program)
            .args(arguments)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(error.contains(diagnostic), "{error}");
    }
}

#[cfg(unix)]
fn fake_opencode(directory: &Path) -> std::path::PathBuf {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let program = directory.join("fake-opencode");
    fs::write(
        &program,
        r#"#!/bin/sh
if [ "$1" = serve ]; then
  printf '%s\n' "$@" > serve-args
  if [ -f keep-serving ]; then
    printf '%s\n' "$$" > serve-pid
    exec sleep 12
  fi
  exit 17
fi
printf '%s\n' "$@" > attached
test -f keep-serving
"#,
    )
    .unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    program
}

#[cfg(unix)]
#[test]
fn hs2_yy8s7k_an_exited_serve_child_never_starts_the_tui() {
    use std::fs;
    use std::net::TcpListener;

    const PASSWORD: &str = "synthetic-opencode-password";
    let directory = tempfile::tempdir().unwrap();
    let program = fake_opencode(directory.path());

    // Reserve the address so only this fixture can receive any startup probe.
    let loopback = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = loopback.local_addr().unwrap().port().to_string();
    let output = wrapper(directory.path())
        .env("OPENCODE_SERVER_PASSWORD", PASSWORD)
        .arg(&program)
        .args([port.as_str(), "ses_fixture"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(
        error.contains("OpenCode v2 server exited during startup"),
        "{error}"
    );
    assert!(error.contains("exit status: 17"), "{error}");
    assert!(!error.contains(PASSWORD));
    assert!(output.stdout.is_empty());
    assert_eq!(
        fs::read_to_string(directory.path().join("serve-args")).unwrap(),
        format!("serve\n--hostname\n127.0.0.1\n--port\n{port}\n")
    );
    assert!(!directory.path().join("attached").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn hs2_f9n55c_only_attaches_to_the_requested_opencode_session() {
    use std::fs;
    use std::io::Error;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use axum::{Json, Router, routing};
    use serde_json::{Value, json};

    const PASSWORD: &str = "synthetic-opencode-password";
    const SESSION: &str = "ses_fixture";

    for returned_id in ["ses_different", SESSION] {
        let directory = tempfile::tempdir().unwrap();
        let program = fake_opencode(directory.path());
        fs::write(directory.path().join("keep-serving"), "").unwrap();
        let pid_file = directory.path().join("serve-pid");
        let info_reads = Arc::new(Mutex::new(Vec::new()));
        let session_creates = Arc::new(Mutex::new(Vec::new()));

        let app = Router::new()
            .route(
                "/api/info",
                routing::get({
                    let info_reads = info_reads.clone();
                    let pid_file = pid_file.clone();
                    move || async move {
                        let pid = fs::read_to_string(pid_file)
                            .ok()
                            .and_then(|text| text.trim().parse::<i32>().ok());
                        info_reads.lock().unwrap().extend(pid);
                        Json(json!({ "pid": pid }))
                    }
                }),
            )
            .route(
                "/api/session",
                routing::post({
                    let session_creates = session_creates.clone();
                    move |Json(body): Json<Value>| async move {
                        session_creates.lock().unwrap().push(body);
                        Json(json!({ "data": { "id": returned_id } }))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port().to_string();
        let fake_server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let mut command = tokio::process::Command::from(wrapper(directory.path()));
        command
            .kill_on_drop(true)
            .env("OPENCODE_SERVER_PASSWORD", PASSWORD)
            .arg(&program)
            .args([port.as_str(), SESSION]);
        let output = tokio::time::timeout(Duration::from_secs(8), command.output()).await;
        fake_server.abort();
        assert!(fake_server.await.unwrap_err().is_cancelled());
        let output = output.expect("OpenCode wrapper did not exit").unwrap();

        let pid: i32 = fs::read_to_string(pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid > 0);
        assert!(info_reads.lock().unwrap().contains(&pid));
        // SAFETY: signal 0 only checks whether this recorded fixture PID still exists.
        let alive = unsafe { libc::kill(pid, 0) };
        assert_eq!(alive, -1, "OpenCode wrapper did not reap its serve child");
        assert_eq!(Error::last_os_error().raw_os_error(), Some(libc::ESRCH));

        let creates = session_creates.lock().unwrap();
        assert_eq!(creates.len(), 1);
        assert_eq!(creates[0]["id"], SESSION);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!error.contains(PASSWORD));
        let attach = directory.path().join("attached");
        if returned_id == SESSION {
            assert!(output.status.success(), "{error}");
            assert_eq!(
                fs::read_to_string(attach).unwrap(),
                format!("--server\nhttp://127.0.0.1:{port}\n--session\n{SESSION}\n"),
            );
        } else {
            assert!(!output.status.success());
            assert!(
                error.contains("OpenCode v2 returned a different session id"),
                "{error}"
            );
            assert!(!attach.exists());
        }
    }
}
