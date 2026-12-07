//! HS2-FW64Z1: terminal routes report detached-broker failures with typed statuses and stable
//! codes, never a bare 500 or a caller's match on reply text.

use super::*;
use crate::api_error::{
    TERMINAL_BROKER_BAD_REPLY_CODE, TERMINAL_BROKER_UNAVAILABLE_CODE,
    TERMINAL_BROKER_UNSUPPORTED_CODE,
};
use hotsheet_terminals::BrokerResponse;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

fn broker_state(dir: &tempfile::TempDir, socket: &std::path::Path) -> AppState {
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    AppState::new(store, "secret".into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_terminal_broker_at(crate::terminal_broker::TerminalBroker::at(
            socket, "project",
        ))
}

/// A synthetic broker that answers every request line with `reply`, or closes the connection
/// without answering when `reply` is `None` (a broker that went away mid-request).
fn fake_broker(socket: &std::path::Path, reply: Option<&'static str>) {
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = tokio::io::BufReader::new(read).lines();
                while let Ok(Some(_)) = lines.next_line().await {
                    let Some(reply) = reply else { return };
                    let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                }
            });
        }
    });
}

fn input() -> Json<signals::TerminalInput> {
    Json(serde_json::from_value(serde_json::json!({ "data": "x" })).unwrap())
}

#[tokio::test]
async fn hs2_fw64z1_a_broker_that_drops_the_request_is_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("broker.sock");
    fake_broker(&socket, None);
    let state = broker_state(&dir, &socket);

    let error = write_terminal(State(state.clone()), Path("t".into()), input())
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(error.has_code(TERMINAL_BROKER_UNAVAILABLE_CODE));
    let error = read_terminal(State(state.clone()), Path("t".into()))
        .await
        .err()
        .unwrap();
    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
    let error = kill_terminal(State(state.clone()), Path("t".into()))
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::SERVICE_UNAVAILABLE);
    let error = clear_terminal(State(state), Path("t".into()))
        .await
        .unwrap_err();
    assert!(error.has_code(TERMINAL_BROKER_UNAVAILABLE_CODE));
}

#[tokio::test]
async fn hs2_fw64z1_a_malformed_broker_reply_is_a_bad_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("broker.sock");
    fake_broker(&socket, Some("not a broker reply"));
    let state = broker_state(&dir, &socket);

    let error = write_terminal(State(state), Path("t".into()), input())
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_GATEWAY);
    assert!(error.has_code(TERMINAL_BROKER_BAD_REPLY_CODE));
}

#[tokio::test]
async fn hs2_fw64z1_an_older_broker_reports_an_op_it_predates_as_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("broker.sock");
    fake_broker(
        &socket,
        Some(r#"{"result":"err","message":"bad request: unknown variant `kill`"}"#),
    );
    let state = broker_state(&dir, &socket);

    let error = kill_terminal(State(state.clone()), Path("t".into()))
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::NOT_IMPLEMENTED);
    assert!(error.has_code(TERMINAL_BROKER_UNSUPPORTED_CODE));
    let error = clear_terminal(State(state), Path("t".into()))
        .await
        .unwrap_err();
    assert_eq!(error.status, StatusCode::NOT_IMPLEMENTED);
    assert!(error.has_code(TERMINAL_BROKER_UNSUPPORTED_CODE));
    assert!(error.message.contains("predates the shared clear"));
}

#[test]
fn hs2_fw64z1_each_broker_reply_kind_maps_to_one_status_and_code() {
    let cases = [
        (
            BrokerResponse::Err {
                message: "bad request: unknown variant `info`".into(),
            },
            StatusCode::NOT_IMPLEMENTED,
            Some(TERMINAL_BROKER_UNSUPPORTED_CODE),
        ),
        (
            BrokerResponse::Err {
                message: "spawn failed".into(),
            },
            StatusCode::BAD_REQUEST,
            None,
        ),
        (BrokerResponse::NotFound, StatusCode::NOT_FOUND, None),
        (
            BrokerResponse::Pong,
            StatusCode::BAD_GATEWAY,
            Some(TERMINAL_BROKER_BAD_REPLY_CODE),
        ),
    ];
    for (reply, status, code) in cases {
        let label = format!("{reply:?}");
        let error = broker_err(reply);
        assert_eq!(error.status, status, "{label}");
        for known in [
            TERMINAL_BROKER_UNSUPPORTED_CODE,
            TERMINAL_BROKER_BAD_REPLY_CODE,
            TERMINAL_BROKER_UNAVAILABLE_CODE,
        ] {
            assert_eq!(error.has_code(known), code == Some(known), "{label}");
        }
    }
    for (kind, status, code) in [
        (
            std::io::ErrorKind::ConnectionRefused,
            StatusCode::SERVICE_UNAVAILABLE,
            TERMINAL_BROKER_UNAVAILABLE_CODE,
        ),
        (
            std::io::ErrorKind::UnexpectedEof,
            StatusCode::SERVICE_UNAVAILABLE,
            TERMINAL_BROKER_UNAVAILABLE_CODE,
        ),
        (
            std::io::ErrorKind::InvalidData,
            StatusCode::BAD_GATEWAY,
            TERMINAL_BROKER_BAD_REPLY_CODE,
        ),
    ] {
        let error = ApiError::terminal_broker(&std::io::Error::new(kind, "synthetic"));
        assert_eq!(error.status, status, "{kind:?}");
        assert!(error.has_code(code), "{kind:?}");
    }
}
