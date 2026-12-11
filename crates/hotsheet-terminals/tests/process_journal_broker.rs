#![cfg(unix)]

use hotsheet_process_journal::{ExitReason, ProcessJournal, Purpose};
use hotsheet_terminals::{BrokerClient, BrokerRequest, BrokerResponse, TerminalKind};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

/// The broker binary, launched once without arguments (a usage exit) before any bind window
/// starts, so the macOS first-launch assessment is not timed (HS2-04D6DW).
fn broker_binary() -> std::path::PathBuf {
    first_launch::launched(workspace_bin::path("hotsheet-terminal-broker"), &[])
}

struct BrokerChild(Child);

impl Drop for BrokerChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn hs2_bnghkm_dedicated_test_broker_exits_with_its_runner() {
    let home = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = home.path().join("broker.sock");
    let mut owner = Command::new("sleep").arg("30").spawn().unwrap();
    let mut broker = BrokerChild(
        Command::new(broker_binary())
            .arg(&socket)
            .arg("test-project")
            .env("HOTSHEET_TEST_SERVER_OWNER_PID", owner.id().to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while !socket.exists() && Instant::now() < deadline {
        assert!(
            broker.0.try_wait().unwrap().is_none(),
            "broker exited before binding"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(socket.exists(), "broker did not bind");
    owner.kill().unwrap();
    owner.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while broker.0.try_wait().unwrap().is_none() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(broker.0.try_wait().unwrap().unwrap().success());
    assert!(!socket.exists(), "broker left its socket behind");
}

#[tokio::test]
async fn hs2_gdcmxe_broker_pty_records_launcher_and_session() {
    let home =
        tempfile::tempdir_in(hotsheet_sync::paths::canonicalize(std::env::temp_dir()).unwrap())
            .unwrap();
    std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = home.path().join("broker.sock");
    let mut broker = BrokerChild(
        Command::new(broker_binary())
            .arg(&socket)
            .arg("project-1")
            .env("HOTSHEET_PROCESS_JOURNAL_HOME", home.path())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    // HS2-T3XBKJ: bind can publish the socket pathname before the broker accepts connections.
    let mut client = tokio::time::timeout_at(deadline.into(), async {
        loop {
            match BrokerClient::connect(&socket).await {
                Ok(client) => break client,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::NotFound | ErrorKind::ConnectionRefused
                    ) =>
                {
                    assert!(
                        broker.0.try_wait().unwrap().is_none(),
                        "broker exited before accepting a connection: {error}"
                    );
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("connecting to the broker failed: {error}"),
            }
        }
    })
    .await
    .expect("broker did not accept a connection before the journal deadline");
    let response = client
        .request(&BrokerRequest::Open {
            id: "session-1".into(),
            kind: TerminalKind::Ai,
            command: "true".into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            replay_bytes: None,
            push: None,
        })
        .await
        .unwrap();
    assert!(matches!(response, BrokerResponse::Terminal { .. }));
    let journal = ProcessJournal::at(home.path());
    loop {
        let records = journal.list().unwrap();
        if let Some(record) = records.first() {
            assert_eq!(record.supervisor_pid, broker.0.id());
            assert_eq!(record.supervisor, "terminal-broker");
            assert_eq!(record.project_id.as_deref(), Some("project-1"));
            assert_eq!(record.session_id.as_deref(), Some("session-1"));
            assert_eq!(record.purpose, Purpose::TerminalAi);
            if record.exit_reason == Some(ExitReason::Completed) {
                break;
            }
        }
        assert!(
            Instant::now() < deadline,
            "broker PTY exit was not recorded"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
