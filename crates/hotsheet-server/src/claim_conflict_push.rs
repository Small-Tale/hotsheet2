//! Telling a session at once that its ticket claim was lost to another machine (HS2-1639Q0,
//! `docs/36-resource-claims.md` §36.14).
//!
//! `hotsheet_ticketing::claim_gate::reconcile` runs after every sync pass that pulls and records
//! each claim this host held that another machine's claim now overrides. Nothing read that record
//! until the losing session's next renew was refused. After each sync pass the server now reads
//! the pending conflicts and pushes each one into the live terminal whose claim worker id is the
//! loser, through the same session-push path as every other server-initiated prompt. A conflict
//! whose session is not reachable stays pending and is tried again after the next pass; one that
//! was delivered is acknowledged, so a session is told once.
//!
//! HS2-23G0Z8: a busy session reads a queued prompt only when its turn ends, so a session whose
//! `PreToolUse` hook asks for notices ([`take_terminal_notices`]) is told at its next tool call
//! instead, and a transport receipt is a delivery only when the session was idle. The decisions
//! live in [`crate::claim_notice_ledger`].

use std::path::Path;
use std::sync::Mutex;

use hotsheet_ai_drive::session_push::PushMessage;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::FsStore;
use hotsheet_ticketing::claim_gate::{
    ClaimConflict, LostClaimNotice, acknowledge_conflict_records, pending_conflicts,
    take_worker_notices,
};

use crate::AppState;
use crate::claim_notice_ledger::{ClaimNoticeLedger, Outcome, Plan};
use crate::routes::{feedback_session, session_messages, terminals};

/// How conflicts reach sessions. The server's reach is [`ServerReach`]; tests supply a fake.
pub trait SessionReach {
    /// Live push-capable terminals of this project as `(terminal id, claim worker id)`.
    fn sessions(&self) -> Vec<(String, String)>;
    /// Push `prompt` into one terminal; an unconfirmed receipt is an error (HS2-NMZX5D).
    fn push(&self, terminal: &str, prompt: &str) -> Result<(), String>;
    /// HS2-23G0Z8: the terminal's AI session id and whether its tool reports a turn in progress.
    fn turn(&self, _terminal: &str) -> (Option<String>, bool) {
        (None, false)
    }
    /// HS2-23G0Z8: push `prompt` and say whether the transport confirmed accepting it.
    fn send(&self, terminal: &str, prompt: &str) -> Result<bool, String> {
        self.push(terminal, prompt).map(|()| true)
    }
}

/// HS2-23G0Z8: the server's in-memory notice ledger, plus the runtime a finished turn spawns its
/// held passes on (a Codex rollout watcher reports turn ends from its own thread).
#[derive(Default)]
pub struct ClaimNotices {
    ledger: Mutex<ClaimNoticeLedger>,
    runtime: Mutex<Option<tokio::runtime::Handle>>,
}

/// The words a losing session is told; the same text a CLI or MCP worker reads
/// (HS2-0M383C, [`hotsheet_ticketing::claim_gate::conflict_message`]).
pub fn message(conflict: &ClaimConflict) -> String {
    hotsheet_ticketing::claim_gate::conflict_message(conflict)
}

/// Push each pending conflict of `store` (in `project`) to its losing session and acknowledge
/// the ones delivered. A busy session with a tool-boundary hook is left to that hook, and a
/// session already pushed a conflict is not pushed it again (HS2-23G0Z8). Returns how many
/// conflicts were acknowledged.
pub fn deliver(
    store: &FsStore,
    reach: &dyn SessionReach,
    ledger: &Mutex<ClaimNoticeLedger>,
    project: &Path,
) -> usize {
    let pending = pending_conflicts(store);
    if pending.is_empty() {
        return 0;
    }
    let sessions = reach.sessions();
    let mut told = Vec::new();
    for conflict in &pending {
        let Some((terminal, _)) = sessions
            .iter()
            .find(|(_, worker)| *worker == conflict.worker)
        else {
            continue;
        };
        let (session, busy) = reach.turn(terminal);
        let session = session.as_deref();
        let plan = ledger
            .lock_or_recover()
            .plan(terminal, session, busy, conflict);
        match plan {
            Plan::Skip => {}
            Plan::Hold => ledger.lock_or_recover().hold(
                terminal,
                session,
                project.to_path_buf(),
                store.root().to_path_buf(),
            ),
            // The ledger lock is not held across the push: a Codex queue call can take seconds.
            Plan::Push => match reach.send(terminal, &message(conflict)) {
                Err(_) => ledger
                    .lock_or_recover()
                    .push_failed(terminal, session, conflict),
                Ok(confirmed) => {
                    let outcome = ledger.lock_or_recover().pushed(
                        terminal,
                        session,
                        busy,
                        confirmed,
                        store.root().to_path_buf(),
                        conflict,
                    );
                    if outcome == Outcome::Acknowledge {
                        told.push(conflict.clone());
                    }
                }
            },
        }
    }
    acknowledge_conflict_records(store, &told);
    told.len()
}

/// The server's reach: live terminals that report a push-capable AI session.
pub struct ServerReach<'a> {
    pub state: &'a AppState,
    pub project: &'a Path,
    pub workers: std::collections::HashMap<String, String>,
}

impl SessionReach for ServerReach<'_> {
    fn sessions(&self) -> Vec<(String, String)> {
        feedback_session::push_capable_terminals(self.state, None)
            .into_iter()
            .filter(|t| crate::watcher::same_path(Path::new(&t.project), self.project))
            .filter_map(|t| {
                let worker = self.workers.get(&t.id)?.clone();
                Some((t.id, worker))
            })
            .collect()
    }

    fn push(&self, terminal: &str, prompt: &str) -> Result<(), String> {
        // HS2-NMZX5D: an accepted but unconfirmed prompt must remain available to
        // the next ticket command or a later confirmed delivery.
        if !self.send(terminal, prompt)? {
            return Err("claim-loss prompt delivery was not confirmed".into());
        }
        Ok(())
    }

    fn turn(&self, terminal: &str) -> (Option<String>, bool) {
        (
            terminals::terminal_session_id(self.state, terminal),
            terminals::hook_busy_or(self.state, terminal, false),
        )
    }

    fn send(&self, terminal: &str, prompt: &str) -> Result<bool, String> {
        let adapter = session_messages::adapter(self.state, terminal)
            .ok_or_else(|| "the AI session is no longer reachable".to_string())?;
        let receipt = adapter
            .message(&PushMessage::Prompt {
                text: prompt.to_string(),
                banner: None,
            })
            .map_err(|error| error.to_string())?;
        Ok(receipt.confirmed)
    }
}

/// After a sync pass: tell the sessions of `store_root`'s project about claims they lost.
pub async fn after_pass(state: &AppState, project: &Path, store_root: &Path) -> usize {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        *state.claim_notices.runtime.lock_or_recover() = Some(runtime);
    }
    let Ok(store) = FsStore::open(store_root) else {
        return 0;
    };
    if pending_conflicts(&store).is_empty() {
        return 0;
    }
    let Some(workers) = terminals::terminal_workers(state).await else {
        return 0;
    };
    let reach = ServerReach {
        state,
        project,
        workers,
    };
    deliver(&store, &reach, &state.claim_notices.ledger, project)
}

/// HS2-23G0Z8: the losses of terminal `terminal`'s worker, for its session's `PreToolUse` hook
/// to hand the model before the tool runs. Reading them is the delivery, so they are
/// acknowledged. The caller has checked that `session` is the session connected to the
/// terminal; asking proves the session reads notices mid-turn, so later busy passes hold for it.
pub async fn take_terminal_notices(
    state: &AppState,
    terminal: &str,
    session: Option<&str>,
) -> Vec<LostClaimNotice> {
    state
        .claim_notices
        .ledger
        .lock_or_recover()
        .tool_boundary(terminal, session);
    let blocking = state.clone();
    let id = terminal.to_owned();
    // Every tool call asks: a store with nothing pending costs a read and asks the broker nothing.
    let stores = tokio::task::spawn_blocking(move || {
        terminals::terminal_claim_stores(&blocking, &id)
            .into_iter()
            .filter(|store| !pending_conflicts(store).is_empty())
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    if stores.is_empty() {
        return Vec::new();
    }
    let Some(worker) = terminals::terminal_workers(state)
        .await
        .and_then(|mut workers| workers.remove(terminal))
    else {
        return Vec::new();
    };
    tokio::task::spawn_blocking(move || {
        stores
            .iter()
            .flat_map(|store| take_worker_notices(store, &[worker.as_str()]))
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// HS2-23G0Z8: terminal `terminal`'s turn ended. Prompts its transport accepted during the turn
/// are read now, and a notice held for a tool call that never came is pushed now that the
/// session is idle.
pub fn turn_ended(state: &AppState, terminal: &str) {
    let end = state
        .claim_notices
        .ledger
        .lock_or_recover()
        .turn_ended(terminal);
    for (root, conflict) in &end.acknowledge {
        if let Ok(store) = FsStore::open(root) {
            acknowledge_conflict_records(&store, std::slice::from_ref(conflict));
        }
    }
    if end.rerun.is_empty() {
        return;
    }
    let runtime = tokio::runtime::Handle::try_current()
        .ok()
        .or_else(|| state.claim_notices.runtime.lock_or_recover().clone());
    // Without a runtime the conflict stays pending for the next sync pass.
    let Some(runtime) = runtime else {
        return;
    };
    let state = state.clone();
    runtime.spawn(async move {
        for (project, root) in end.rerun {
            after_pass(&state, &project, &root).await;
        }
    });
}

/// HS2-23G0Z8: the terminal's session ended; its unread notices stay pending in the store.
pub fn forget_terminal(state: &AppState, terminal: &str) {
    state
        .claim_notices
        .ledger
        .lock_or_recover()
        .forget(terminal);
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::StoreMetadata;

    use super::*;

    struct Fake {
        sessions: Vec<(String, String)>,
        pushed: RefCell<Vec<(String, String)>>,
        fail: bool,
    }

    impl SessionReach for Fake {
        fn sessions(&self) -> Vec<(String, String)> {
            self.sessions.clone()
        }
        fn push(&self, terminal: &str, prompt: &str) -> Result<(), String> {
            if self.fail {
                return Err("gone".into());
            }
            self.pushed
                .borrow_mut()
                .push((terminal.into(), prompt.into()));
            Ok(())
        }
    }

    /// A Git store with `conflicts` recorded the way `reconcile` records them.
    fn store_with(conflicts: &[ClaimConflict]) -> (tempfile::TempDir, FsStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = FsStore::init_git(dir.path().join("s.hs2"), &StoreMetadata::new("HS")).unwrap();
        let output = hotsheet_ticketing::git::command_in(store.root())
            .args(["rev-parse", "--git-path", "hotsheet-claim-conflicts.json"])
            .output()
            .unwrap();
        let path = std::path::PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
        let path = if path.is_absolute() {
            path
        } else {
            store.root().join(path)
        };
        std::fs::write(&path, serde_json::to_string(conflicts).unwrap()).unwrap();
        (dir, store)
    }

    fn conflict(slug: &str, worker: &str, holder: &str) -> ClaimConflict {
        ClaimConflict {
            ticket: Ulid::new(),
            slug: slug.into(),
            worker: worker.into(),
            holder: holder.into(),
            holder_confirmed: None,
            detected_at: Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
        }
    }

    #[test]
    fn hs2_1639q0_the_losing_session_alone_is_told_once_and_the_others_stay_pending() {
        let ledger = Mutex::default();
        let lost = conflict("HS-1", "claude-a", "Build agent");
        let unreachable = conflict("HS-2", "claude-gone", "Build agent");
        let (_dir, store) = store_with(&[lost.clone(), unreachable.clone()]);
        let reach = Fake {
            sessions: vec![
                ("t1".into(), "claude-b".into()),
                ("t2".into(), "claude-a".into()),
            ],
            pushed: RefCell::default(),
            fail: false,
        };
        assert_eq!(deliver(&store, &reach, &ledger, Path::new("project")), 1);
        let pushed = reach.pushed.borrow().clone();
        assert_eq!(pushed.len(), 1);
        assert_eq!(
            pushed[0].0, "t2",
            "only the terminal whose worker lost the claim"
        );
        assert!(
            pushed[0].1.contains("HS-1") && pushed[0].1.contains("Build agent"),
            "{}",
            pushed[0].1
        );
        assert!(
            !pushed[0].1.contains("claude-a"),
            "the losing worker id is not echoed"
        );
        // Told once: the delivered conflict is acknowledged, the unreachable one waits.
        let left = pending_conflicts(&store);
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].slug, "HS-2");
        assert_eq!(
            deliver(&store, &reach, &ledger, Path::new("project")),
            0,
            "nothing new reaches a session twice"
        );
        // When its session appears, the waiting conflict is delivered and cleared.
        let later = Fake {
            sessions: vec![("t9".into(), "claude-gone".into())],
            pushed: RefCell::default(),
            fail: false,
        };
        assert_eq!(deliver(&store, &later, &ledger, Path::new("project")), 1);
        assert!(pending_conflicts(&store).is_empty());
    }

    #[test]
    fn hs2_1639q0_a_failed_push_keeps_the_conflict_pending() {
        let ledger = Mutex::default();
        let (_dir, store) = store_with(&[conflict("HS-1", "claude-a", "Build agent")]);
        let reach = Fake {
            sessions: vec![("t2".into(), "claude-a".into())],
            pushed: RefCell::default(),
            fail: true,
        };
        assert_eq!(deliver(&store, &reach, &ledger, Path::new("project")), 0);
        assert_eq!(
            pending_conflicts(&store).len(),
            1,
            "retried after the next pass"
        );
    }

    #[test]
    fn hs2_1639q0_no_pending_conflict_asks_for_no_session_list() {
        let ledger = Mutex::default();
        let (_dir, store) = store_with(&[]);
        struct Panics;
        impl SessionReach for Panics {
            fn sessions(&self) -> Vec<(String, String)> {
                panic!("a healthy store never lists sessions");
            }
            fn push(&self, _: &str, _: &str) -> Result<(), String> {
                unreachable!()
            }
        }
        assert_eq!(deliver(&store, &Panics, &ledger, Path::new("project")), 0);
    }

    /// A recording session push, as the server keeps one per push-capable terminal.
    struct RecordingPush {
        sent: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        confirmed: bool,
    }

    impl hotsheet_ai_drive::session_push::SessionPush for RecordingPush {
        fn mechanism(&self) -> &'static str {
            "codex-queue"
        }
        fn session_id(&self) -> Option<String> {
            Some("synthetic-thread".into())
        }
        fn message(
            &self,
            message: &PushMessage,
        ) -> Result<
            hotsheet_ai_drive::session_push::PushReceipt,
            hotsheet_ai_drive::session_push::PushError,
        > {
            if let PushMessage::Prompt { text, .. } = message {
                self.sent.lock().unwrap().push(text.clone());
            }
            Ok(hotsheet_ai_drive::session_push::PushReceipt {
                mechanism: "codex-queue",
                session_id: None,
                confirmed: self.confirmed,
            })
        }
    }

    struct ServerFixture {
        app: AppState,
        store: FsStore,
        lost: ClaimConflict,
        project: std::path::PathBuf,
        other_project: std::path::PathBuf,
        _dir: tempfile::TempDir,
    }

    impl ServerFixture {
        fn new(unconfirmed: bool) -> Self {
            let mut lost = conflict("HS-1", "claude-a", "Build agent");
            let (dir, store) = store_with(std::slice::from_ref(&lost));
            if unconfirmed {
                use hotsheet_model::{ClaimEvent, ClaimEventKind, Ticket};
                acknowledge_conflict_records(&store, std::slice::from_ref(&lost));
                let now = lost.detected_at.clone();
                let mut ticket = Ticket::new(
                    lost.ticket,
                    "HS-1",
                    "Synthetic",
                    "bug",
                    now.clone(),
                    now.clone(),
                );
                ticket.claim_history.push(ClaimEvent {
                    id: Ulid::new(),
                    kind: ClaimEventKind::Claim,
                    worker: lost.worker.clone(),
                    host: hotsheet_ticketing::claim_host::local_host_id(),
                    at: now.clone(),
                    lease_expires_at: Some(now.plus_minutes(30)),
                    eta_at: None,
                    worker_label: None,
                    reason: None,
                    holder: None,
                });
                store.write_ticket_committing(&ticket).unwrap();
                lost = hotsheet_ticketing::claim_gate::reconcile(&store, &now)
                    .unwrap()
                    .conflicts
                    .remove(0);
                assert!(!message(&lost).contains("Another machine holds"));
                assert!(message(&lost).contains("no longer confirmed"));
            }
            let project = dir.path().join("project");
            let other_project = dir.path().join("other");
            std::fs::create_dir_all(&project).unwrap();
            std::fs::create_dir_all(&other_project).unwrap();
            let app = AppState::new(
                FsStore::init(dir.path().join("app-store"), &StoreMetadata::new("HS")).unwrap(),
                "secret".into(),
            )
            .unwrap()
            .with_machine_home(dir.path().join("home"));
            Self {
                app,
                store,
                lost,
                project,
                other_project,
                _dir: dir,
            }
        }

        fn sessions(&self) -> [(&'static str, &Path, &'static str); 3] {
            [
                ("t-loser", &self.project, "claude-a"),
                ("t-other", &self.project, "claude-b"),
                ("t-elsewhere", &self.other_project, "claude-a"),
            ]
        }

        async fn assert_push_once(&self) {
            use hotsheet_sync::LockExt;

            assert_eq!(
                after_pass(&self.app, &self.project, self.store.root()).await,
                0
            );
            assert_eq!(
                pending_conflicts(&self.store),
                vec![self.lost.clone()],
                "unreachable sessions retain notices"
            );
            let sent = self.sessions().map(|(id, root, _)| {
                self.app
                    .drive_registry
                    .lock_or_recover()
                    .register(hotsheet_aitools::Connection {
                        id: id.into(),
                        project: root.display().to_string(),
                        tool: "codex".into(),
                        role: hotsheet_aitools::Role::Worker,
                        transport: hotsheet_aitools::Transport::AppServer,
                        pid: None,
                        started_at_ms: 1,
                    });
                let record = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
                self.app.session_pushes.lock_or_recover().insert(
                    id.into(),
                    std::sync::Arc::new(RecordingPush {
                        sent: record.clone(),
                        confirmed: true,
                    }),
                );
                (id, record)
            });
            assert_eq!(
                after_pass(&self.app, &self.project, self.store.root()).await,
                1
            );
            assert!(pending_conflicts(&self.store).is_empty(), "acknowledged");
            assert_eq!(
                after_pass(&self.app, &self.project, self.store.root()).await,
                0
            );
            for (id, record) in sent {
                let got = record.lock().unwrap().clone();
                if id == "t-loser" {
                    assert_eq!(got, vec![message(&self.lost)]);
                } else {
                    assert!(got.is_empty(), "{id} was told: {got:?}");
                }
            }
        }
    }

    /// HS2-1639Q0: `after_pass` reads claim worker IDs from the server's live
    /// in-process PTYs and routes the message through the drive registry.
    #[tokio::test]
    async fn hs2_1639q0_after_pass_tells_the_losing_terminal_through_the_server_reach() {
        for unconfirmed in [false, true] {
            let fixture = ServerFixture::new(unconfirmed);
            let terminals = fixture.sessions().map(|(id, root, worker)| {
                let mut spec = hotsheet_terminals::TermSpec::new("cat");
                spec.env = vec![(hotsheet_aitools::WORKER_ID_ENV.into(), worker.into())];
                fixture
                    .app
                    .terminals
                    .get_or_spawn((root.display().to_string(), id.to_string()), spec)
                    .unwrap()
            });
            fixture.assert_push_once().await;
            for term in terminals {
                term.kill().unwrap();
            }
        }
    }

    #[tokio::test]
    async fn hs2_nmzx5d_unconfirmed_session_push_leaves_the_loss_for_cli_fallback() {
        use hotsheet_sync::LockExt;

        let fixture = ServerFixture::new(false);
        let (id, root, worker) = fixture.sessions()[0];
        let mut spec = hotsheet_terminals::TermSpec::new("cat");
        spec.env = vec![(hotsheet_aitools::WORKER_ID_ENV.into(), worker.into())];
        let term = fixture
            .app
            .terminals
            .get_or_spawn((root.display().to_string(), id.to_string()), spec)
            .unwrap();
        fixture
            .app
            .drive_registry
            .lock_or_recover()
            .register(hotsheet_aitools::Connection {
                id: id.into(),
                project: root.display().to_string(),
                tool: "codex".into(),
                role: hotsheet_aitools::Role::Worker,
                transport: hotsheet_aitools::Transport::AppServer,
                pid: None,
                started_at_ms: 1,
            });
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        fixture.app.session_pushes.lock_or_recover().insert(
            id.into(),
            std::sync::Arc::new(RecordingPush {
                sent: sent.clone(),
                confirmed: false,
            }),
        );
        let delivered = after_pass(&fixture.app, &fixture.project, fixture.store.root()).await;
        term.kill().unwrap();
        assert_eq!(sent.lock().unwrap().as_slice(), &[message(&fixture.lost)]);
        assert_eq!(delivered, 0, "an unconfirmed receipt is not a delivery");
        assert_eq!(
            pending_conflicts(&fixture.store),
            vec![fixture.lost.clone()]
        );
        assert_eq!(
            hotsheet_ticketing::claim_gate::take_worker_conflicts(&fixture.store, &[worker]),
            vec![fixture.lost.clone()],
            "a direct CLI worker can still read this loss"
        );
        assert!(pending_conflicts(&fixture.store).is_empty());
    }

    /// The losing terminal alone, live and push-capable, with a recording transport.
    struct Loser {
        fixture: ServerFixture,
        term: std::sync::Arc<hotsheet_terminals::Terminal>,
        sent: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl Loser {
        fn new(confirmed: bool) -> Self {
            use hotsheet_sync::LockExt;

            let fixture = ServerFixture::new(false);
            let (id, root, worker) = fixture.sessions()[0];
            let mut spec = hotsheet_terminals::TermSpec::new("cat");
            spec.env = vec![(hotsheet_aitools::WORKER_ID_ENV.into(), worker.into())];
            let term = fixture
                .app
                .terminals
                .get_or_spawn((root.display().to_string(), id.to_string()), spec)
                .unwrap();
            fixture
                .app
                .drive_registry
                .lock_or_recover()
                .register(hotsheet_aitools::Connection {
                    id: id.into(),
                    project: root.display().to_string(),
                    tool: "codex".into(),
                    role: hotsheet_aitools::Role::Worker,
                    transport: hotsheet_aitools::Transport::AppServer,
                    pid: None,
                    started_at_ms: 1,
                });
            let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            fixture.app.session_pushes.lock_or_recover().insert(
                id.into(),
                std::sync::Arc::new(RecordingPush {
                    sent: sent.clone(),
                    confirmed,
                }),
            );
            Self {
                fixture,
                term,
                sent,
            }
        }

        async fn pass(&self) -> usize {
            after_pass(
                &self.fixture.app,
                &self.fixture.project,
                self.fixture.store.root(),
            )
            .await
        }

        fn sent(&self) -> Vec<String> {
            self.sent.lock().unwrap().clone()
        }

        fn pending(&self) -> Vec<ClaimConflict> {
            pending_conflicts(&self.fixture.store)
        }

        fn turn(&self, boundary: terminals::hook_turns::TurnBoundary) {
            terminals::note_hook_turn(&self.fixture.app, "t-loser", boundary);
        }

        /// Wait for a state the spawned turn-end pass reaches, never a fixed delay.
        async fn until(&self, done: impl Fn(&Self) -> bool) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while !done(self) {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the turn-end pass never ran"
                );
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        }
    }

    impl Drop for Loser {
        fn drop(&mut self) {
            let _ = self.term.kill();
        }
    }

    /// HS2-23G0Z8: a busy session whose tool-boundary hook reads notices is not queued a prompt
    /// it would read only after its turn; when the turn ends with the notice still unread, the
    /// now-idle session is pushed it at once and the confirmed delivery is acknowledged.
    #[tokio::test]
    async fn hs2_23g0z8_a_busy_turn_with_a_tool_boundary_hook_holds_until_the_turn_ends() {
        use terminals::hook_turns::TurnBoundary;

        let loser = Loser::new(true);
        loser
            .fixture
            .app
            .claim_notices
            .ledger
            .lock_or_recover()
            .tool_boundary("t-loser", None);
        loser.turn(TurnBoundary::Started);
        for _ in 0..2 {
            assert_eq!(loser.pass().await, 0);
            assert!(loser.sent().is_empty(), "held for the next tool call");
            assert_eq!(loser.pending(), vec![loser.fixture.lost.clone()]);
        }
        loser.turn(TurnBoundary::Ended);
        loser.until(|loser| loser.pending().is_empty()).await;
        assert_eq!(loser.sent(), vec![message(&loser.fixture.lost)], "once");
        loser.turn(TurnBoundary::Started);
        loser.turn(TurnBoundary::Ended);
        assert_eq!(loser.pass().await, 0);
        assert_eq!(loser.sent().len(), 1, "no repeat after delivery");
    }

    /// HS2-23G0Z8 (HS2-ACPYJW): a confirmed queue into a busy turn is acceptance, not
    /// consumption. The loss stays pending (the web banner and CLI fallback stay accurate),
    /// is not queued again on later passes, and is acknowledged when the turn ends.
    #[tokio::test]
    async fn hs2_23g0z8_a_prompt_queued_into_a_busy_turn_is_acknowledged_when_the_turn_ends() {
        use terminals::hook_turns::TurnBoundary;

        let loser = Loser::new(true);
        loser.turn(TurnBoundary::Started);
        assert_eq!(loser.pass().await, 0, "accepted, not delivered");
        assert_eq!(loser.pending(), vec![loser.fixture.lost.clone()]);
        assert_eq!(loser.pass().await, 0);
        assert_eq!(
            loser.sent(),
            vec![message(&loser.fixture.lost)],
            "queued once"
        );
        loser.turn(TurnBoundary::Ended);
        assert!(loser.pending().is_empty(), "the tool reads its queue now");
        assert_eq!(loser.sent().len(), 1);
    }

    /// HS2-23G0Z8: an unconfirmed transport (Claude's inbox socket) is no longer posted the same
    /// loss after every sync pass, and the loss stays pending for the hook, CLI or MCP.
    #[tokio::test]
    async fn hs2_23g0z8_an_unconfirmed_push_is_not_repeated_on_every_pass() {
        let loser = Loser::new(false);
        for _ in 0..3 {
            assert_eq!(loser.pass().await, 0);
        }
        assert_eq!(loser.sent(), vec![message(&loser.fixture.lost)]);
        // The session ended; the next session in the terminal is told again.
        terminals::forget_hook_turn(&loser.fixture.app, "t-loser");
        assert_eq!(loser.pass().await, 0);
        assert_eq!(loser.sent().len(), 2);
        assert_eq!(
            hotsheet_ticketing::claim_gate::take_worker_conflicts(
                &loser.fixture.store,
                &["claude-a"]
            ),
            vec![loser.fixture.lost.clone()],
            "still there for the CLI and MCP fallback (HS2-NMZX5D)"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn hs2_fpgtys_after_pass_tells_only_the_losing_broker_terminal_once() {
        use hotsheet_terminals::{BrokerRequest, BrokerResponse, TerminalKind, TerminalManager};
        use std::sync::Arc;

        struct BrokerFixture {
            task: tokio::task::JoinHandle<()>,
            manager: Arc<TerminalManager>,
        }

        impl Drop for BrokerFixture {
            fn drop(&mut self) {
                self.task.abort();
                for key in self.manager.list() {
                    let _ = self.manager.kill(&key);
                }
            }
        }

        for unconfirmed in [false, true] {
            let mut fixture = ServerFixture::new(unconfirmed);
            let socket = fixture._dir.path().join("broker.sock");
            let listener = tokio::net::UnixListener::bind(&socket).unwrap();
            let broker = crate::terminal_broker::TerminalBroker::at(socket, "claim-push");
            let manager = Arc::new(TerminalManager::new());
            let mut running = BrokerFixture {
                task: tokio::spawn(hotsheet_terminals::serve_broker(
                    listener,
                    broker.project.clone(),
                    manager.clone(),
                )),
                manager,
            };
            fixture.app = fixture.app.with_terminal_broker_at(broker.clone());
            for (id, root, worker) in fixture.sessions() {
                let opened = broker
                    .call(BrokerRequest::Open {
                        id: id.into(),
                        kind: TerminalKind::Ai,
                        command: "/bin/cat".into(),
                        args: Vec::new(),
                        cwd: Some(root.display().to_string()),
                        env: vec![(hotsheet_aitools::WORKER_ID_ENV.into(), worker.into())],
                        replay_bytes: None,
                        push: None,
                    })
                    .await
                    .unwrap();
                let BrokerResponse::Terminal { info } = opened else {
                    panic!("broker did not open {id}: {opened:?}");
                };
                assert!(info.alive, "{id}");
            }
            assert_eq!(
                fixture.app.terminals.count(),
                0,
                "all PTYs live in the broker"
            );
            fixture.assert_push_once().await;
            assert_eq!(broker.kill_all().await.unwrap(), 3);
            running.task.abort();
            assert!((&mut running.task).await.unwrap_err().is_cancelled());
        }
    }
}
