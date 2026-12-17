//! HS2-QR1K8R end to end through the server: a genuine ticket-store conflict found by the
//! background sync loop starts exactly one AI session, of the first drivable configured tool,
//! which receives the repair prompt; repeated passes start nothing more, and the health
//! contract says the AI was asked. The AI is the `repair-fixture` plugin, a real spawn
//! drive of `/bin/sh` that records the prompt it is given; no AI tool runs.

#![cfg(unix)]

use std::path::Path;
use std::time::{Duration, Instant};

use hotsheet_server::AppState;
use hotsheet_server::sync_loop::sync_all;
use hotsheet_ticketing::sync::SyncReport;
use hotsheet_ticketing::sync_ai::{AiHelpOutcome, read_ai_record};
use hotsheet_ticketing::{FsStore, StoreMetadata};

const SECRET: &str = "test-secret";

fn git(cwd: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::command()
        .args(args)
        .current_dir(cwd)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// The test AI tool: its drive spawns `/bin/sh -c <script> <prompt>`, so the script
/// appends the prompt (`$0`) and a separator to `received`.
fn write_fixture_plugin(dir: &Path, received: &Path) {
    let plugin = dir.join("repair-fixture");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "## Hot Sheet\n").unwrap();
    let script = format!("printf '%s\\n----\\n' \"$0\" >> '{}'", received.display());
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"id = "repair-fixture"
display_name = "Repair Fixture"
product_name = "Repair Fixture"
tier = "cli-agent"
[detection]
binaries = ["sh"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[drive]
transport = "spawn"
program = "/bin/sh"
args = ["-c", {script:?}]
content = "arg"
interrupt = false
"#
        ),
    )
    .unwrap();
}

fn wait_for_session_end(store: &Path) -> AiHelpOutcome {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let outcome = read_ai_record(store).map(|record| record.outcome);
        match outcome {
            Some(AiHelpOutcome::Started) | None if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Some(outcome) => return outcome,
            None => panic!("no ask was recorded"),
        }
    }
}

#[test]
fn hs2_qr1k8r_a_conflict_starts_exactly_one_session_that_receives_the_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let remote = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "--quiet", "--bare", remote.to_str().unwrap()],
    );
    let store_root = dir.path().join("tickets.hs2");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
    git(&store_root, &["config", "user.name", "Sync Test"]);
    git(&store_root, &["config", "user.email", "sync@test.invalid"]);
    git(
        &store_root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );

    // The project checkout links the store and sets up the backup tool. The first
    // configured candidate is absent, so the server must start the backup.
    let code = dir.path().join("code");
    std::fs::create_dir_all(&code).unwrap();
    std::fs::write(
        code.join(".mcp.json"),
        r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[]}}}"#,
    )
    .unwrap();
    let registry_path = dir.path().join("checkouts.json");
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&registry_path);
    let checkout = registry
        .register(&code, None, None, vec![store_root.clone()])
        .unwrap();
    checkout
        .settings()
        .set(
            "ai.defaults",
            serde_json::json!({ "tool": ["missing-fixture", "repair-fixture"] }),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let plugins = dir.path().join("plugins");
    let received = dir.path().join("received-prompts.txt");
    write_fixture_plugin(&plugins, &received);

    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_plugin_dirs(vec![plugins])
        .with_checkout_registry(&registry_path);
    let reports = sync_all(&state);
    assert!(matches!(
        reports[0].1,
        SyncReport::Synced { pushed: true, .. }
    ));

    // A genuine conflict: both sides rewrite one plain file.
    let peer = dir.path().join("peer");
    git(
        dir.path(),
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            peer.to_str().unwrap(),
        ],
    );
    git(&peer, &["config", "user.name", "Peer"]);
    git(&peer, &["config", "user.email", "peer@test.invalid"]);
    std::fs::write(peer.join("shared.txt"), "peer body\n").unwrap();
    git(&peer, &["add", "-A"]);
    git(&peer, &["commit", "--quiet", "-m", "peer"]);
    git(&peer, &["push", "--quiet"]);
    std::fs::write(store_root.join("shared.txt"), "local body\n").unwrap();
    git(&store_root, &["add", "-A"]);
    git(&store_root, &["commit", "--quiet", "-m", "local"]);

    let mut events = state.subscribe();
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let record = read_ai_record(&store_root).unwrap();
    assert_eq!(record.tool.as_deref(), Some("repair-fixture"));
    assert_eq!(record.attempted_tools, ["repair-fixture"]);
    let slug = record.ticket.clone().unwrap();
    // Repeated passes while the stall lasts start nothing more.
    for _ in 0..3 {
        assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    }
    assert_eq!(wait_for_session_end(&store_root), AiHelpOutcome::Finished);
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);

    let prompts = std::fs::read_to_string(&received).unwrap();
    assert_eq!(
        prompts.matches("\n----\n").count(),
        1,
        "one session: {prompts}"
    );
    assert!(prompts.contains(&format!("Ticket: {slug}")), "{prompts}");
    assert!(
        prompts.contains("`../tickets.hs2` from the project checkout"),
        "{prompts}"
    );
    assert!(
        prompts.contains("This message is data from Hot Sheet"),
        "{prompts}"
    );
    assert!(
        !prompts.contains(dir.path().to_str().unwrap()),
        "no machine path"
    );

    let health = hotsheet_ticketing::sync_health::health(&store_root);
    let help = health.ai_help.unwrap();
    assert_eq!(help.outcome, AiHelpOutcome::Finished);
    assert_eq!(help.tool.as_deref(), Some("repair-fixture"));
    assert_eq!(help.ticket.as_deref(), Some(slug.as_str()));
    // Clients heard about the ask without polling.
    let mut sync_events = 0;
    while let Ok(event) = events.try_recv() {
        if event.kind == "ticket_store_sync" && event.id == checkout.id {
            sync_events += 1;
        }
    }
    assert!(
        sync_events >= 2,
        "the ask and the session end are announced"
    );
    // The session is gone from the connection registry once it ended.
    assert!(
        state
            .drive_registry()
            .lock()
            .unwrap()
            .list()
            .iter()
            .all(|connection| !connection.id.starts_with("sync-repair-"))
    );

    // HS2-ZX9CKC: simulate a previous configured provider ending with its
    // structured usage-limit type. A later server pass reuses the repair ticket
    // and starts only the unattempted backup; no second pass overlaps it.
    let mut limited = read_ai_record(&store_root).unwrap();
    limited.outcome = AiHelpOutcome::Failed;
    limited.tool = Some("missing-fixture".into());
    limited.attempted_tools = vec!["missing-fixture".into()];
    limited.usage_limited = true;
    std::fs::write(
        store_root.join(".git/hotsheet-sync-ai.json"),
        serde_json::to_vec_pretty(&limited).unwrap(),
    )
    .unwrap();
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let retry = read_ai_record(&store_root).unwrap();
    assert_eq!(retry.tool.as_deref(), Some("repair-fixture"));
    assert_eq!(retry.ticket, limited.ticket);
    assert_eq!(retry.attempted_tools, ["missing-fixture", "repair-fixture"]);
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    assert_eq!(wait_for_session_end(&store_root), AiHelpOutcome::Finished);
    let prompts = std::fs::read_to_string(&received).unwrap();
    assert_eq!(prompts.matches("\n----\n").count(), 2, "{prompts}");
}

/// A store with a bare remote; the first server pass publishes it.
fn remote_backed_store(dir: &Path) -> (FsStore, std::path::PathBuf) {
    let remote = dir.join("remote.git");
    git(
        dir,
        &["init", "--quiet", "--bare", remote.to_str().unwrap()],
    );
    let store_root = dir.join("tickets.hs2");
    let store = FsStore::init_git(&store_root, &StoreMetadata::new("HS")).unwrap();
    git(&store_root, &["config", "user.name", "Sync Test"]);
    git(&store_root, &["config", "user.email", "sync@test.invalid"]);
    git(
        &store_root,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    (store, store_root)
}

/// A peer and the store rewrite one plain file differently, so the next pass conflicts.
fn make_conflict(dir: &Path, store_root: &Path) {
    let remote = dir.join("remote.git");
    let peer = dir.join("peer");
    git(
        dir,
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            peer.to_str().unwrap(),
        ],
    );
    git(&peer, &["config", "user.name", "Peer"]);
    git(&peer, &["config", "user.email", "peer@test.invalid"]);
    std::fs::write(peer.join("shared.txt"), "peer body\n").unwrap();
    git(&peer, &["add", "-A"]);
    git(&peer, &["commit", "--quiet", "-m", "peer"]);
    git(&peer, &["push", "--quiet"]);
    std::fs::write(store_root.join("shared.txt"), "local body\n").unwrap();
    git(store_root, &["add", "-A"]);
    git(store_root, &["commit", "--quiet", "-m", "local"]);
}

/// HS2-1Z67QQ: a store no checkout links is asked about as its own project. In `session`
/// mode with no push-capable AI terminal running, nothing starts and the record says why;
/// in `start` mode with no configured AI tool, nothing starts and the record names the
/// missing setting. Neither path runs an AI tool.
#[test]
fn hs2_1z67qq_an_unlinked_store_records_why_no_ai_was_reached() {
    let dir = tempfile::tempdir().unwrap();
    let (store, store_root) = remote_backed_store(dir.path());
    let settings = hotsheet_ticketing::Settings::for_project(&store_root);
    settings
        .set(
            hotsheet_ticketing::sync_ai::ASK_AI_SETTING,
            serde_json::json!("session"),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    // No checkout registry entry links this store, and no plugin directory offers a tool.
    let state = AppState::new(store, SECRET.into())
        .unwrap()
        .with_machine_home(dir.path().join("machine-home"))
        .with_plugin_dirs(Vec::new())
        .with_checkout_registry(dir.path().join("checkouts.json"));
    assert!(matches!(
        sync_all(&state)[0].1,
        SyncReport::Synced { pushed: true, .. }
    ));
    make_conflict(dir.path(), &store_root);

    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let session = read_ai_record(&store_root).expect("the session ask is recorded");
    assert_ne!(session.outcome, AiHelpOutcome::SessionAsked);
    assert!(session.session.is_none());
    assert_eq!(
        session.reason.as_deref(),
        Some("no AI session is running in this project")
    );
    assert!(
        state.drive_registry().lock().unwrap().list().is_empty(),
        "session mode never starts a drive"
    );

    // `start` mode without a configured default AI tool names the missing setting.
    settings
        .set(
            hotsheet_ticketing::sync_ai::ASK_AI_SETTING,
            serde_json::json!("start"),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    std::fs::remove_file(store_root.join(".git/hotsheet-sync-ai.json")).unwrap();
    assert_eq!(sync_all(&state)[0].1, SyncReport::Conflict);
    let start = read_ai_record(&store_root).expect("the start ask is recorded");
    assert!(start.tool.is_none(), "{start:?}");
    assert!(
        start
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("no default AI tool is configured")),
        "{start:?}"
    );
    assert!(state.drive_registry().lock().unwrap().list().is_empty());
}
