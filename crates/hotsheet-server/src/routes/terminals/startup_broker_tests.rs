//! HS2-RSRATT: the detached-broker round trips server startup makes before its listener binds
//! are bounded, so a broker that accepts but never answers cannot hold the bind.

use super::launch::{prune_orphaned_terminal_names_within, resume_broker_terminal_sessions_within};
use super::*;
use hotsheet_terminals::{BrokerRequest, BrokerResponse};
use hotsheet_ticketing::{FsStore, Settings, StoreMetadata};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

const LIMIT: Duration = Duration::from_millis(200);
/// Far below an unbounded wait, far above the bound plus scheduling noise.
const CEILING: Duration = Duration::from_secs(5);

fn broker_state(dir: &tempfile::TempDir, socket: &std::path::Path) -> AppState {
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    AppState::new(store, "secret".into())
        .unwrap()
        .with_machine_home(dir.path().join("home"))
        .with_terminal_broker_at(crate::terminal_broker::TerminalBroker::at(
            socket, "project",
        ))
}

/// A synthetic broker that accepts every connection and reads its requests. With `reply` it
/// answers each request line; without it, it never answers and keeps the connection open.
fn fake_broker(socket: &std::path::Path, reply: Option<String>) {
    let listener = tokio::net::UnixListener::bind(socket).unwrap();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let reply = reply.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = tokio::io::BufReader::new(read).lines();
                while let Ok(Some(_)) = lines.next_line().await {
                    if let Some(reply) = &reply {
                        let _ = write.write_all(format!("{reply}\n").as_bytes()).await;
                    }
                }
            });
        }
    });
}

fn save_name(state: &AppState, id: &str, name: &str) {
    crate::terminal_names::set(&Settings::new(state.store.root()), id, Some(name)).unwrap();
}

fn saved_names(state: &AppState) -> Vec<String> {
    crate::terminal_names::all(&Settings::new(state.store.root()))
        .unwrap()
        .into_keys()
        .collect()
}

#[tokio::test]
async fn hs2_rsratt_a_silent_broker_call_times_out_within_its_bound() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("broker.sock");
    fake_broker(&socket, None);
    let broker = crate::terminal_broker::TerminalBroker::at(&socket, "project");

    let started = Instant::now();
    let error = broker
        .call_within(BrokerRequest::List, LIMIT)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(started.elapsed() >= LIMIT);
    assert!(started.elapsed() < CEILING, "{:?}", started.elapsed());
}

#[tokio::test]
async fn hs2_rsratt_startup_resume_and_prune_finish_when_the_broker_never_answers() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("broker.sock");
    fake_broker(&socket, None);
    let state = broker_state(&dir, &socket);
    save_name(&state, "survivor", "Kept");

    let started = Instant::now();
    resume_broker_terminal_sessions_within(&state, LIMIT).await;
    let pruned = prune_orphaned_terminal_names_within(&state, LIMIT).await;
    assert!(
        started.elapsed() < CEILING,
        "startup broker steps took {:?}",
        started.elapsed()
    );
    // No authoritative live list: nothing is pruned, so the saved name survives.
    assert!(pruned.is_empty());
    assert_eq!(saved_names(&state), ["survivor"]);
}

#[tokio::test]
async fn hs2_rsratt_a_broker_that_answers_within_the_bound_still_prunes() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("broker.sock");
    let reply = serde_json::to_string(&BrokerResponse::List {
        terminals: Vec::new(),
    })
    .unwrap();
    fake_broker(&socket, Some(reply));
    let state = broker_state(&dir, &socket);
    save_name(&state, "ended", "Gone");

    resume_broker_terminal_sessions_within(&state, LIMIT).await;
    assert_eq!(
        prune_orphaned_terminal_names_within(&state, LIMIT).await,
        ["ended"]
    );
    assert!(saved_names(&state).is_empty());
}
