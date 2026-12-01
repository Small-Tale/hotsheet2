#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use assert_cmd::Command;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

#[test]
fn hs2_hg05b7_status_line_chain_scrubs_git_environment_and_reports_only_numbers() {
    let directory = tempfile::tempdir().unwrap();
    let settings = [
        (
            directory.path().join("settings.json"),
            r#"{"statusLine":{"type":"command","command":"existing-user-command","padding":2}}"#,
        ),
        (
            directory.path().join("managed-settings.json"),
            r#"{"statusLine":{"type":"command","command":"managed-command"}}"#,
        ),
    ];
    for (path, content) in &settings {
        std::fs::write(path, content).unwrap();
    }
    let bridge = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = bridge.local_addr().unwrap();
    let (sent, report) = std::sync::mpsc::channel();
    let receiver = std::thread::spawn(move || {
        let (mut stream, _) = bridge.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut path = String::new();
        reader.read_line(&mut path).unwrap();
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            assert!(!line.is_empty());
            headers.push_str(&line.to_ascii_lowercase());
        }
        let length = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        stream
            .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
            .unwrap();
        sent.send((path, headers, body)).unwrap();
    });
    let input = "{\"session_id\":\"session-fixture\",\"session_name\":\"private fixture\",\"rate_limits\":{\"five_hour\":{\"used_percentage\":25}}}\n";
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .current_dir(directory.path())
        .env("CLAUDE_CONFIG_DIR", directory.path())
        .env("HOTSHEET_HOME", directory.path().join("hotsheet"))
        .env("HOTSHEET_SERVER", format!("http://{address}"))
        .env("HOTSHEET_SECRET", "synthetic-host-bearer")
        .env("HOTSHEET_TERMINAL_ID", "terminal-fixture")
        .env("GIT_DIR", directory.path().join("unrelated.git"))
        .env("GIT_WORK_TREE", directory.path().join("unrelated"))
        .env("GIT_INDEX_FILE", directory.path().join("unrelated-index"))
        .env("HOT_SHEET_BUILD_REVISION", "synthetic-build-pin")
        .env("HOTSHEET_FIXTURE_STATUS_LINE_MARKER", "present")
        .args([
            "claude-status-line",
            "--",
            "/bin/sh",
            "-c",
            r#"
[ -z "${GIT_DIR+x}${GIT_WORK_TREE+x}${GIT_INDEX_FILE+x}${HOT_SHEET_BUILD_REVISION+x}" ] || exit 83
[ "$HOTSHEET_FIXTURE_STATUS_LINE_MARKER" = present ] || exit 84
cat
exit 7
"#,
        ])
        .write_stdin(input)
        .assert()
        .code(7)
        .stdout(input)
        .stderr("");
    let (path, headers, body) = report.recv_timeout(Duration::from_secs(3)).unwrap();
    receiver.join().unwrap();
    assert_eq!(
        path,
        "POST /terminals/terminal-fixture/provider-usage HTTP/1.1\r\n"
    );
    assert!(headers.contains("x-hotsheet-secret: synthetic-host-bearer"));
    let body = std::str::from_utf8(&body).unwrap();
    assert!(!body.contains("private") && !body.contains("synthetic-host-bearer"));
    let reading: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(reading["session_id"], "session-fixture");
    assert_eq!(reading["five_hour"]["percent_remaining"], 75.0);
    for (path, content) in settings {
        assert_eq!(std::fs::read_to_string(path).unwrap(), content);
    }
}
