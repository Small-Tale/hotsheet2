//! HS2-Z7XQ28: the server-hosted distributed driving loop's **production drive**
//! (`dist_work_loop::live_drive`, HS2-1TY7GC) end to end through a driving pass, the way
//! `hotsheet-server --drive-tool` wires it. Each pass self-claims the store's ticket over a
//! real bare remote and drives it with a fixture AI tool from the server's plugin
//! directory: an unknown tool, a tool whose program is missing, a tool that ends at a usage
//! limit, a Codex app-server stand-in that makes progress and reports usage, and a spawn
//! tool that completes its ticket. No AI tool runs and nothing leaves the machine.
//! Synthetic data only.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use hotsheet_model::{Timestamp, Ulid};
use hotsheet_server::AppState;
use hotsheet_server::dist_work_loop::{
    DistWorkConfig, LiveDriveCtx, StorePass, WorkerSession, live_drive, live_state_limit_sink,
    live_state_usage_sink, work_pass,
};
use hotsheet_server::turn_stream::ClientTurnEvent;
use hotsheet_ticketing::distwork::WorkOutcome;
use hotsheet_ticketing::ops::{NewTicket, create};
use hotsheet_ticketing::{ActivityEvent, ActivityKind, FsStore, StoreMetadata};

const SECRET: &str = "synthetic-dist-work";

fn git(args: &[&str]) {
    assert!(
        hotsheet_ticketing::git::command()
            .args(args)
            .status()
            .unwrap()
            .success(),
        "git {args:?}"
    );
}

/// A clone of a fresh bare remote (so distributed claims work), seeded with one Up Next
/// ticket; returns the clone's path and that ticket.
fn store_with_remote(root: &Path) -> (PathBuf, hotsheet_model::Ticket) {
    let bare = root.join("remote.git");
    let base = root.join("base");
    git(&["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
    git(&["init", "-q", "-b", "main", base.to_str().unwrap()]);
    let seeded = up_next(
        &FsStore::init_git(&base, &StoreMetadata::new("HS")).unwrap(),
        "Synthetic driven ticket",
    );
    let base = base.to_str().unwrap();
    git(&[
        "-C",
        base,
        "remote",
        "add",
        "origin",
        bare.to_str().unwrap(),
    ]);
    git(&["-C", base, "push", "-q", "-u", "origin", "main"]);
    let clone = root.join("clone");
    git(&[
        "clone",
        "-q",
        bare.to_str().unwrap(),
        clone.to_str().unwrap(),
    ]);
    git(&[
        "-C",
        clone.to_str().unwrap(),
        "config",
        "user.name",
        "Drive",
    ]);
    git(&[
        "-C",
        clone.to_str().unwrap(),
        "config",
        "user.email",
        "drive@test.invalid",
    ]);
    (clone, seeded)
}

fn now() -> Timestamp {
    Timestamp::from_datetime(time::OffsetDateTime::now_utc())
}

fn up_next(store: &FsStore, title: &str) -> hotsheet_model::Ticket {
    create(
        store,
        Ulid::new(),
        "HS",
        now(),
        NewTicket {
            title: title.into(),
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap()
}

fn executable(path: &Path, body: &str) {
    std::fs::write(path, body).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A fixture plugin `id` in the machine plugin directory with the given `[drive]` table.
fn plugin(plugins: &Path, id: &str, drive: &str) {
    let dir = plugins.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("instructions.md"), "## Hot Sheet\n").unwrap();
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            r#"id = "{id}"
display_name = "{id}"
product_name = "{id}"
tier = "cli-agent"
[detection]
binaries = ["sh"]
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "codex-toml"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[drive]
{drive}
"#
        ),
    )
    .unwrap();
}

/// A Codex `app-server` stand-in speaking the JSON-RPC stdio protocol. It records the
/// thread request it got (`thread/start` or `thread/resume`), adds a note to `slug` through
/// the `hotsheet` shim on its PATH (progress without closing the ticket), reports this
/// turn's token usage, and completes the turn. The store is the drive's `HOTSHEET_PROJECT`;
/// the requests go to `codex-requests` beside the store's parent (`<dir>/r/clone`).
fn fake_codex(dir: &Path, slug: &str) -> PathBuf {
    let script = dir.join("fake-codex.sh");
    executable(
        &script,
        &format!(
            r#"#!/bin/sh
out="$HOTSHEET_PROJECT/../../codex-requests"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
    *'"method":"initialized"'*) : ;;
    *'"method":"thread/start"'*|*'"method":"thread/resume"'*)
      printf '%s\n' "$line" >> "$out"
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"thread":{{"id":"thread-dw"}}}}}}\n' "$id" ;;
    *'"method":"turn/start"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"turn":{{"id":"turn-1"}}}}}}\n' "$id"
      hotsheet -C "$HOTSHEET_PROJECT" edit '{slug}' --note 'Synthetic driven progress' \
        </dev/null >>"$out.cli" 2>&1
      printf '%s\n' '{{"jsonrpc":"2.0","method":"thread/tokenUsage/updated","params":{{"threadId":"thread-dw","turnId":"turn-1","tokenUsage":{{"last":{{"inputTokens":1200,"cachedInputTokens":250,"outputTokens":340,"totalTokens":1540}}}}}}}}'
      printf '%s\n' '{{"jsonrpc":"2.0","method":"turn/completed","params":{{"threadId":"thread-dw","turn":{{"id":"turn-1","status":"completed"}}}}}}' ;;
    *)
      if [ -n "$id" ]; then printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"; fi ;;
  esac
done
"#,
        ),
    );
    script
}

/// A streamed turn event with its connection and ticket slug.
type HeardTurn = (String, Option<String>, ClientTurnEvent);

#[derive(Default, Clone)]
struct Heard {
    activity: Arc<Mutex<Vec<ActivityEvent>>>,
    turns: Arc<Mutex<Vec<HeardTurn>>>,
    usage: Arc<Mutex<Vec<(PathBuf, u64)>>>,
}

impl Heard {
    fn clear(&self) {
        self.activity.lock().unwrap().clear();
        self.turns.lock().unwrap().clear();
        self.usage.lock().unwrap().clear();
    }

    fn kinds(&self) -> Vec<ActivityKind> {
        self.activity
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.kind)
            .collect()
    }
}

/// The production drive context the server binary builds, with each host sink observed.
fn ctx(state: &AppState, heard: &Heard, sessions: &SharedSessions, homes: &Path) -> LiveDriveCtx {
    let activity = heard.activity.clone();
    let turns = heard.turns.clone();
    let usage = heard.usage.clone();
    let host_usage = live_state_usage_sink(state);
    LiveDriveCtx {
        journal_home: Some(state.machine_home().to_path_buf()),
        permission_bridge: Some(state.permission_bridge()),
        drive_registry: Some(state.drive_registry()),
        server_env: Some(("http://127.0.0.1:9".into(), SECRET.into())),
        activity_sink: Some(Arc::new(move |_store, event| {
            activity.lock().unwrap().push(event);
        })),
        turn_sink: Some(Arc::new(
            move |_store, connection, _tool, ticket, turn_id, event| {
                assert!(turn_id.is_some(), "every streamed event names its turn");
                turns
                    .lock()
                    .unwrap()
                    .push((connection.to_string(), ticket, event));
            },
        )),
        usage_sink: Some(Arc::new(move |store, event| {
            usage
                .lock()
                .unwrap()
                .push((store.root().to_path_buf(), event.tokens_in));
            host_usage(store, event);
        })),
        limit_sink: Some(live_state_limit_sink(state)),
        worker_sessions: Some(sessions.clone()),
        persistent_home_root: Some(homes.to_path_buf()),
        plugin_dirs: Some(state.plugin_dirs()),
        ai_drive: state.ai_drive_route(),
    }
}

type SharedSessions = Arc<Mutex<std::collections::HashMap<String, WorkerSession>>>;

/// One driving pass with `tool` as the production drive; returns the primary store's pass.
fn pass(state: &AppState, tool: &str, prompt: &str, ctx: LiveDriveCtx) -> StorePass {
    pass_at(state, tool, prompt, ctx, &now())
}

/// [`pass`] at a given pass time, so a test can run a pass after a lease lapsed.
fn pass_at(
    state: &AppState,
    tool: &str,
    prompt: &str,
    ctx: LiveDriveCtx,
    now: &Timestamp,
) -> StorePass {
    let cfg = DistWorkConfig {
        enabled: true,
        worker: "drive@test.invalid".into(),
        tool: tool.into(),
        prompt: prompt.into(),
        ..Default::default()
    };
    let drive = live_drive(cfg.tool.clone(), cfg.prompt.clone(), ctx);
    let passes = work_pass(state, &cfg, now, &drive);
    assert_eq!(passes.len(), 1, "{passes:?}");
    passes.into_iter().next().unwrap().1
}

fn no_drive_connections(state: &AppState) -> bool {
    state
        .drive_registry()
        .lock()
        .unwrap()
        .list()
        .iter()
        .all(|connection| !connection.id.starts_with("srv-"))
}

#[test]
fn hs2_z7xq28_the_production_drive_maps_each_fixture_turn_to_its_outcome() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("machine-home");
    let plugins = home.join("plugins");
    std::fs::create_dir_all(&plugins).unwrap();
    // SAFETY: this binary holds only this test, and the change precedes every spawn. An
    // empty source CODEX_HOME keeps the developer's Codex credentials out of the isolated
    // homes the drive builds.
    unsafe { std::env::set_var("CODEX_HOME", dir.path().join("no-codex-home")) };

    let (clone, first) = store_with_remote(&dir.path().join("r"));
    // The fixture tools are set up in the project (here the store itself), which the
    // launch's MCP isolation requires of every non-app-server tool.
    std::fs::write(clone.join(".mcp.json"), r#"{"mcpServers":{}}"#).unwrap();
    let store = FsStore::open(&clone).unwrap();
    let state = AppState::new(store.clone(), SECRET.into())
        .unwrap()
        .with_machine_home(home.clone())
        .with_plugin_dirs(vec![plugins.clone()]);
    let heard = Heard::default();
    let sessions = SharedSessions::default();
    let homes = dir.path().join("worker-homes");
    let first_id = first.id.to_string();

    // 1) An unknown tool cannot be prepared: the claim is released for a retry, and the
    //    drive never started a turn, so nothing was narrated or registered.
    assert_eq!(
        pass(
            &state,
            "no-such-tool",
            "p",
            ctx(&state, &heard, &sessions, &homes)
        ),
        StorePass::Worked(first_id.clone(), WorkOutcome::Failed)
    );
    assert!(heard.kinds().is_empty(), "{:?}", heard.kinds());
    assert!(no_drive_connections(&state));

    // 2) A tool whose program is missing fails at launch: clients see the turn end as
    //    failed with the transport's diagnostic, and the activity narrates start and end.
    plugin(
        &plugins,
        "drive-broken",
        &format!(
            "transport = \"app-server\"\nprogram = \"{}\"\ninterrupt = true",
            dir.path().join("missing-program").display()
        ),
    );
    assert_eq!(
        pass(
            &state,
            "drive-broken",
            "p",
            ctx(&state, &heard, &sessions, &homes)
        ),
        StorePass::Worked(first_id.clone(), WorkOutcome::Failed)
    );
    assert_eq!(
        heard.kinds(),
        [ActivityKind::TurnStart, ActivityKind::TurnEnd]
    );
    {
        let activity = heard.activity.lock().unwrap();
        let end = &activity[1];
        assert_eq!(end.detail["reason"], "failed");
        assert!(
            end.detail["error"]
                .as_str()
                .is_some_and(|error| error.contains("missing-program")),
            "{end:?}"
        );
        assert_eq!(end.ticket.as_deref(), Some(first_id.as_str()));
        assert_eq!(end.tool, "drive-broken");
        assert_eq!(
            end.session.as_deref(),
            Some(format!("srv-{first_id}").as_str())
        );
    }
    {
        let turns = heard.turns.lock().unwrap();
        let (connection, ticket, last) = turns.last().expect("the failure was streamed");
        assert_eq!(connection, &format!("srv-{first_id}"));
        assert_eq!(ticket.as_deref(), Some(first.slug.as_str()));
        assert!(
            matches!(last, ClientTurnEvent::Done { reason, .. } if reason == "failed"),
            "{last:?}"
        );
    }
    assert!(no_drive_connections(&state), "the guard unregistered it");
    heard.clear();

    // 3) A turn that ends at a typed usage limit fails the pass and limits the tool in this
    //    machine's capacity registry, unattributed (HS2-86MK1Y).
    plugin(
        &plugins,
        "drive-limited",
        r#"transport = "spawn"
program = "/bin/sh"
args = ["-c", "printf 'LIMIT: {\"status\":\"RESOURCE_EXHAUSTED\",\"retryable\":false}\\n' >&2; exit 4"]
content = "arg"
error_line = "LIMIT: "
"#,
    );
    assert_eq!(
        pass(
            &state,
            "drive-limited",
            "p",
            ctx(&state, &heard, &sessions, &homes)
        ),
        StorePass::Worked(first_id.clone(), WorkOutcome::Failed)
    );
    let limited = hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(&home)
        .entries()
        .unwrap()
        .into_iter()
        .find(|entry| entry.tool == "drive-limited")
        .expect("the limit reached tool capacity");
    assert!(limited.limit.is_some(), "{limited:?}");
    assert_eq!(limited.account, None);
    assert!(
        heard
            .activity
            .lock()
            .unwrap()
            .iter()
            .any(|event| event.kind == ActivityKind::TurnEnd
                && event.detail["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.contains("usage_limit_exceeded"))),
        "the turn end names the typed limit"
    );
    heard.clear();

    // 4) A Codex app-server turn that adds a note but leaves the ticket open continues: the
    //    lease is kept, the thread is remembered for the next pass in a stable per-ticket
    //    home, and the reported usage is recorded against the ticket and its store.
    let codex = fake_codex(dir.path(), &first.slug);
    plugin(
        &plugins,
        "drive-codex",
        &format!(
            "transport = \"app-server\"\nprogram = \"{}\"\ninterrupt = true",
            codex.display()
        ),
    );
    let outcome = pass(
        &state,
        "drive-codex",
        "p",
        ctx(&state, &heard, &sessions, &homes),
    );
    let cli_log =
        std::fs::read_to_string(dir.path().join("codex-requests.cli")).unwrap_or_default();
    assert_eq!(
        outcome,
        StorePass::Worked(first_id.clone(), WorkOutcome::Continued),
        "fixture CLI output: {cli_log}"
    );
    let requests = std::fs::read_to_string(dir.path().join("codex-requests")).unwrap();
    assert!(
        requests.contains("\"method\":\"thread/start\""),
        "{requests}"
    );
    let remembered: Vec<WorkerSession> = sessions.lock().unwrap().values().cloned().collect();
    assert_eq!(
        remembered,
        [WorkerSession {
            session_id: "thread-dw".into(),
            cost_usd: None,
        }]
    );
    let worker_homes: Vec<_> = std::fs::read_dir(&homes).unwrap().collect();
    assert_eq!(worker_homes.len(), 1, "one isolated home per driven ticket");
    let recorded = hotsheet_ticketing::metrics::read_raw(&store).unwrap();
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    assert_eq!((recorded[0].tokens_in, recorded[0].tokens_out), (1200, 340));
    assert_eq!(recorded[0].tool, "drive-codex");
    assert_eq!(recorded[0].ticket.as_deref(), Some(first_id.as_str()));
    assert_eq!(
        heard.usage.lock().unwrap().as_slice(),
        [(store.root().to_path_buf(), 1200)]
    );
    assert!(
        heard
            .turns
            .lock()
            .unwrap()
            .iter()
            .any(|(_, _, event)| matches!(
                event,
                ClientTurnEvent::Usage {
                    tokens_in: 1200,
                    ..
                }
            )),
        "clients saw the usage"
    );
    assert!(no_drive_connections(&state));
    heard.clear();

    // 4b) HS2-C70D93: the continued ticket keeps its lease, so the next pass leaves it
    //     alone. Once that lease lapses, the pass that takes it again resumes the retained
    //     thread in the same per-ticket home instead of starting a new one.
    assert_eq!(
        pass(
            &state,
            "drive-codex",
            "p",
            ctx(&state, &heard, &sessions, &homes)
        ),
        StorePass::Idle
    );
    let lapsed = now().plus_minutes(DistWorkConfig::default().lease_minutes + 1);
    let outcome = pass_at(
        &state,
        "drive-codex",
        "p",
        ctx(&state, &heard, &sessions, &homes),
        &lapsed,
    );
    assert_eq!(
        outcome,
        StorePass::Worked(first_id.clone(), WorkOutcome::Continued)
    );
    let requests = std::fs::read_to_string(dir.path().join("codex-requests")).unwrap();
    let resume = requests
        .lines()
        .find(|line| line.contains("\"method\":\"thread/resume\""))
        .expect("the second pass resumed its thread");
    assert!(resume.contains("\"threadId\":\"thread-dw\""), "{resume}");
    assert_eq!(std::fs::read_dir(&homes).unwrap().count(), 1);
    heard.clear();

    // 5) The continued ticket keeps its lease, so the next pass drives the next ticket: a
    //    spawn tool that completes it, which releases its claim.
    let second = up_next(&store, "Synthetic ticket the tool completes");
    plugin(
        &plugins,
        "drive-done",
        &format!(
            r#"transport = "spawn"
program = "/bin/sh"
args = ["-c", "hotsheet -C '{}' edit \"$0\" --status completed --note 'Synthetic completion' --note-confidence 90 </dev/null >>'{}' 2>&1"]
content = "arg"
"#,
            clone.display(),
            dir.path().join("done.cli").display()
        ),
    );
    let outcome = pass(
        &state,
        "drive-done",
        &second.slug,
        ctx(&state, &heard, &sessions, &homes),
    );
    let cli_log = std::fs::read_to_string(dir.path().join("done.cli")).unwrap_or_default();
    assert_eq!(
        outcome,
        StorePass::Worked(second.id.to_string(), WorkOutcome::Completed),
        "fixture CLI output: {cli_log}"
    );
    assert!(!hotsheet_ticketing::ops::is_open(
        &store.read_ticket(&second.id).unwrap()
    ));
    assert_eq!(
        heard.kinds(),
        [ActivityKind::TurnStart, ActivityKind::TurnEnd]
    );
    assert_eq!(
        heard.activity.lock().unwrap()[1].detail["reason"],
        "Completed"
    );
    assert!(no_drive_connections(&state));
}
