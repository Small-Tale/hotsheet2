//! End-to-end tests driving the built `hotsheet` binary (double coverage per
//! AGENTS.md — the store/import logic is unit-tested; this exercises real user flows
//! through the CLI).

use assert_cmd::Command;
use predicates::prelude::*;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::OnceLock;

#[path = "../../test-support/first_launch.rs"]
mod first_launch;
#[path = "../../test-support/process_home.rs"]
mod process_home;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

#[cfg(target_os = "macos")]
#[test]
fn hs2_v0wmcd_host_doctor_reports_a_dead_bootstrap_without_a_store() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("synthetic-missing-store");
    let mut command = std::process::Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .current_dir(root.path())
        .env("HOTSHEET_HOME", root.path().join("machine"))
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .arg("--test-fixture-credentials")
        .arg("-C")
        .arg(&store)
        .args(["doctor", "host"]);
    hotsheet_terminals::bootstrap::null_bootstrap_for_child(&mut command);
    let output = command.output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.lines().count(), 1);
    assert!(!stdout.contains("synthetic-missing-store"));
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report.as_object().unwrap().len(), 4);
    assert_eq!(report["bootstrap"]["state"], "dead");
    assert_eq!(report["bootstrap"]["code"], 0x1000_0003);
    assert_eq!(report["broker"]["state"], "no_socket");
    assert!(report["fsevents"].is_string());
    assert!(report["dns"].is_string());
    assert!(!store.exists());
}

#[test]
fn hs2_f1qj03_note_doctor_reads_real_store_and_filters_notes() {
    let root = tempfile::tempdir().unwrap();
    let store = hotsheet_ticketing::FsStore::init_git(
        root.path(),
        &hotsheet_ticketing::StoreMetadata::new("TST"),
    )
    .unwrap();
    let ticket = hotsheet_ticketing::ops::create(
        &store,
        hotsheet_model::Ulid::new(),
        "TST",
        hotsheet_model::Timestamp::new("2026-01-01T00:00:00Z"),
        hotsheet_ticketing::NewTicket {
            title: "Synthetic note diagnosis".into(),
            category: "issue".into(),
            details: "FEEDBACK NEEDED: see note".into(),
            ..Default::default()
        },
    )
    .unwrap();
    hs(root.path())
        .args([
            "edit",
            &ticket.slug,
            "--note-kind",
            "feedback_needed",
            "--note",
            "FEEDBACK NEEDED: choose",
        ])
        .assert()
        .success();
    let output = hs(root.path())
        .args(["note", "doctor", &ticket.slug, "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["ticket_id"], ticket.id.to_string());
    let findings = report["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|finding| finding["id"] == "duplicate_details_pointer"),
        "{report}"
    );
    let note_id = store.read_ticket(&ticket.id).unwrap().notes[0]
        .id
        .to_string();
    let filtered = hs(root.path())
        .args(["note", "doctor", &ticket.slug, "--note", &note_id, "--json"])
        .output()
        .unwrap();
    assert!(filtered.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&filtered.stdout).unwrap(),
        report
    );
}

#[test]
fn hs2_2knvv0_mcp_child_cli_registers_only_in_its_pinned_home() {
    let root = tempfile::tempdir().unwrap();
    let source_tool_home = root.path().join("codex-source");
    let isolated_home = root.path().join("isolated-hotsheet-home");
    let default_home = root.path().join("different-user-home");
    let project = root.path().join("project");
    let store_path = root.path().join("project.hs2");
    std::fs::create_dir_all(&source_tool_home).unwrap();
    std::fs::create_dir_all(&default_home).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    hotsheet_ticketing::FsStore::init_git(
        &store_path,
        &hotsheet_ticketing::StoreMetadata::new("TST"),
    )
    .unwrap();

    let codex_home = hotsheet_ai_drive::codex_home::IsolatedCodexHome::create(
        &source_tool_home,
        "hotsheet",
        "hotsheet-mcp",
        &[],
    )
    .unwrap();
    codex_home
        .set_mcp_hotsheet_home("hotsheet", &isolated_home, "codex")
        .unwrap();
    let config: toml::Value = std::fs::read_to_string(codex_home.path().join("config.toml"))
        .unwrap()
        .parse()
        .unwrap();
    let mcp_env = config["mcp_servers"]["hotsheet"]["env"].as_table().unwrap();
    assert_eq!(mcp_env["HOTSHEET_ACTOR_ROLE"].as_str(), Some("ai"));
    assert_eq!(mcp_env["HOTSHEET_ACTOR_ID"].as_str(), Some("codex"));

    // Cross a real CLI process boundary with a different HOME and no inherited
    // HOTSHEET_HOME, as a tool runtime may sanitize its MCP child environment.
    let mut child = hs(&store_path);
    child
        .env("HOME", &default_home)
        .env_remove("HOTSHEET_HOME")
        .env("HOTSHEET_HOME", mcp_env["HOTSHEET_HOME"].as_str().unwrap())
        .args(["checkout", "register"])
        .arg(&project)
        .arg("--store")
        .arg(&store_path)
        .assert()
        .success();

    assert!(isolated_home.join("checkouts.json").is_file());
    assert!(!default_home.join(".hotsheet2/checkouts.json").exists());
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(isolated_home.join("checkouts.json"));
    assert_eq!(registry.list().unwrap().len(), 1);

    let claude_config = root.path().join(".mcp.json");
    std::fs::write(
        &claude_config,
        r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[],"env":{"HOTSHEET_ACTOR_ROLE":"ai"}}}}"#,
    )
    .unwrap();
    let pinned = hotsheet_aitools::launch_safety::pin_json_mcp_home(
        &claude_config,
        "hotsheet",
        &isolated_home,
        "claude",
    )
    .unwrap();
    let config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(pinned.path()).unwrap()).unwrap();
    let claude_env = &config["mcpServers"]["hotsheet"]["env"];
    assert_eq!(claude_env["HOTSHEET_ACTOR_ID"], "claude");
    let second_project = root.path().join("second-project");
    std::fs::create_dir(&second_project).unwrap();
    hs(&store_path)
        .env("HOME", &default_home)
        .env_remove("HOTSHEET_HOME")
        .env(
            "HOTSHEET_HOME",
            claude_env["HOTSHEET_HOME"].as_str().unwrap(),
        )
        .args(["checkout", "register"])
        .arg(&second_project)
        .arg("--store")
        .arg(&store_path)
        .assert()
        .success();
    assert_eq!(registry.list().unwrap().len(), 2);
    assert!(!default_home.join(".hotsheet2/checkouts.json").exists());
    assert!(
        !std::fs::read_to_string(&claude_config)
            .unwrap()
            .contains("HOTSHEET_HOME"),
        "portable project config is unchanged"
    );
}

#[test]
fn hs2_2z11a5_cli_new_records_a_qualified_follow_up_after_creation() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let project = root.path().join("project");
    let store_path = root.path().join("tickets.hs2");
    std::fs::create_dir(&project).unwrap();
    let store = hotsheet_ticketing::FsStore::init_git(
        &store_path,
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = registry
        .register(&project, None, None, vec![store_path.clone()])
        .unwrap();
    let source = hotsheet_ticketing::ops::create(
        &store,
        hotsheet_model::Ulid::new(),
        "HS",
        hotsheet_model::Timestamp::from("2026-10-28T00:00:00Z"),
        hotsheet_ticketing::NewTicket {
            title: "Source".into(),
            ..Default::default()
        },
    )
    .unwrap();
    hs(&store_path)
        .env("HOTSHEET_HOME", &home)
        .args([
            "new",
            "Next work",
            "--follow-up-to",
            &source.slug,
            "--project",
            &checkout.id,
        ])
        .assert()
        .success();
    let linked = store.read_ticket(&source.id).unwrap();
    assert_eq!(linked.follow_ups.len(), 1);
    assert_eq!(linked.follow_ups[0].project_id, checkout.id);
    assert_eq!(
        linked.follow_ups[0].connection_id,
        hotsheet_ticketing::git_connection_id(&store)
    );
    assert!(hotsheet_model::Ulid::from_string(&linked.follow_ups[0].native_id).is_ok());
    assert!(linked.blocked_by.is_empty());
    let target = linked.follow_ups[0].qualified();
    for _ in 0..2 {
        hs(&store_path)
            .env("HOTSHEET_HOME", &home)
            .args(["link-follow-up", &source.slug, &target])
            .assert()
            .success();
    }
    assert_eq!(store.read_ticket(&source.id).unwrap().follow_ups.len(), 1);
}

#[cfg(unix)]
#[test]
fn hs2_b14hyw_control_commands_ignore_startup_owner_sentinel() {
    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let store = fixture.path().join("store");
    std::fs::create_dir(&store).unwrap();
    let store = hotsheet_sync::paths::canonicalize(&store).unwrap();
    let server = workspace_bin::path("hotsheet-cli")
        .with_file_name(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));

    // Startup must still reject this invalid PID before creating state or reading
    // credentials. Read-only revision inspection must not consume startup ownership.
    Command::new(&server)
        .arg("-C")
        .arg(&store)
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_TEST_SERVER_OWNER_PID", "host")
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid digit found in string"));
    assert!(!home.exists());
    // The broker branch precedes stop: combined internal flags must still take
    // the startup guard, rather than accidentally treating a broker as stop-only.
    let socket = fixture.path().join("broker.sock");
    Command::new(&server)
        .args(["--stop", "--terminal-broker-process"])
        .arg(&socket)
        .args(["--terminal-broker-project", "fixture-project"])
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_TEST_SERVER_OWNER_PID", "host")
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid digit found in string"));
    assert!(!socket.exists());
    assert!(!home.exists());
    let revision = Command::new(&server)
        .arg("--revision-status")
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_TEST_SERVER_OWNER_PID", "host")
        .output()
        .unwrap();
    assert!(revision.status.success(), "{revision:?}");
    assert!(
        serde_json::from_slice::<serde_json::Value>(&revision.stdout).unwrap()["build_revision"]
            .is_string()
    );

    let mut stop = Command::new(workspace_bin::path("hotsheet-cli"));
    stop.arg("serve")
        .arg("-C")
        .arg(&store)
        .arg("--stop")
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_TEST_SERVER_OWNER_PID", "host");
    stop.assert()
        .success()
        .stdout(predicate::str::contains("no running server"));

    // A synthetic live pinned registration exercises the same real CLI/server
    // dispatch as local-host.e2e without launching a credential-using server.
    let instances = home.join("instances");
    std::fs::create_dir_all(&instances).unwrap();
    let project = hotsheet_index::hash_bytes(store.to_string_lossy().as_bytes());
    let instance = instances.join(format!("{}.json", &project[..16]));
    let registration = serde_json::to_vec(&serde_json::json!({
        "pid": std::process::id(), "url": "http://127.0.0.1:1", "secret": "fixture-only",
        "store_path": store, "index_path": "unused", "started_at": "2026-01-01T00:00:00Z",
        "launcher": "local-host-snapshot", "build_revision": "fixture"
    }))
    .unwrap();
    std::fs::write(&instance, &registration).unwrap();
    // HS2-FDTZX3: the refusal holds only while a pinned host holds a live lease; this test
    // process stands in for that host (and for the server, so the stop must never signal it).
    let expires_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        + 600_000;
    std::fs::write(
        instances.join("pinned-host.json"),
        serde_json::to_vec(&serde_json::json!({
            "pid": std::process::id(), "expires_at_ms": u64::try_from(expires_at_ms).unwrap()
        }))
        .unwrap(),
    )
    .unwrap();
    for _ in 0..2 {
        stop.assert().failure().stderr(
            predicate::str::contains("refusing to stop")
                .and(predicate::str::contains("launcher=local-host-snapshot"))
                .and(predicate::str::contains("--force")),
        );
        assert_eq!(std::fs::read(&instance).unwrap(), registration);
    }
    std::fs::remove_file(&instance).unwrap();
    stop.assert().success();
}

#[test]
fn hs2_gdcmxe_processes_lists_machine_local_session_provenance() {
    use hotsheet_process_journal::{ExitReason, LaunchMeta, ProcessJournal, Purpose};

    let home = tempfile::tempdir().unwrap();
    let journal = ProcessJournal::at(home.path());
    let record = journal
        .start(LaunchMeta {
            pid: 42,
            supervisor_pid: 7,
            supervisor: "test-host".into(),
            purpose: Purpose::AiChannel,
            project_id: Some("project-1".into()),
            session_id: Some("session-1".into()),
            binary_revision: Some("rev-1".into()),
        })
        .unwrap();
    journal
        .finish(&record.launch_id, ExitReason::Completed)
        .unwrap();
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .arg("processes")
        .output()
        .unwrap();
    assert!(output.status.success());
    let records: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(records[0]["launch_id"], record.launch_id);
    assert_eq!(records[0]["session_id"], "session-1");
    assert_eq!(records[0]["exit_reason"], "completed");
    assert!(records[0].get("command").is_none());
    assert!(records[0].get("args").is_none());

    // HS2-3EZ1GR: a damaged record is counted on stderr, not allowed to hide the others.
    std::fs::write(
        home.path()
            .join("processes")
            .join(format!("{}.json", ulid::Ulid::new())),
        b"not-json",
    )
    .unwrap();
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .arg("processes")
        .output()
        .unwrap();
    assert!(output.status.success());
    let records: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(records.as_array().unwrap().len(), 1);
    assert_eq!(records[0]["launch_id"], record.launch_id);
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("1 process record(s) could not be read")
    );
}

// HS2-QXYWNH: launch tests start a detached server. Keep tool configuration in the
// fixture and stop the server before the temporary home disappears.
#[cfg(unix)]
struct TemporaryLaunchHost {
    home: std::path::PathBuf,
    stopped: bool,
}

#[cfg(unix)]
impl TemporaryLaunchHost {
    fn new(home: &Path) -> Self {
        // HS2-B14HYW: a normally built server may block on the real OS Keychain even
        // with a temporary HOTSHEET_HOME. Check the actual sibling artifact before any
        // launch, rather than assuming Cargo feature unification rebuilt another package.
        let server = workspace_bin::path("hotsheet-cli")
            .with_file_name(format!("hotsheet-server{}", std::env::consts::EXE_SUFFIX));
        let output = std::process::Command::new(&server)
            .arg("--test-fixture-capabilities")
            .output()
            .expect("build the isolated server fixture before CLI launch tests");
        let capability = serde_json::from_slice::<serde_json::Value>(&output.stdout).ok();
        assert!(
            output.status.success()
                && capability
                    .as_ref()
                    .and_then(|c| c["isolated_permission_vault"].as_bool())
                    == Some(true)
                && capability
                    .as_ref()
                    .and_then(|c| c["isolated_native_credentials"].as_bool())
                    == Some(true),
            "CLI launch tests require a matching isolated server artifact; run once: \
             cargo build -p hotsheet-server -p hotsheet-cli --bins --features hotsheet-aitools/test-permission-vault"
        );
        Self {
            home: home.to_path_buf(),
            stopped: false,
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .arg("--test-fixture-credentials")
            .env("HOTSHEET_HOME", &self.home)
            .env(
                "HOTSHEET_TEST_SERVER_OWNER_PID",
                std::process::id().to_string(),
            )
            .env("CODEX_HOME", self.home.join("codex-home"))
            .env("CLAUDE_CONFIG_DIR", self.home.join("claude-home"));
        command
    }

    fn stop(&mut self) {
        let bootstrap = self.home.join("server-bootstrap.hs2");
        let output = self
            .command()
            .args([
                "-C",
                bootstrap.to_str().unwrap(),
                "serve",
                "--stop",
                "--kill-all-terminals",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "temporary host did not stop: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            hotsheet_cli::external_launch::discover_running_server(&bootstrap, &self.home).is_err(),
            "temporary host remained discoverable after stop"
        );
        self.stopped = true;
    }
}

#[cfg(unix)]
impl Drop for TemporaryLaunchHost {
    fn drop(&mut self) {
        if !self.stopped {
            let bootstrap = self.home.join("server-bootstrap.hs2");
            if bootstrap.exists() {
                let _ = self
                    .command()
                    .args([
                        "-C",
                        bootstrap.to_str().unwrap(),
                        "serve",
                        "--stop",
                        "--kill-all-terminals",
                    ])
                    .output();
            }
        }
    }
}

/// HS2-B4EQ87: the reroute previews by default, then moves only the Claude row whose
/// session transcript names exactly one registered checkout, and converges on a rerun.
#[test]
fn hs2_b4eq87_reroute_bootstrap_usage_moves_only_provable_rows() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    use hotsheet_ticketing::metrics::{self, UsageEvent};
    use hotsheet_ticketing::{FsStore, StoreMetadata};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("hotsheet-home");
    let bootstrap =
        FsStore::init(home.join("server-bootstrap.hs2"), &StoreMetadata::new("BT")).unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let project_store =
        FsStore::init_git(root.path().join("project.hs2"), &StoreMetadata::new("PJ")).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(
            &project,
            None,
            None,
            vec![project_store.root().to_path_buf()],
        )
        .unwrap();
    let projects = root.path().join("claude").join("projects");
    let encoded: String = checkout
        .root
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    std::fs::create_dir_all(projects.join(&encoded)).unwrap();
    std::fs::write(projects.join(&encoded).join("in-project.jsonl"), "").unwrap();
    std::fs::create_dir_all(projects.join("-elsewhere")).unwrap();
    std::fs::write(projects.join("-elsewhere").join("elsewhere.jsonl"), "").unwrap();
    let row = |session: &str, ticket: Option<&str>| UsageEvent {
        ts: "2026-11-01T00:00:00Z".into(),
        tool: "claude".into(),
        model: Some("claude-opus-4-8".into()),
        tokens_in: 5,
        tokens_out: 1,
        cache_read_tokens: 0,
        cost_usd: None,
        ticket: ticket.map(str::to_owned),
        session: Some(session.into()),
    };
    metrics::record_once(&bootstrap, &row("in-project", None), "turn-1").unwrap();
    metrics::record(&bootstrap, &row("elsewhere", None)).unwrap();
    metrics::record(
        &bootstrap,
        &row("in-project", Some("01M6QHZ6SDGA77Y9589QCQG3QQ")),
    )
    .unwrap();
    let run = |args: &[&str]| {
        let output = Command::new(workspace_bin::path("hotsheet-cli"))
            .current_dir(root.path())
            .env("HOTSHEET_HOME", &home)
            .args(["metrics", "reroute-bootstrap-usage", "--claude-projects"])
            .arg(&projects)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let sessions = |store: &FsStore| {
        metrics::read_raw(store)
            .unwrap()
            .into_iter()
            .map(|event| (event.session.unwrap(), event.ticket.is_some()))
            .collect::<Vec<_>>()
    };

    let preview = run(&["--dry-run"]);
    assert!(preview.contains("Would move 1 usage row(s)"), "{preview}");
    assert!(
        preview.contains("1 with a bootstrap ticket")
            && preview.contains("1 without one matching checkout"),
        "{preview}"
    );
    assert_eq!(sessions(&bootstrap).len(), 3);
    assert!(sessions(&project_store).is_empty());

    let applied = run(&["--apply"]);
    assert!(applied.contains("Moved 1 usage row(s)"), "{applied}");
    assert!(applied.contains("project ("), "{applied}");
    assert_eq!(sessions(&project_store), [("in-project".to_owned(), false)]);
    assert_eq!(
        sessions(&bootstrap),
        [
            ("elsewhere".to_owned(), false),
            ("in-project".to_owned(), true)
        ]
    );
    assert!(run(&["--apply"]).contains("Moved 0 usage row(s)"));
    assert_eq!(sessions(&project_store).len(), 1);
}

#[test]
fn hs2_38saet_reprice_cli_previews_and_applies_without_rewriting_raw() {
    use hotsheet_ticketing::metrics::{self, ClaudeTokenCategories, UsageEvent};
    use hotsheet_ticketing::{FsStore, StoreMetadata};

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    metrics::record_once_with_claude_tokens(
        &store,
        &UsageEvent {
            ts: "2026-10-22T12:00:00Z".into(),
            tool: "claude".into(),
            model: Some("claude-fable-5-1".into()),
            tokens_in: 2_000_000,
            tokens_out: 0,
            cache_read_tokens: 0,
            cost_usd: None,
            ticket: None,
            session: Some("session-1".into()),
        },
        "turn-1",
        Some(ClaudeTokenCategories {
            uncached_input: 1_000_000,
            cache_read: 1_000_000,
            cache_write_5m: 0,
            cache_write_1h: 0,
            cache_write_unclassified: 0,
            output: 0,
        }),
    )
    .unwrap();
    let raw_path = dir.path().join("metrics/raw/2026-10-22.jsonl");
    let original = std::fs::read(&raw_path).unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.args(["-C", dir.path().to_str().unwrap()]).args(args);
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    let preview: serde_json::Value = serde_json::from_str(&run(&["reprice", "--json"])).unwrap();
    assert_eq!(preview["changed"], 1);
    assert_eq!(preview["rows"][0]["event_id"], "turn-1");
    assert!(run(&["reprice"]).contains("cache read $0.2500"));
    assert!(!dir.path().join("metrics/local/corrections.json").exists());
    let applied: serde_json::Value =
        serde_json::from_str(&run(&["reprice", "--apply", "--json"])).unwrap();
    assert_eq!(applied["changed"], 1);
    assert_eq!(std::fs::read(raw_path).unwrap(), original);
    assert!(run(&["metrics"]).contains("$10.2500 total"));
    let again: serde_json::Value =
        serde_json::from_str(&run(&["reprice", "--apply", "--json"])).unwrap();
    assert_eq!(again["changed"], 0);

    metrics::roll_up_through(&store, "2026-10-23").unwrap();
    assert_eq!(metrics::prune_raw_before(&store, "2026-10-23").unwrap(), 1);
    std::fs::write(dir.path().join("metrics/local/corrections.json"), "{broken").unwrap();
    let rebuilt: serde_json::Value =
        serde_json::from_str(&run(&["reprice", "--apply", "--rebuild-ledger", "--json"])).unwrap();
    assert_eq!(rebuilt["changed"], 0);
    assert!(run(&["metrics"]).contains("$10.2500 total"));
}

/// The bundled workflow version a project renders with its declared push policy
/// (source version + 1, crates/hotsheet-plugins `with_push_policy`).
fn rendered_instruction_version() -> u64 {
    include_str!("../../../plugins/codex/instructions.md")
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("<!-- hotsheet-instructions-version: "))
        .and_then(|line| line.strip_suffix(" -->"))
        .and_then(|version| version.parse::<u64>().ok())
        .expect("bundled workflow version marker")
        + 1
}

fn rendered_instruction(raw: &str) -> String {
    let rendered = rendered_instruction_version();
    raw.replacen(
        &format!("<!-- hotsheet-instructions-version: {} -->", rendered - 1),
        &format!("<!-- hotsheet-instructions-version: {rendered} -->"),
        1,
    )
    .replace(
        "**Pushing is up to this repository.** Follow whatever push/PR/review conventions this project\nalready uses; this default guidance does not require or forbid pushing on its own.",
        "<!-- hotsheet:push-policy:begin -->\nPush policy: `push-per-ticket`. The maintainer authorizes routine fast-forward\npushes of verified ticket commits to the shipping branch. Push each ticket\ncommit immediately, confirm it succeeded, then begin the next ticket.\n<!-- hotsheet:push-policy:end -->",
    )
}

fn rendered_previous_instruction() -> String {
    include_str!("../../../plugins/shared/legacy-workflow-v64.md")
        .trim_end()
        .replace(
            "<!-- hotsheet-instructions-version: 64 -->",
            "<!-- hotsheet-instructions-version: 65 -->",
        )
        .replace(
            "**Pushing is up to this repository.** Follow whatever push/PR/review conventions this project\nalready uses; this default guidance does not require or forbid pushing on its own.",
            "<!-- hotsheet:push-policy:begin -->\nPush policy: `push-per-ticket`. The maintainer authorizes routine fast-forward\npushes of verified ticket commits to the shipping branch. Push each ticket\ncommit immediately, confirm it succeeded, then begin the next ticket.\n<!-- hotsheet:push-policy:end -->",
        )
}

fn rendered_skill(raw: &str) -> String {
    raw.replace(
        "{{HOTSHEET_PUSH_POLICY}}",
        "Push policy: `push-per-ticket`. The maintainer authorizes routine fast-forward\n   pushes of verified ticket commits to the shipping branch. Push each ticket\n   commit immediately, confirm it succeeded, then begin the next ticket.",
    )
}

#[test]
fn hs2_vv9b85_a_selected_newer_workflow_survives_codex_setup_and_refresh() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let project = root.path().join("project");
    let store = root.path().join("store");
    let home = root.path().join("home");
    for path in [&source, &project, &store, &home] {
        std::fs::create_dir_all(path).unwrap();
    }
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let output = hotsheet_ticketing::git::command_in(dir)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&project, &["init", "-q"]);
    std::fs::write(project.join("AGENTS.md"), "# Local\n\nKeep this prose.\n").unwrap();
    git(&source, &["init", "-q"]);
    let newer = rendered_instruction_version() + 10;
    let body = format!(
        "<!-- hotsheet-instructions-version: {newer} -->\n\n## Hot Sheet workflow\n\nSelected newer workflow.\n"
    );
    std::fs::create_dir(source.join("rules")).unwrap();
    std::fs::write(
        source.join("rules/hotsheet-workflow.md"),
        format!("---\nroot: true\ntargets: [\"*\"]\ndescription: \"Workflow\"\n---\n\n{body}"),
    )
    .unwrap();
    std::fs::write(source.join("rules-manifest.json"), serde_json::json!({
        "schema_version": 1, "rules": [{"name": "hotsheet-workflow", "path": "rules/hotsheet-workflow.md",
            "version": newer, "sha256": format!("{:x}", Sha256::digest(body.as_bytes())),
            "owner": "hotsheet", "tags": ["workflow"]}]
    }).to_string()).unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "fixture"]);
    let commit = git(&source, &["rev-parse", "HEAD"]);
    let run = |args: &[&str]| {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(args)
            .arg("--project")
            .arg(&project)
            .assert()
            .success();
    };
    let guidance = |args: &[&str]| {
        hs(&project)
            .env("HOTSHEET_HOME", &home)
            .args(["guidance", "--project"])
            .arg(&project)
            .args(args)
            .assert()
            .success();
    };
    guidance(&[
        "register",
        "--repository",
        source.to_str().unwrap(),
        "--ref",
        &commit,
    ]);
    guidance(&[
        "select",
        "--source",
        "ai-playbook",
        "--rule",
        "hotsheet-workflow",
    ]);
    guidance(&["apply"]);
    let selected = |stage: &str| {
        let agents = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
        assert_eq!(
            agents.matches("Selected newer workflow.").count(),
            1,
            "{stage}:\n{agents}"
        );
        assert!(agents.contains("Keep this prose."), "{stage}:\n{agents}");
    };
    selected("after apply");
    run(&["setup", "codex"]);
    selected("after setup codex");
    for round in ["first refresh", "second refresh"] {
        run(&["setup", "--refresh"]);
        selected(round);
    }
}

/// HS2-0CE1A1: the headless path lists the bundled sections, turns them off and on, refuses
/// unknown or contradictory names, and `apply` writes the choice.
#[test]
fn hs2_0ce1a1_guidance_sections_turns_bundled_sections_off_and_on() {
    let project = tempfile::tempdir().unwrap();
    let sections = |args: &[&str]| -> serde_json::Value {
        let output = hs(project.path())
            .args(["guidance", "--project"])
            .arg(project.path())
            .arg("sections")
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&output).unwrap()
    };
    let enabled = |listing: &serde_json::Value, name: &str| {
        listing
            .as_array()
            .unwrap()
            .iter()
            .find(|section| section["name"] == name)
            .unwrap()["enabled"]
            .as_bool()
            .unwrap()
    };
    let apply = || {
        hs(project.path())
            .args(["guidance", "--project"])
            .arg(project.path())
            .arg("apply")
            .assert()
            .success();
        std::fs::read_to_string(project.path().join("AGENTS.md")).unwrap()
    };
    let listing = sections(&[]);
    assert!(listing.as_array().unwrap().len() >= 5);
    assert!(enabled(&listing, "visual-qa"));
    assert!(apply().contains("<!-- hotsheet:begin section=visual-qa v="));

    let listing = sections(&["--disable", "visual-qa"]);
    assert!(!enabled(&listing, "visual-qa"));
    assert!(enabled(&listing, "testing-philosophy"));
    let agents = apply();
    assert!(!agents.contains("<!-- hotsheet:begin section=visual-qa v="));
    assert!(agents.contains("<!-- hotsheet:begin section=testing-philosophy v="));

    for args in [
        ["--disable", "no-such-section"].as_slice(),
        [
            "--disable",
            "testing-philosophy",
            "--enable",
            "testing-philosophy",
        ]
        .as_slice(),
    ] {
        hs(project.path())
            .args(["guidance", "--project"])
            .arg(project.path())
            .arg("sections")
            .args(args)
            .assert()
            .failure();
    }
    assert!(!enabled(&sections(&[]), "visual-qa"));

    assert!(enabled(&sections(&["--enable", "visual-qa"]), "visual-qa"));
    assert!(apply().contains("<!-- hotsheet:begin section=visual-qa v="));
}

/// HS2-762WT3: `guidance apply` and `setup --refresh` merge a cleanly mergeable edit of a
/// managed section and report it; a conflict writes nothing and `guidance merge` reviews
/// and resolves it with the review's revision check.
#[test]
fn hs2_762wt3_guidance_merge_reports_and_resolves_customized_sections() {
    let root = tempfile::tempdir().unwrap();
    let (project, store) = (root.path().join("project"), root.path().join("store"));
    std::fs::create_dir_all(&project).unwrap();
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let v1 = include_str!("../../../plugins/shared/legacy-sandbox-recovery-v1.md").trim();
    let guidance = |args: &[&str]| -> String {
        let output = hs(&project)
            .args(["guidance", "--project"])
            .arg(&project)
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(output).unwrap()
    };
    let agents = || std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    hs(&store)
        .args(["setup", "codex", "--project"])
        .arg(&project)
        .assert()
        .success();
    let settled = agents();
    let begin = "<!-- hotsheet:begin section=sandbox-recovery v=2 -->";
    let end = "<!-- hotsheet:end section=sandbox-recovery -->";
    let (start, finish) = (
        settled.find(begin).unwrap(),
        settled.find(end).unwrap() + end.len(),
    );
    let current = settled[start..finish].to_owned();
    let with_section = |section: &str| settled.replace(&current, section);
    // Refresh may also rewrite the workflow block, so the checks read this section alone.
    let section = || {
        let agents = agents();
        let start = agents
            .find("<!-- hotsheet:begin section=sandbox-recovery v=")
            .unwrap();
        let finish = agents.find(end).unwrap() + end.len();
        agents[start..finish].to_owned()
    };

    // Edited and clean: apply merges it and says so; a repeat says nothing more.
    let heading = "## Launched-session sandbox recovery";
    std::fs::write(
        project.join("AGENTS.md"),
        with_section(&v1.replace(heading, "## Local recovery")),
    )
    .unwrap();
    let output = guidance(&["apply"]);
    assert!(
        output.contains("Notice: Merged automatically: guidance section sandbox-recovery"),
        "{output}"
    );
    assert_eq!(section(), current.replace(heading, "## Local recovery"));
    assert!(!guidance(&["apply"]).contains("Notice:"));

    // A conflict writes nothing, through apply and through setup --refresh.
    let conflicting = v1.replace(
        "When a Hot Sheet-launched session's `hotsheet-cli` command fails while",
        "Local store fallback wording,",
    );
    std::fs::write(project.join("AGENTS.md"), with_section(&conflicting)).unwrap();
    let held = section();
    let output = guidance(&["apply"]);
    assert!(
        output
            .contains("Notice: Guidance section sandbox-recovery v2 was not applied to AGENTS.md"),
        "{output}"
    );
    assert_eq!(section(), held);
    let refresh = hs(&store)
        .args(["setup", "--refresh", "--project"])
        .arg(&project)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let refresh = String::from_utf8(refresh).unwrap();
    assert!(
        refresh.contains("merge --section sandbox-recovery"),
        "{refresh}"
    );
    assert_eq!(section(), held);

    // Review, a refused stale save, then a resolved save that later refreshes keep.
    let review: serde_json::Value =
        serde_json::from_str(&guidance(&["merge", "--section", "sandbox-recovery"])).unwrap();
    assert_eq!(review["status"], "conflict");
    assert_eq!(review["installed_version"], 1);
    assert_eq!(review["new_version"], 2);
    assert!(
        review["proposed"]
            .as_str()
            .unwrap()
            .contains("<<<<<<< Your version")
    );
    let resolved = root.path().join("resolved.md");
    std::fs::write(
        &resolved,
        current.replace("For FSEvents", "Local store fallback. For FSEvents"),
    )
    .unwrap();
    let resolved_arg = resolved.to_str().unwrap();
    hs(&project)
        .args(["guidance", "--project"])
        .arg(&project)
        .args([
            "merge",
            "--section",
            "sandbox-recovery",
            "--result-file",
            resolved_arg,
        ])
        .args(["--expected-sha256", &"0".repeat(64)])
        .assert()
        .failure();
    assert_eq!(section(), held);
    let sha = review["yours_sha256"].as_str().unwrap();
    let saved: serde_json::Value = serde_json::from_str(&guidance(&[
        "merge",
        "--section",
        "sandbox-recovery",
        "--result-file",
        resolved_arg,
        "--expected-sha256",
        sha,
    ]))
    .unwrap();
    assert_eq!(saved["status"], "customized");
    let kept = section();
    assert!(kept.contains("Local store fallback. For FSEvents"));
    assert!(!guidance(&["apply"]).contains("Notice:"));
    assert_eq!(section(), kept);

    // Reset to managed.
    let reset: serde_json::Value = serde_json::from_str(&guidance(&[
        "merge",
        "--section",
        "sandbox-recovery",
        "--use-new",
    ]))
    .unwrap();
    assert_eq!(reset["status"], "current");
    assert_eq!(section(), current);
}

#[test]
fn guidance_cli_pins_lists_selects_and_applies_a_source() {
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let project = root.path().join("project");
    std::fs::create_dir_all(source.join("rules")).unwrap();
    std::fs::create_dir(&project).unwrap();
    let git = |args: &[&str]| {
        let output = hotsheet_ticketing::git::command_in(&source)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    let body = "<!-- hotsheet:begin section=project-bootstrap v=1 -->\n\nFixture.\n\n<!-- hotsheet:end section=project-bootstrap -->\n";
    std::fs::write(
        source.join("rules/project-bootstrap.md"),
        format!(
            "---\nroot: true\ntargets: [\"*\"]\ndescription: \"Project bootstrap\"\n---\n\n{body}"
        ),
    )
    .unwrap();
    std::fs::write(source.join("rules-manifest.json"), serde_json::json!({
        "schema_version": 1, "rules": [{"name": "project-bootstrap", "path": "rules/project-bootstrap.md",
            "version": 1, "sha256": format!("{:x}", Sha256::digest(body.as_bytes())), "tags": ["general"]}]
    }).to_string()).unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);
    let commit = git(&["rev-parse", "HEAD"]);
    let run = |args: &[&str]| {
        hs(&project)
            .args(["guidance", "--project"])
            .arg(&project)
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    run(&[
        "register",
        "--repository",
        source.to_str().unwrap(),
        "--ref",
        &commit,
    ]);
    let overview: serde_json::Value =
        serde_json::from_slice(&run(&["list", "--tag", "general"])).unwrap();
    assert_eq!(
        overview["sources"][0]["rules"][0]["name"],
        "project-bootstrap"
    );
    assert_eq!(overview["sources"][0]["commit"], commit);
    run(&[
        "select",
        "--source",
        "ai-playbook",
        "--rule",
        "project-bootstrap",
    ]);
    run(&["apply"]);
    assert!(
        std::fs::read_to_string(project.join("AGENTS.md"))
            .unwrap()
            .contains("Fixture.")
    );
    let overview: serde_json::Value = serde_json::from_slice(&run(&["list"])).unwrap();
    assert_eq!(overview["sources"][0]["rules"][0]["installed_version"], 1);

    let branch = git(&["symbolic-ref", "--short", "HEAD"]);
    run(&[
        "register",
        "--repository",
        source.to_str().unwrap(),
        "--ref",
        &branch,
    ]);
    let pin_before = std::fs::read(project.join(".hotsheet2/guidance-sources.json")).unwrap();
    let updates: serde_json::Value = serde_json::from_slice(&run(&["check-updates"])).unwrap();
    assert_eq!(updates[0]["state"], "current");
    std::fs::write(source.join("marker.txt"), "new revision").unwrap();
    git(&["add", "marker.txt"]);
    git(&["commit", "-qm", "new revision"]);
    let updates: serde_json::Value = serde_json::from_slice(&run(&["check-updates"])).unwrap();
    assert_eq!(updates[0]["state"], "revision_changed");
    assert_eq!(updates[0]["pinned_commit"], commit);
    let review: serde_json::Value =
        serde_json::from_slice(&run(&["review", "--source", "ai-playbook"])).unwrap();
    assert_eq!(review["update"]["state"], "revision_changed");
    assert_eq!(review["changes"].as_array().unwrap().len(), 0);
    assert_eq!(
        std::fs::read(project.join(".hotsheet2/guidance-sources.json")).unwrap(),
        pin_before,
        "checking must not modify the pinned source"
    );
    let second = git(&["rev-parse", "HEAD"]);
    let changed_body = body
        .replace("v=1", "v=2")
        .replace("Fixture.", "Updated fixture.");
    std::fs::write(source.join("rules/project-bootstrap.md"), format!(
        "---\nroot: true\ntargets: [\"*\"]\ndescription: \"Project bootstrap\"\n---\n\n{changed_body}"
    )).unwrap();
    std::fs::write(source.join("rules-manifest.json"), serde_json::json!({
        "schema_version": 1, "rules": [{"name": "project-bootstrap", "path": "rules/project-bootstrap.md",
            "version": 2, "sha256": format!("{:x}", Sha256::digest(changed_body.as_bytes())), "tags": ["general"]}]
    }).to_string()).unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "new rule version"]);
    let third = git(&["rev-parse", "HEAD"]);
    let review: serde_json::Value =
        serde_json::from_slice(&run(&["review", "--source", "ai-playbook"])).unwrap();
    assert_eq!(review["update"]["observed_commit"], third);
    assert_eq!(review["changes"][0]["change"], "updated");
    assert_eq!(review["changes"][0]["before_version"], 1);
    assert_eq!(review["changes"][0]["after_version"], 2);
    assert_eq!(
        std::fs::read(project.join(".hotsheet2/guidance-sources.json")).unwrap(),
        pin_before
    );
    hs(&project)
        .args(["guidance", "--project"])
        .arg(&project)
        .args([
            "register",
            "--repository",
            source.to_str().unwrap(),
            "--ref",
            &branch,
            "--expected-commit",
            &second,
        ])
        .assert()
        .failure();
    assert_eq!(
        std::fs::read(project.join(".hotsheet2/guidance-sources.json")).unwrap(),
        pin_before
    );
    run(&[
        "register",
        "--repository",
        source.to_str().unwrap(),
        "--ref",
        &branch,
        "--expected-commit",
        &third,
    ]);
    run(&["apply"]);
    assert!(
        std::fs::read_to_string(project.join("AGENTS.md"))
            .unwrap()
            .contains("Updated fixture.")
    );
    run(&[
        "cache-rule-version",
        "--source",
        "ai-playbook",
        "--rule",
        "project-bootstrap",
        "--ref",
        &commit,
        "--expected-commit",
        &commit,
    ]);
    let history: serde_json::Value = serde_json::from_slice(&run(&["list"])).unwrap();
    let older_digest = history["sources"][0]["rules"][0]["historical_versions"][0]["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    run(&[
        "choose-rule-version",
        "--source",
        "ai-playbook",
        "--rule",
        "project-bootstrap",
        "--sha256",
        &older_digest,
    ]);
    let chosen: serde_json::Value = serde_json::from_slice(&run(&["list"])).unwrap();
    assert_eq!(chosen["sources"][0]["rules"][0]["chosen_version"], 1);
    assert_eq!(chosen["sources"][0]["commit"], third);
    run(&["apply"]);
    assert!(
        std::fs::read_to_string(project.join("AGENTS.md"))
            .unwrap()
            .contains("Fixture.")
    );
    run(&[
        "choose-rule-version",
        "--source",
        "ai-playbook",
        "--rule",
        "project-bootstrap",
    ]);
    run(&["apply"]);
    assert!(
        std::fs::read_to_string(project.join("AGENTS.md"))
            .unwrap()
            .contains("Updated fixture.")
    );
    git(&["tag", "v1.0", &commit]);
    git(&["tag", "v1.1", &third]);
    let sources_file = root.path().join("guidance-sources-batch.json");
    std::fs::write(
        &sources_file,
        serde_json::json!([{
            "id": "history", "repository": source.to_str().unwrap(), "refs": ["v1.*"]
        }])
        .to_string(),
    )
    .unwrap();
    let reviewed = run(&[
        "review-batch",
        "--sources-file",
        sources_file.to_str().unwrap(),
    ]);
    let reviewed: serde_json::Value = serde_json::from_slice(&reviewed).unwrap();
    assert_eq!(reviewed["pins"].as_array().unwrap().len(), 2);
    assert_eq!(reviewed["pins"][0]["commit"], commit);
    assert_eq!(reviewed["pins"][1]["commit"], third);
    let review_file = root.path().join("guidance-reviewed-batch.json");
    std::fs::write(&review_file, reviewed.to_string()).unwrap();
    run(&[
        "register-batch",
        "--review-file",
        review_file.to_str().unwrap(),
    ]);
    let list: serde_json::Value = serde_json::from_slice(&run(&["list"])).unwrap();
    assert_eq!(
        list["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|source| source["group_id"] == "history")
            .count(),
        2
    );
}

#[test]
fn guidance_recommendations_cli_reviews_one_pinned_rule_without_applying_it() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(project.join(".hotsheet2")).unwrap();
    std::fs::write(project.join("Cargo.toml"), "[package]\nname='demo'\n").unwrap();
    let body = "<!-- hotsheet:begin section=rust-check v=1 -->\nRust checks.\n<!-- hotsheet:end section=rust-check -->\n";
    std::fs::write(
        project.join(".hotsheet2/guidance-sources.json"),
        serde_json::json!({
            "schema_version": 1,
            "explicit_selection": false,
            "sources": [{
                "id": "fixture", "repository": "local fixture", "requested_ref": "v1",
                "commit": "a".repeat(40), "selected_rules": [], "selected_skills": [], "skills": [],
                "rules": [{
                    "name": "rust-check", "version": 1,
                    "sha256": format!("{:x}", Sha256::digest(body.as_bytes())),
                    "description": "Check Rust", "tags": ["rust"], "body": body,
                }],
            }],
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| -> serde_json::Value {
        let bytes = hs(&project)
            .args(["guidance", "--project"])
            .arg(&project)
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&bytes).unwrap()
    };
    let first = run(&["recommendations"]);
    assert_eq!(first["signals"][0]["key"], "rust");
    let interview = run(&["recommend-interview-preview"]);
    assert_eq!(interview["state"], "not_started");
    assert_eq!(interview["preview"]["context"]["signals"][0], "rust");
    assert_eq!(interview["preview"]["questions"], serde_json::json!([]));
    assert!(interview["preview"]["outbound_prompt"].is_null());
    assert_eq!(first["candidates"][0]["state"], "new");
    let fingerprint = first["candidates"][0]["fingerprint"].as_str().unwrap();
    let dismissed = run(&[
        "recommend-decide",
        "--source",
        "fixture",
        "--kind",
        "rule",
        "--name",
        "rust-check",
        "--fingerprint",
        fingerprint,
        "--decision",
        "dismiss",
    ]);
    assert_eq!(dismissed["candidates"][0]["state"], "dismissed");
    let accepted = run(&[
        "recommend-decide",
        "--source",
        "fixture",
        "--kind",
        "rule",
        "--name",
        "rust-check",
        "--fingerprint",
        fingerprint,
        "--decision",
        "accept",
    ]);
    assert_eq!(accepted["candidates"][0]["state"], "selected");
    assert!(!project.join("AGENTS.md").exists());
    let list = run(&["list"]);
    assert_eq!(list["sources"][0]["rules"][0]["selected"], true);
}

#[test]
fn guidance_interview_cli_requires_consent_and_keeps_advice_separate_from_selection() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(project.join(".hotsheet2")).unwrap();
    std::fs::write(
        project.join("package.json"),
        r#"{"dependencies":{"react":"1","vue":"1"}}"#,
    )
    .unwrap();
    let rules = ["react-review", "vue-review"].map(|name| {
        let body = format!("{name} body");
        serde_json::json!({
            "name": name, "version": 1, "sha256": format!("{:x}", Sha256::digest(body.as_bytes())),
            "description": name, "tags": [name.split('-').next().unwrap()], "body": body,
        })
    });
    std::fs::write(
        project.join(".hotsheet2/guidance-sources.json"),
        serde_json::json!({
            "schema_version": 1, "explicit_selection": false,
            "sources": [{ "id": "fixture", "repository": "local fixture", "requested_ref": "v1",
                "commit": "a".repeat(40), "selected_rules": [], "selected_skills": [], "skills": [],
                "rules": rules }],
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| -> serde_json::Value {
        let bytes = hs(&project)
            .args(["guidance", "--project"])
            .arg(&project)
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&bytes).unwrap()
    };
    let first = run(&["recommend-interview-preview"]);
    assert_eq!(first["state"], "not_started");
    assert_eq!(first["preview"]["questions"][0]["id"], "active-framework");
    let fingerprint = first["preview"]["fingerprint"].as_str().unwrap();
    hs(&project)
        .args(["guidance", "--project"])
        .arg(&project)
        .args(["recommend-interview-open", "--fingerprint", fingerprint])
        .assert()
        .failure();
    let opened = run(&[
        "recommend-interview-open",
        "--fingerprint",
        fingerprint,
        "--consent",
    ]);
    assert_eq!(opened["state"], "awaiting_answer");
    assert_eq!(
        run(&["recommend-interview-preview"])["state"],
        "awaiting_answer"
    );
    let answer = root.path().join("answer.json");
    std::fs::write(&answer, serde_json::json!({ "advice": [{
        "candidate_id": "candidate-1", "stance": "uncertain", "explanation": "Ask which framework runs."
    }] }).to_string()).unwrap();
    let answered = run(&[
        "recommend-interview-submit",
        "--fingerprint",
        fingerprint,
        "--answer-file",
        answer.to_str().unwrap(),
    ]);
    assert_eq!(answered["state"], "answered");
    assert_eq!(run(&["recommend-interview-preview"])["state"], "answered");
    assert!(
        run(&["list"])["sources"][0]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|rule| rule["selected"] == false)
    );
    assert!(!project.join("AGENTS.md").exists());
}

#[cfg(unix)]
#[test]
fn standalone_rulesync_update_cli_reports_lock_state_without_writing() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let bin = root.path().join("bin");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(project.join("rulesync.jsonc"), "{\"sources\":[]}").unwrap();
    std::fs::write(project.join("rulesync.lock"), "unchanged lock").unwrap();
    let executable = bin.join("rulesync");
    std::fs::write(
        &executable,
        "#!/bin/sh\nif [ \"$1\" = '--version' ]; then echo 38.0.0; exit 0; fi\nprintf '%s\\n' '{\"success\":false,\"command\":\"install\",\"version\":\"38.0.0\",\"error\":{\"details\":{\"sources\":[{\"source\":\"fixture\",\"status\":\"outdated\",\"requestedRef\":\"main\",\"lockedRef\":\"first\",\"latestRef\":\"second\"}]}}}' >&2\nexit 1\n",
    )
    .unwrap();
    let mut permissions = std::fs::metadata(&executable).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&executable, permissions).unwrap();
    // HS2-9K9CP7: the CLI gives `rulesync --version` 5 s. Under full-suite load the fixture's
    // first exec can take longer, so launch it once without a deadline first.
    first_launch::launched(&executable, &["--version"]);
    let path = std::env::join_paths(
        std::iter::once(bin.clone())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let output = hs(&project)
        .env("PATH", path)
        .args(["guidance", "--project"])
        .arg(&project)
        .arg("check-rulesync-updates")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(report["state"], "outdated", "report: {report}");
    assert_eq!(report["executable_version"], "38.0.0", "report: {report}");
    assert_eq!(report["sources"][0]["locked_ref"], "first");
    assert_eq!(report["sources"][0]["latest_ref"], "second");
    assert_eq!(
        std::fs::read_to_string(project.join("rulesync.lock")).unwrap(),
        "unchanged lock"
    );
}

// HS2-SFVWN5: exercise the cross-process flow portably with synthetic native credentials.
#[test]
fn permission_discard_fixture_helper() {
    hotsheet_ticketing::secrets::enable_test_credentials().unwrap();
    let Ok(action) = std::env::var("HS2_PERMISSION_DISCARD_FIXTURE") else {
        return;
    };
    let source = std::path::PathBuf::from(std::env::var_os("HS2_PERMISSION_SOURCE").unwrap());
    match action.as_str() {
        "seed" => {
            hotsheet_aitools::append_permission_rule(
                &source,
                &hotsheet_aitools::PermissionRule {
                    project: std::env::var("HS2_PERMISSION_PROJECT").unwrap(),
                    tool: "Bash".into(),
                    action: "npm test".into(),
                    exact_action: Some("npm test".into()),
                    pattern: None,
                    description: None,
                    decision: hotsheet_aitools::PermissionDecision::Allow,
                    persist: true,
                    connection: None,
                    tool_wide: false,
                },
            )
            .unwrap();
        }
        "assert-source-present" => {
            assert_eq!(hotsheet_aitools::load_permission_rules(&source).len(), 1)
        }
        "assert-source-empty" => {
            assert!(hotsheet_aitools::load_permission_rules(&source).is_empty())
        }
        _ => panic!("unexpected permission discard fixture action"),
    }
}

#[test]
fn hs2_afsf4x_permission_discard_requires_explicit_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let project = root.path().join("project");
    let store_path = root.path().join("tickets.hs2");
    std::fs::create_dir_all(&project).unwrap();
    let store = hotsheet_ticketing::FsStore::init_git(
        &store_path,
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = registry
        .register(&project, None, None, vec![store_path])
        .unwrap();
    let source_id = checkout.sources[0].connection_id.clone();
    let permissions = home.join("permissions");
    let source = permissions.join(format!(
        "{}.json",
        hotsheet_ticketing::git_connection_id(&store)
    ));
    // HS2-5A6JNS keeps the encrypted key under HOTSHEET_HOME. Seed and inspect
    // the vault in isolated processes with the same home as the shipped CLI.
    let fixture = |action: &str| {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "permission_discard_fixture_helper"])
            .env("HOTSHEET_HOME", &home)
            .env("HS2_PERMISSION_DISCARD_FIXTURE", action)
            .env("HS2_PERMISSION_SOURCE", &source)
            .env("HS2_PERMISSION_PROJECT", store.root())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture {action}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    };
    fixture("seed");
    let run = |extra: &[&str]| {
        let mut cmd = hs(&project);
        cmd.env("HOTSHEET_HOME", &home)
            .args([
                "permission-discard",
                "--project",
                &checkout.id,
                "--source",
                &source_id,
            ])
            .args(extra);
        cmd
    };
    let preview = run(&[]).assert().success().get_output().stdout.clone();
    let preview: serde_json::Value = serde_json::from_slice(&preview).unwrap();
    assert_eq!(preview["count"], 1);
    assert!(preview.get("rules").is_none());
    fixture("assert-source-present");
    let instance_dir = home.join("instances");
    std::fs::create_dir_all(&instance_dir).unwrap();
    std::fs::write(instance_dir.join("other.json"), "{}").unwrap();
    run(&["--confirm"]).assert().failure();
    std::fs::remove_file(instance_dir.join("other.json")).unwrap();
    run(&["--confirm"]).assert().success();
    run(&["--confirm"]).assert().success();
    fixture("assert-source-empty");
}

/// The listener polls accept, but each connected HTTP request is read synchronously.
fn read_synthetic_loopback_request(
    stream: std::net::TcpStream,
) -> std::io::Result<(std::io::BufReader<std::net::TcpStream>, String, Vec<u8>)> {
    use std::io::{BufRead, Read};
    // HS2-013E3P: macOS can inherit the listener's nonblocking mode. BufReader needs
    // blocking reads while a connected client is still sending headers or its body.
    stream.set_nonblocking(false)?;
    // The existing fixture already bounds accept by 30 seconds; bound stalled request bytes too.
    stream.set_read_timeout(Some(std::time::Duration::from_secs(30)))?;
    let mut reader = std::io::BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    let request = line.trim_end().to_string();
    let mut length = 0;
    let mut secret = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        if line == "\r\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if let Some(value) = lower.strip_prefix("x-hotsheet-secret:") {
            secret = value.trim().to_owned();
        }
    }
    let mut received = vec![0; length];
    reader.read_exact(&mut received)?;
    assert_eq!(secret, "synthetic-secret");
    Ok((reader, request, received))
}

#[test]
fn hs2_013e3p_mock_reads_delayed_request_headers_and_body_from_nonblocking_accept() {
    use std::io::Write;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Duration;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (stream, _) = listener.accept().unwrap();
    // Force the inherited macOS socket state on every platform, before any request bytes exist.
    stream.set_nonblocking(true).unwrap();
    assert_eq!(
        stream.peek(&mut [0]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        tx.send(read_synthetic_loopback_request(stream).map(|(_, request, body)| (request, body)))
            .unwrap();
    });
    // Channel deadlines deliberately withhold bytes; they are not readiness sleeps or read retries.
    for fragment in [
        b"POST /synthetic HTTP/1.1\r\n".as_slice(),
        b"X-Hotsheet-Secret: synthetic-secret\r\nContent-Length: 4\r\n\r\n[",
        b"42]",
    ] {
        assert!(
            matches!(
                rx.recv_timeout(Duration::from_millis(100)),
                Err(RecvTimeoutError::Timeout)
            ),
            "mock must wait for the next request fragment instead of returning WouldBlock"
        );
        client.write_all(fragment).unwrap();
    }
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap(),
        ("POST /synthetic HTTP/1.1".into(), b"[42]".to_vec())
    );
    reader.join().unwrap();
}

#[test]
fn hs2_013e3p_mock_rejects_eof_before_request_headers_or_complete_body() {
    use std::io::Write;
    for bytes in [b"".as_slice(), b"GET /synthetic HTTP/1.1\r\n", b"POST /synthetic HTTP/1.1\r\nX-Hotsheet-Secret: synthetic-secret\r\nContent-Length: 4\r\n\r\n["] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        client.write_all(bytes).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(read_synthetic_loopback_request(stream).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
    }
}

#[test]
fn hs2_54ebk3_permission_discard_routes_extra_source_through_its_host() {
    use std::io::Write;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let project = root.path().join("project");
    let anchor = root.path().join("anchor.hs2");
    let extra = root.path().join("extra.hs2");
    std::fs::create_dir_all(&project).unwrap();
    hotsheet_ticketing::FsStore::init_git(&anchor, &hotsheet_ticketing::StoreMetadata::new("AN"))
        .unwrap();
    let extra_store = hotsheet_ticketing::FsStore::init_git(
        &extra,
        &hotsheet_ticketing::StoreMetadata::new("EX"),
    )
    .unwrap();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = registry
        .register(&project, None, None, vec![anchor.clone(), extra.clone()])
        .unwrap();
    let source_id = checkout
        .sources
        .iter()
        .find(|source| {
            source.locator
                == hotsheet_sync::paths::canonicalize(&extra)
                    .unwrap()
                    .display()
                    .to_string()
        })
        .unwrap()
        .connection_id
        .clone();
    let vault = home.join("permissions").join(format!(
        "{}.json",
        hotsheet_ticketing::git_connection_id(&extra_store)
    ));
    std::fs::create_dir_all(vault.parent().unwrap()).unwrap();
    std::fs::write(&vault, "synthetic vault fixture").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &anchor);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "synthetic-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&anchor).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    assert!(!hotsheet_cli::external_launch::instance_path(&home, &extra).exists());
    let server = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let mut requests = Vec::new();
        for body in [
            r#"{"hosted":true}"#,
            r#"{"count":0}"#,
            r#"{"hosted":true}"#,
            r#"{"hosted":true}"#,
            r#"{"discarded":0}"#,
        ] {
            let (stream, _) = loop {
                match listener.accept() {
                    Ok(accepted) => break accepted,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(
                            std::time::Instant::now() < deadline,
                            "discard did not reach host"
                        );
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(error) => panic!("accept failed: {error}"),
                }
            };
            let (mut reader, request, _) = read_synthetic_loopback_request(stream).unwrap();
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            reader.get_mut().flush().unwrap();
            requests.push(request);
        }
        requests
    });
    let mut preview = hs(&project);
    preview.env("HOTSHEET_HOME", &home).args([
        "permission-discard",
        "--project",
        &checkout.id,
        "--source",
        &source_id,
    ]);
    preview
        .assert()
        .success()
        .stdout(predicate::str::contains("\"count\": 0"));
    let mut apply = hs(&project);
    apply.env("HOTSHEET_HOME", &home).args([
        "permission-discard",
        "--project",
        &checkout.id,
        "--source",
        &source_id,
        "--confirm",
    ]);
    apply
        .assert()
        .success()
        .stdout(predicate::str::contains("\"discarded\": 0"));
    let requests = server.join().unwrap();
    assert!(requests[0].starts_with("GET /checkouts/"));
    assert!(requests[0].contains("/permissions/legacy/invalidate?source="));
    assert!(requests[1].contains("/permissions/legacy?source="));
    assert!(requests[2].contains("/permissions/legacy/invalidate?source="));
    assert!(requests[3].starts_with("POST /checkouts/"));
    assert!(requests[4].starts_with("DELETE /checkouts/"));
}

#[test]
fn hs2_54ebk3_permission_discard_fails_closed_for_unavailable_host() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let project = root.path().join("project");
    let store_path = root.path().join("tickets.hs2");
    std::fs::create_dir_all(&project).unwrap();
    let store = hotsheet_ticketing::FsStore::init_git(
        &store_path,
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = registry
        .register(&project, None, None, vec![store_path.clone()])
        .unwrap();
    let vault = home.join("permissions").join(format!(
        "{}.json",
        hotsheet_ticketing::git_connection_id(&store)
    ));
    std::fs::create_dir_all(vault.parent().unwrap()).unwrap();
    std::fs::write(&vault, "synthetic vault fixture").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store_path);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": "http://127.0.0.1:0",
            "secret": "synthetic-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store_path).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let mut discard = hs(&project);
    discard.env("HOTSHEET_HOME", &home).args([
        "permission-discard",
        "--project",
        &checkout.id,
        "--source",
        &checkout.sources[0].connection_id,
        "--confirm",
    ]);
    discard
        .assert()
        .failure()
        .stderr(predicate::str::contains("probing permission host"));
    assert_eq!(std::fs::read(&vault).unwrap(), b"synthetic vault fixture");
}

#[test]
fn hs2_4yx6k9_guidance_owner_explicitly_adopts_reviewed_rulesync_input() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    for path in [&store, &project, &home] {
        std::fs::create_dir(path).unwrap();
    }
    let source = hotsheet_ticketing::FsStore::init(
        &store,
        &hotsheet_ticketing::StoreMetadata::new("FIXTURE"),
    )
    .unwrap();
    let agents = project.join("AGENTS.md");
    let rule = project.join(".rulesync/rules/project-local.md");
    let marker = project.join(".hotsheet2/guidance-owner.json");
    let generated = b"# Captured synthetic instructions\r\n";
    let reviewed = b"---\nroot: true\ntargets: [\"*\"]\n---\n\n# Reviewed local policy\n";
    std::fs::create_dir_all(rule.parent().unwrap()).unwrap();
    std::fs::write(&agents, generated).unwrap();
    std::fs::write(&rule, reviewed).unwrap();
    let command = |args: &[&str]| {
        let mut command = hs(&store);
        command
            .env("HOTSHEET_HOME", &home)
            .args(["guidance", "--project"])
            .arg(&project)
            .args(["owner", "rulesync"])
            .args(args);
        command
    };

    command(&[])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already differs"));
    let preview = command(&["--preview"]).assert().success();
    let output: serde_json::Value = serde_json::from_slice(&preview.get_output().stdout).unwrap();
    assert_eq!(output["current_owner"], "unmarked");
    assert_eq!(output["proposed_owner"], "rulesync");
    assert_eq!(
        output["preserved_paths"],
        serde_json::json!(["AGENTS.md", ".rulesync/rules/project-local.md"])
    );
    assert!(!marker.exists());
    assert!(!project.join(".gitignore").exists());
    let approval = output["approval"].as_str().unwrap();
    command(&["--adopt-reviewed", "invalid-approval"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("Run a fresh preview"));
    assert!(!marker.exists());
    assert!(!project.join(".gitignore").exists());
    for _ in 0..2 {
        command(&["--adopt-reviewed", approval]).assert().success();
    }
    assert_eq!(std::fs::read(&agents).unwrap(), generated);
    assert_eq!(std::fs::read(&rule).unwrap(), reviewed);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(marker).unwrap()).unwrap(),
        serde_json::json!({"schema_version": 1, "owner": "rulesync"})
    );
    let reviews = hotsheet_ticketing::ops::query(
        &source,
        &hotsheet_ticketing::TicketQuery {
            tags: vec!["rulesync-consolidation".into()],
            ..hotsheet_ticketing::TicketQuery::default()
        },
    )
    .unwrap();
    assert_eq!(reviews.len(), 1);
}

#[test]
fn setup_rulesync_owner_preserves_generated_files_and_reports_external_ownership() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    for path in [&store, &project, &home] {
        std::fs::create_dir(path).unwrap();
    }
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    std::fs::write(
        project.join("hotsheet-settings.json"),
        r#"{"enabled_plugins":["claude"]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("AGENTS.md"),
        "Rulesync-generated local and selected guidance.\n",
    )
    .unwrap();
    std::fs::write(project.join("CLAUDE.md"), "@AGENTS.md\n").unwrap();
    let run = |args: &[&str]| {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(args)
            .arg("--project")
            .arg(&project)
            .assert()
            .success()
    };
    run(&["setup", "--guidance-owner", "rulesync"]);
    let local_rule =
        std::fs::read_to_string(project.join(".rulesync/rules/project-local.md")).unwrap();
    assert!(local_rule.contains("Rulesync-generated local and selected guidance."));
    run(&["setup", "--guidance-owner", "rulesync"]);
    let reviews = hotsheet_ticketing::ops::query(
        &hotsheet_ticketing::FsStore::open(&store).unwrap(),
        &hotsheet_ticketing::TicketQuery {
            tags: vec!["rulesync-consolidation".into()],
            ..hotsheet_ticketing::TicketQuery::default()
        },
    )
    .unwrap();
    assert_eq!(
        reviews.len(),
        1,
        "HS2-34S102 queues one review on repeated setup"
    );
    for _ in 0..2 {
        run(&["setup", "claude"]);
        run(&["setup", "--refresh"]);
        assert_eq!(
            std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            "Rulesync-generated local and selected guidance.\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("CLAUDE.md")).unwrap(),
            "@AGENTS.md\n"
        );
    }
    assert!(project.join(".claude/skills/hotsheet/SKILL.md").exists());
    let output = run(&["setup", "--diagnose", "--tool", "claude", "--json"])
        .get_output()
        .clone();
    let diagnostic = String::from_utf8(output.stdout).unwrap();
    assert!(diagnostic.contains("managed by Rulesync"));
    run(&["setup", "--guidance-owner", "builtin"]);
    run(&["setup", "claude"]);
    let restored = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    assert!(restored.starts_with("Rulesync-generated local and selected guidance.\n"));
    assert_eq!(
        restored.matches("## Hot Sheet — ticket workflow").count(),
        1
    );
}

#[test]
fn hs2_c9fc2k_cli_links_source_and_queues_pending_rulesync_review() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    for path in [&store, &project, &home] {
        std::fs::create_dir(path).unwrap();
    }
    let source_store = hotsheet_ticketing::FsStore::init_git(
        &store,
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap();
    std::fs::write(project.join("AGENTS.md"), "Project guidance.\n").unwrap();
    hs(Path::new("."))
        .env("HOTSHEET_HOME", &home)
        .args(["checkout", "register"])
        .arg(&project)
        .arg("--alias")
        .arg("pending-review")
        .assert()
        .success();
    hotsheet_plugins::setup::set_guidance_owner_in(&project, "rulesync").unwrap();
    std::fs::write(project.join("AGENTS.md"), "Rulesync-generated guidance.\n").unwrap();
    assert!(hotsheet_plugins::rulesync_consolidation::needs_review(&project, &home).unwrap());
    let source = hotsheet_ticketing::checkouts::TicketSource::git(&store);
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args([
            "checkout",
            "add-source",
            "pending-review",
            &source.connection_id,
            "git",
        ])
        .arg(&store)
        .arg("--default")
        .assert()
        .success();
    assert!(!hotsheet_plugins::rulesync_consolidation::needs_review(&project, &home).unwrap());
    let reviews = hotsheet_ticketing::ops::query(
        &source_store,
        &hotsheet_ticketing::TicketQuery {
            tags: vec!["rulesync-consolidation".into()],
            ..hotsheet_ticketing::TicketQuery::default()
        },
    )
    .unwrap();
    assert_eq!(reviews.len(), 1);
}

#[test]
fn hs2_1gaxk6_default_setup_and_refresh_deliver_guidance_commit_policy() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let home = root.path().join("home");
    for directory in [&store, &home] {
        std::fs::create_dir(directory).unwrap();
    }
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();

    let previous = include_str!("../../../plugins/shared/legacy-workflow-v67.md")
        .trim_end()
        .replace(
            "<!-- hotsheet-instructions-version: 67 -->",
            "<!-- hotsheet-instructions-version: 68 -->",
        )
        .replace(
            "**Pushing is up to this repository.** Follow whatever push/PR/review conventions this project\nalready uses; this default guidance does not require or forbid pushing on its own.",
            "<!-- hotsheet:push-policy:begin -->\nPush policy: `push-per-ticket`.\n<!-- hotsheet:push-policy:end -->",
        );
    let customized = previous.replace("## Commit hygiene", "## Project commit hygiene");
    let policy = "Commit refreshed agent guidance separately (HS2-49PC8Z)";
    let current_marker = format!(
        "<!-- hotsheet-instructions-version: {} -->",
        rendered_instruction_version()
    );

    for (name, old, expect_policy) in [
        ("fresh", None, true),
        ("upgrade", Some(previous.as_str()), true),
        ("custom", Some(customized.as_str()), false),
    ] {
        let project = root.path().join(name);
        std::fs::create_dir(&project).unwrap();
        hotsheet_ticketing::git::run_at(&project, &["init", "--quiet"]).unwrap();
        std::fs::write(
            project.join("hotsheet-settings.json"),
            r#"{"enabled_plugins":["codex"]}"#,
        )
        .unwrap();
        let instructions = project.join("AGENTS.md");
        let local = "Local project notes.\n";
        let before = match old {
            Some(body) => format!(
                "{local}\n<!-- BEGIN hotsheet:agents-md -->\n<!-- hotsheet-shared-section: codex -->\n{body}\n<!-- END hotsheet:agents-md -->\n"
            ),
            None => local.to_string(),
        };
        std::fs::write(&instructions, before).unwrap();
        let run = |args: &[&str]| {
            hs(&store)
                .env("HOTSHEET_HOME", &home)
                .args(args)
                .arg("--project")
                .arg(&project)
                .assert()
                .success()
                .stderr(predicate::str::contains("commit --check"));
        };
        if old.is_none() {
            run(&["setup", "codex"]);
        } else {
            run(&["setup", "--refresh"]);
        }
        let rendered = std::fs::read_to_string(&instructions).unwrap();
        assert!(rendered.starts_with(local), "{name} lost local notes");
        assert_eq!(
            rendered.matches(policy).count(),
            usize::from(expect_policy),
            "{name}"
        );
        if expect_policy {
            assert!(rendered.contains(&current_marker), "{name}");
            assert!(
                rendered.contains("Push policy: `push-per-ticket`"),
                "{name}"
            );
        } else {
            assert!(
                rendered.contains(&customized),
                "{name} changed customized instructions"
            );
        }
        run(&["setup", "--refresh"]);
        assert_eq!(
            std::fs::read_to_string(&instructions).unwrap(),
            rendered,
            "{name}"
        );
    }
}

#[test]
fn setup_claude_migrates_to_agents_and_refresh_keeps_one_native_import() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    for path in [&store, &project, &home] {
        std::fs::create_dir(path).unwrap();
    }
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    std::fs::write(
        project.join("hotsheet-settings.json"),
        r#"{"enabled_plugins":["claude"]}"#,
    )
    .unwrap();
    let body = rendered_previous_instruction();
    std::fs::write(project.join("CLAUDE.md"), format!(
        "Claude-local policy.\n\n<!-- BEGIN hotsheet:claude -->\n{body}\n<!-- END hotsheet:claude -->\n\n{}",
        include_str!("../../../plugins/shared/testing-philosophy.md"))).unwrap();
    let run = |args: &[&str]| {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(args)
            .arg("--project")
            .arg(&project)
            .assert()
            .success();
    };
    run(&["setup", "claude"]);
    let canonical = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    let native = std::fs::read_to_string(project.join("CLAUDE.md")).unwrap();
    assert!(canonical.contains(&rendered_instruction(
        include_str!("../../../plugins/claude/instructions.md").trim_end()
    )));
    assert_eq!(
        canonical.matches("section=testing-philosophy v=").count(),
        1
    );
    assert!(native.starts_with("Claude-local policy.\n"));
    assert_eq!(native.matches("@AGENTS.md").count(), 1);
    assert!(!native.contains("## Hot Sheet"));
    for _ in 0..2 {
        run(&["setup", "--refresh"]);
        assert_eq!(
            std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            canonical
        );
        assert_eq!(
            std::fs::read_to_string(project.join("CLAUDE.md")).unwrap(),
            native
        );
    }
}

#[test]
fn setup_diagnose_is_read_only_and_predicts_refresh_paths() {
    fn files(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
        fn walk(
            root: &Path,
            path: &Path,
            out: &mut std::collections::BTreeMap<std::path::PathBuf, Vec<u8>>,
        ) {
            for entry in std::fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() {
                    out.insert(path.strip_prefix(root).unwrap().to_path_buf(), Vec::new());
                    walk(root, &path, out);
                } else {
                    out.insert(
                        path.strip_prefix(root).unwrap().to_path_buf(),
                        std::fs::read(&path).unwrap(),
                    );
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(root, root, &mut out);
        out
    }

    fn assert_ignore_plan(diagnosis: &serde_json::Value, ignore: &Path) {
        let canonical = hotsheet_sync::paths::canonicalize(ignore.parent().unwrap())
            .unwrap()
            .join(".gitignore");
        let expected = serde_json::json!({"path": hotsheet_ticketing::slash_path(&canonical), "action": "write"});
        let matching = diagnosis["would_change"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|change| change["path"] == expected["path"])
            .collect::<Vec<_>>();
        assert_eq!(matching, vec![&expected], "{diagnosis}");
    }

    let root = tempfile::tempdir().unwrap();
    let canonical_root = hotsheet_sync::paths::canonicalize(root.path()).unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    let bin = root.path().join("bin");
    for path in [&store, &project, &home, &bin] {
        std::fs::create_dir(path).unwrap();
    }
    std::fs::create_dir_all(project.join(".git/info")).unwrap();
    std::fs::write(project.join(".git/info/exclude"), "existing-rule\n").unwrap();
    std::fs::write(bin.join("codex"), "fake executable for detection").unwrap();
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    std::fs::write(
        project.join("hotsheet-settings.json"),
        r#"{"enabled_plugins":["codex"]}"#,
    )
    .unwrap();
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let command = || {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .env("HOTSHEET_HOME", &home)
            .env("PATH", &path)
            .env_remove("HOTSHEET_PROJECT")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_TERMINAL_ID")
            .arg("-C")
            .arg(&store)
            .arg("setup")
            .arg("--project")
            .arg(&project);
        command
    };
    // Diagnosis must leave absent and stale source-store maintenance files alone (HS2-Q939Y2).
    let store_ignore = store.join(".gitignore");
    let current_ignore = std::fs::read(&store_ignore).unwrap();
    std::fs::remove_file(&store_ignore).unwrap();
    for ignore in [None, Some(b"# Local fixture rule\n".as_slice())] {
        if let Some(ignore) = ignore {
            std::fs::write(&store_ignore, ignore).unwrap();
        }
        let before_diagnose = files(root.path());
        let diagnosis: serde_json::Value = serde_json::from_slice(
            &command()
                .args(["--diagnose", "--tool", "codex", "--json"])
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap();
        assert_ignore_plan(&diagnosis, &store_ignore);
        assert_eq!(files(root.path()), before_diagnose);
    }
    std::fs::remove_file(&store_ignore).unwrap();
    let before = files(root.path());
    let output = command()
        .args(["--diagnose", "--tool", "codex", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let diagnosis: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(diagnosis["tools"].as_array().unwrap().len(), 1);
    assert_eq!(diagnosis["tools"][0]["tool"], "codex");
    assert_eq!(diagnosis["registry"]["status"], "missing");
    assert_eq!(diagnosis["push_policy"]["status"], "missing");
    assert_eq!(diagnosis["push_policy"]["effective"], "push-per-ticket");
    assert!(
        diagnosis["push_policy"]["fix"]
            .as_str()
            .unwrap()
            .contains("setup --refresh")
    );
    assert_eq!(diagnosis["tools"][0]["verdict"], "setup_incomplete");
    assert_eq!(
        files(root.path()),
        before,
        "diagnose modified the project, store, or machine home"
    );

    command().arg("--refresh").assert().success();
    let after = files(root.path());
    assert_eq!(std::fs::read(&store_ignore).unwrap(), current_ignore);
    let changed_files = after
        .iter()
        .filter(|(path, bytes)| {
            before.get(*path) != Some(*bytes)
                && !root.path().join(path).is_dir()
                && (path.starts_with("project")
                    || path.as_path() == Path::new("home/checkouts.json")
                    || path.as_path() == Path::new("store/.gitignore"))
        })
        .map(|(path, _)| path.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let predicted = diagnosis["would_change"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|change| change["path"].as_str())
        .map(|path| {
            if Path::new(path).is_absolute() {
                Path::new(path)
                    .strip_prefix(root.path())
                    .or_else(|_| Path::new(path).strip_prefix(&canonical_root))
                    .unwrap_or_else(|_| panic!("unexpected external change path: {path}"))
                    .to_path_buf()
            } else {
                Path::new("project").join(path)
            }
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(predicted, changed_files);
    let after_refresh = files(root.path());
    let current: serde_json::Value = serde_json::from_slice(
        &command()
            .args(["--diagnose", "--tool", "codex", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert!(current["would_change"].as_array().unwrap().is_empty());
    assert_eq!(current["push_policy"]["status"], "declared");
    assert_eq!(current["push_policy"]["value"], "push-per-ticket");
    assert_eq!(files(root.path()), after_refresh);

    let probe_terminal_status = |status: &'static str, response: String| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (sent, received) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            use std::io::Write;
            let (stream, _) = listener.accept().unwrap();
            let (mut reader, request, body) = read_synthetic_loopback_request(stream).unwrap();
            assert_eq!(request, "GET /terminals HTTP/1.1");
            assert!(body.is_empty());
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len(),
            )
            .unwrap();
            sent.send(()).unwrap();
        });
        let result = command()
            .env("HOTSHEET_SERVER", format!("http://{address}"))
            .env("HOTSHEET_SECRET", "synthetic-secret")
            .args(["--diagnose", "--tool", "codex", "--json"])
            .timeout(std::time::Duration::from_secs(30))
            .assert()
            .success();
        received
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("diagnosis did not read the configured terminal endpoint");
        server.join().unwrap();
        serde_json::from_slice::<serde_json::Value>(&result.get_output().stdout).unwrap()
    };

    let response = serde_json::json!([{
        "id": "terminal-1", "tool": "codex", "cwd": project,
        "mcp_connected": false, "ai_connection": {"source": "session_start"},
        "last_hook_report": {"source": "session_start", "at": "2026-10-17T00:00:00Z"}
    }])
    .to_string();
    let live = probe_terminal_status("200 OK", response);
    assert_eq!(live["tools"][0]["verdict"], "mcp_not_connected");
    assert_eq!(live["tools"][0]["live_terminal"]["hooks_active"], true);
    assert_eq!(live["tools"][0]["live_terminal"]["mcp_connected"], false);
    assert_eq!(
        live["tools"][0]["live_terminal"]["last_hook_report"]["source"],
        "session_start"
    );
    assert_eq!(files(root.path()), after_refresh);

    // HS2-VKREJ7: an unsuccessful configured host read is unknown, not a negative MCP lease.
    let unavailable = probe_terminal_status(
        "503 Service Unavailable",
        r#"{"error":"synthetic terminal endpoint unavailable"}"#.into(),
    );
    assert_eq!(
        unavailable["live"],
        serde_json::json!({"server": "unreachable", "connection": "unknown"}),
    );
    assert_eq!(
        unavailable["tools"][0]["verdict"],
        "configured_connection_unverified",
    );
    assert!(unavailable["tools"][0]["live_terminal"].is_null());
    assert_eq!(files(root.path()), after_refresh);

    let project_two = root.path().join("project-two");
    std::fs::create_dir(&project_two).unwrap();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", &home)
        .env("PATH", &path)
        .arg("-C")
        .arg(&store)
        .arg("setup")
        .arg("codex")
        .arg("--project")
        .arg(&project_two)
        .assert()
        .success();
    let linked_store = root.path().join("linked-store");
    hotsheet_ticketing::FsStore::init_git(
        &linked_store,
        &hotsheet_ticketing::StoreMetadata::new("LK"),
    )
    .unwrap();
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
        .register(
            &project_two,
            None,
            None,
            vec![store.clone(), linked_store.clone()],
        )
        .unwrap();

    // HS2-WFZA0E: two checkouts share the main store, and the second also has its own source.
    let shared_custom = b"# Local fixture rule without a final newline";
    std::fs::write(&store_ignore, shared_custom).unwrap();
    let linked_ignore = linked_store.join(".gitignore");
    let linked_current = std::fs::read(&linked_ignore).unwrap();
    let mut managed = linked_current.splitn(2, |byte| *byte == b'\n');
    let first_managed_rule = managed.next().unwrap();
    let missing_rules = managed.next().unwrap();
    let linked_custom = [
        b"# Local linked rule\r\n".as_slice(),
        first_managed_rule,
        b"\r\n",
    ]
    .concat();
    std::fs::write(&linked_ignore, &linked_custom).unwrap();
    let other_worklist = project_two.join(".hotsheet2/worklist.md");
    std::fs::remove_file(&other_worklist).unwrap();
    let before_linked = files(root.path());
    let linked: serde_json::Value = serde_json::from_slice(
        &command()
            .args(["--diagnose", "--tool", "codex", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let canonical_other_worklist = hotsheet_sync::paths::canonicalize(&project_two)
        .unwrap()
        .join(".hotsheet2/worklist.md");
    assert!(
        linked["would_change"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| {
                change["path"] == canonical_other_worklist.to_string_lossy().as_ref()
                    && change["action"] == "write"
            }),
        "linked checkout worklist missing from plan: {}",
        linked["would_change"]
    );
    assert_ignore_plan(&linked, &store_ignore);
    assert_ignore_plan(&linked, &linked_ignore);
    assert_eq!(files(root.path()), before_linked);
    command().arg("--refresh").assert().success();
    assert!(other_worklist.is_file());
    assert_eq!(
        std::fs::read(&store_ignore).unwrap(),
        [shared_custom.as_slice(), b"\n", &current_ignore].concat()
    );
    assert_eq!(
        std::fs::read(&linked_ignore).unwrap(),
        [linked_custom.as_slice(), missing_rules].concat()
    );

    std::fs::write(
        project.join(".hotsheet2/settings.json"),
        "{\n  \"$hotsheetSchema\": 1,\n  \"enabled_plugins\": []\n}\n",
    )
    .unwrap();
    let before_disabled = files(root.path());
    let disabled: serde_json::Value = serde_json::from_slice(
        &command()
            .args(["--diagnose", "--tool", "codex", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(disabled["tools"][0]["verdict"], "disabled");
    assert!(
        disabled["would_change"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| {
                change["path"] == ".codex/config.toml" && change["action"] == "remove"
            })
    );
    assert_eq!(files(root.path()), before_disabled);
    command().arg("--refresh").assert().success();
    assert!(!project.join(".codex/config.toml").exists());

    // CheckoutRegistry::list repairs one known corruption shape, so diagnosis must
    // inspect its bytes directly and leave even a malformed registry untouched.
    std::fs::write(home.join("checkouts.json"), "{invalid registry").unwrap();
    let before_invalid = files(root.path());
    let invalid: serde_json::Value = serde_json::from_slice(
        &command()
            .args(["--diagnose", "--tool", "codex", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(invalid["registry"]["status"], "invalid");
    assert_eq!(files(root.path()), before_invalid);
}

/// HS2-K99RB5: the headless path of the project-open refresh setting. `setup --refresh
/// --on-open` honors `ai_setup.refresh_on_open` as opening a project does; an explicit
/// `setup --refresh` always applies (the headless Allow); `settings unset` resets the
/// project override so the app setting applies again.
#[test]
fn hs2_k99rb5_on_open_refresh_honors_the_app_setting_and_project_override() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&project).unwrap();
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    // Only Claude, so an AI tool installed where the test runs adds nothing.
    std::fs::create_dir_all(project.join(".hotsheet2")).unwrap();
    std::fs::write(
        project.join(".hotsheet2/settings.json"),
        r#"{"$hotsheetSchema":1,"enabled_plugins":["claude"]}"#,
    )
    .unwrap();
    let cli = |args: &[&str]| {
        let mut command = hs(&store);
        command
            .current_dir(&project)
            .env("HOTSHEET_HOME", &home)
            .args(args);
        command
    };
    let stdout = |args: &[&str]| {
        String::from_utf8(cli(args).assert().success().get_output().stdout.clone()).unwrap()
    };
    let project_arg = project.to_str().unwrap();
    stdout(&["setup", "claude", "--project", project_arg]);
    let skill = project.join(".claude/skills/hotsheet/SKILL.md");
    let stale = "<!-- hotsheet-skill-version: 0 -->\nold\n";
    std::fs::write(&skill, stale).unwrap();
    let on_open = || -> serde_json::Value {
        serde_json::from_str(&stdout(&[
            "setup",
            "--refresh",
            "--on-open",
            "--project",
            project_arg,
            "--json",
        ]))
        .unwrap()
    };

    // The built-in default stays automatic.
    assert_eq!(
        stdout(&["settings", "get", "ai_setup.refresh_on_open"]).trim(),
        "automatic"
    );
    // The app setting (Global by default) asks first: nothing is written, and the report
    // lists the pending change and the command that applies it.
    stdout(&["settings", "set", "ai_setup.refresh_on_open", "ask"]);
    let settings: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["ai_setup.refresh_on_open"], "ask");
    let held = on_open();
    assert_eq!(held["held"]["mode"], "ask");
    assert!(
        held["held"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["path"] == ".claude/skills/hotsheet/SKILL.md")
    );
    assert!(
        held["held"]["apply"]
            .as_str()
            .unwrap()
            .contains("setup --refresh --project")
    );
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), stale);
    // Repeating it is idempotent.
    assert_eq!(on_open(), held);
    let human = stdout(&["setup", "--refresh", "--on-open", "--project", project_arg]);
    assert!(human.contains("Nothing was written"), "{human}");
    assert!(
        human.contains("write .claude/skills/hotsheet/SKILL.md"),
        "{human}"
    );

    // Shared is refused: the choice is personal.
    cli(&[
        "settings",
        "set",
        "ai_setup.refresh_on_open",
        "off",
        "--scope",
        "shared",
    ])
    .assert()
    .failure();
    cli(&["settings", "set", "ai_setup.refresh_on_open", "sometimes"])
        .assert()
        .failure();

    // The project override wins: Off writes nothing and plans nothing.
    stdout(&[
        "settings",
        "set",
        "ai_setup.refresh_on_open",
        "off",
        "--scope",
        "local",
    ]);
    let off = on_open();
    assert_eq!(off["held"]["mode"], "off");
    assert_eq!(off["held"]["changes"], serde_json::json!([]));
    assert_eq!(std::fs::read_to_string(&skill).unwrap(), stale);

    // Reset removes the override; the app setting (Ask) applies again.
    stdout(&[
        "settings",
        "unset",
        "ai_setup.refresh_on_open",
        "--scope",
        "local",
    ]);
    assert_eq!(
        stdout(&["settings", "get", "ai_setup.refresh_on_open"]).trim(),
        "ask"
    );
    assert_eq!(on_open()["held"]["mode"], "ask");
    assert!(
        stdout(&[
            "settings",
            "unset",
            "ai_setup.refresh_on_open",
            "--scope",
            "local",
        ])
        .contains("was not set")
    );

    // The explicit refresh is the headless Allow: it applies whatever the setting says.
    let applied: serde_json::Value = serde_json::from_str(&stdout(&[
        "setup",
        "--refresh",
        "--project",
        project_arg,
        "--json",
    ]))
    .unwrap();
    assert!(applied.get("held").is_none());
    assert_ne!(std::fs::read_to_string(&skill).unwrap(), stale);
    // Current now: Ask has nothing to ask about.
    assert_eq!(on_open()["held"]["changes"], serde_json::json!([]));

    // Automatic for this project refreshes on open again.
    std::fs::write(&skill, stale).unwrap();
    stdout(&[
        "settings",
        "set",
        "ai_setup.refresh_on_open",
        "automatic",
        "--scope",
        "local",
    ]);
    assert!(on_open().get("held").is_none());
    assert_ne!(std::fs::read_to_string(&skill).unwrap(), stale);
}

#[test]
fn setup_diagnose_and_refresh_report_blocked_bundled_guidance_without_replacing_it() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&project).unwrap();
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let run = |args: &[&str]| {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["setup", "--project", project.to_str().unwrap()])
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    run(&["codex"]);
    let agents_path = project.join("AGENTS.md");
    let current = include_str!("../../../plugins/shared/ticket-driven-work.md").trim();
    let local = "<!-- hotsheet:begin section=ticket-driven-work v=1 -->\n\nLocal wording\n\n<!-- hotsheet:end section=ticket-driven-work -->";
    let agents = std::fs::read_to_string(&agents_path)
        .unwrap()
        .replace(current, local);
    std::fs::write(&agents_path, &agents).unwrap();
    let diagnosis: serde_json::Value =
        serde_json::from_slice(&run(&["--diagnose", "--json"])).unwrap();
    assert_eq!(
        diagnosis["guidance_notices"][0]["kind"],
        "bundled_guidance_blocked"
    );
    assert_eq!(
        diagnosis["guidance_notices"][0]["section"],
        "ticket-driven-work"
    );
    assert_eq!(std::fs::read_to_string(&agents_path).unwrap(), agents);
    let refresh: serde_json::Value =
        serde_json::from_slice(&run(&["--refresh", "--json"])).unwrap();
    assert!(refresh["set_up"].as_array().unwrap().iter().any(|tool| {
        tool["notices"].as_array().is_some_and(|notices| {
            notices
                .iter()
                .any(|notice| notice["kind"] == "bundled_guidance_blocked")
        })
    }));
    assert!(
        std::fs::read_to_string(&agents_path)
            .unwrap()
            .contains(local)
    );
}

#[test]
fn saved_commands_cli_uses_checkout_scoped_authenticated_server_routes() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "command-test-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let mut requests = [
        (
            "GET",
            "/checkouts/project%20one/commands",
            200,
            r#"[{"id":"build"}]"#,
        ),
        (
            "GET",
            "/checkouts/project%20one/command-groups",
            200,
            r#"["Checks"]"#,
        ),
        (
            "POST",
            "/checkouts/project%20one/commands/build/run",
            202,
            r#"{"id":"run-1","state":"running"}"#,
        ),
        (
            "GET",
            "/checkouts/project%20one/command-runs",
            200,
            r#"[{"id":"run-1","state":"completed"}]"#,
        ),
        (
            "GET",
            "/checkouts/project%20one/command-runs/run-1?after=2",
            200,
            r#"{"id":"run-1","output":[{"seq":3,"text":"done"}]}"#,
        ),
        (
            "POST",
            "/checkouts/project%20one/command-runs/run-1/cancel",
            200,
            r#"{"id":"run-1","state":"cancelled"}"#,
        ),
        (
            "POST",
            "/checkouts/project%20one/commands/missing/run",
            400,
            r#"{"error":"unknown configured command"}"#,
        ),
    ]
    .map(|(method, path, status, body)| (method, path, status, body.to_owned(), None))
    .to_vec();
    let fixture_jobs = hotsheet_jobs::JobStore::at(root.path().join("fixture-jobs"));
    let ticket = hotsheet_jobs::TicketLink {
        connection_id: "synthetic-store".into(),
        native_id: "synthetic-ticket".into(),
    };
    let program = fixture_jobs
        .create(hotsheet_jobs::NewJob {
            checkout_id: "project-one-0123456789ab".into(),
            kind: hotsheet_jobs::JobKind {
                family: hotsheet_jobs::ProducerFamily::Owned,
                name: hotsheet_jobs::PROJECT_COMMAND_KIND.into(),
            },
            title: "Synthetic program".into(),
            job_key: "project-command:synthetic".into(),
            capabilities: hotsheet_jobs::Capabilities {
                cancel: true,
                ..Default::default()
            },
            ticket: Some(ticket.clone()),
            external: None,
            retry_of: None,
            url: None,
        })
        .unwrap();
    requests.insert(
        3,
        (
            "POST",
            "/checkouts/project%20one/commands/program/run",
            202,
            serde_json::to_string(&program.view(fixture_jobs.now_ms())).unwrap(),
            Some(serde_json::json!({"ticket":ticket})),
        ),
    );
    let server = std::thread::spawn(move || {
        for (method, path, status, body, expected_request) in requests {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), format!("{method} {path} HTTP/1.1"));
            let mut secret = None;
            let mut length = 0usize;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("x-hotsheet-secret:") {
                    secret = Some(value.trim().to_string());
                }
                if let Some(value) = lower.strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            assert_eq!(secret.as_deref(), Some("command-test-secret"));
            // Read the whole body before answering: closing with unread request bytes resets
            // the client's connection before it reads the answer (HS2-AR3X0E).
            let mut request_body = vec![0; length];
            std::io::Read::read_exact(&mut reader, &mut request_body).unwrap();
            if let Some(expected_request) = expected_request {
                assert_eq!(
                    serde_json::from_slice::<serde_json::Value>(&request_body).unwrap(),
                    expected_request
                );
            } else {
                assert!(
                    request_body.is_empty(),
                    "the default launch sends no ticket context"
                );
            }
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let cli = |args: &[&str]| {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .env("HOTSHEET_HOME", &home)
            .args(["-C", store.to_str().unwrap(), "commands"])
            .args(args);
        command.output().unwrap()
    };
    for (args, expected) in [
        (vec!["list", "project one"], "build"),
        (vec!["groups", "project one"], "Checks"),
        (vec!["run", "project one", "build"], "running"),
        (
            vec![
                "run",
                "project one",
                "program",
                "--ticket",
                "synthetic-store:synthetic-ticket",
            ],
            "project-command",
        ),
        (vec!["history", "project one"], "completed"),
        (vec!["get", "project one", "run-1", "--after", "2"], "done"),
        (vec!["cancel", "project one", "run-1"], "cancelled"),
    ] {
        let output = cli(&args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains(expected));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("command-test-secret"));
    }
    let failed = cli(&["run", "project one", "missing"]);
    assert!(!failed.status.success());
    assert!(
        String::from_utf8_lossy(&failed.stderr).contains("unknown configured command"),
        "{}",
        String::from_utf8_lossy(&failed.stderr)
    );
    assert!(!String::from_utf8_lossy(&failed.stderr).contains("command-test-secret"));
    server.join().unwrap();
    let malformed = cli(&["run", "project one", "program", "--ticket", "bare-id"]);
    assert!(!malformed.status.success());
    assert!(
        String::from_utf8_lossy(&malformed.stderr)
            .contains("ticket must be connection_id:native_id")
    );
}

#[test]
fn terminal_message_cli_uses_authenticated_session_push_route() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "message-test-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let server = std::thread::spawn(move || {
        for (expected_text, status, body) in [
            (
                "Continue work",
                200,
                r#"{"delivered":true,"mechanism":"claude-inbox","confirmed":false}"#,
            ),
            (
                "Try again",
                422,
                r#"{"error":"session cannot be messaged","code":"session_push_unsupported"}"#,
            ),
        ] {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), "POST /connections/t%2F1/message HTTP/1.1");
            let mut secret = None;
            let mut content_length = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(value) = lower.strip_prefix("x-hotsheet-secret:") {
                    secret = Some(value.trim().to_owned());
                }
                if let Some(value) = lower.strip_prefix("content-length:") {
                    content_length = value.trim().parse().unwrap();
                }
            }
            assert_eq!(secret.as_deref(), Some("message-test-secret"));
            let mut request_body = vec![0; content_length];
            reader.read_exact(&mut request_body).unwrap();
            let request: serde_json::Value = serde_json::from_slice(&request_body).unwrap();
            assert_eq!(request, serde_json::json!({ "text": expected_text }));
            write!(reader.get_mut(), "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let cli = |text: &str| {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command.env("HOTSHEET_HOME", &home).args([
            "-C",
            store.to_str().unwrap(),
            "terminal",
            "message",
            "t/1",
            "--text",
            text,
        ]);
        command.output().unwrap()
    };
    let delivered = cli("Continue work");
    assert!(
        delivered.status.success(),
        "{}",
        String::from_utf8_lossy(&delivered.stderr)
    );
    assert!(String::from_utf8_lossy(&delivered.stdout).contains("claude-inbox"));
    let unsupported = cli("Try again");
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("session cannot be messaged"));
    let empty = cli("  ");
    assert!(!empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stderr).contains("message text must not be empty"));
    server.join().unwrap();
}

#[test]
fn headless_flow_activity_and_notifications_preserve_filters_ack_and_errors() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    // HS2-82A7A7: project reads name the store through its store-scoped route.
    let store_id = hotsheet_ticketing::git_connection_id(
        &hotsheet_ticketing::FsStore::init_git(
            &store,
            &hotsheet_ticketing::StoreMetadata::new("HS"),
        )
        .unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "feed-test-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let requests = [
        (
            "GET",
            format!("/stores/{store_id}/analytics/tickets"),
            200,
            r#"{"total":2}"#,
        ),
        (
            "GET",
            format!(
                "/stores/{store_id}/activity?ticket=HS-1&session=agent%201&min_importance=high&limit=5"
            ),
            200,
            r#"[{"id":"activity-1"}]"#,
        ),
        (
            "GET",
            "/notifications?checkout=web&store=git&ticket=HS-1&recipient=reviewer%40example.com"
                .to_string(),
            200,
            r#"[{"id":"notice-1","acknowledged":false}]"#,
        ),
        (
            "POST",
            "/notifications/notice-1/ack".to_string(),
            200,
            r#"{"id":"notice-1","acknowledged":true}"#,
        ),
        (
            "POST",
            "/notifications/missing/ack".to_string(),
            404,
            r#"{"error":"unknown notification"}"#,
        ),
    ];
    let server = std::thread::spawn(move || {
        for (method, path, status, body) in requests {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), format!("{method} {path} HTTP/1.1"));
            let mut secret = None;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("x-hotsheet-secret:") {
                    secret = Some(value.trim().to_string());
                }
            }
            assert_eq!(secret.as_deref(), Some("feed-test-secret"));
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let cli = |args: &[&str]| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .args(["-C", store.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };
    for (args, expected) in [
        (vec!["ticket-flow"], "\"total\": 2"),
        (
            vec![
                "activity",
                "--ticket",
                "HS-1",
                "--session",
                "agent 1",
                "--min-importance",
                "high",
                "--limit",
                "5",
            ],
            "activity-1",
        ),
        (
            vec![
                "notifications",
                "list",
                "--checkout",
                "web",
                "--store",
                "git",
                "--ticket",
                "HS-1",
                "--recipient",
                "reviewer@example.com",
            ],
            "notice-1",
        ),
        (
            vec!["notifications", "ack", "notice-1"],
            "\"acknowledged\": true",
        ),
    ] {
        let output = cli(&args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains(expected));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("feed-test-secret"));
    }
    let missing = cli(&["notifications", "ack", "missing"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("unknown notification"));
    assert!(!String::from_utf8_lossy(&missing.stderr).contains("feed-test-secret"));
    server.join().unwrap();

    std::fs::remove_file(hotsheet_cli::external_launch::instance_path(&home, &store)).unwrap();
    let offline = cli(&["notifications", "list"]);
    assert!(!offline.status.success());
    assert!(String::from_utf8_lossy(&offline.stderr).contains("start the web app"));
}

/// HS2-JTTQMY: `live-state` reads the local server's snapshot, selects this store by its
/// root, prints every hosted store with `--all`, and fails clearly for an unhosted store.
#[test]
fn hs2_jttqmy_live_state_reads_the_local_server_snapshot() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "live-test-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let hosted = serde_json::json!({
        "epoch_ms": 1,
        "stores": [
            {"store": "other", "root": "/elsewhere/other.hs2", "state": "stopped"},
            {"store": "mine", "root": hotsheet_sync::paths::canonicalize(&store).unwrap(), "state": "waiting_on_you"},
        ],
    })
    .to_string();
    let unhosted = serde_json::json!({"epoch_ms": 1, "stores": []}).to_string();
    let bodies = [hosted.clone(), hosted, unhosted];
    let server = std::thread::spawn(move || {
        for body in bodies {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), "GET /live-state HTTP/1.1");
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
            }
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let cli = |args: &[&str]| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .args(["-C", store.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };
    let mine = cli(&["live-state"]);
    assert!(
        mine.status.success(),
        "{}",
        String::from_utf8_lossy(&mine.stderr)
    );
    let mine: serde_json::Value = serde_json::from_slice(&mine.stdout).unwrap();
    assert_eq!(mine["store"], "mine");
    assert_eq!(mine["state"], "waiting_on_you");
    let all = cli(&["live-state", "--all"]);
    assert!(all.status.success());
    let all: serde_json::Value = serde_json::from_slice(&all.stdout).unwrap();
    assert_eq!(all["stores"].as_array().unwrap().len(), 2);
    let missing = cli(&["live-state"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("does not host"));
    server.join().unwrap();
}

/// HS2-M8HHEA: `ci report` posts the run to the local server's
/// `POST /checkouts/{reference}/ci-status`, naming an explicit checkout or the checkout of the
/// current directory, and prints the server's answer; outside a checkout it asks for one.
/// HS2-7PSBHQ: `ci clear` sends `DELETE` to the same route the same way; HS2-D3JJ49: with
/// its branch and workflow filters.
#[test]
fn hs2_m8hhea_ci_report_posts_the_run_to_the_local_server() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(project.join(".hotsheet2")).unwrap();
    std::fs::write(
        project.join(hotsheet_cli::STORE_LINK),
        hotsheet_sync::paths::canonicalize(&store)
            .unwrap()
            .to_string_lossy()
            .as_bytes(),
    )
    .unwrap();
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "ci-test-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let encoded: String = hotsheet_sync::paths::canonicalize(&project)
        .unwrap()
        .to_string_lossy()
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect();
    let expected = [
        "POST /checkouts/demo-1234/ci-status HTTP/1.1".to_string(),
        format!("POST /checkouts/{encoded}/ci-status HTTP/1.1"),
        // HS2-7PSBHQ: `ci clear` forgets the stored run through `DELETE` on the same route.
        // HS2-D3JJ49: the branch and workflow filters name one run.
        "DELETE /checkouts/demo-1234/ci-status?reported_at_ms=17&branch=release%2F2&workflow=Build%20all HTTP/1.1"
            .to_string(),
        format!("DELETE /checkouts/{encoded}/ci-status HTTP/1.1"),
    ];
    let server = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        for request_line in expected {
            let (stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), request_line);
            let mut length = 0;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            bodies.push(if body.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()
            });
            let answer = serde_json::json!({"checkout": "demo-1234", "applied": true,
                "ci": {"status": "success"}, "stores": ["mine"]})
            .to_string();
            write!(
                reader.get_mut(),
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            )
            .unwrap();
        }
        bodies
    });
    let cli = |cwd: &std::path::Path, args: &[&str]| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .current_dir(cwd)
            .args(["-C", store.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };
    let explicit = cli(
        &elsewhere,
        &[
            "ci",
            "report",
            "--checkout",
            "demo-1234",
            "--status",
            "success",
            "--branch",
            "main",
            "--sha",
            "abcdef1",
            "--run-url",
            "https://ci.example/runs/7",
            "--workflow",
            "CI",
            "--started-at-ms",
            "1000",
            "--finished-at-ms",
            "2000",
        ],
    );
    assert!(
        explicit.status.success(),
        "{}",
        String::from_utf8_lossy(&explicit.stderr)
    );
    let answer: serde_json::Value = serde_json::from_slice(&explicit.stdout).unwrap();
    assert_eq!(answer["applied"], true);
    assert_eq!(answer["stores"], serde_json::json!(["mine"]));

    let from_cwd = cli(&project, &["ci", "report", "--status", "in_progress"]);
    assert!(
        from_cwd.status.success(),
        "{}",
        String::from_utf8_lossy(&from_cwd.stderr)
    );

    let outside = cli(&elsewhere, &["ci", "report", "--status", "queued"]);
    assert!(!outside.status.success());
    assert!(String::from_utf8_lossy(&outside.stderr).contains("pass --checkout"));
    let invalid = cli(&project, &["ci", "report", "--status", "passed"]);
    assert!(!invalid.status.success());

    let cleared = cli(
        &elsewhere,
        &[
            "ci",
            "clear",
            "--checkout",
            "demo-1234",
            "--reported-at-ms",
            "17",
            "--branch",
            "release/2",
            "--workflow",
            "Build all",
        ],
    );
    assert!(
        cleared.status.success(),
        "{}",
        String::from_utf8_lossy(&cleared.stderr)
    );
    let clear_from_cwd = cli(&project, &["ci", "clear"]);
    assert!(
        clear_from_cwd.status.success(),
        "{}",
        String::from_utf8_lossy(&clear_from_cwd.stderr)
    );
    let clear_outside = cli(&elsewhere, &["ci", "clear"]);
    assert!(!clear_outside.status.success());
    assert!(String::from_utf8_lossy(&clear_outside.stderr).contains("pass --checkout"));

    let bodies = server.join().unwrap();
    assert_eq!(bodies[2], serde_json::Value::Null, "a clear sends no body");
    assert_eq!(bodies[3], serde_json::Value::Null);
    assert_eq!(
        bodies[0],
        serde_json::json!({"status": "success", "branch": "main", "sha": "abcdef1",
            "run_url": "https://ci.example/runs/7", "workflow": "CI",
            "started_at_ms": 1000, "finished_at_ms": 2000})
    );
    assert_eq!(bodies[1]["status"], "in_progress");
    assert_eq!(bodies[1]["sha"], serde_json::Value::Null);
}

/// HS2-ZWBSH1: a Hot Sheet-launched terminal exports its session identity and the agent
/// harness exports its own; a permission-hook child must see only what its fixture sets.
const INHERITED_HOOK_SESSION_ENV: &[&str] = &[
    "HOTSHEET_STORE",
    "HOTSHEET_PERMISSION_PROJECT",
    "HOTSHEET_PROJECT",
    "HOTSHEET_SERVER",
    "HOTSHEET_SECRET",
    "HOTSHEET_TERMINAL_ID",
    "HOTSHEET_AGENT",
    "HOTSHEET_CLAUDE_PRETOOLUSE",
    "HOTSHEET_CLAUDE_HEADLESS_AUTO",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "AI_AGENT",
];

/// A `hotsheet-cli` child for permission-hook fixtures, without inherited session identity.
/// Fixture-owned `.env(...)` calls after this still apply; toolchain and home settings stay.
/// The binary is launched once first: the hook fixtures' fake servers time how long the hook
/// takes to connect, and the macOS first-launch assessment must not count (HS2-04D6DW).
fn hook_cli() -> Command {
    let mut command = Command::new(first_launch::launched(
        workspace_bin::path("hotsheet-cli"),
        &["--version"],
    ));
    for name in INHERITED_HOOK_SESSION_ENV {
        command.env_remove(name);
    }
    command
}

/// Every permission-hook fixture; HS2-ZWBSH1 reruns them under a poisoned session.
const HOOK_TESTS: &[&str] = &[
    "headless_claude_auto_denies_an_unanswered_native_permission_request",
    "retained_permission_hook_uses_restarted_server_route",
    "permission_hook_reports_interactive_question_lifecycle_to_terminal",
    "hs2_qkwsj7_permission_hook_uses_its_route_without_refreshing_the_linked_store",
    "permission_hook_returns_all_browser_answers_to_claude",
    "permission_hook_reports_halted_and_resumed_sessions_to_its_terminal",
    "permission_hook_reports_claude_turn_boundaries_without_prompt_content",
    "permission_hook_reports_session_start_and_end_as_the_terminals_ai_connection",
    "claude_session_start_reports_its_inbox_socket_token_and_version",
    "hs2_ssmdq1_permission_hook_reconnects_a_session_the_server_forgot_and_retries",
    "hs2_5ycgh5_permission_hook_reports_claude_tool_activity_without_file_contents",
    "hs2_x0zsz8_external_claude_subagent_hooks_report_progress_to_the_machine_host",
];

#[test]
fn hs2_zwbsh1_every_hook_fixture_uses_the_isolated_child() {
    // A new permission-hook fixture must build its child with `hook_cli()` and join the
    // poisoned-session rerun above, or a launched terminal can leak into it again.
    let source = include_str!("cli.rs");
    let mut found = Vec::new();
    for chunk in source.split("\nfn ").skip(1) {
        let name = chunk.split('(').next().unwrap();
        let body = chunk.split("\n}\n").next().unwrap();
        if body.contains(concat!("\"permission-hook\"", ", \"--agent\"")) {
            assert!(
                HOOK_TESTS.contains(&name),
                "{name} is missing from HOOK_TESTS"
            );
            assert!(
                !body.contains(concat!("Command::cargo_bin", "(\"hotsheet-cli\")")),
                "{name} builds its hook child without hook_cli()"
            );
            found.push(name);
        }
    }
    found.sort_unstable();
    let mut expected = HOOK_TESTS.to_vec();
    expected.sort_unstable();
    assert_eq!(found, expected);
}

#[test]
fn hs2_zwbsh1_hook_fixtures_ignore_a_poisoned_hot_sheet_session() {
    // Reproduce a Hot Sheet-launched terminal: run every permission-hook fixture in a child
    // of this test binary whose inherited environment carries a foreign session's identity.
    // The parent test process's own environment is never changed.
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        // Each fixture owns a temp home and an ephemeral listener. A bounded replay keeps
        // the inherited-session check intact without serializing host contention (HS2-SWBHYG).
        .args(["--exact", "--test-threads", "4"])
        .args(HOOK_TESTS);
    for name in INHERITED_HOOK_SESSION_ENV {
        child.env(name, format!("poisoned-{}", name.to_ascii_lowercase()));
    }
    child
        .env(
            "HOTSHEET_PERMISSION_PROJECT",
            "checkout:poisoned-session-123456",
        )
        .env("HOTSHEET_SERVER", "http://127.0.0.1:9")
        .env("HOTSHEET_CLAUDE_HEADLESS_AUTO", "1")
        .env("HOTSHEET_CLAUDE_PRETOOLUSE", "1");
    let output = child.output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "hook fixtures read the inherited session:\n{stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        stdout.contains(&format!("{} passed", HOOK_TESTS.len())),
        "not every hook fixture ran:\n{stdout}"
    );
}

#[test]
fn headless_claude_auto_denies_an_unanswered_native_permission_request() {
    let home = tempfile::tempdir().unwrap();
    let input = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"pwd"}}"#;
    for server in [None, Some("http://127.0.0.1:1")] {
        let mut command = hook_cli();
        command
            .env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_CLAUDE_HEADLESS_AUTO", "1")
            .env_remove("HOTSHEET_PROJECT")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .args(["permission-hook", "--agent", "claude"])
            .write_stdin(input);
        if let Some(server) = server {
            command
                .env("HOTSHEET_SERVER", server)
                .env("HOTSHEET_SECRET", "probe");
        }
        let output = command.assert().success().get_output().stdout.clone();
        let answer: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(answer["hookSpecificOutput"]["decision"]["behavior"], "deny");
    }

    let output = hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env("HOTSHEET_CLAUDE_HEADLESS_AUTO", "1")
        .env_remove("HOTSHEET_PROJECT")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(r#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"probe"}}"#)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert!(output.is_empty(), "auto PreToolUse must not ask or decide");
}

#[test]
fn retained_permission_hook_uses_restarted_server_route() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let current_url = format!("http://{}", listener.local_addr().unwrap());
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": current_url,
            "secret": "current-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    // Build (and first-launch) the hook CLI before the server's accept window starts.
    let mut hook = hook_cli();
    let store_for_server = store.clone();
    let server = std::thread::spawn(move || {
        // HS2-4T1VRE: the hook child starts, fails its stale route, and only then reaches this
        // server. Under full-workspace load that took longer than the former 3 s (HS2-T4TQK0 widened
        // the shared capture helper the same way); this bound only stops a hook that never comes.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        let stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "hook did not reach the restarted server"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(error) => panic!("accept failed: {error}"),
            }
        };
        // The listening socket is nonblocking; an accepted stream may also be
        // nonblocking, so a parallel test run can accept before the request arrives.
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(30)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "POST /permissions/ask HTTP/1.1");
        let mut length = 0;
        let mut secret = String::new();
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("x-hotsheet-secret:") {
                secret = value.trim().to_string();
            }
        }
        assert_eq!(secret, "current-secret");
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["project"], store_for_server.to_string_lossy().as_ref());
        assert_eq!(body["agent"], "codex");
        assert_eq!(body["action"], "git push");
        assert_eq!(body["terminal_id"], "codex-7");
        assert_eq!(body["session_id"], "codex-retained");
        let reply = r#"{"decision":"allow"}"#;
        write!(
            reader.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
    });
    let output = hook
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_PROJECT", &store)
        .env("HOTSHEET_SERVER", "http://127.0.0.1:1")
        .env("HOTSHEET_SECRET", "stale-secret")
        .env("HOTSHEET_TERMINAL_ID", "codex-7")
        .args(["permission-hook", "--agent", "codex"])
        .write_stdin(
            r#"{"hook_event_name":"PermissionRequest","session_id":"codex-retained","tool_name":"Bash","tool_input":{"command":"git push"}}"#,
        )
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    server.join().unwrap();
    let answer: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        answer["hookSpecificOutput"]["decision"]["behavior"],
        "allow"
    );
}

/// Accept one HTTP request on `listener`, answer 204, and return its request line, secret, and body.
fn capture_one_request(listener: std::net::TcpListener) -> (String, String, String) {
    capture_one_request_replying(
        listener,
        "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    )
}

/// [`capture_one_request`] answering with the raw HTTP `response` instead.
fn capture_one_request_replying(
    listener: std::net::TcpListener,
    response: &str,
) -> (String, String, String) {
    use std::io::{BufRead, BufReader, Read, Write};
    listener.set_nonblocking(true).unwrap();
    // HS2-T4TQK0: a parallel root gate can delay the client process past five seconds.
    let timeout = std::time::Duration::from_secs(30);
    let deadline = std::time::Instant::now() + timeout;
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "hook never reached the server"
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(error) => panic!("accept failed: {error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(timeout)).unwrap();
    stream.set_write_timeout(Some(timeout)).unwrap();
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    assert!(
        reader
            .read_line(&mut request)
            .expect("read hook request line")
            > 0,
        "hook peer closed before the request line"
    );
    let (mut length, mut secret, mut line) = (0, String::new(), String::new());
    loop {
        line.clear();
        assert!(
            reader.read_line(&mut line).expect("read hook header line") > 0,
            "hook peer closed before the end of its headers"
        );
        if line == "\r\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        if let Some(value) = lower.strip_prefix("x-hotsheet-secret:") {
            secret = value.trim().to_string();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    write!(reader.get_mut(), "{response}").unwrap();
    reader.get_mut().flush().unwrap();
    (
        request.trim_end().to_string(),
        secret,
        String::from_utf8(body).unwrap(),
    )
}

#[test]
fn hs2_qkwsj7_permission_hook_uses_its_route_without_refreshing_the_linked_store() {
    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("checkout");
    let home = root.path().join("machine");
    std::fs::create_dir(&checkout).unwrap();
    std::fs::create_dir(&home).unwrap();
    let store = hotsheet_ticketing::FsStore::init_git(
        root.path().join("source.hs2"),
        &hotsheet_ticketing::StoreMetadata::new("SYN"),
    )
    .unwrap();
    hotsheet_cli::link_store(store.root(), &checkout).unwrap();
    let worklist = checkout.join(hotsheet_ticketing::worklist::CHECKOUT_WORKLIST);
    std::fs::write(&worklist, "synthetic worklist sentinel\n").unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server_url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || capture_one_request(listener));
    hook_cli()
        .current_dir(&checkout)
        .env("HOTSHEET_HOME", &home)
        .env("HOTSHEET_SERVER", server_url)
        .env("HOTSHEET_SECRET", "synthetic-hook-secret")
        .env("HOTSHEET_TERMINAL_ID", "synthetic-terminal")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(r#"{"hook_event_name":"PermissionRequest","session_id":"synthetic-session","tool_name":"Bash","tool_input":{"command":"fixture-action"}}"#)
        .assert()
        .success();

    let (route, secret, body) = server.join().unwrap();
    assert_eq!(route, "POST /permissions/ask HTTP/1.1");
    assert_eq!(secret, "synthetic-hook-secret");
    let request: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(request["terminal_id"], "synthetic-terminal");
    assert_eq!(request["action"], "fixture-action");
    assert_eq!(
        std::fs::read_to_string(worklist).unwrap(),
        "synthetic worklist sentinel\n"
    );
    assert!(!home.join("index").exists());
}

#[test]
fn hs2_93hxxn_hook_relay_reports_truncated_request_and_headers() {
    use std::io::Write;
    use std::net::{Shutdown, TcpListener, TcpStream};

    for (wire, expected) in [
        ("", "hook peer closed before the request line"),
        (
            "POST /synthetic HTTP/1.1\r\nContent-Length: 0\r\n",
            "hook peer closed before the end of its headers",
        ),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut peer = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        peer.write_all(wire.as_bytes()).unwrap();
        peer.shutdown(Shutdown::Write).unwrap();
        let failure = std::panic::catch_unwind(|| capture_one_request(listener))
            .expect_err("a truncated fixture request must fail");
        let message = failure
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| failure.downcast_ref::<String>().map(String::as_str))
            .expect("fixture error message");
        assert!(message.contains(expected), "{message}");
    }
}

#[test]
fn permission_hook_reports_interactive_question_lifecycle_to_terminal() {
    let home = tempfile::tempdir().unwrap();
    let hook = |input: &'static str| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || capture_one_request(listener));
        hook_cli()
            .env("HOTSHEET_HOME", home.path())
            .env_remove("HOTSHEET_PROJECT")
            .env("HOTSHEET_SERVER", &url)
            .env("HOTSHEET_SECRET", "terminal-secret")
            .env("HOTSHEET_TERMINAL_ID", "claude 7")
            .args(["permission-hook", "--agent", "claude"])
            .write_stdin(input)
            .assert()
            .success()
            .stdout(predicate::str::is_empty());
        server.join().unwrap()
    };
    let asked = hook(
        r#"{"hook_event_name":"PreToolUse","session_id":"s-1","tool_name":"AskUserQuestion","tool_use_id":"tool-1","tool_input":{"questions":[{"question":"Which direction?"}]}}"#,
    );
    assert_eq!(asked.0, "POST /terminals/claude%207/question HTTP/1.1");
    let body: serde_json::Value = serde_json::from_str(&asked.2).unwrap();
    assert_eq!(body["question"], "Which direction?");
    assert_eq!(body["tool_use_id"], "tool-1");
    assert_eq!(body["session_id"], "s-1");
    let resolved = hook(
        r#"{"hook_event_name":"PostToolUse","session_id":"s-1","tool_name":"AskUserQuestion","tool_use_id":"tool-1"}"#,
    );
    assert_eq!(
        resolved.0,
        "DELETE /terminals/claude%207/question?tool_use_id=tool-1&session_id=s-1 HTTP/1.1"
    );
}

#[test]
fn permission_hook_returns_all_browser_answers_to_claude() {
    use std::io::{BufRead, BufReader, Read, Write};

    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut paths = Vec::new();
        for index in 0..2 {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut path = String::new();
            reader.read_line(&mut path).unwrap();
            paths.push(path.trim().to_owned());
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let reply = if index == 0 {
                String::new()
            } else {
                r#"{"answers":{"First?":"A","Second?":"B, C"}}"#.to_owned()
            };
            let status = if index == 0 {
                "204 No Content"
            } else {
                "200 OK"
            };
            write!(reader.get_mut(), "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n{reply}", reply.len()).unwrap();
        }
        paths
    });
    let input = r#"{"hook_event_name":"PreToolUse","session_id":"s-1","tool_name":"AskUserQuestion","tool_use_id":"tool-1","tool_input":{"questions":[{"question":"First?"},{"question":"Second?","multiSelect":true}]}}"#;
    let output = hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env("HOTSHEET_SERVER", &url)
        .env("HOTSHEET_SECRET", "terminal-secret")
        .env("HOTSHEET_TERMINAL_ID", "claude-7")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(input)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let output: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(output["hookSpecificOutput"]["permissionDecision"], "allow");
    assert_eq!(
        output["hookSpecificOutput"]["updatedInput"]["answers"],
        serde_json::json!({"First?":"A","Second?":"B, C"})
    );
    assert_eq!(
        output["hookSpecificOutput"]["updatedInput"]["questions"],
        serde_json::from_str::<serde_json::Value>(input).unwrap()["tool_input"]["questions"]
    );
    let paths = server.join().unwrap();
    assert_eq!(paths[0], "POST /terminals/claude-7/question HTTP/1.1");
    assert_eq!(
        paths[1],
        "GET /terminals/claude-7/question?tool_use_id=tool-1&session_id=s-1&wait_ms=25000 HTTP/1.1"
    );
}

#[test]
fn permission_hook_reports_halted_and_resumed_sessions_to_its_terminal() {
    // HS2-HJ4D1H: StopFailure marks the hook's Hot Sheet terminal halted; UserPromptSubmit clears
    // it. Neither prints a decision, and outside a Hot Sheet terminal nothing is sent.
    let home = tempfile::tempdir().unwrap();
    let hook = |listener: std::net::TcpListener, input: &'static str, terminal: Option<&str>| {
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || capture_one_request(listener));
        let mut command = hook_cli();
        command
            .env("HOTSHEET_HOME", home.path())
            .env_remove("HOTSHEET_PROJECT")
            .env("HOTSHEET_SERVER", &url)
            .env("HOTSHEET_SECRET", "terminal-secret")
            .args(["permission-hook", "--agent", "claude"])
            .write_stdin(input);
        match terminal {
            Some(id) => command.env("HOTSHEET_TERMINAL_ID", id),
            None => command.env_remove("HOTSHEET_TERMINAL_ID"),
        };
        let output = command.assert().success().get_output().stdout.clone();
        assert!(output.is_empty(), "session events print no decision");
        server
    };
    let halted = hook(
        std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
        r#"{"hook_event_name":"StopFailure","session_id":"s-1","error_type":"overloaded","error_message":"Selected model is at capacity. Please try a different model."}"#,
        Some("term 7"),
    )
    .join()
    .unwrap();
    assert_eq!(halted.0, "POST /terminals/term%207/halt HTTP/1.1");
    assert_eq!(halted.1, "terminal-secret");
    let body: serde_json::Value = serde_json::from_str(&halted.2).unwrap();
    assert_eq!(body["error_type"], "overloaded");
    assert_eq!(
        body["message"],
        "Selected model is at capacity. Please try a different model."
    );
    assert_eq!(body["agent"], "claude");

    let resumed = hook(
        std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
        r#"{"hook_event_name":"UserPromptSubmit","session_id":"s-1","prompt":"try again"}"#,
        Some("term 7"),
    )
    .join()
    .unwrap();
    assert_eq!(resumed.0, "DELETE /terminals/term%207/halt HTTP/1.1");

    let completed = hook(
        std::net::TcpListener::bind("127.0.0.1:0").unwrap(),
        r#"{"hook_event_name":"Stop","session_id":"s-1","last_assistant_message":"Done."}"#,
        Some("term 7"),
    )
    .join()
    .unwrap();
    assert_eq!(completed.0, "DELETE /terminals/term%207/halt HTTP/1.1");

    // No Hot Sheet terminal: the hook exits quietly and the listener never hears from it.
    let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    quiet.set_nonblocking(true).unwrap();
    let url = format!("http://{}", quiet.local_addr().unwrap());
    hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_PROJECT")
        .env_remove("HOTSHEET_TERMINAL_ID")
        .env("HOTSHEET_SERVER", &url)
        .env("HOTSHEET_SECRET", "terminal-secret")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(r#"{"hook_event_name":"StopFailure","error_type":"overloaded"}"#)
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    assert!(
        quiet.accept().is_err(),
        "no request without HOTSHEET_TERMINAL_ID"
    );
}

#[test]
fn permission_hook_reports_claude_turn_boundaries_without_prompt_content() {
    let home = tempfile::tempdir().unwrap();
    for (event, expected) in [("UserPromptSubmit", "start"), ("Stop", "stop")] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            (0..2)
                .map(|_| capture_one_request(listener.try_clone().unwrap()))
                .collect::<Vec<_>>()
        });
        let input = serde_json::json!({
            "hook_event_name": event,
            "session_id": "native-session",
            "transcript_path": "/tmp/projects/fixture/native-session.jsonl",
            "prompt": "private prompt text"
        });
        hook_cli()
            .env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_TERMINAL_ID", "claude-7")
            .env("HOTSHEET_SERVER", &url)
            .env("HOTSHEET_SECRET", "terminal-secret")
            .args(["permission-hook", "--agent", "claude"])
            .write_stdin(input.to_string())
            .assert()
            .success()
            .stdout(predicate::str::is_empty());
        let requests = server.join().unwrap();
        assert_eq!(
            requests[0].0,
            "POST /terminals/claude-7/claude-turn HTTP/1.1"
        );
        assert_eq!(requests[1].0, "DELETE /terminals/claude-7/halt HTTP/1.1");
        let body: serde_json::Value = serde_json::from_str(&requests[0].2).unwrap();
        assert_eq!(body["event"], expected);
        assert_eq!(body["session_id"], "native-session");
        assert_eq!(
            body["transcript_path"],
            "/tmp/projects/fixture/native-session.jsonl"
        );
        assert!(!requests[0].2.contains("private prompt text"));
    }
}

/// HS2-5YCGH5: an interactive Claude session's tool call in a Hot Sheet terminal is reported to
/// the server's activity ingest as one request carrying only the tool, command, and path, never
/// the file contents; the hook prints no decision, so Claude's own flow is untouched.
#[test]
fn hs2_5ycgh5_permission_hook_reports_claude_tool_activity_without_file_contents() {
    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || capture_one_request(listener));
    let input = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "session_id": "native-session",
        "tool_name": "Write",
        "tool_input": { "file_path": "src/notes.md", "content": "private file body" },
        "transcript_path": "/tmp/projects/fixture/native-session.jsonl"
    });
    hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env("HOTSHEET_TERMINAL_ID", "claude-7")
        .env("HOTSHEET_SERVER", &url)
        .env("HOTSHEET_SECRET", "terminal-secret")
        .env_remove("HOTSHEET_CLAUDE_PRETOOLUSE")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(input.to_string())
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let (line, secret, body) = server.join().unwrap();
    assert_eq!(line, "POST /terminals/claude-7/claude-activity HTTP/1.1");
    assert_eq!(secret, "terminal-secret");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["session_id"], "native-session");
    assert_eq!(body["hook"]["tool_name"], "Write");
    assert_eq!(
        body["hook"]["tool_input"],
        serde_json::json!({ "file_path": "src/notes.md" })
    );
    assert!(!body.to_string().contains("private file body"));
}

/// HS2-X0ZSZ8: a Claude session started outside any Hot Sheet terminal inherits no server
/// route. Its subagent hooks still reach the running machine host, found through the host's
/// instance record, and send only identifiers. Inside a Hot Sheet terminal the server already
/// follows the subagent transcripts, so the hook sends nothing for them.
#[test]
fn hs2_x0zsz8_external_claude_subagent_hooks_report_progress_to_the_machine_host() {
    let home = tempfile::tempdir().unwrap();
    let anchor = hotsheet_cli::external_launch::machine_host_store(home.path());
    std::fs::create_dir_all(&anchor).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let instance = hotsheet_cli::external_launch::instance_path(home.path(), &anchor);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        &instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": url,
            "secret": "machine-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&anchor).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let stop = serde_json::json!({
        "session_id": "external-session",
        "transcript_path": "/tmp/projects/fixture/external-session.jsonl",
        "cwd": "/work/app",
        "permission_mode": "default",
        "hook_event_name": "SubagentStop",
        "stop_hook_active": false,
        "agent_id": "def456",
        "agent_type": "Explore",
        "agent_transcript_path": "/tmp/projects/fixture/external-session/subagents/agent-def456.jsonl",
        "last_assistant_message": "private subagent summary",
    });
    let server = std::thread::spawn({
        let listener = listener.try_clone().unwrap();
        move || capture_one_request(listener)
    });
    hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(stop.to_string())
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let (line, secret, body) = server.join().unwrap();
    assert_eq!(line, "POST /ai-hooks/subagent-progress HTTP/1.1");
    assert_eq!(secret, "machine-secret");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "event": "stop", "session_id": "external-session", "cwd": "/work/app",
            "agent_id": "def456", "agent_type": "Explore",
        })
    );

    // In a Hot Sheet terminal the same hook stays silent: nothing reaches any server.
    hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env("HOTSHEET_TERMINAL_ID", "claude-9")
        .env("HOTSHEET_SERVER", &url)
        .env("HOTSHEET_SECRET", "terminal-secret")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(stop.to_string())
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    listener.set_nonblocking(true).unwrap();
    assert_eq!(
        listener.accept().map(|_| ()).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock,
        "a terminal session's subagent hook sends nothing"
    );
}

/// HS2-SSMDQ1: a restarted server answers a turn report with "not connected". The hook then
/// re-sends its SessionStart connection report and retries the boundary once, so a Claude
/// session that began before the restart keeps recording usage.
#[test]
fn hs2_ssmdq1_permission_hook_reconnects_a_session_the_server_forgot_and_retries() {
    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let refused = r#"{"error":"Claude terminal session not connected","code":"claude_session_not_connected"}"#;
        let mut requests = vec![capture_one_request_replying(
            listener.try_clone().unwrap(),
            &format!(
                "HTTP/1.1 409 Conflict\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{refused}",
                refused.len()
            ),
        )];
        requests.extend((0..3).map(|_| capture_one_request(listener.try_clone().unwrap())));
        requests
    });
    let input = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "session_id": "native-session",
        "transcript_path": "/tmp/projects/fixture/native-session.jsonl",
        "prompt": "private prompt text"
    });
    hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_PROJECT")
        .env("HOTSHEET_TERMINAL_ID", "claude-8")
        .env("HOTSHEET_SERVER", &url)
        .env("HOTSHEET_SECRET", "terminal-secret")
        .env_remove("CLAUDE_CODE_MESSAGING_SOCKET")
        .env_remove("CLAUDE_CODE_MESSAGING_TOKEN")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(input.to_string())
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let requests = server.join().unwrap();
    let lines: Vec<&str> = requests.iter().map(|request| request.0.as_str()).collect();
    assert_eq!(
        lines,
        [
            "POST /terminals/claude-8/claude-turn HTTP/1.1",
            "POST /terminals/claude-8/ai-connection HTTP/1.1",
            "POST /terminals/claude-8/claude-turn HTTP/1.1",
            "DELETE /terminals/claude-8/halt HTTP/1.1",
        ]
    );
    let connection: serde_json::Value = serde_json::from_str(&requests[1].2).unwrap();
    assert_eq!(connection["agent"], "claude");
    assert_eq!(connection["session_id"], "native-session");
    assert_eq!(requests[0].2, requests[2].2, "the same boundary is retried");
    assert!(
        requests
            .iter()
            .all(|request| !request.2.contains("private prompt text"))
    );
}

#[test]
fn permission_hook_reports_session_start_and_end_as_the_terminals_ai_connection() {
    // HS2-EV1XK3: a Codex (or Claude) session that starts with Hot Sheet's hooks trusted reports
    // its terminal connected; SessionEnd disconnects it. Neither prints anything, because a
    // SessionStart hook's output would otherwise become model context.
    let home = tempfile::tempdir().unwrap();
    let hook_in = |input: &'static str, codex_home: Option<&str>| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || capture_one_request(listener));
        let mut cmd = hook_cli();
        match codex_home {
            Some(path) => cmd.env("CODEX_HOME", path),
            None => cmd.env_remove("CODEX_HOME"),
        };
        cmd.env("HOTSHEET_HOME", home.path())
            .env_remove("HOTSHEET_PROJECT")
            .env("HOTSHEET_SERVER", &url)
            .env("HOTSHEET_SECRET", "terminal-secret")
            .env("HOTSHEET_TERMINAL_ID", "codex-7")
            .env_remove("CLAUDE_CODE_MESSAGING_SOCKET")
            .env_remove("CLAUDE_CODE_MESSAGING_TOKEN")
            .args(["permission-hook", "--agent", "codex"])
            .write_stdin(input)
            .assert()
            .success()
            .stdout(predicate::str::is_empty());
        server.join().unwrap()
    };
    let hook = |input: &'static str| hook_in(input, None);
    let started =
        hook(r#"{"hook_event_name":"SessionStart","session_id":"s-1","source":"startup"}"#);
    assert_eq!(started.0, "POST /terminals/codex-7/ai-connection HTTP/1.1");
    assert_eq!(started.1, "terminal-secret");
    let body: serde_json::Value = serde_json::from_str(&started.2).unwrap();
    assert_eq!(body["agent"], "codex");
    assert_eq!(body["session_id"], "s-1");
    // HS2-FKM97G: the default home is reported as absent; an explicit one is passed on so the
    // server can `codex queue` into the same per-home message queue.
    assert!(body["codex_home"].is_null());
    let homed = hook_in(
        r#"{"hook_event_name":"SessionStart","session_id":"s-2","source":"startup"}"#,
        Some("/tmp/codex-home"),
    );
    let body: serde_json::Value = serde_json::from_str(&homed.2).unwrap();
    assert_eq!(body["codex_home"], "/tmp/codex-home");
    assert!(
        body.get("messaging_socket").is_none(),
        "no inbox outside Claude"
    );
    let ended = hook(r#"{"hook_event_name":"SessionEnd","session_id":"s-1","reason":"exit"}"#);
    assert_eq!(
        ended.0,
        "DELETE /terminals/codex-7/ai-connection?session_id=s-1 HTTP/1.1"
    );
}

/// HS2-4J7WCV: run the real `hotsheet-cli permission-hook --agent codex` the way Codex does,
/// through `sh -c` under a fake `codex` whose arguments are `codex_args`, with a Hot Sheet
/// terminal's identity in its environment. Returns the request the hook sent.
#[cfg(unix)]
fn codex_hook_under(codex_args: &[&str], input: &str) -> (String, String, String) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || capture_one_request(listener));
    let output = run_codex_hook(codex_args, &url, input);
    assert!(output.status.success());
    server.join().unwrap()
}

/// Run the hook through `sh -c` under a fake `codex <codex_args>` whose environment names
/// terminal `codex-tab-a` and the route `url` (HS2-4J7WCV).
#[cfg(unix)]
fn run_codex_hook(codex_args: &[&str], url: &str, input: &str) -> std::process::Output {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let codex = bin.path().join("codex");
    // The compound script keeps the wrapper shell alive (no exec of a lone command), so the
    // hook's parent is a shell whose own arguments name `--agent codex`, as under Codex.
    std::fs::write(
        &codex,
        "#!/bin/sh\n/bin/sh -c \"\\\"$HOOK\\\" permission-hook --agent codex; exit \\$?\"\nexit $?\n",
    )
    .unwrap();
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut command = std::process::Command::new(&codex);
    for name in INHERITED_HOOK_SESSION_ENV {
        command.env_remove(name);
    }
    let mut child = command
        .current_dir(home.path())
        .args(codex_args)
        .env("HOOK", workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        // What a daemon started from the first Codex tab would carry.
        .env("HOTSHEET_SERVER", url)
        .env("HOTSHEET_SECRET", "first-tab-secret")
        .env("HOTSHEET_TERMINAL_ID", "codex-tab-a")
        .env("HOTSHEET_AGENT", "codex")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[cfg(unix)]
#[test]
fn hs2_4j7wcv_a_codex_hook_under_the_shared_app_server_reports_no_terminal() {
    let ask = r#"{"hook_event_name":"PermissionRequest","session_id":"s-daemon","tool_name":"Bash","tool_input":{"command":"git push"}}"#;
    let daemon = ["app-server", "--listen", "unix://", "--managed-daemon"];
    let (route, secret, body) = codex_hook_under(&daemon, ask);
    assert_eq!(route.trim_end(), "POST /permissions/ask HTTP/1.1");
    assert_eq!(secret, "first-tab-secret");
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    // The prompt still reaches Hot Sheet, but pinned to no tab rather than the one that
    // started the daemon.
    assert!(body["terminal_id"].is_null(), "{body}");
    assert_eq!(body["agent"], "codex");
    assert_eq!(body["action"], "git push");

    // Hot Sheet's own launches (`--no-daemon`, with or without an effort) host the session in
    // the TUI, so the hook's terminal is the tab's own.
    for tui in [
        &["--no-daemon"][..],
        &[
            "--no-daemon",
            "--model",
            "gpt-6-astra",
            "--config",
            "model_reasoning_effort=\"high\"",
        ][..],
    ] {
        let (route, _, body) = codex_hook_under(tui, ask);
        assert_eq!(route.trim_end(), "POST /permissions/ask HTTP/1.1");
        let body: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["terminal_id"], "codex-tab-a", "{tui:?}");
    }

    // SessionStart under the TUI connects the tab (the daemon case is the next test).
    let start = r#"{"hook_event_name":"SessionStart","session_id":"s-1","source":"startup"}"#;
    let (route, _, _) = codex_hook_under(&["--no-daemon"], start);
    assert_eq!(
        route.trim_end(),
        "POST /terminals/codex-tab-a/ai-connection HTTP/1.1"
    );
}

/// HS2-4J7WCV: a daemon-hosted SessionStart sends nothing at all, so a listener that never
/// answers is never contacted and the hook still exits at once.
#[cfg(unix)]
#[test]
fn hs2_4j7wcv_a_daemon_hosted_codex_session_start_reports_nothing() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let output = run_codex_hook(
        &["app-server", "--managed-daemon"],
        &url,
        r#"{"hook_event_name":"SessionStart","session_id":"s-1","source":"startup"}"#,
    );
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    // The hook has exited; any connection it made would be queued on the listener.
    assert_eq!(
        listener.accept().map_err(|error| error.kind()).err(),
        Some(std::io::ErrorKind::WouldBlock),
        "a daemon-hosted SessionStart must not report a terminal"
    );
}

#[test]
fn claude_session_start_reports_its_inbox_socket_token_and_version() {
    // HS2-M15CHN: Claude exports its per-session inbox to hooks; SessionStart forwards the
    // socket, token, and Claude version so the server can message the session later.
    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || capture_one_request(listener));
    hook_cli()
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_PROJECT")
        .env("HOTSHEET_SERVER", &url)
        .env("HOTSHEET_SECRET", "terminal-secret")
        .env("HOTSHEET_TERMINAL_ID", "claude-3")
        .env("CLAUDE_CODE_MESSAGING_SOCKET", "/tmp/cc-socks/42.sock")
        .env("CLAUDE_CODE_MESSAGING_TOKEN", "inbox-token")
        .env("AI_AGENT", "claude-code_2-1-302_harness")
        .env_remove("CLAUDE_CODE_EXECPATH")
        .args(["permission-hook", "--agent", "claude"])
        .write_stdin(r#"{"hook_event_name":"SessionStart","session_id":"s-9","source":"startup"}"#)
        .assert()
        .success()
        .stdout(predicate::str::is_empty());
    let started = server.join().unwrap();
    assert_eq!(started.0, "POST /terminals/claude-3/ai-connection HTTP/1.1");
    let body: serde_json::Value = serde_json::from_str(&started.2).unwrap();
    assert_eq!(body["agent"], "claude");
    assert_eq!(body["messaging_socket"], "/tmp/cc-socks/42.sock");
    assert_eq!(body["messaging_token"], "inbox-token");
    assert_eq!(body["tool_version"], "2.1.302");
}

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

fn hs(dir: &Path) -> Command {
    static HOME: OnceLock<std::path::PathBuf> = OnceLock::new();
    // HS2-RMHAJR: removed when the test process exits.
    let home = HOME.get_or_init(|| process_home::process_home("hotsheet-cli-tests-"));
    let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
    // An ambient actor role (HS2-RD4M29) must not change unrelated tests' behavior.
    cmd.arg("--test-fixture-credentials")
        .env("HOTSHEET_HOME", home)
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .arg("-C")
        .arg(dir);
    cmd
}

/// HS2-RMHAJR: one ordinary CLI command through [`hs`], run alone in a child process by
/// [`hs2_rmhajr_a_test_process_removes_its_cli_home_at_exit`].
#[test]
fn hs2_rmhajr_probe_runs_one_cli_command() {
    let root = tempfile::tempdir().unwrap();
    hs(root.path()).arg("init").assert().success();
}

/// HS2-RMHAJR: a test process leaves no `hotsheet-cli-tests-<pid>` home behind, and a stale
/// one from a killed process is swept while a fresh one is kept.
#[cfg(unix)]
#[test]
fn hs2_rmhajr_a_test_process_removes_its_cli_home_at_exit() {
    let temp = tempfile::tempdir().unwrap();
    let homes = || {
        std::fs::read_dir(temp.path())
            .unwrap()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("hotsheet-cli-tests-")
            })
            .count()
    };
    let probe = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "hs2_rmhajr_probe_runs_one_cli_command",
            "--test-threads",
            "1",
        ])
        .env("TMPDIR", temp.path())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&probe.stdout);
    assert!(
        probe.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&probe.stderr)
    );
    assert!(stdout.contains("1 passed"), "the probe ran: {stdout}");
    assert_eq!(homes(), 0, "the probe's home was removed at exit");

    let stale = temp.path().join("hotsheet-cli-tests-1");
    let fresh = temp.path().join("hotsheet-cli-tests-2");
    let other = temp.path().join("hotsheet-cli-tests-keep");
    for dir in [&stale, &fresh, &other] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let later = std::time::SystemTime::now() + process_home::STALE_AFTER;
    std::fs::File::open(&fresh)
        .unwrap()
        .set_modified(later)
        .unwrap();
    process_home::sweep_stale(temp.path(), "hotsheet-cli-tests-", later);
    assert!(!stale.exists(), "a home older than the bound is swept");
    assert!(fresh.exists(), "a recent home is kept");
    assert!(other.exists(), "only <prefix><pid> names are touched");
}

/// HS2-AFV7BN: a process whose pid was used by an earlier, killed test process starts
/// from an empty home, so that process's machine provider registry cannot add a second
/// connection to `providers_reports_default_git_connection_and_capabilities`.
#[test]
fn hs2_afv7bn_a_reused_pid_starts_from_an_empty_home() {
    let temp = tempfile::tempdir().unwrap();
    let leftover = temp.path().join("hotsheet-cli-tests-4242");
    std::fs::create_dir_all(leftover.join("stores")).unwrap();
    std::fs::write(leftover.join("providers.json"), "{}\n").unwrap();

    let home = process_home::fresh_home(temp.path(), "hotsheet-cli-tests-", 4242);

    assert_eq!(home, leftover);
    assert!(home.is_dir());
    assert_eq!(
        std::fs::read_dir(&home).unwrap().count(),
        0,
        "nothing inherited"
    );
    let created = process_home::fresh_home(temp.path(), "hotsheet-cli-tests-", 4243);
    assert!(created.is_dir(), "a new pid's home is created");
}

#[test]
fn hs2_sfvwn5_synthetic_credentials_persist_between_cli_processes() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    hs(root.path())
        .env("HOTSHEET_HOME", &home)
        .args(["key", "set", "synthetic-fixture"])
        .write_stdin("synthetic-fixture-value\n")
        .assert()
        .success();
    hs(root.path())
        .env("HOTSHEET_HOME", &home)
        .args(["key", "get", "synthetic-fixture"])
        .assert()
        .success()
        .stdout("synthetic-fixture-value\n");
    // The native master was written through the synthetic port, never an OS credential API.
    let native = home.join("test-native-credentials");
    let values = std::fs::read_dir(native)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(
        values
            .iter()
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
    );
    let other_home = root.path().join("other-home");
    hs(root.path())
        .env("HOTSHEET_HOME", other_home)
        .args(["key", "get", "synthetic-fixture"])
        .assert()
        .failure();
    hs(root.path())
        .env("HOTSHEET_HOME", &home)
        .args(["key", "delete", "synthetic-fixture"])
        .assert()
        .success();
    hs(root.path())
        .env("HOTSHEET_HOME", &home)
        .args(["key", "get", "synthetic-fixture"])
        .assert()
        .failure();
}

/// Read one complete HTTP/1.1 request (headers plus a `Content-Length` body) from a fake
/// server's accepted connection.
///
/// `ureq` writes the request prelude and the body in separate `write` calls, so a single
/// `read` can return only the headers under load (HS2-AR3X0E). Asserting on that partial
/// request panics the fake-server thread, and closing a socket with unread body bytes
/// resets the client's connection; both made device sign-in tests flaky.
fn read_http_request(stream: &mut std::net::TcpStream) -> String {
    use std::io::Read;
    // HS2-9EDKDQ: macOS accepted sockets inherit a nonblocking listener's mode (as in
    // HS2-013E3P); a read before the client's bytes arrive would fail with WouldBlock.
    stream.set_nonblocking(false).unwrap();
    let mut buf = [0; 4096];
    let mut request = Vec::new();
    loop {
        if let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&request[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            if request.len() >= header_end + 4 + content_length {
                return String::from_utf8_lossy(&request).into_owned();
            }
        }
        let n = stream.read(&mut buf).unwrap();
        assert!(
            n > 0,
            "client closed before sending a complete request: {}",
            String::from_utf8_lossy(&request)
        );
        request.extend_from_slice(&buf[..n]);
    }
}

/// HS2-8XXZBV: with no server, direct CLI writes and external file changes reach the
/// machine-local persistent index incrementally on the next indexed read, and a corrupt
/// index file is rebuilt from the authoritative ticket files.
#[test]
fn hs2_8xxzbv_serverless_cli_keeps_the_persistent_index_current() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = || {
        let mut command = hs(root);
        command.env("HOTSHEET_HOME", home.path());
        command
    };
    let listed = || {
        String::from_utf8(
            cli()
                .args(["ls"])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )
        .unwrap()
    };
    cli().args(["init", "--prefix", "HS"]).assert().success();
    let created = |title: &str| {
        let out = cli().args(["new", "--title", title]).assert().success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        let slug = stdout.split_whitespace().nth(1).unwrap().to_string();
        let file = stdout
            .split_once('(')
            .and_then(|(_, rest)| rest.trim().strip_suffix(')'))
            .map(std::path::PathBuf::from)
            .unwrap();
        (
            slug,
            if file.is_absolute() {
                file
            } else {
                root.join(file)
            },
        )
    };

    // Create: the index picks up both new tickets.
    let (first, _) = created("Synthetic first ticket");
    let (second, second_file) = created("Synthetic second ticket");
    let index_path = hotsheet_index::default_index_path(
        home.path(),
        hotsheet_ticketing::FsStore::open(root).unwrap().root(),
    )
    .unwrap();
    let after_create = listed();
    assert!(
        after_create.contains(&first) && after_create.contains(&second),
        "{after_create}"
    );
    assert!(
        index_path.exists(),
        "the serverless read wrote the persistent index"
    );

    // A CLI edit, then slug resolution and `ls` read the new title.
    cli()
        .args(["edit", &first, "--title", "Synthetic renamed ticket"])
        .assert()
        .success();
    assert!(listed().contains("Synthetic renamed ticket"));
    cli()
        .args(["show", &first])
        .assert()
        .success()
        .stdout(predicates::str::contains("Synthetic renamed ticket"));

    // An external edit the CLI never saw is reconciled from the file.
    let text = std::fs::read_to_string(&second_file).unwrap();
    assert!(text.contains("Synthetic second ticket"), "{text}");
    std::fs::write(
        &second_file,
        text.replace("Synthetic second ticket", "Synthetic external edit"),
    )
    .unwrap();
    let after_external = listed();
    assert!(
        after_external.contains("Synthetic external edit"),
        "{after_external}"
    );
    assert!(
        !after_external.contains("Synthetic second ticket"),
        "{after_external}"
    );

    // An external deletion drops the row.
    std::fs::remove_file(&second_file).unwrap();
    let after_delete = listed();
    assert!(!after_delete.contains(&second), "{after_delete}");
    assert!(after_delete.contains(&first), "{after_delete}");

    // A corrupt index file is rebuilt from the ticket files, not trusted or fatal.
    std::fs::write(&index_path, b"not a sqlite database").unwrap();
    let after_corrupt = listed();
    assert!(
        after_corrupt.contains("Synthetic renamed ticket"),
        "{after_corrupt}"
    );
    assert!(!after_corrupt.contains(&second), "{after_corrupt}");
    assert_ne!(
        std::fs::read(&index_path).unwrap(),
        b"not a sqlite database"
    );
}

/// HS2-D33WPH: `digest` reads a window through the real binary as text or JSON, an empty
/// window says so, and bad bounds are refused.
#[test]
fn hs2_d33wph_digest_cli_reports_a_window() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    hs(root).args(["init", "--prefix", "HS"]).assert().success();
    let task = new_ticket(root, "Synthetic digest task");
    let bug = String::from_utf8(
        hs(root)
            .args([
                "new",
                "--title",
                "Synthetic digest bug",
                "--category",
                "bug",
            ])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();
    let bug = bug.split_whitespace().nth(1).unwrap().to_string();
    hs(root)
        .args(["edit", &task, "--status", "completed", "--no-commit"])
        .assert()
        .success();
    let json: serde_json::Value = serde_json::from_slice(
        &hs(root)
            .args(["digest", "--since", "1h", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();
    assert_eq!(json["created_count"], 2);
    assert_eq!(json["completed"][0]["slug"], task.as_str());
    assert_eq!(json["new_bugs"][0]["slug"], bug.as_str());
    hs(root)
        .args(["digest", "--since", "1h"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Completed (1)"))
        .stdout(predicates::str::contains("New bugs (1)"));
    hs(root)
        .args(["digest", "--since", "2020-01-01", "--until", "2020-01-02"])
        .assert()
        .success()
        .stdout(predicates::str::contains(
            "Nothing happened in this window.",
        ));
    for args in [
        ["digest", "--since", "0h"].as_slice(),
        ["digest", "--since", "yesterday"].as_slice(),
        ["digest", "--since", "2020-01-02", "--until", "2020-01-01"].as_slice(),
    ] {
        hs(root).args(args).assert().failure();
    }
}

/// HS2-JK134R: `digest` lists every option of every answered question, and the finished main
/// CI runs that a checkout linking the store reported, read from the machine-local CI status
/// cache. Without a cache it lists none. Synthetic data only.
#[test]
fn hs2_jk134r_digest_cli_lists_every_answer_and_main_ci() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("store");
    let home = dir.path().join("machine");
    let code = dir.path().join("code");
    std::fs::create_dir_all(&code).unwrap();
    let cli = || {
        let mut cmd = hs(&root);
        cmd.env("HOTSHEET_HOME", &home);
        cmd
    };
    cli().args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(&root, "Synthetic digest question");
    cli()
        .args([
            "edit",
            &slug,
            "--note",
            "FEEDBACK NEEDED: two synthetic questions",
        ])
        .assert()
        .success();
    // `show` prints the ticket file; the request is the last note, named in its marker.
    let shown = String::from_utf8(
        cli()
            .args(["show", &slug])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();
    let request = shown
        .lines()
        .filter_map(|line| line.strip_prefix("<!-- hotsheet:note:begin "))
        .rfind(|rest| !rest.contains("kind: activity"))
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap()
        .to_owned();
    cli()
        .args([
            "edit",
            &slug,
            "--note",
            "**Synthetic first?**\n- **Yes.** Because.\n\n**Synthetic second?**\n- X\n- Y",
            "--response-to",
            &request,
        ])
        .assert()
        .success();
    let digest_json = || -> serde_json::Value {
        serde_json::from_slice(
            &cli()
                .args(["digest", "--since", "1h", "--json"])
                .assert()
                .success()
                .get_output()
                .stdout
                .clone(),
        )
        .unwrap()
    };
    let json = digest_json();
    let answers = &json["decisions"][0]["answers"];
    assert_eq!(json["decisions"][0]["choice"], "Yes.");
    assert_eq!(answers[0]["question"], "Synthetic first?");
    assert_eq!(answers[1]["options"], serde_json::json!(["X", "Y"]));
    assert_eq!(json["main_ci"], serde_json::json!([]), "no cache, no runs");

    // A checkout links the store and the server cached its runs.
    let checkout =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&code, Some("Synthetic"), None, vec![root.clone()])
            .unwrap();
    let now_ms = (time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000) as i64;
    let cached = |status: &str, branch: &str, workflow: &str, finished: i64| {
        serde_json::json!({
            "status": status, "branch": branch, "sha": "0123456789abcdef",
            "run_url": null, "workflow": workflow, "started_at_ms": finished - 1,
            "finished_at_ms": finished, "reported_at_ms": finished,
            "verification": "verified",
        })
    };
    std::fs::write(
        home.join("ci-status.json"),
        serde_json::to_vec(&serde_json::json!({
            "version": 2,
            "checkouts": {
                checkout.id.clone(): [
                    cached("failure", "main", "CI", now_ms - 60_000),
                    cached("success", "feature", "CI", now_ms - 60_000),
                    cached("success", "main", "Old", now_ms - 7_200_000),
                ],
                "another-checkout": [cached("success", "main", "CI", now_ms - 60_000)],
            },
        }))
        .unwrap(),
    )
    .unwrap();
    let json = digest_json();
    let runs = json["main_ci"].as_array().unwrap();
    assert_eq!(runs.len(), 1, "{json}");
    assert_eq!(runs[0]["status"], "failure");
    assert_eq!(runs[0]["workflow"], "CI");
    cli()
        .args(["digest", "--since", "1h"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Decisions (1)"))
        .stdout(predicates::str::contains("  Synthetic second? X; Y"))
        .stdout(predicates::str::contains("Main CI (1)"))
        .stdout(predicates::str::contains(
            "- CI on main failed for 0123456789",
        ));
}

/// Create a ticket and return its slug (parsed from `Created <slug> (<path>)`).
fn new_ticket(dir: &Path, title: &str) -> String {
    let out = hs(dir).args(["new", "--title", title]).assert().success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    stdout.split_whitespace().nth(1).unwrap().to_string()
}

#[test]
fn concurrent_edits_retry_external_git_locks_without_losing_history() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    hs(root).args(["init", "--prefix", "HS"]).assert().success();
    let slugs: Vec<_> = (0..4)
        .map(|index| new_ticket(root, &format!("Before {index}")))
        .collect();
    let lock = root.join(".git/index.lock");
    std::fs::write(&lock, "another process owns this lock").unwrap();
    std::thread::scope(|scope| {
        let workers: Vec<_> = slugs
            .iter()
            .enumerate()
            .map(|(index, slug)| {
                scope.spawn(move || {
                    hs(root)
                        .args(["edit", slug, "--title", &format!("After {index}")])
                        .assert()
                        .success()
                        .stderr(predicate::str::contains("autocommit failed").not());
                })
            })
            .collect();
        // HS2-P2178F: each writer's lock-retry budget is bounded (about 4.4 s of backoff,
        // `retry_autocommit`), and it starts the moment that writer's edit lands. Holding
        // the external lock until *every* worker has written made the test depend on
        // process-start skew: under a loaded suite one CLI process can start several
        // seconds after the others, exhausting the earliest writer's budget (reproduced by
        // delaying one worker 7 s: "autocommit failed ... index.lock: File exists"). Hold
        // the lock only until all writes land or HOLD after the first one, so the external
        // lock outlives no writer's budget however skewed the starts are.
        const HOLD: std::time::Duration = std::time::Duration::from_millis(1500);
        let store = hotsheet_ticketing::FsStore::open(root).unwrap();
        let no_write_deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut first_write = None;
        loop {
            let written = store
                .list_tickets()
                .unwrap()
                .iter()
                .filter(|ticket| ticket.title.starts_with("After "))
                .count();
            if written > 0 {
                let first = *first_write.get_or_insert_with(std::time::Instant::now);
                if written == slugs.len() || first.elapsed() >= HOLD {
                    break;
                }
            }
            assert!(
                std::time::Instant::now() < no_write_deadline,
                "no ticket write landed while the external lock was held"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        // At least one durable edit preceded its commit retries; no writer removes another
        // process's lock. Only this test, its owner, releases it.
        assert_eq!(
            std::fs::read_to_string(&lock).unwrap(),
            "another process owns this lock"
        );
        std::fs::remove_file(&lock).unwrap();
        for worker in workers {
            worker.join().unwrap();
        }
    });
    let store = hotsheet_ticketing::FsStore::open(root).unwrap();
    assert!(
        store
            .list_tickets()
            .unwrap()
            .iter()
            .all(|ticket| ticket.title.starts_with("After ")),
        "every edit is durable once its writer exits"
    );
    let status = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(status.status.success());
    if !status.stdout.is_empty() {
        let diff = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(root)
            .args(["diff", "--", "tickets"])
            .output()
            .unwrap();
        let staged = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(root)
            .args(["diff", "--cached", "--", "tickets"])
            .output()
            .unwrap();
        panic!(
            "git status:\n{}\nworktree vs index:\n{}\nindex vs HEAD:\n{}",
            String::from_utf8_lossy(&status.stdout),
            String::from_utf8_lossy(&diff.stdout),
            String::from_utf8_lossy(&staged.stdout)
        );
    }
    let history = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(root)
        .args(["log", "--format=%s", "-4"])
        .output()
        .unwrap();
    assert!(history.status.success());
    let subjects = String::from_utf8(history.stdout).unwrap();
    for slug in slugs {
        assert!(
            subjects.contains(&slug),
            "missing commit for {slug}: {subjects}"
        );
    }
}

#[test]
fn exhausted_git_lock_retries_preserve_the_edit_and_external_lock() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    hs(root).args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(root, "Before persistent lock");
    let lock = root.join(".git/index.lock");
    std::fs::write(&lock, "external owner").unwrap();
    hs(root)
        .args(["edit", &slug, "--title", "Durable despite lock"])
        .assert()
        .success()
        .stderr(predicate::str::contains("autocommit failed"));
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), "external owner");
    let store = hotsheet_ticketing::FsStore::open(root).unwrap();
    assert_eq!(
        store.list_tickets().unwrap()[0].title,
        "Durable despite lock"
    );
    std::fs::remove_file(lock).unwrap();
    hs(root)
        .args(["edit", &slug, "--title", "Recovery commits pending edit"])
        .assert()
        .success()
        .stderr(predicate::str::contains("autocommit failed").not());
    let status = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(root)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert!(
        status.stdout.is_empty(),
        "the recovered edit must leave a clean store"
    );
}

#[test]
fn trash_restore_and_purge_have_headless_cli_parity() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(p, "Recoverable");
    hs(p)
        .args(["edit", &slug, "--status", "started"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--status", "deleted"])
        .assert()
        .success();

    hs(p)
        .args(["restore", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Restored {slug} to started"
        )));
    hs(p)
        .args(["restore", &slug])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "only a ticket in Trash can be restored",
        ));

    // Nothing is past the default 30-day retention yet.
    hs(p)
        .args(["edit", &slug, "--status", "deleted"])
        .assert()
        .success();
    hs(p)
        .args(["purge-trash"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Trash has no tickets deleted 30+ days ago",
        ));
    hs(p).args(["show", &slug]).assert().success();

    hs(p)
        .args([
            "settings",
            "set",
            "trash_cleanup_days",
            "7",
            "--scope",
            "shared",
        ])
        .assert()
        .success();
    hs(p)
        .args(["purge-trash"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Trash has no tickets deleted 7+ days ago",
        ));
    hs(p)
        .args([
            "settings",
            "set",
            "trash_cleanup_days",
            "0",
            "--scope",
            "shared",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "must be a positive whole number of days",
        ));

    // --dry-run previews the same selection without removing anything (HS2-1APM9K).
    hs(p)
        .args(["purge-trash", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Would purge 0 Trash ticket(s) deleted 7+ days ago",
        ));
    hs(p)
        .args(["purge-trash", "--older-than-days", "0", "--dry-run"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Would purge 1 Trash ticket(s) deleted 0+ days ago",
        ))
        .stdout(predicate::str::contains(format!(
            "Would purge {slug} Recoverable"
        )));
    hs(p).args(["show", &slug]).assert().success();

    hs(p)
        .args(["purge-trash", "--older-than-days", "0"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Purged {slug} Recoverable"
        )));
    hs(p).args(["show", &slug]).assert().failure();
    hs(p)
        .args(["purge-trash", "--older-than-days", "-1"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unexpected argument '-1'"));
}

#[test]
fn concurrent_checkout_register_processes_preserve_every_entry() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let binary = workspace_bin::path("hotsheet-cli");
    let children = (0..24)
        .map(|index| {
            let checkout = root.path().join(format!("project-{index}"));
            std::fs::create_dir(&checkout).unwrap();
            std::process::Command::new(&binary)
                .env("HOTSHEET_HOME", &home)
                .args(["checkout", "register"])
                .arg(checkout)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect::<Vec<_>>();
    for child in children {
        assert!(child.wait_with_output().unwrap().status.success());
    }

    let path = home.join("checkouts.json");
    let registry = hotsheet_ticketing::checkouts::CheckoutRegistry::new(&path);
    assert_eq!(registry.list().unwrap().len(), 24);
    serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(path).unwrap()).unwrap();
}

#[test]
fn hs2_7e5r4a_headless_setup_installs_and_refreshes_three_role_skills() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    for tool in ["codex", "claude"] {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["setup", tool, "--project"])
            .arg(&project)
            .assert()
            .success();
    }
    let roles = [
        "hotsheet-dispatcher",
        "hotsheet-integrator",
        "hotsheet-worker",
    ];
    let before = [".agents", ".claude"].map(|directory| {
        roles.map(|role| {
            std::fs::read_to_string(
                project
                    .join(directory)
                    .join("skills")
                    .join(role)
                    .join("SKILL.md"),
            )
            .unwrap()
        })
    });
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["setup", "--refresh", "--project"])
        .arg(&project)
        .assert()
        .success();
    let after = [".agents", ".claude"].map(|directory| {
        roles.map(|role| {
            std::fs::read_to_string(
                project
                    .join(directory)
                    .join("skills")
                    .join(role)
                    .join("SKILL.md"),
            )
            .unwrap()
        })
    });
    assert_eq!(before, after);
    for installed in before.into_iter().flatten() {
        assert!(installed.contains("<!-- hotsheet-skill-version:"));
    }
}

#[test]
fn setup_reports_changed_codex_hooks_for_review_and_omits_noop_notices() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let setup = |json: bool| {
        let mut cmd = hs(&store);
        cmd.env("HOTSHEET_HOME", &home)
            .args(["setup", "codex", "--project"])
            .arg(&project);
        if json {
            cmd.arg("--json");
        }
        cmd.assert().success().get_output().stdout.clone()
    };
    let first: serde_json::Value = serde_json::from_slice(&setup(true)).unwrap();
    assert_eq!(
        first["set_up"][0]["notices"][0]["kind"],
        "codex_hooks_changed"
    );
    assert_eq!(
        first["set_up"][0]["notices"][0]["path"],
        ".codex/hooks.json"
    );
    let second: serde_json::Value = serde_json::from_slice(&setup(true)).unwrap();
    assert!(second["set_up"][0].get("notices").is_none());
    let path = project.join(".codex/hooks.json");
    let mut hooks: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let timeout = |hooks: &serde_json::Value, event: &str| {
        hooks["hooks"][event][0]["hooks"][0]["timeout"].as_u64()
    };
    assert_eq!(timeout(&hooks, "PermissionRequest"), Some(86_430));
    assert_eq!(timeout(&hooks, "SessionStart"), Some(30));
    assert_eq!(timeout(&hooks, "SessionEnd"), Some(3));
    // A previous setup gave every event the permission allowance. Refresh migrates those
    // bytes and requires a new Codex /hooks trust review exactly once.
    hooks["hooks"]["SessionStart"][0]["hooks"][0]["timeout"] = serde_json::json!(86_430);
    hooks["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"] = serde_json::json!(86_430);
    std::fs::write(&path, serde_json::to_vec(&hooks).unwrap()).unwrap();
    let changed = String::from_utf8(setup(false)).unwrap();
    assert!(changed.contains("Run /hooks in Codex for this checkout"));
    let migrated: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(timeout(&migrated, "PermissionRequest"), Some(86_430));
    assert_eq!(timeout(&migrated, "SessionStart"), Some(30));
    assert_eq!(timeout(&migrated, "SessionEnd"), Some(3));
    assert!(!String::from_utf8(setup(false)).unwrap().contains("Notice:"));
    hotsheet_ticketing::Settings::for_project(&project)
        .set(
            "enabled_plugins",
            serde_json::json!(["codex"]),
            hotsheet_ticketing::Scope::Shared,
        )
        .unwrap();
    let refresh = || {
        let output = hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["setup", "--refresh", "--json", "--project"])
            .arg(&project)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice::<serde_json::Value>(&output).unwrap()
    };
    let mut old_lifecycle = migrated;
    old_lifecycle["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"] = serde_json::json!(86_430);
    std::fs::write(&path, serde_json::to_vec(&old_lifecycle).unwrap()).unwrap();
    let changed = refresh();
    assert_eq!(
        changed["set_up"][0]["notices"][0]["kind"], "codex_hooks_changed",
        "{changed}"
    );
    let refreshed: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(timeout(&refreshed, "SessionEnd"), Some(3));
    let refresh = refresh();
    assert!(
        refresh["set_up"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| tool.get("notices").is_none())
    );
}

/// HS2-RMQ5XX: headless setup merges into a commented `opencode.json` without losing the
/// user's comments or keys, a second run is byte-identical, and an unparsable config is
/// refused by name and left untouched.
#[test]
fn hs2_rmq5xx_headless_setup_keeps_jsonc_opencode_config_and_refuses_broken_ones() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let setup = || {
        let mut cmd = hs(&store);
        cmd.env("HOTSHEET_HOME", &home)
            .args(["setup", "opencode", "--project"])
            .arg(&project);
        cmd
    };
    let config = project.join("opencode.json");
    std::fs::write(
        &config,
        "{\n  // synthetic user config\n  \"model\": \"synthetic/model-b\", // keep\n}\n",
    )
    .unwrap();
    setup().assert().success();
    let first = std::fs::read_to_string(&config).unwrap();
    assert!(first.contains("// synthetic user config") && first.contains("// keep"));
    assert!(first.contains("\"model\": \"synthetic/model-b\""));
    assert!(first.contains("\"hotsheet\""));
    setup().assert().success();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), first);

    let broken = "{ \"model\": \"synthetic/model-b\" \"mcp\": {} }\n";
    std::fs::write(&config, broken).unwrap();
    let output = setup().assert().failure().get_output().stderr.clone();
    let stderr = String::from_utf8_lossy(&output);
    assert!(stderr.contains("opencode.json"), "{stderr}");
    assert!(
        stderr.contains("Hot Sheet left the file unchanged"),
        "{stderr}"
    );
    assert!(stderr.contains("hotsheet-cli setup opencode"), "{stderr}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), broken);
}

/// HS2-3MH5FH: headless setup edits only Hot Sheet's table in a commented Codex
/// `config.toml`; the user's comments, order and spacing stay, and a rerun is
/// byte-identical.
#[test]
fn hs2_3mh5fh_headless_setup_keeps_codex_toml_comments() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(project.join(".codex")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let setup = || {
        let mut cmd = hs(&store);
        cmd.env("HOTSHEET_HOME", &home)
            .args(["setup", "codex", "--project"])
            .arg(&project);
        cmd
    };
    let config = project.join(".codex/config.toml");
    let user = "# synthetic user config\nmodel = \"synthetic-model\"  # keep\n\n[mcp_servers.other]\ncommand = \"other-mcp\"\n\n[tui]\nnotifications = true\n";
    std::fs::write(&config, user).unwrap();
    setup().assert().success();
    let first = std::fs::read_to_string(&config).unwrap();
    let split = user.find("[tui]").unwrap();
    assert!(first.starts_with(&user[..split]), "{first}");
    assert!(first.ends_with(&user[split..]), "{first}");
    assert!(first.contains("[mcp_servers.hotsheet]"), "{first}");
    setup().assert().success();
    assert_eq!(std::fs::read_to_string(&config).unwrap(), first);
}

#[test]
fn hs2_hxmgn8_headless_setup_refuses_an_unreadable_agents_md_and_creates_a_missing_one() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let run = |args: &[&str]| {
        let mut cmd = hs(&store);
        cmd.env("HOTSHEET_HOME", &home)
            .args(args)
            .arg("--project")
            .arg(&project);
        cmd
    };
    let agents = project.join("AGENTS.md");
    let not_utf8: &[u8] = b"# Synthetic notes\n\xff\xfe\n";
    std::fs::write(&agents, not_utf8).unwrap();
    for args in [&["setup", "codex"][..], &["setup", "--refresh"][..]] {
        let output = run(args).assert().failure().get_output().stderr.clone();
        let stderr = String::from_utf8_lossy(&output);
        assert!(
            stderr.contains("cannot update AGENTS.md"),
            "{args:?}: {stderr}"
        );
        assert!(stderr.contains("not UTF-8 text"), "{args:?}: {stderr}");
        assert!(
            stderr.contains("hotsheet-cli setup --refresh"),
            "{args:?}: {stderr}"
        );
        assert_eq!(std::fs::read(&agents).unwrap(), not_utf8);
        assert!(!project.join(".codex").exists(), "{args:?}");
    }

    std::fs::remove_file(&agents).unwrap();
    run(&["setup", "codex"]).assert().success();
    assert!(
        std::fs::read_to_string(&agents)
            .unwrap()
            .contains("hotsheet")
    );
}

/// HS2-ETJ4TB: headless setup and refresh refuse to overwrite an installed skill that is
/// not UTF-8 and leave it byte-identical. Codex is set up first, so refresh includes it
/// without a `codex` binary on PATH.
#[test]
fn hs2_etj4tb_headless_setup_refuses_an_unreadable_skill() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let run = |args: &[&str]| {
        let mut cmd = hs(&store);
        cmd.env("HOTSHEET_HOME", &home)
            .args(args)
            .arg("--project")
            .arg(&project);
        cmd
    };
    run(&["setup", "codex"]).assert().success();
    let skill = project.join(".agents/skills/hotsheet/SKILL.md");
    let not_utf8: &[u8] = b"# Synthetic skill\n\xff\xfe\n";
    std::fs::write(&skill, not_utf8).unwrap();
    let agents = std::fs::read(project.join("AGENTS.md")).unwrap();
    for args in [&["setup", "codex"][..], &["setup", "--refresh"][..]] {
        let output = run(args).assert().failure().get_output().stderr.clone();
        let stderr = String::from_utf8_lossy(&output);
        assert!(
            stderr.contains("cannot update .agents/skills/hotsheet/SKILL.md"),
            "{args:?}: {stderr}"
        );
        assert!(stderr.contains("not UTF-8 text"), "{args:?}: {stderr}");
        assert_eq!(std::fs::read(&skill).unwrap(), not_utf8, "{args:?}");
        assert_eq!(
            std::fs::read(project.join("AGENTS.md")).unwrap(),
            agents,
            "{args:?}"
        );
    }
}

#[test]
fn setup_refresh_is_headless_and_idempotently_repairs_managed_artifacts() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    std::fs::write(
        store.join("hotsheet-settings.json"),
        r#"{"enabled_plugins":["codex"],"user_key":7}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("AGENTS.md"),
        "User text.\n\n<!-- BEGIN hotsheet:codex -->\nstale\n<!-- END hotsheet:codex -->\n",
    )
    .unwrap();
    let stale_skill = project.join(".agents/skills/hotsheet/SKILL.md");
    std::fs::create_dir_all(stale_skill.parent().unwrap()).unwrap();
    std::fs::write(&stale_skill, "stale Codex adapter\n").unwrap();
    let custom_skill = project.join(".agents/skills/custom/SKILL.md");
    std::fs::create_dir_all(custom_skill.parent().unwrap()).unwrap();
    std::fs::write(&custom_skill, "user-authored custom skill\n").unwrap();

    let refresh = || {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .arg("setup")
            .arg("--refresh")
            .arg("--project")
            .arg(&project)
            .assert()
            .success();
    };
    refresh();
    let instructions = std::fs::read(project.join("AGENTS.md")).unwrap();
    let skill = std::fs::read(&stale_skill).unwrap();
    let mcp = std::fs::read(project.join(".codex/config.toml")).unwrap();
    assert!(String::from_utf8_lossy(&instructions).contains("User text."));
    assert!(
        String::from_utf8_lossy(&instructions).contains("hotsheet-cli claim <slug> --worker <id>")
    );
    // The installed workflow asks for preliminary thoughts on non-trivial tickets (HS2-C4X2MD).
    assert!(String::from_utf8_lossy(&instructions).contains("## Preliminary thoughts"));
    assert!(
        String::from_utf8_lossy(&instructions)
            .contains("Add `--eta <duration>` for non-trivial work")
    );
    // Worktree and background-agent work must be integrated before completion (HS2-YVV6A0).
    assert!(
        String::from_utf8_lossy(&instructions)
            .contains("Integrate side-branch, worktree and delegated work on the shipping branch")
    );
    assert_eq!(
        skill,
        rendered_skill(include_str!("../../../plugins/codex/SKILL.md")).as_bytes()
    );
    assert_eq!(
        std::fs::read_to_string(&custom_skill).unwrap(),
        "user-authored custom skill\n"
    );
    let settings: serde_json::Value =
        serde_json::from_slice(&std::fs::read(project.join(".hotsheet2/settings.json")).unwrap())
            .unwrap();
    assert_eq!(settings["$hotsheetSchema"], 1);
    assert_eq!(settings["user_key"], 7);
    assert_eq!(
        std::fs::read_to_string(store.join("hotsheet-settings.json")).unwrap(),
        r#"{"enabled_plugins":["codex"],"user_key":7}"#
    );

    refresh();
    assert_eq!(
        std::fs::read(project.join("AGENTS.md")).unwrap(),
        instructions
    );
    assert_eq!(
        std::fs::read(project.join(".codex/config.toml")).unwrap(),
        mcp
    );
    assert_eq!(std::fs::read(&stale_skill).unwrap(), skill);
    assert_eq!(
        std::fs::read_to_string(&custom_skill).unwrap(),
        "user-authored custom skill\n"
    );
}

#[test]
fn setup_claude_scopes_question_resolution_hooks_without_narrowing_permissions() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["setup", "claude", "--project"])
        .arg(&project)
        .assert()
        .success();

    let settings: serde_json::Value = serde_json::from_slice(
        &std::fs::read(project.join(".claude/settings.local.json")).unwrap(),
    )
    .unwrap();
    for event in ["PermissionRequest", "PreToolUse"] {
        assert_eq!(settings["hooks"][event][0]["matcher"], "*");
    }
    for event in ["PostToolUse", "PostToolUseFailure"] {
        assert_eq!(settings["hooks"][event][0]["matcher"], "AskUserQuestion");
    }
    for event in [
        "StopFailure",
        "Stop",
        "UserPromptSubmit",
        "SessionStart",
        "SessionEnd",
        "SubagentStart",
        "SubagentStop",
    ] {
        assert!(
            settings["hooks"][event][0].get("matcher").is_none(),
            "{event} must run without a matcher"
        );
    }
}

#[test]
fn setup_refresh_migrates_agents_md_sharers_into_one_shared_section() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let enable = |tools: &str| {
        std::fs::write(
            store.join("hotsheet-settings.json"),
            format!(r#"{{"enabled_plugins":[{tools}]}}"#),
        )
        .unwrap();
        // Settings migrate into the project on the first refresh; keep both in step.
        let project_settings = project.join(".hotsheet2/settings.json");
        if project_settings.is_file() {
            let mut settings: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&project_settings).unwrap()).unwrap();
            settings["enabled_plugins"] = serde_json::from_str(&format!("[{tools}]")).unwrap();
            std::fs::write(&project_settings, settings.to_string()).unwrap();
        }
    };
    enable(r#""codex","antigravity","opencode""#);
    // The pre-HS2-329EED layout: one byte-identical copy per tool around user content.
    std::fs::write(
        project.join("AGENTS.md"),
        "User text.\n\n<!-- BEGIN hotsheet:codex -->\nstale\n<!-- END hotsheet:codex -->\n\n\
         <!-- BEGIN hotsheet:antigravity -->\nstale\n<!-- END hotsheet:antigravity -->\n\n\
         Middle user text.\n\n\
         <!-- BEGIN hotsheet:opencode -->\nstale\n<!-- END hotsheet:opencode -->\n",
    )
    .unwrap();

    let refresh = || {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .arg("setup")
            .arg("--refresh")
            .arg("--project")
            .arg(&project)
            .assert()
            .success();
    };
    let body =
        rendered_instruction(include_str!("../../../plugins/codex/instructions.md").trim_end());
    let expected = |tools: &str| {
        format!(
            "User text.\n\n<!-- BEGIN hotsheet:agents-md -->\n<!-- hotsheet-shared-section: {tools} -->\n{body}\n<!-- END hotsheet:agents-md -->\n\nMiddle user text.\n\n{}\n\n{}\n\n{}\n\n{}\n\n{}\n",
            include_str!("../../../plugins/shared/ticket-driven-work.md").trim(),
            include_str!("../../../plugins/shared/testing-philosophy.md").trim(),
            include_str!("../../../plugins/shared/requirements-documentation.md").trim(),
            include_str!("../../../plugins/shared/visual-qa.md").trim(),
            include_str!("../../../plugins/shared/sandbox-recovery.md").trim(),
        )
    };

    refresh();
    let migrated = std::fs::read(project.join("AGENTS.md")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&migrated),
        expected("antigravity, codex, opencode")
    );
    let migrated_text = String::from_utf8_lossy(&migrated);
    assert!(migrated_text.contains("Record `activity` at meaningful subtask starts/finishes"));
    assert!(migrated_text.contains("`note_summary`"));
    assert!(migrated_text.contains("`--note-file <path>`"));
    assert!(migrated_text.contains("repository-relative locations"));
    assert!(migrated_text.contains("If either document is absent"));
    assert!(!project.join("docs").exists());
    refresh();
    assert_eq!(
        std::fs::read(project.join("AGENTS.md")).unwrap(),
        migrated,
        "a second refresh is a byte-level no-op"
    );

    // Disabling sharers keeps the section while any remains.
    enable(r#""codex""#);
    refresh();
    assert_eq!(
        std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
        expected("codex")
    );
    refresh();
    assert_eq!(
        std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
        expected("codex")
    );

    // HS2-FKC8VN: a disabled tool's per-tool section leaves too. Claude writes CLAUDE.md
    // alone (a per-tool section); once it is excluded, refresh removes only that section.
    let claude_body = include_str!("../../../plugins/claude/instructions.md").trim_end();
    std::fs::write(
        project.join("CLAUDE.md"),
        format!(
            "# Project rules\n\n<!-- BEGIN hotsheet:claude -->\n{}\n<!-- END hotsheet:claude -->\n\nMore rules.\n",
            rendered_instruction(claude_body)
        ),
    )
    .unwrap();
    refresh();
    assert_eq!(
        std::fs::read_to_string(project.join("CLAUDE.md")).unwrap(),
        "# Project rules\n\nMore rules.\n"
    );
    refresh();
    assert_eq!(
        std::fs::read_to_string(project.join("CLAUDE.md")).unwrap(),
        "# Project rules\n\nMore rules.\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
        expected("codex"),
        "an enabled tool is untouched"
    );
}

/// HS2-ZTGX6P: disabling a tool through `enabled_plugins` removes its wholly Hot Sheet-owned
/// skill, MCP entry, and permission hook on the headless refresh, keeping the user's own
/// config; re-enabling and setting it up again restores the same layout.
#[test]
fn setup_refresh_removes_a_disabled_tools_owned_artifacts() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let enable = |tools: &str| {
        std::fs::write(
            store.join("hotsheet-settings.json"),
            format!(r#"{{"enabled_plugins":[{tools}]}}"#),
        )
        .unwrap();
        let project_settings = project.join(".hotsheet2/settings.json");
        if project_settings.is_file() {
            let mut settings: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&project_settings).unwrap()).unwrap();
            settings["enabled_plugins"] = serde_json::from_str(&format!("[{tools}]")).unwrap();
            std::fs::write(&project_settings, settings.to_string()).unwrap();
        }
    };
    let run = |args: &[&str]| {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(args)
            .arg("--project")
            .arg(&project)
            .assert()
            .success();
    };
    enable(r#""codex""#);
    std::fs::write(project.join("AGENTS.md"), "User text.\n").unwrap();
    std::fs::create_dir_all(project.join(".codex")).unwrap();
    std::fs::write(project.join(".codex/config.toml"), "model = \"o3\"\n").unwrap();
    let artifacts = [
        "AGENTS.md",
        ".agents/skills/hotsheet/SKILL.md",
        ".codex/config.toml",
        ".codex/hooks.json",
    ];
    let snapshot = || artifacts.map(|rel| std::fs::read_to_string(project.join(rel)).ok());

    run(&["setup", "codex"]);
    run(&["setup", "--refresh"]);
    let enabled = snapshot();
    assert!(enabled.iter().all(Option::is_some), "{enabled:?}");
    assert!(enabled[2].as_deref().unwrap().contains("hotsheet-mcp"));

    // Disable every tool explicitly; Claude now shares AGENTS.md with Codex.
    enable("");
    for pass in 0..2 {
        let output = hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["setup", "--refresh", "--project"])
            .arg(&project)
            .assert()
            .success()
            .get_output()
            .clone();
        let stdout = String::from_utf8(output.stdout).unwrap();
        // HS2-CAM9J5: a shared config keeping the user's settings is reported as edited.
        let edited_config = stdout.lines().any(|l| l == "  edited .codex/config.toml");
        let removed_hooks = stdout.lines().any(|l| l == "  removed .codex/hooks.json");
        assert_eq!(edited_config && removed_hooks, pass == 0, "{stdout}");
        assert!(
            !stdout.contains("Removed disabled Codex CLI") || pass == 0,
            "{stdout}"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            "User text.\n"
        );
        assert!(
            !project.join(".agents").exists(),
            "the skill tree is pruned"
        );
        assert_eq!(
            std::fs::read_to_string(project.join(".codex/config.toml")).unwrap(),
            "model = \"o3\"\n",
            "the user's own config stays"
        );
        assert!(!project.join(".codex/hooks.json").exists());
    }

    enable(r#""codex""#);
    run(&["setup", "codex"]);
    for _ in 0..2 {
        run(&["setup", "--refresh"]);
        assert_eq!(snapshot(), enabled);
    }
}

/// HS2-8B3VJP: an explicit empty `enabled_plugins` list disables every AI tool, unlike an
/// unset setting. Walk unset (a detected tool is set up) → `[]` (every managed artifact
/// leaves; a second refresh is a no-op; detect-setup reports nothing enabled) → a restored
/// list (the detected tool returns with the identical layout).
#[test]
fn setup_refresh_with_an_empty_enabled_list_disables_every_tool() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    let bin = root.path().join("bin");
    for dir in [&store, &project, &home, &bin] {
        std::fs::create_dir(dir).unwrap();
    }
    // A stand-in `codex` on PATH makes Codex detected on every machine.
    let codex = bin.join(if cfg!(windows) { "codex.exe" } else { "codex" });
    std::fs::write(&codex, b"codex detection fixture").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(std::iter::once(bin.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    // `None` removes the key (unset); `Some(json)` sets it, in the store and, once
    // migrated, in the project settings.
    let set_enabled = |tools: Option<&str>| {
        let mut store_settings = serde_json::json!({});
        if let Some(tools) = tools {
            store_settings["enabled_plugins"] = serde_json::from_str(tools).unwrap();
        }
        std::fs::write(
            store.join("hotsheet-settings.json"),
            store_settings.to_string(),
        )
        .unwrap();
        let project_settings = project.join(".hotsheet2/settings.json");
        if project_settings.is_file() {
            let mut settings: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&project_settings).unwrap()).unwrap();
            let object = settings.as_object_mut().unwrap();
            match tools {
                Some(tools) => {
                    object.insert(
                        "enabled_plugins".into(),
                        serde_json::from_str(tools).unwrap(),
                    );
                }
                None => {
                    object.remove("enabled_plugins");
                }
            }
            std::fs::write(&project_settings, settings.to_string()).unwrap();
        }
    };
    let run = |args: &[&str]| {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .env("PATH", &path)
            .args(args)
            .arg("--project")
            .arg(&project)
            .assert()
    };
    std::fs::write(project.join("AGENTS.md"), "User text.\n").unwrap();
    let artifacts = [
        "AGENTS.md",
        ".agents/skills/hotsheet/SKILL.md",
        ".codex/config.toml",
        ".codex/hooks.json",
    ];
    let snapshot = || artifacts.map(|rel| std::fs::read_to_string(project.join(rel)).ok());

    // Unset: the detected tool is set up by refresh alone.
    set_enabled(None);
    run(&["setup", "--refresh"]).success();
    let unset = snapshot();
    assert!(unset.iter().all(Option::is_some), "{unset:?}");
    assert!(unset[0].as_deref().unwrap().contains("hotsheet:"));
    // HS2-M3F0MS: the section setup writes tells AIs to release claims whenever they stop.
    assert!(
        unset[0]
            .as_deref()
            .unwrap()
            .contains("**Release whenever work stops.**")
    );
    assert!(
        unset[1]
            .as_deref()
            .unwrap()
            .contains("hotsheet-cli ls --claimed")
    );

    // An explicit empty list disables every tool.
    set_enabled(Some("[]"));
    for pass in 0..2 {
        let output = run(&["setup", "--refresh"]).success().get_output().clone();
        let stdout = String::from_utf8(output.stdout).unwrap();
        // HS2-CAM9J5: the refresh that deletes files says so; only a no-op is "current".
        if pass == 0 {
            assert!(
                stdout.contains("Removed disabled Codex CLI setup in "),
                "{stdout}"
            );
            for line in [
                "  edited AGENTS.md",
                "  removed .agents/skills/hotsheet/SKILL.md",
                "  removed .codex/config.toml",
                "  removed .codex/hooks.json",
            ] {
                assert!(stdout.lines().any(|l| l == line), "{line}: {stdout}");
            }
            assert!(!stdout.contains("Setup is current"), "{stdout}");
        } else {
            assert_eq!(
                stdout,
                "Setup is current; no applicable AI-tool integrations found.\n"
            );
        }
        assert_eq!(
            std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            "User text.\n"
        );
        for rel in &artifacts[1..] {
            assert!(!project.join(rel).exists(), "{rel} was left behind");
        }
        // Claude may be detected on this machine; its owned artifacts leave too.
        for rel in [".claude", ".mcp.json", ".agents", ".codex"] {
            assert!(!project.join(rel).exists(), "{rel} was left behind");
        }
        // Setup created CLAUDE.md (when Claude is detected) for its section alone, so the
        // file leaves with the section instead of lingering empty (HS2-G9CD1W).
        assert!(
            !project.join("CLAUDE.md").exists(),
            "{:?}",
            std::fs::read_to_string(project.join("CLAUDE.md"))
        );
    }
    run(&["setup", "--detect"])
        .failure()
        .stderr(predicates::str::contains("enabled_plugins"));

    // Restoring a list re-enables the detected tool. Other tools this machine detects
    // stay out, so only Codex's own artifacts must match the unset layout.
    set_enabled(Some(r#"["codex"]"#));
    run(&["setup", "--refresh"]).success();
    let restored = snapshot();
    assert_eq!(restored[1..], unset[1..]);
    assert!(
        restored[0]
            .as_deref()
            .unwrap()
            .contains("hotsheet-instructions-version")
    );
    run(&["setup", "--refresh"]).success();
    assert_eq!(snapshot(), restored, "a second refresh is a no-op");

    // Unsetting again restores exactly the original unset layout.
    set_enabled(None);
    run(&["setup", "--refresh"]).success();
    assert_eq!(snapshot(), unset);

    // HS2-G9CD1W: an instruction file holding only Hot Sheet's section is deleted, and
    // reported as removed, when disabling leaves it with no user content.
    let agents = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    std::fs::write(
        project.join("AGENTS.md"),
        agents.replacen("User text.\n", "", 1),
    )
    .unwrap();
    set_enabled(Some("[]"));
    let output = run(&["setup", "--refresh"]).success().get_output().clone();
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.lines().any(|line| line == "  removed AGENTS.md"),
        "{stdout}"
    );
    assert!(!project.join("AGENTS.md").exists());
}

#[test]
fn setup_refresh_preserves_a_newer_managed_workflow_bundle() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    std::fs::write(
        store.join("hotsheet-settings.json"),
        r#"{"enabled_plugins":["codex"]}"#,
    )
    .unwrap();
    let instructions = format!(
        "User text.\n\n<!-- BEGIN hotsheet:codex -->\n<!-- hotsheet-instructions-version: {} -->\nnewer instructions\n<!-- END hotsheet:codex -->\n",
        rendered_instruction_version() + 1
    );
    let instructions = instructions.as_str();
    std::fs::write(project.join("AGENTS.md"), instructions).unwrap();
    let skill_path = project.join(".agents/skills/hotsheet/SKILL.md");
    std::fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
    let skill = "<!-- hotsheet-skill-version: 66 -->\nnewer skill\n";
    std::fs::write(&skill_path, skill).unwrap();

    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .arg("setup")
        .arg("--refresh")
        .arg("--project")
        .arg(&project)
        .assert()
        .success();

    let refreshed = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    assert!(refreshed.starts_with(instructions));
    assert!(
        refreshed.contains(include_str!("../../../plugins/shared/ticket-driven-work.md").trim())
    );
    assert_eq!(std::fs::read_to_string(skill_path).unwrap(), skill);
    assert!(project.join(".codex/config.toml").is_file());
}

#[test]
fn setup_refresh_preserves_an_equal_version_customized_workflow_bundle() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&home).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    std::fs::write(
        store.join("hotsheet-settings.json"),
        r#"{"enabled_plugins":["codex"]}"#,
    )
    .unwrap();
    let instructions = format!(
        "User text.\n\n<!-- BEGIN hotsheet:codex -->\n<!-- hotsheet-instructions-version: {} -->\nproject-formatted equal-version instructions\n<!-- END hotsheet:codex -->\n",
        rendered_instruction_version()
    );
    let instructions = instructions.as_str();
    std::fs::write(project.join("AGENTS.md"), instructions).unwrap();
    let skill_path = project.join(".agents/skills/hotsheet/SKILL.md");
    std::fs::create_dir_all(skill_path.parent().unwrap()).unwrap();
    let skill = "---\nname: hotsheet\ndescription: Project adapter\n---\n\n<!-- hotsheet-skill-version: 65 -->\n\nRead the canonical project workflow.\n";
    std::fs::write(&skill_path, skill).unwrap();

    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .arg("setup")
        .arg("--refresh")
        .arg("--project")
        .arg(&project)
        .assert()
        .success();

    let refreshed = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    assert!(refreshed.starts_with(instructions));
    assert!(
        refreshed.contains(include_str!("../../../plugins/shared/ticket-driven-work.md").trim())
    );
    assert_eq!(std::fs::read_to_string(skill_path).unwrap(), skill);
    assert!(project.join(".codex/config.toml").is_file());
}

#[cfg(unix)]
#[test]
fn ai_tool_catalog_and_machine_defaults_have_headless_cli_parity() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let home = root.path().join("home");
    let bin = root.path().join("bin");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir(&bin).unwrap();
    let codex = bin.join("codex");
    std::fs::write(&codex, "#!/bin/sh\nexit 0\n").unwrap();
    let mut permissions = std::fs::metadata(&codex).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&codex, permissions).unwrap();

    let tools = hs(&store)
        .env("HOTSHEET_HOME", &home)
        .env("PATH", &bin)
        .args(["ai-tools", "--json"])
        .output()
        .unwrap();
    assert!(tools.status.success());
    let tools: serde_json::Value = serde_json::from_slice(&tools.stdout).unwrap();
    assert_eq!(tools[0]["id"], "codex");
    assert_eq!(
        tools[0]["actions"],
        serde_json::json!(["change_model", "change_effort", "change_permission_mode"])
    );
    assert_eq!(tools[0]["default_permission_mode"], "never");

    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .env("PATH", &bin)
        .args([
            "ai-settings",
            "set",
            "--tool",
            "codex",
            "--model",
            "legacy model \"beta\"",
            "--effort",
            "high",
        ])
        .assert()
        .success();
    let read = hs(&store)
        .env("HOTSHEET_HOME", &home)
        .env("PATH", &bin)
        .args(["ai-settings", "get", "--json"])
        .output()
        .unwrap();
    let defaults: serde_json::Value = serde_json::from_slice(&read.stdout).unwrap();
    assert_eq!(
        defaults,
        serde_json::json!({
            "tool": "codex",
            "model": "legacy model \"beta\"",
            "effort": "high",
            "providers": {"codex": {"model": "legacy model \"beta\"", "effort": "high"}}
        })
    );
    // HS2-SW5S13: the plain `set` is this project's choice, so nothing machine-wide was written.
    assert!(!home.join("settings.json").is_file());
    let read_json = |args: &[&str]| -> serde_json::Value {
        let output = hs(&store)
            .env("HOTSHEET_HOME", &home)
            .env("PATH", &bin)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        serde_json::from_slice(&output.stdout).unwrap()
    };
    // With no machine-wide fallback saved, `--global` reports the discovered default tool.
    assert_eq!(
        read_json(&["ai-settings", "get", "--json", "--global"])["tool"],
        "codex"
    );
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .env("PATH", &bin)
        .args([
            "ai-settings",
            "set",
            "--global",
            "--tool",
            "codex",
            "--model",
            "legacy model \"beta\"",
            "--effort",
            "low",
        ])
        .assert()
        .success();
    assert!(home.join("settings.json").is_file());
    assert_eq!(
        read_json(&["ai-settings", "get", "--json", "--global"])["effort"],
        "low"
    );
    // The project's own choice still wins over the machine-wide fallback.
    assert_eq!(
        read_json(&["ai-settings", "get", "--json"])["effort"],
        "high"
    );
    // HS2-EK24KF: a non-default provider gets its own default model without changing the default.
    let claude = bin.join("claude");
    std::fs::write(&claude, "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(&claude, std::fs::metadata(&codex).unwrap().permissions()).unwrap();
    let set_provider = read_json(&[
        "ai-settings",
        "set-provider",
        "--tool",
        "claude",
        "--model",
        "custom-claude",
    ]);
    assert_eq!(set_provider["tool"], "codex");
    let project = read_json(&["ai-settings", "get", "--json"]);
    assert_eq!(project["tool"], "codex");
    assert_eq!(project["providers"]["claude"]["model"], "custom-claude");
    assert_eq!(project["providers"]["codex"]["effort"], "high");
    // Making Claude the default keeps Codex's choice.
    read_json(&[
        "ai-settings",
        "set",
        "--tool",
        "claude",
        "--model",
        "custom-claude",
    ]);
    let switched = read_json(&["ai-settings", "get", "--json"]);
    assert_eq!(switched["tool"], "claude");
    assert_eq!(
        switched["providers"]["codex"]["model"],
        "legacy model \"beta\""
    );
    // HS2-NHRDMW: each provider's chat permission mode is settable headlessly and validated
    // against that tool's own declared modes.
    let moded = read_json(&[
        "ai-settings",
        "set-provider",
        "--tool",
        "codex",
        "--model",
        "gpt-6-astra",
        "--permission-mode",
        "on-request",
    ]);
    assert_eq!(moded["providers"]["codex"]["permission_mode"], "on-request");
    let claude_mode = read_json(&[
        "ai-settings",
        "set",
        "--tool",
        "claude",
        "--model",
        "custom-claude",
        "--permission-mode",
        "auto",
    ]);
    assert_eq!(claude_mode["permission_mode"], "auto");
    assert_eq!(
        claude_mode["providers"]["claude"]["permission_mode"],
        "auto"
    );
    assert_eq!(
        claude_mode["providers"]["codex"]["permission_mode"],
        "on-request"
    );
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .env("PATH", &bin)
        .args([
            "ai-settings",
            "set-provider",
            "--tool",
            "codex",
            "--permission-mode",
            "acceptEdits",
        ])
        .assert()
        .failure();
}

#[test]
fn hs2_8qj6w3_prefix_reads_and_sets_the_prefix_for_new_tickets_only() {
    let store = tempfile::tempdir().unwrap();
    hs(store.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let read = |args: &[&str]| -> serde_json::Value {
        let output = hs(store.path())
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&output).unwrap()
    };
    assert_eq!(
        read(&["prefix", "--json"]),
        serde_json::json!({"ticket_prefix": "HS", "changed": false})
    );
    hs(store.path())
        .args(["new", "--title", "Before the change"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Created HS-"));

    assert_eq!(
        read(&["prefix", "acme", "--json"]),
        serde_json::json!({"ticket_prefix": "ACME", "changed": true})
    );
    // Idempotent: the same prefix again reports no change.
    assert_eq!(
        read(&["prefix", "ACME", "--json"]),
        serde_json::json!({"ticket_prefix": "ACME", "changed": false})
    );
    hs(store.path())
        .args(["prefix", "A-1"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("invalid ticket prefix"));
    hs(store.path())
        .args(["new", "--title", "After the change"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Created ACME-"));
    // The earlier ticket keeps the slug it was created with.
    let listed = String::from_utf8(
        hs(store.path())
            .args(["ls"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();
    assert!(listed.contains("HS-"), "{listed}");
    assert!(listed.contains("ACME-"), "{listed}");
}

#[test]
fn hs2_k1m1z7_compatibility_keeps_current_and_future_stores_unchanged() {
    let store = tempfile::tempdir().unwrap();
    hs(store.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let metadata_path = store.path().join("hotsheet-store.json");
    let mut metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&metadata_path).unwrap()).unwrap();
    let exclude = store.path().join(".git/info/exclude");
    let original_exclude = std::fs::read(&exclude).ok();
    for schema in [
        hotsheet_ticketing::STORE_SCHEMA_VERSION,
        hotsheet_ticketing::STORE_SCHEMA_VERSION + 1,
    ] {
        metadata["schemaVersion"] = schema.into();
        let bytes = serde_json::to_vec(&metadata).unwrap();
        std::fs::write(&metadata_path, &bytes).unwrap();
        for args in [vec!["compatibility"], vec!["compatibility", "--json"]] {
            hs(store.path()).args(args).assert().success();
            assert_eq!(std::fs::read(&metadata_path).unwrap(), bytes);
            assert_eq!(std::fs::read(&exclude).ok(), original_exclude);
            assert!(!store.path().join(".hotsheet2/worklist.md").exists());
        }
    }
    std::fs::write(&metadata_path, b"{invalid").unwrap();
    hs(store.path())
        .args(["compatibility", "--json"])
        .assert()
        .failure();
    assert_eq!(std::fs::read(&metadata_path).unwrap(), b"{invalid");
    assert_eq!(std::fs::read(&exclude).ok(), original_exclude);
    assert!(!store.path().join(".hotsheet2/worklist.md").exists());
}

#[test]
fn hs2_vzt5a4_setup_refuses_future_and_malformed_stores_before_writes() {
    let store = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    hs(store.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let metadata_path = store.path().join("hotsheet-store.json");
    let mut metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&metadata_path).unwrap()).unwrap();
    metadata["schemaVersion"] = (hotsheet_ticketing::STORE_SCHEMA_VERSION + 1).into();
    let exclude = store.path().join(".git/info/exclude");
    let original_exclude = std::fs::read(&exclude).ok();
    for bytes in [serde_json::to_vec(&metadata).unwrap(), b"{invalid".to_vec()] {
        std::fs::write(&metadata_path, &bytes).unwrap();
        for args in [
            vec!["setup", "--refresh"],
            vec!["setup", "claude"],
            vec!["setup", "--guidance-owner", "rulesync"],
        ] {
            hs(store.path())
                .args(args)
                .arg("--project")
                .arg(project.path())
                .assert()
                .failure();
            assert_eq!(std::fs::read(&metadata_path).unwrap(), bytes);
            assert_eq!(std::fs::read(&exclude).ok(), original_exclude);
            assert!(!store.path().join(".hotsheet-note-mutation.lock").exists());
            assert!(!store.path().join(".hotsheet2/worklist.md").exists());
            assert_eq!(std::fs::read_dir(project.path()).unwrap().count(), 0);
        }
    }
}

#[test]
fn hs2_3xh76f_0jbgat_cli_refuses_store_reads_and_reinit_without_writes() {
    fn snapshot(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Option<Vec<u8>>> {
        fn visit(
            root: &Path,
            directory: &Path,
            out: &mut std::collections::BTreeMap<std::path::PathBuf, Option<Vec<u8>>>,
        ) {
            for entry in std::fs::read_dir(directory).unwrap() {
                let path = entry.unwrap().path();
                let relative = path.strip_prefix(root).unwrap().to_path_buf();
                if path.is_dir() {
                    out.insert(relative, None);
                    visit(root, &path, out);
                } else {
                    out.insert(relative, Some(std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        visit(root, root, &mut out);
        out
    }
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    hs(&store)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let path = store.join("hotsheet-store.json");
    let mut future: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    future["schemaVersion"] = (hotsheet_ticketing::STORE_SCHEMA_VERSION + 1).into();
    future["syntheticFutureField"] = serde_json::json!({"preserve": [1, 2, 3]});
    let mut named = future.clone();
    named["schemaVersion"] = "hotsheet/v999-synthetic-future".into();
    for (bytes, upgrade) in [
        (serde_json::to_vec(&future).unwrap(), true),
        (serde_json::to_vec(&named).unwrap(), true),
        (b"{invalid".to_vec(), false),
    ] {
        std::fs::write(&path, &bytes).unwrap();
        std::fs::write(store.join(".gitignore"), "# synthetic prior rules\n").unwrap();
        let before = snapshot(&store);
        for args in [vec!["ls"], vec!["doctor"], vec!["init", "--prefix", "HS"]] {
            let assertion = hs(&store).args(args).assert().failure();
            if upgrade {
                assertion.stderr(predicate::str::contains("newer version of Hot Sheet 2"));
            }
            assert_eq!(snapshot(&store), before);
        }
    }
    std::fs::write(&path, serde_json::to_vec(&future).unwrap()).unwrap();
    let before = snapshot(&store);
    let output = hs(&store)
        .args(["compatibility", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let reported: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        reported["selected_store_schema"],
        hotsheet_ticketing::STORE_SCHEMA_VERSION + 1
    );
    assert_eq!(snapshot(&store), before);
    let absent = root.path().join("absent");
    hs(&absent).arg("ls").assert().failure();
    assert!(!absent.exists());
}

#[test]
fn compatibility_reports_created_and_selected_store_schemas_headlessly() {
    let store = tempfile::tempdir().unwrap();
    hs(store.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let output = hs(store.path())
        .args(["compatibility", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        value["store_schema"]["creates"],
        hotsheet_ticketing::STORE_SCHEMA_VERSION
    );
    assert_eq!(
        value["selected_store_schema"],
        hotsheet_ticketing::STORE_SCHEMA_VERSION
    );
    assert_eq!(
        value["setup_assets_fingerprint"].as_str().unwrap().len(),
        64
    );
}

#[test]
fn edit_preserves_updated_at_for_up_next_only_but_not_mixed_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(p, "Stable chronology");
    let updated_at = |output: &[u8]| {
        String::from_utf8_lossy(output)
            .lines()
            .find_map(|line| line.strip_prefix("updated_at: "))
            .unwrap()
            .to_string()
    };
    let show = || {
        hs(p)
            .args(["show", &slug])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };

    let created_at = updated_at(&show());
    hs(p).args(["edit", &slug, "--up-next"]).assert().success();
    assert_eq!(updated_at(&show()), created_at);

    std::thread::sleep(std::time::Duration::from_millis(2));
    hs(p)
        .args([
            "edit",
            &slug,
            "--title",
            "Changed chronology",
            "--no-up-next",
        ])
        .assert()
        .success();
    let substantively_updated_at = updated_at(&show());
    assert_ne!(substantively_updated_at, created_at);

    hs(p).args(["edit", &slug, "--up-next"]).assert().success();
    assert_eq!(updated_at(&show()), substantively_updated_at);
}

#[test]
fn reopening_verified_ticket_starts_a_fresh_completion_cycle() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(p, "Repeat completion cycle");

    hs(p)
        .args([
            "edit",
            &slug,
            "--status",
            "completed",
            "--note",
            "Initial result",
        ])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--status", "verified"])
        .assert()
        .success();

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let first_cycle = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let first_completed_at = first_cycle.completed_at.unwrap();
    assert!(first_cycle.verified_at.is_some());

    hs(p)
        .args(["edit", &slug, "--status", "started"])
        .assert()
        .success();
    let reopened = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(reopened.completed_at, None);
    assert_eq!(reopened.verified_at, None);

    hs(p)
        .args([
            "edit",
            &slug,
            "--status",
            "completed",
            "--note",
            "Revised result",
        ])
        .assert()
        .success();
    let second_cycle = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert!(second_cycle.completed_at.is_some());
    assert_ne!(second_cycle.completed_at, Some(first_completed_at));
    assert_eq!(second_cycle.verified_at, None);
}

#[test]
fn hs2_9an4dn_live_history_prints_segments_and_completions_without_a_server() {
    // Headless parity with GET /live-history: read the store's own history file and tickets.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(p, "Overnight work");
    hs(p)
        .args(["edit", &slug, "--status", "completed"])
        .assert()
        .success();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let path = hotsheet_ticketing::live_history::history_path(p);
    for (at, state) in [
        (
            now - 3 * 3_600_000,
            hotsheet_ticketing::live_history::HistoryState::Active,
        ),
        (
            now - 3_600_000,
            hotsheet_ticketing::live_history::HistoryState::Stopped,
        ),
    ] {
        hotsheet_ticketing::live_history::append_transition(&path, at, state).unwrap();
    }
    let output = hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["live-history", "--hours", "2"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let body: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let segments = body["segments"].as_array().unwrap();
    assert_eq!(segments.len(), 2, "{body}");
    assert_eq!(segments[0]["state"], "active");
    assert_eq!(
        segments[0]["start_ms"], body["since_ms"],
        "clipped to the window"
    );
    assert_eq!(segments[1]["state"], "stopped");
    assert_eq!(segments[1]["end_ms"], body["until_ms"]);
    assert_eq!(body["completions"][0]["slug"], slug.as_str());
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["live-history", "--hours", "0"])
        .assert()
        .failure();
}

#[test]
fn edit_reopens_completed_tickets_to_each_active_status_without_stale_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();

    for active_status in ["started", "not_started"] {
        let slug = new_ticket(p, &format!("Reopen to {active_status}"));
        hs(p)
            .args(["edit", &slug, "--status", "completed"])
            .assert()
            .success();
        hs(p)
            .args(["edit", &slug, "--status", active_status])
            .assert()
            .success();

        let store = hotsheet_ticketing::FsStore::open(p).unwrap();
        let reopened = hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap();
        assert_eq!(
            format!("{:?}", reopened.status).to_lowercase(),
            active_status.replace('_', "")
        );
        assert_eq!(reopened.completed_at, None);
        assert_eq!(reopened.verified_at, None);
        let serialized = std::fs::read_to_string(store.ticket_path(&reopened.id)).unwrap();
        assert!(!serialized.contains("completed_at:"), "{serialized}");
        assert!(!serialized.contains("verified_at:"), "{serialized}");
    }
}

#[test]
fn providers_reports_default_git_connection_and_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let output = hs(dir.path())
        .args(["providers", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value.as_array().unwrap().len(), 1);
    assert_eq!(value[0]["provider"], "git");
    assert_eq!(value[0]["default"], true);
    assert_eq!(value[0]["capabilities"]["offline_mutation"], true);
    assert_eq!(value[0]["connection_id"].as_str().unwrap().len(), 16);
}

#[test]
fn hs2_j58z4y_linked_providers_use_the_nearest_checkout_and_its_default() {
    use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
    use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection};

    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let first = fixture.path().join("first");
    let second = fixture.path().join("second");
    let store = fixture.path().join("store");
    let nested = first.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::create_dir(&second).unwrap();
    std::fs::create_dir(&store).unwrap();
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .arg("init")
        .assert()
        .success();
    let config = ProviderConfigRegistry::for_machine(&home);
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let connections = ["first-source", "second-source"].map(|id| ProviderConnection {
        id: id.into(),
        provider: "github".into(),
        locator: format!("synthetic/{id}"),
        name: None,
        default: false,
        settings: serde_json::Value::Null,
        disabled: false,
    });
    config.save(&connections).unwrap();
    for (project, connection) in [&first, &second].into_iter().zip(&connections) {
        let mut sources = vec![TicketSource {
            connection_id: connection.id.clone(),
            provider: connection.provider.clone(),
            locator: connection.locator.clone(),
        }];
        if project == &first {
            sources.push(TicketSource::git(&store));
        }
        registry
            .register_registered_sources(
                &config,
                project,
                None,
                None,
                sources,
                Some(connection.id.clone()),
            )
            .unwrap();
    }
    for (cwd, expected, git_count) in [(&nested, "first-source", 1), (&second, "second-source", 0)]
    {
        let output = hs(fixture.path())
            .env("HOTSHEET_HOME", &home)
            .current_dir(cwd)
            .args(["providers", "--linked", "--json"])
            .assert()
            .success();
        let descriptors: Vec<hotsheet_ticketing::ProviderDescriptor> =
            serde_json::from_slice(&output.get_output().stdout).unwrap();
        assert_eq!(descriptors.len(), 1 + git_count);
        let external = descriptors
            .iter()
            .find(|descriptor| descriptor.provider == "github")
            .unwrap();
        assert_eq!(external.connection_id, expected);
        assert!(external.default);
        assert_eq!(
            descriptors
                .iter()
                .filter(|descriptor| descriptor.default)
                .count(),
            1
        );
    }
    hs(fixture.path())
        .env("HOTSHEET_HOME", &home)
        .current_dir(fixture.path())
        .args(["providers", "--linked", "--json"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no registered checkout"));

    // HS2-C1TB3A: restore a stale catalog independently of the checkout registry.
    let mut stale_connections = connections;
    stale_connections[0].locator = "synthetic/retargeted".into();
    let stale_catalog_bytes =
        serde_json::to_vec(&serde_json::json!({"connections": stale_connections})).unwrap();
    std::fs::write(config.path(), &stale_catalog_bytes).unwrap();
    let before_checkout_bytes = std::fs::read(registry.path()).unwrap();

    hs(fixture.path())
        .env("HOTSHEET_HOME", &home)
        .current_dir(&nested)
        .args(["providers", "--linked", "--json"])
        .assert()
        .code(1)
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "linked provider 'first-source' has no matching configuration",
        ));
    let unaffected = hs(fixture.path())
        .env("HOTSHEET_HOME", &home)
        .current_dir(&second)
        .args(["providers", "--linked", "--json"])
        .assert()
        .success();
    let descriptors: Vec<hotsheet_ticketing::ProviderDescriptor> =
        serde_json::from_slice(&unaffected.get_output().stdout).unwrap();
    assert_eq!(descriptors.len(), 1);
    assert_eq!(descriptors[0].connection_id, "second-source");
    assert!(descriptors[0].default);
    assert_eq!(std::fs::read(config.path()).unwrap(), stale_catalog_bytes);
    assert_eq!(
        std::fs::read(registry.path()).unwrap(),
        before_checkout_bytes
    );
}

#[test]
fn format_activation_requires_an_explicit_pre_release_acknowledgement() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let store = hotsheet_ticketing::FsStore::open(dir.path()).unwrap();
    // A ULID's random suffix can equal its first two characters. Then the
    // legacy and current shard paths coincide and there is no move to test.
    let (slug, suffix_path, prefix_path) = loop {
        let slug = new_ticket(dir.path(), "Migrate my shard");
        let ticket = store
            .list_tickets()
            .unwrap()
            .into_iter()
            .find(|ticket| ticket.slug == slug)
            .unwrap();
        let suffix_path = store.ticket_path(&ticket.id);
        let id = ticket.id.to_string();
        let prefix_path = dir
            .path()
            .join("tickets")
            .join(&id[..2])
            .join(format!("{id}.md"));
        if suffix_path != prefix_path {
            break (slug, suffix_path, prefix_path);
        }
    };
    std::fs::create_dir_all(prefix_path.parent().unwrap()).unwrap();
    std::fs::rename(&suffix_path, &prefix_path).unwrap();
    std::fs::write(
        dir.path().join("hotsheet-store.json"),
        r#"{"schemaVersion":2,"ticketPrefix":"HS","idStrategy":"ulid","shard":"id-prefix-2"}"#,
    )
    .unwrap();

    hs(dir.path()).args(["show", &slug]).assert().success();
    hs(dir.path())
        .args(["edit", &slug, "--title", "Still writable before activation"])
        .assert()
        .success();
    assert!(prefix_path.is_file());
    assert!(!suffix_path.exists());

    hs(dir.path())
        .arg("activate-format")
        .assert()
        .failure()
        .stderr(predicate::str::contains("announce the change"));
    hs(dir.path())
        .args(["activate-format", "--acknowledge-pre-release-breakage"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Older HS2 processes may no longer open this store",
        ));
    assert_eq!(
        hotsheet_ticketing::FsStore::open(dir.path())
            .unwrap()
            .metadata()
            .unwrap()
            .schema_version,
        hotsheet_ticketing::STORE_SCHEMA_VERSION,
    );
    assert!(suffix_path.is_file());
    assert!(!prefix_path.exists());
    hs(dir.path())
        .args(["edit", &slug, "--title", "Writable after activation"])
        .assert()
        .success();
}

#[test]
fn provider_copy_retries_use_one_destination_ticket() {
    let source = tempfile::tempdir().unwrap();
    let destination = tempfile::tempdir().unwrap();
    hs(source.path())
        .args(["init", "--prefix", "SRC"])
        .assert()
        .success();
    hs(destination.path())
        .args(["init", "--prefix", "DST"])
        .assert()
        .success();
    let slug = new_ticket(source.path(), "copy through real cli");
    for _ in 0..2 {
        hs(source.path())
            .args([
                "provider-copy",
                &slug,
                "--to",
                destination.path().to_str().unwrap(),
                "--operation-id",
                "cli-e2e-operation",
            ])
            .assert()
            .success()
            .stdout(predicate::str::contains("cli-e2e-operation"));
    }
    let tickets = hotsheet_ticketing::FsStore::open(destination.path())
        .unwrap()
        .list_tickets()
        .unwrap();
    assert_eq!(tickets.len(), 1);
    assert_eq!(
        tickets[0]
            .transferred_from
            .as_deref()
            .unwrap()
            .split(':')
            .count(),
        2
    );
}

#[test]
fn import_normalizes_close_state_and_retains_the_hs1_number() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let export = root.path().join("hotsheet-export.json");
    std::fs::write(
        &export,
        r#"{
          "exportVersion": 1,
          "project": {"name":"Demo","ticketPrefix":"HS"},
          "tickets": [
            {"ticket_number":"HS-1","title":"done","status":"completed","up_next":true,
             "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-02T00:00:00Z",
             "completed_at":"2026-01-02T00:00:00Z"},
            {"ticket_number":"HS-2","title":"removed","status":"deleted","up_next":true,
             "created_at":"2026-01-03T00:00:00Z","updated_at":"2026-01-04T00:00:00Z",
             "deleted_at":"2026-01-05T00:00:00Z"}
          ]
        }"#,
    )
    .unwrap();

    hs(&store)
        .args(["import", export.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("Imported 2 ticket(s)"));
    hs(&store)
        .args(["import", export.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("skipped 2 already present"));

    let files = std::fs::read_dir(store.join("tickets"))
        .unwrap()
        .flat_map(|shard| std::fs::read_dir(shard.unwrap().path()).unwrap())
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 2);
    // The HS1 ticket numbers are retained (and survive the idempotent re-import) so old
    // references resolve/search against the new tickets (HS2-4H2ZR1).
    assert!(files.iter().all(|text| text.contains("legacy_number: HS-")));
    let done = files
        .iter()
        .find(|text| text.contains("title: done"))
        .unwrap();
    assert!(done.contains("status: completed"));
    assert!(done.contains("close_reason: completed"));
    assert!(done.contains("legacy_number: HS-1"));
    assert!(!done.contains("up_next: true"));
    let removed = files
        .iter()
        .find(|text| text.contains("title: removed"))
        .unwrap();
    assert!(removed.contains("status: deleted"));
    assert!(removed.contains("close_reason: obsolete"));
    assert!(removed.contains("closed_at: 2026-01-05T00:00:00Z"));
    assert!(removed.contains("legacy_number: HS-2"));
    assert!(!removed.contains("up_next: true"));
}

/// HS2-D0XKZS: import never re-initializes an existing store it cannot open.
#[cfg(unix)]
#[test]
fn hs2_d0xkzs_import_exits_nonzero_instead_of_re_initializing_an_unopenable_store() {
    let root = tempfile::tempdir().unwrap();
    let store_path = root.path().join("store");
    hotsheet_ticketing::FsStore::init(&store_path, &hotsheet_ticketing::StoreMetadata::new("KEEP"))
        .unwrap();
    let metadata = store_path.join("hotsheet-store.json");
    let target = root.path().join("unmounted/hotsheet-store.json");
    std::fs::remove_file(&metadata).unwrap();
    std::os::unix::fs::symlink(&target, &metadata).unwrap();
    let export = root.path().join("hotsheet-export.json");
    std::fs::write(
        &export,
        r#"{"exportVersion":1,"project":{"ticketPrefix":"EXP"},"tickets":[{"ticket_number":"HS-1","title":"Synthetic"}]}"#,
    )
    .unwrap();
    hs(&store_path)
        .args(["import", export.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("refusing to re-initialize"));
    assert_eq!(std::fs::read_link(&metadata).unwrap(), target);
}

#[test]
fn import_retry_repairs_attachments_without_rewriting_edits_and_commits_recovery() {
    let root = tempfile::tempdir().unwrap();
    let store_path = root.path().join("store");
    let export = root.path().join("hotsheet-export.json");
    let run = || {
        let mut command = hs(&store_path);
        command
            .env("GIT_AUTHOR_NAME", "Hot Sheet test")
            .env("GIT_AUTHOR_EMAIL", "hotsheet@example.invalid")
            .env("GIT_COMMITTER_NAME", "Hot Sheet test")
            .env("GIT_COMMITTER_EMAIL", "hotsheet@example.invalid");
        command
    };
    std::fs::write(
        &export,
        r#"{
      "exportVersion": 1,
      "project": {"name":"Retry demo","ticketPrefix":"HS"},
      "tickets": [{"ticket_number":"HS-1","title":"Original title",
        "created_at":"2026-01-01T00:00:00Z","updated_at":"2026-01-02T00:00:00Z",
        "attachments":[
          {"original_filename":"first.png","stored_path":"attachments/first.png"},
          {"original_filename":"second.png","stored_path":"attachments/second.png"}
        ]}]
    }"#,
    )
    .unwrap();
    std::fs::create_dir_all(root.path().join("attachments")).unwrap();
    std::fs::write(root.path().join("attachments/first.png"), b"FIRST").unwrap();
    run()
        .args(["import", export.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("reading staged attachment"));
    let store = hotsheet_ticketing::FsStore::open(&store_path).unwrap();
    let ticket = store.list_tickets().unwrap().remove(0);
    let checkpoint = store_path
        .join("hotsheet-hs1-import-pending")
        .join(format!("{}.json", ticket.id));
    assert!(checkpoint.is_file());
    assert_eq!(ticket.attachments.len(), 1);
    run()
        .args([
            "edit",
            &ticket.slug,
            "--title",
            "User title",
            "--note",
            "Keep this note",
        ])
        .assert()
        .success();
    let edited = store.read_ticket(&ticket.id).unwrap();
    // Completed files no longer need the staging source on a retry.
    std::fs::remove_file(root.path().join("attachments/first.png")).unwrap();
    run()
        .args(["import", export.to_str().unwrap()])
        .assert()
        .failure();
    assert!(checkpoint.is_file());
    std::fs::write(root.path().join("attachments/second.png"), b"SECOND").unwrap();
    run()
        .args(["import", export.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Imported 0 ticket(s) (1 attachment file(s)), skipped 1 already present",
        ));
    let repaired = store.read_ticket(&ticket.id).unwrap();
    assert_eq!(repaired.title, edited.title);
    assert_eq!(repaired.notes, edited.notes);
    assert_eq!(repaired.updated_at, edited.updated_at);
    assert_eq!(repaired.attachments.len(), 2);
    for (name, bytes) in [
        ("first.png", b"FIRST".as_slice()),
        ("second.png", b"SECOND".as_slice()),
    ] {
        let attachment = repaired
            .attachments
            .iter()
            .find(|att| att.filename == name)
            .unwrap();
        assert_eq!(
            store.read_attachment(&ticket.id, &attachment.id).unwrap().1,
            bytes
        );
    }
    assert!(!checkpoint.exists());
    let git = |args: &[&str]| {
        let output = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(&store_path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(git(&["status", "--porcelain"]).is_empty());
    let repaired_head = git(&["rev-parse", "HEAD"]);
    run()
        .args(["import", export.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Imported 0 ticket(s) (0 attachment file(s)), skipped 1 already present",
        ))
        .stderr(predicate::str::contains("warning:").not());
    assert_eq!(git(&["rev-parse", "HEAD"]), repaired_head);
    assert!(git(&["status", "--porcelain"]).is_empty());
    assert_eq!(store.list_tickets().unwrap().len(), 1);
}

#[test]
fn checkout_repo_size_reports_code_store_attachments_and_unsupported_sources() {
    let checkout = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    for dir in [checkout.path(), store.path()] {
        let status = hotsheet_ticketing::git::command_in(dir)
            .args(["init", "-q"])
            .status()
            .unwrap();
        assert!(status.success());
    }
    std::fs::create_dir_all(store.path().join("attachments/01ABC")).unwrap();
    std::fs::write(
        store.path().join("attachments/01ABC/shot.png"),
        vec![0u8; 1500],
    )
    .unwrap();
    std::fs::write(
        home.path().join("providers.json"),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/web","default":false,"settings":{}}]}"#,
    )
    .unwrap();
    let cli = || {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.env("HOTSHEET_HOME", home.path());
        cmd
    };
    cli()
        .args(["checkout", "register"])
        .arg(checkout.path())
        .args(["--alias", "sized", "--store"])
        .arg(store.path())
        .assert()
        .success();
    cli()
        .arg("-C")
        .arg(home.path())
        .args([
            "checkout",
            "add-source",
            "sized",
            "github-main",
            "github",
            "acme/web",
        ])
        .assert()
        .success();

    let output = cli()
        .args(["checkout", "repo-size", "sized", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["level"], "ok");
    let entries = report["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3, "{report}");
    assert_eq!(entries[0]["kind"], "code");
    assert_eq!(entries[0]["status"], "measured");
    assert_eq!(entries[1]["status"], "measured");
    assert_eq!(entries[1]["attachments"]["bytes"], 1500);
    assert_eq!(entries[2]["provider"], "github");
    assert_eq!(entries[2]["status"], "unsupported");

    // The default reference is the current directory; the text report names each entry.
    cli()
        .current_dir(checkout.path())
        .args(["checkout", "repo-size"])
        .assert()
        .success()
        .stdout(predicate::str::contains("code     sized"))
        .stdout(predicate::str::contains("attachments 1.5 kB in 1 files"))
        .stdout(predicate::str::contains("unsupported"));
    cli()
        .args(["checkout", "repo-size", "no-such-checkout"])
        .assert()
        .failure();
}

#[test]
fn checkout_compact_previews_and_requires_exact_execution_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let store_root = root.path().join("tickets");
    let remote = root.path().join("remote.git");
    let home = root.path().join("home");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&store_root).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let output = hotsheet_ticketing::git::command_in(dir)
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&store_root, &["init", "-q", "-b", "main"]);
    git(&store_root, &["config", "user.name", "Test"]);
    git(&store_root, &["config", "user.email", "test@example.com"]);
    let store = hotsheet_ticketing::FsStore::init(
        &store_root,
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap()
    .with_deferred_push();
    git(&store_root, &["add", "-A"]);
    git(&store_root, &["commit", "-qm", "store"]);
    let old = hotsheet_model::Timestamp::new("2025-01-01T00:00:00Z");
    let id = hotsheet_model::Ulid::new();
    let mut ticket =
        hotsheet_model::Ticket::new(id, "HS-OLD", "Old", "task", old.clone(), old.clone());
    ticket.status = hotsheet_model::Status::Completed;
    ticket.completed_at = Some(old.clone());
    store.write_ticket_committing(&ticket).unwrap();
    store
        .write_attachment(
            &id,
            hotsheet_model::Ulid::new(),
            old.clone(),
            "large.png",
            b"large attachment payload",
        )
        .unwrap();
    let removed_id = hotsheet_model::Ulid::new();
    store
        .write_attachment(
            &id,
            removed_id,
            old.clone(),
            "removed.png",
            b"synthetic removed payload",
        )
        .unwrap();
    store.remove_attachment(&id, &removed_id, old).unwrap();
    git(
        root.path(),
        &["init", "-q", "--bare", &remote.to_string_lossy()],
    );
    git(
        &store_root,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    git(&store_root, &["push", "-q", "origin", "main"]);
    let mut register = Command::new(workspace_bin::path("hotsheet-cli"));
    register
        .env("HOTSHEET_HOME", &home)
        .args(["checkout", "register"])
        .arg(&project)
        .args(["--alias", "compact", "--store"])
        .arg(&store_root)
        .assert()
        .success();
    let source = hotsheet_ticketing::checkouts::TicketSource::git(&store_root).connection_id;
    let cli = || {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.env("HOTSHEET_HOME", &home);
        cmd
    };
    let output = cli()
        .args([
            "checkout",
            "compact",
            &source,
            "compact",
            "--min-age-days",
            "30",
            "--oversized-bytes",
            "10",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let plan: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(plan["candidates"][0]["ticket_slug"], "HS-OLD");
    assert!(plan["candidates"].as_array().unwrap().iter().any(|item| {
        item["reason"] == "orphaned"
            && item["filename"] == "removed.png"
            && item["historical_blobs"][0]["oid"].as_str().is_some()
    }));
    assert!(plan.get("remote").is_none());
    let backup = root.path().join("backup.git");
    cli()
        .args([
            "checkout",
            "compact",
            &source,
            "compact",
            "--min-age-days",
            "30",
            "--oversized-bytes",
            "10",
            "--execute",
            "--backup",
        ])
        .arg(&backup)
        .args(["--confirm", "wrong"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("confirmation must exactly match"));
    assert!(!backup.exists());
    cli()
        .args([
            "checkout",
            "compact",
            &source,
            "compact",
            "--min-age-days",
            "30",
            "--oversized-bytes",
            "10",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Deleted history:"))
        .stdout(predicate::str::contains("Git LFS"))
        .stdout(predicate::str::contains("--execute --backup"));
    let confirmation = format!(
        "rewrite {} {}",
        plan["branch"].as_str().unwrap(),
        plan["fingerprint"].as_str().unwrap()
    );
    cli()
        .args([
            "checkout",
            "compact",
            &source,
            "compact",
            "--min-age-days",
            "30",
            "--oversized-bytes",
            "10",
            "--execute",
            "--backup",
        ])
        .arg(&backup)
        .args(["--confirm", &confirmation])
        .assert()
        .success();
    cli()
        .args(["checkout", "compact", &source, "compact", "--recover"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "recovery requires a clean checkout",
        ));
    git(&store_root, &["fetch", "-q", "origin"]);
    git(&store_root, &["reset", "--hard", "origin/main"]);
    cli()
        .args(["checkout", "compact", &source, "compact", "--recover"])
        .assert()
        .success()
        .stdout(predicate::str::contains("recovery guard cleared"));
}

#[test]
fn checkout_register_list_and_resolve_are_store_independent() {
    let checkout = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    std::fs::write(
        home.path().join("providers.json"),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/web","default":false,"settings":{}}]}"#,
    )
    .unwrap();
    let mut register = Command::new(workspace_bin::path("hotsheet-cli"));
    register
        .env("HOTSHEET_HOME", home.path())
        .args([
            "checkout",
            "register",
            checkout.path().to_str().unwrap(),
            "--alias",
            "web",
            "--store",
            store.path().to_str().unwrap(),
            "--repository",
            "github.com/acme/web",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"alias\": \"web\""));

    let mut list = Command::new(workspace_bin::path("hotsheet-cli"));
    list.env("HOTSHEET_HOME", home.path())
        .args(["checkout", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("github.com/acme/web"));

    let resolved = Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args(["checkout", "resolve", "web"])
        .output()
        .unwrap();
    assert!(resolved.status.success());
    // HS2-CTV942: the registered root is the canonical spelling (long, never `\\?\`),
    // read from the JSON so Windows backslashes compare unescaped.
    let resolved: serde_json::Value = serde_json::from_slice(&resolved.stdout).unwrap();
    assert_eq!(
        resolved["root"].as_str(),
        hotsheet_sync::paths::canonicalize(checkout.path())
            .unwrap()
            .to_str()
    );

    let mut add_source = Command::new(workspace_bin::path("hotsheet-cli"));
    add_source
        .env("HOTSHEET_HOME", home.path())
        .arg("-C")
        .arg(home.path())
        .args([
            "checkout",
            "add-source",
            "web",
            "github-main",
            "github",
            "acme/web",
            "--default",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            r#""default_source": "github-main""#,
        ));
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args([
            "checkout",
            "register",
            checkout.path().to_str().unwrap(),
            "--alias",
            "web",
            "--store",
            store.path().to_str().unwrap(),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "\"connection_id\": \"github-main\"",
        ))
        .stdout(predicate::str::contains(
            "\"default_source\": \"github-main\"",
        ));
    let mut remove_source = Command::new(workspace_bin::path("hotsheet-cli"));
    remove_source
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_STORE")
        .current_dir(home.path())
        .arg("-C")
        .arg(home.path())
        .args(["checkout", "remove-source", "web", "github-main"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Removed ticket source 'github-main'",
        ));
    let mut resolved = Command::new(workspace_bin::path("hotsheet-cli"));
    resolved
        .env("HOTSHEET_HOME", home.path())
        .args(["checkout", "resolve", "web"])
        .assert()
        .success()
        .stdout(predicate::str::contains("github-main").not());
}

#[test]
fn checkout_clear_default_survives_fresh_cli_processes_and_reregistration() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    let root = project.path().to_str().unwrap();
    let store_path = store.path().to_str().unwrap();
    let run = |args: &[&str]| -> serde_json::Value {
        let output = Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", home.path())
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&output).unwrap()
    };
    let registered = run(&["checkout", "register", root, "--store", store_path]);
    let source = registered["default_source"].as_str().unwrap();
    let cleared = run(&["checkout", "set-default", root, "--clear"]);
    assert!(cleared["default_source"].is_null());
    assert_eq!(cleared["default_source_cleared"], true);
    let resolved = run(&["checkout", "resolve", root]);
    assert!(resolved["default_source"].is_null());
    let reopened = run(&["checkout", "register", root, "--store", store_path]);
    assert!(reopened["default_source"].is_null());
    assert_eq!(reopened["default_source_cleared"], true);
    let selected = run(&["checkout", "set-default", root, source]);
    assert_eq!(selected["default_source"], source);
    assert!(selected["default_source_cleared"].is_null());
}

#[test]
fn checkout_source_color_is_project_local_and_has_stable_json() {
    let home = tempfile::tempdir().unwrap();
    let store = tempfile::tempdir().unwrap();
    std::fs::write(
        store.path().join("providers.json"),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/issues","default":false,"settings":{}}]}"#,
    )
    .unwrap();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let first_root = first.path().to_str().unwrap();
    let second_root = second.path().to_str().unwrap();
    let run = |args: &[&str]| -> serde_json::Value {
        let output = Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", home.path())
            .arg("-C")
            .arg(store.path())
            .args(args)
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&output).unwrap()
    };
    let first_id = run(&["checkout", "register", first_root])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let second_id = run(&["checkout", "register", second_root])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    for root in [first_root, second_root] {
        run(&[
            "checkout",
            "add-source",
            root,
            "github-main",
            "github",
            "acme/issues",
        ]);
    }
    let inspect = |root| run(&["checkout", "source-color", root, "github-main"]);
    assert_eq!(
        inspect(first_root),
        serde_json::json!({
            "checkout_id": first_id,
            "connection_id": "github-main",
            "color": "#6b7280"
        })
    );
    let first_color = run(&[
        "checkout",
        "set-source-color",
        first_root,
        "github-main",
        "#3b82f6",
    ]);
    assert_eq!(first_color["color"], "#3b82f6");
    assert_eq!(inspect(first_root), first_color);
    assert_eq!(inspect(second_root)["color"], "#6b7280");
    let second_color = run(&[
        "checkout",
        "set-source-color",
        second_root,
        "github-main",
        "#ef4444",
    ]);
    assert_eq!(second_color["checkout_id"], second_id);
    assert_eq!(second_color["color"], "#ef4444");
    assert_eq!(inspect(first_root)["color"], "#3b82f6");

    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args([
            "checkout",
            "set-source-color",
            first_root,
            "github-main",
            "red",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unsupported ticket source color"));
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args(["checkout", "source-color", first_root, "missing"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("is not linked"));
    assert_eq!(inspect(first_root)["color"], "#3b82f6");
    assert_eq!(
        run(&[
            "checkout",
            "set-source-color",
            first_root,
            "github-main",
            "#6b7280",
        ])["color"],
        "#6b7280"
    );
    assert_eq!(inspect(first_root)["color"], "#6b7280");
    assert_eq!(inspect(second_root)["color"], "#ef4444");
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args([
            "checkout",
            "set-source-color",
            first_root,
            "github-main",
            "transparent",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unsupported ticket source color"));
}

#[test]
fn setup_refresh_preserves_a_project_github_source() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let store_dir = tempfile::tempdir().unwrap();
    hotsheet_ticketing::FsStore::init_git(
        store_dir.path(),
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap();
    std::fs::write(
        store_dir.path().join("providers.json"),
        r#"{"connections":[{"id":"github-issues","provider":"github","locator":"acme/issues","default":false,"settings":{}}]}"#,
    )
    .unwrap();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .arg("-C")
        .arg(store_dir.path())
        .args([
            "checkout",
            "register",
            project.path().to_str().unwrap(),
            "--store",
            store_dir.path().to_str().unwrap(),
        ])
        .assert()
        .success();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .arg("-C")
        .arg(store_dir.path())
        .args([
            "checkout",
            "add-source",
            project.path().to_str().unwrap(),
            "github-issues",
            "github",
            "acme/issues",
            "--default",
        ])
        .assert()
        .success();

    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args([
            "-C",
            store_dir.path().to_str().unwrap(),
            "setup",
            "--refresh",
            "--project",
            project.path().to_str().unwrap(),
            "--json",
        ])
        .assert()
        .success();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", home.path())
        .args(["checkout", "resolve", project.path().to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "\"connection_id\": \"github-issues\"",
        ))
        .stdout(predicate::str::contains(
            "\"default_source\": \"github-issues\"",
        ));
}

#[cfg(unix)]
#[test]
fn launch_opens_the_project_and_injects_the_running_server() {
    fn assert_project_launch(
        output: Vec<u8>,
        arg: &str,
        project: &std::path::Path,
        identity: &str,
    ) {
        let output = String::from_utf8(output).unwrap();
        let fields = output.trim_end().split('|').collect::<Vec<_>>();
        assert_eq!(fields.len(), 6, "{output}");
        assert!(fields[0].starts_with("http://127.0.0.1:"), "{output}");
        assert!(!fields[1].is_empty(), "{output}");
        assert_eq!(fields[2], arg);
        assert_eq!(
            fields[3],
            hotsheet_sync::paths::canonicalize(project)
                .unwrap()
                .to_string_lossy()
        );
        assert_eq!(fields[4], identity);
        let stores: Vec<String> = serde_json::from_str(fields[5]).unwrap();
        assert_eq!(stores.len(), 1);
    }
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let store = root.path().join("tickets");
    let home = root.path().join("home");
    let mut host = TemporaryLaunchHost::new(&home);
    std::fs::create_dir_all(&project).unwrap();
    let nested = project.join("src/nested");
    std::fs::create_dir_all(&nested).unwrap();
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let linked = project.join(".hotsheet");
    std::fs::create_dir_all(&linked).unwrap();
    std::fs::write(linked.join("store"), format!("{}\n", store.display())).unwrap();

    let agent = root.path().join("fake-agent");
    std::fs::write(
        &agent,
        "#!/bin/sh\nprintf '%s|%s|%s|%s|%s|%s\\n' \"$HOTSHEET_SERVER\" \"$HOTSHEET_SECRET\" \"$1\" \"$HOTSHEET_PROJECT\" \"$HOTSHEET_PERMISSION_PROJECT\" \"$HOTSHEET_USAGE_STORES\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plugin = home.join("plugins/fake");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "## Fake agent\n").unwrap();
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"id = "fake"
display_name = "Fake"
product_name = "Fake Agent"
tier = "cli-agent"
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[launch]
program = "{}"
[hooks]
target = ".fake/settings.json"
event = "PreToolUse"
command = "hotsheet-cli permission-hook"
"#,
            agent.display()
        ),
    )
    .unwrap();

    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": "http://127.0.0.1:4567",
            "secret": "route-back",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();

    let mut command = host.command();
    let output = command
        .current_dir(&nested)
        .args(["launch", "fake", "--", "hello"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"));
    let identity = registry
        .resolve(project.to_str().unwrap())
        .unwrap()
        .permission_identity();
    assert_project_launch(output, "hello", &project, &identity);
    assert!(project.join(".fake/settings.json").is_file());
    assert!(
        !nested.join(".fake/settings.json").is_file(),
        "subdirectory launch installs provider config at the checkout root"
    );

    // One exact adjacent source is accepted and persisted without -C or a legacy link.
    let adjacent_project = root.path().join("adjacent");
    let adjacent_store = root.path().join("adjacent.hs2");
    std::fs::create_dir(&adjacent_project).unwrap();
    hotsheet_ticketing::FsStore::init_git(
        &adjacent_store,
        &hotsheet_ticketing::StoreMetadata::new("AD"),
    )
    .unwrap();
    let adjacent_instance = hotsheet_cli::external_launch::instance_path(&home, &adjacent_store);
    std::fs::write(
        adjacent_instance,
        serde_json::json!({
            "pid": std::process::id(), "url": "http://127.0.0.1:4567",
            "secret": "route-back", "store_path": hotsheet_sync::paths::canonicalize(&adjacent_store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let mut adjacent = host.command();
    let output = adjacent
        .current_dir(&adjacent_project)
        .args(["launch", "fake", "--", "adjacent"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let adjacent_identity = registry
        .resolve(adjacent_project.to_str().unwrap())
        .unwrap()
        .permission_identity();
    assert_project_launch(output, "adjacent", &adjacent_project, &adjacent_identity);
    assert_eq!(
        registry
            .resolve(adjacent_project.to_str().unwrap())
            .unwrap()
            .default_source,
        Some(hotsheet_ticketing::git_connection_id(
            &hotsheet_ticketing::FsStore::open(&adjacent_store).unwrap()
        ))
    );

    // A registered non-adjacent default resolves directly.
    let registered_project = root.path().join("registered");
    let registered_store = root.path().join("registered-tickets");
    std::fs::create_dir(&registered_project).unwrap();
    hotsheet_ticketing::FsStore::init_git(
        &registered_store,
        &hotsheet_ticketing::StoreMetadata::new("RG"),
    )
    .unwrap();
    registry
        .register(
            &registered_project,
            None,
            None,
            vec![registered_store.clone()],
        )
        .unwrap();
    let registered_instance =
        hotsheet_cli::external_launch::instance_path(&home, &registered_store);
    std::fs::write(
        registered_instance,
        serde_json::json!({
            "pid": std::process::id(), "url": "http://127.0.0.1:4567",
            "secret": "route-back", "store_path": hotsheet_sync::paths::canonicalize(&registered_store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let mut registered = host.command();
    let output = registered
        .current_dir(&registered_project)
        .args(["launch", "fake", "--", "registered"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let registered_identity = registry
        .resolve(registered_project.to_str().unwrap())
        .unwrap()
        .permission_identity();
    assert_project_launch(
        output,
        "registered",
        &registered_project,
        &registered_identity,
    );

    let created_project = root.path().join("created");
    let created_store = hotsheet_sync::paths::canonicalize(root.path())
        .unwrap()
        .join("chosen-ticket-store");
    std::fs::create_dir(&created_project).unwrap();
    let created_instance = hotsheet_cli::external_launch::instance_path(&home, &created_store);
    std::fs::write(
        created_instance,
        serde_json::json!({
            "pid": std::process::id(), "url": "http://127.0.0.1:4567",
            "secret": "route-back", "store_path": created_store,
        })
        .to_string(),
    )
    .unwrap();
    let mut created = host.command();
    let output = created
        .current_dir(&created_project)
        .args([
            "launch",
            "fake",
            "--create-ticket-store",
            created_store.to_str().unwrap(),
            "--",
            "created",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let created_identity = registry
        .resolve(created_project.to_str().unwrap())
        .unwrap()
        .permission_identity();
    assert_project_launch(output, "created", &created_project, &created_identity);
    assert!(created_store.join("hotsheet-store.json").is_file());
    host.stop();
}

/// A launched session gets its own worker id, and whatever it leaves claimed is released when it
/// exits, with the tool's exit code passed through (HS2-1VAW1C). `release --all` is the same
/// safety net by hand.
#[cfg(unix)]
#[test]
fn launch_releases_the_claims_its_session_left_behind() {
    use hotsheet_model::{Timestamp, Ulid};
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let store_path = root.path().join("tickets");
    let home = root.path().join("home");
    let mut host = TemporaryLaunchHost::new(&home);
    std::fs::create_dir_all(&project).unwrap();
    let store = hotsheet_ticketing::FsStore::init_git(
        &store_path,
        &hotsheet_ticketing::StoreMetadata::new("HS"),
    )
    .unwrap();
    // HS2-FVRH24: a remote makes the release a headless-published commit that launch must
    // kick to a host before it exits.
    let remote = root.path().join("remote.git");
    for args in [
        vec!["init", "--quiet", "--bare", remote.to_str().unwrap()],
        vec![
            "-C",
            store_path.to_str().unwrap(),
            "remote",
            "add",
            "origin",
            remote.to_str().unwrap(),
        ],
    ] {
        assert!(
            hotsheet_ticketing::git::command()
                .args(&args)
                .status()
                .unwrap()
                .success()
        );
    }
    let ticket = |title: &str| {
        hotsheet_ticketing::ops::create(
            &store,
            Ulid::new(),
            "HS",
            Timestamp::new("2026-09-28T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: title.into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    let left = ticket("left claimed by the session");
    let other = ticket("claimed by someone else");
    let cli = workspace_bin::path("hotsheet-cli");
    let store_arg = store_path.display().to_string();
    let bootstrap = home.join("server-bootstrap.hs2");
    Command::new(workspace_bin::path("hotsheet-cli"))
        .args([
            "-C",
            &store_arg,
            "claim",
            &other.slug,
            "--worker",
            "someone",
        ])
        .assert()
        .success();

    // The fake tool claims with the worker id it was given, reports it, then exits non-zero
    // without releasing.
    let agent = root.path().join("fake-agent");
    std::fs::write(
        &agent,
        format!(
            // HS2-D871T2: stop signals the host and terminal cleanup waits for unregistration.
            // Also wait for process exit so an in-flight sync cannot commit the release first.
            r#"#!/bin/sh
'{cli}' -C '{store_arg}' claim {slug} --worker "$HOTSHEET_WORKER_ID" >/dev/null || exit 9
printf '%s\n' "$HOTSHEET_WORKER_ID"
printf '%s:%s\n' "$HOTSHEET_ACTOR_ROLE" "$HOTSHEET_ACTOR_ID" >&2
stop_output=$('{cli}' -C '{bootstrap}' serve --stop --kill-all-terminals) || exit 8
server_pid=$(printf '%s\n' "$stop_output" | sed -n 's/^  pid=\([0-9][0-9]*\) .*/\1/p')
test -n "$server_pid" || exit 8
attempts=100
while :; do
    case $(ps -p "$server_pid" -o stat=) in
        ''|Z*) break ;;
    esac
    attempts=$((attempts - 1))
    test "$attempts" -gt 0 || exit 8
    sleep 0.05
done
exit 3
"#,
            cli = cli.display(),
            slug = left.slug,
            bootstrap = bootstrap.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plugin = home.join("plugins/fake");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "## Fake agent\n").unwrap();
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            r#"id = "fake"
display_name = "Fake"
product_name = "Fake Agent"
tier = "cli-agent"
[instructions]
target = "AGENTS.md"
section = "instructions.md"
[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = ["--path", "{{store}}"]
[launch]
program = "{}"
[hooks]
target = ".fake/settings.json"
event = "PreToolUse"
command = "hotsheet-cli permission-hook"
"#,
            agent.display()
        ),
    )
    .unwrap();
    let output = host
        .command()
        .current_dir(&project)
        .args(["launch", "fake", "--ticket-store", &store_arg])
        .output()
        .unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    // HS2-AWQW0F: a launch that fails before the tool runs exits 1; say why.
    assert_eq!(
        output.status.code(),
        Some(3),
        "the tool's exit code passes through; launch stderr:\n{stderr}"
    );
    let worker = String::from_utf8(output.stdout).unwrap().trim().to_string();
    assert!(
        worker.starts_with("fake-"),
        "worker id {worker:?}; launch stderr:\n{stderr}"
    );
    // HS2-RD4M29: the launched AI session acts as `ai` under its worker id.
    assert!(stderr.contains(&format!("ai:{worker}\n")), "{stderr}");
    assert!(
        stderr.contains(&format!("Released claims left by fake: {}", left.slug)),
        "{stderr}"
    );
    // HS2-FVRH24: the release commits are kicked to a host before launch exits. The tool
    // stopped the host, so launch says they may be local only.
    assert!(hotsheet_cli::external_launch::running_servers(&home).is_empty());
    host.stopped = true;
    let released_at = stderr.find("Released claims left by fake").unwrap();
    assert!(
        stderr[released_at..].contains("may be local only (no Hot Sheet host is running)"),
        "the release commit is kicked after the release: {stderr}"
    );
    let reread = |slug: &hotsheet_model::Ticket| store.read_ticket(&slug.id).unwrap();
    assert_eq!(reread(&left).claimed_by, None);
    assert_eq!(
        reread(&left)
            .claim_history
            .first()
            .map(|event| event.worker.clone()),
        Some(worker)
    );
    assert_eq!(reread(&other).claimed_by.as_deref(), Some("someone"));

    // `release --all` releases one worker's claims and nobody else's.
    Command::new(workspace_bin::path("hotsheet-cli"))
        .args(["-C", &store_arg, "release", "--all", "--worker", "someone"])
        .assert()
        .success()
        .stdout(format!("Released {}\n", other.slug));
    assert_eq!(reread(&other).claimed_by, None);
    Command::new(workspace_bin::path("hotsheet-cli"))
        .args(["-C", &store_arg, "release", "--all", "--worker", "someone"])
        .assert()
        .success()
        .stdout("someone holds no claims\n");
}

#[cfg(unix)]
#[test]
fn launch_requires_only_the_project_with_zero_or_mixed_sources() {
    let root = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut host = TemporaryLaunchHost::new(home.path());
    let agent = root.path().join("fake-agent");
    std::fs::write(
        &agent,
        "#!/bin/sh\nprintf '%s|%s\\n' \"$HOTSHEET_PROJECT\" \"$HOTSHEET_PERMISSION_PROJECT\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let plugin = home.path().join("plugins/fake");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(plugin.join("instructions.md"), "## Fake agent\n").unwrap();
    std::fs::write(
        plugin.join("manifest.toml"),
        format!(
            "id = \"fake\"\ndisplay_name = \"Fake\"\nproduct_name = \"Fake Agent\"\ntier = \"cli-agent\"\n[instructions]\ntarget = \"AGENTS.md\"\nsection = \"instructions.md\"\n[mcp]\ntarget = \".mcp.json\"\nformat = \"claude-json\"\nserver_name = \"hotsheet\"\ncommand = \"hotsheet-mcp\"\nargs = [\"--path\", \"{{store}}\"]\n[launch]\nprogram = \"{}\"\n[hooks]\ntarget = \".fake/settings.json\"\nevent = \"PreToolUse\"\ncommand = \"hotsheet-cli permission-hook\"\n",
            agent.display()
        ),
    )
    .unwrap();
    let empty = root.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    // HS2-HA63BE: a fixture server that exits during startup must expose its own bounded
    // diagnostic; the next launch must still start a clean server for the same project.
    let failed = host
        .command()
        .env("HOTSHEET_TEST_SERVER_OWNER_PID", "invalid")
        .current_dir(&empty)
        .args(["launch", "fake"])
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let diagnostic = String::from_utf8_lossy(&failed.stderr);
    assert!(
        diagnostic.contains("isolated server stderr (first 4096 bytes)")
            && diagnostic.contains("invalid digit found in string"),
        "unexpected isolated startup diagnostic: {diagnostic}"
    );
    let mut zero = host.command();
    let zero_output = zero
        .current_dir(&empty)
        .args(["launch", "fake"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.path().join("checkouts.json"));
    let empty_checkout = registry.resolve(empty.to_str().unwrap()).unwrap();
    assert!(empty_checkout.sources.is_empty());
    assert_eq!(
        String::from_utf8(zero_output).unwrap(),
        format!(
            "{}|{}\n",
            hotsheet_sync::paths::canonicalize(&empty)
                .unwrap()
                .display(),
            empty_checkout.permission_identity()
        )
    );

    let mixed = root.path().join("mixed");
    std::fs::create_dir(&mixed).unwrap();
    let stores = [
        root.path().join("first.hs2"),
        root.path().join("second.hs2"),
    ];
    for store in &stores {
        hotsheet_ticketing::FsStore::init_git(store, &hotsheet_ticketing::StoreMetadata::new("HS"))
            .unwrap();
    }
    let mut sources = stores
        .iter()
        .map(hotsheet_ticketing::checkouts::TicketSource::git)
        .collect::<Vec<_>>();
    for (connection_id, provider) in [
        ("github-work", "github-issues"),
        ("jira-work", "jira"),
        ("gitlab-work", "gitlab"),
    ] {
        sources.push(hotsheet_ticketing::checkouts::TicketSource {
            connection_id: connection_id.into(),
            provider: provider.into(),
            locator: "synthetic/project".into(),
        });
    }
    let providers =
        hotsheet_ticketing::ProviderConfigRegistry::new(home.path().join("providers.json"));
    providers
        .save(
            &sources
                .iter()
                .filter(|source| source.provider != "git")
                .map(|source| hotsheet_ticketing::ProviderConnection {
                    id: source.connection_id.clone(),
                    provider: source.provider.clone(),
                    locator: source.locator.clone(),
                    name: None,
                    default: false,
                    disabled: false,
                    settings: serde_json::json!({}),
                })
                .collect::<Vec<_>>(),
        )
        .unwrap();
    registry
        .register_registered_sources(
            &providers,
            &mixed,
            Some("mixed-alias"),
            None,
            sources.clone(),
            Some("jira-work".into()),
        )
        .unwrap();
    let mut multiple = host.command();
    let mixed_output = multiple
        .current_dir(&empty)
        .args(["launch", "fake", "--project", "mixed-alias"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let mixed_checkout = registry.resolve(mixed.to_str().unwrap()).unwrap();
    assert_eq!(mixed_checkout.sources.len(), sources.len());
    assert_eq!(mixed_checkout.default_source.as_deref(), Some("jira-work"));
    assert_eq!(
        String::from_utf8(mixed_output).unwrap(),
        format!(
            "{}|{}\n",
            hotsheet_sync::paths::canonicalize(&mixed)
                .unwrap()
                .display(),
            mixed_checkout.permission_identity()
        )
    );
    let identity = mixed_checkout.permission_identity();
    let git_default = sources[0].connection_id.clone();
    registry
        .set_registered_default_source(&providers, "mixed-alias", Some(&git_default))
        .unwrap();
    host.command()
        .current_dir(&empty)
        .args(["launch", "fake", "--project", "mixed-alias"])
        .assert()
        .success()
        .stdout(format!(
            "{}|{}\n",
            hotsheet_sync::paths::canonicalize(&mixed)
                .unwrap()
                .display(),
            identity
        ));
    assert_eq!(
        registry.resolve("mixed-alias").unwrap().sources.len(),
        sources.len()
    );
    host.stop();
}

#[test]
fn setup_registers_a_source_free_code_project_without_a_server() {
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_STORE") // HS2-DKES52: this setup fixture has no ticket source.
        .args([
            "setup",
            "claude",
            "--project",
            project.path().to_str().unwrap(),
            "--json",
        ])
        .assert()
        .success();
    let registry =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.path().join("checkouts.json"));
    let checkout = registry.resolve(project.path().to_str().unwrap()).unwrap();
    assert!(checkout.sources.is_empty());
    let mcp: serde_json::Value =
        serde_json::from_slice(&std::fs::read(project.path().join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(mcp["mcpServers"]["hotsheet"]["args"][0], "--project");
    assert_eq!(
        mcp["mcpServers"]["hotsheet"]["args"][1],
        hotsheet_sync::paths::canonicalize(project.path())
            .unwrap()
            .to_string_lossy()
            .as_ref()
    );
    assert!(!home.path().join("instances").exists());
}

#[test]
fn people_seed_github_uses_public_emails_and_reports_private_ones() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path()).arg("init").assert().success();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        for _ in 0..3 {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&mut stream);
            let body = if request.contains("/collaborators") {
                r#"[{"login":"dana"},{"login":"private"}]"#
            } else if request.contains("/users/dana") {
                r#"{"login":"dana","name":"Dana","email":"dana@example.com"}"#
            } else {
                r#"{"login":"private","name":"Private","email":null}"#
            };
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
        }
    });
    hs(dir.path())
        .env("HOTSHEET_API_KEY_GITHUB", "test")
        .args([
            "people",
            "seed-github",
            "--repo",
            "acme/app",
            "--api-base",
            &format!("http://{addr}"),
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Seeded 1 people"))
        .stdout(predicate::str::contains("private"));
    server.join().unwrap();
    let roster = std::fs::read_to_string(dir.path().join("people.json")).unwrap();
    assert!(roster.contains("dana@example.com"));
    assert!(!roster.contains("\"email\": \"private"));
}

#[test]
fn provider_new_uses_direct_github_api_without_writing_git_ticket() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    hs(dir.path()).arg("init").assert().success();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::fs::write(
        dir.path().join("providers.json"),
        format!(
            r#"{{"connections":[{{"id":"github-main","provider":"github","locator":"acme/repo","settings":{{"api_base":"http://{addr}","credential":{{"secret":"cli-github-fixture"}}}}}}]}}"#
        ),
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        assert!(request.starts_with("POST /repos/acme/repo/issues "));
        assert!(request.contains("authorization: Bearer fixture-token"));
        let body = r#"{"number":31,"title":"remote from cli","body":"","state":"open","state_reason":null,"html_url":"https://github.test/acme/repo/issues/31","created_at":"2026-08-26T00:00:00Z","updated_at":"2026-08-26T00:00:00Z","closed_at":null,"labels":[],"assignees":[],"pull_request":null}"#;
        write!(stream,"HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
    });
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .env("HOTSHEET_API_KEY_CLI_GITHUB_FIXTURE", "fixture-token")
        .args(["provider-new", "github-main", "remote from cli"])
        .assert()
        .success()
        .stdout(predicate::str::contains("github-main:31"));
    server.join().unwrap();
    assert!(
        hotsheet_ticketing::FsStore::open(dir.path())
            .unwrap()
            .list_tickets()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn init_new_ls_show_edit_close_flow() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();

    hs(p)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Initialized"));

    let slug = new_ticket(p, "Fix flicker");
    assert!(slug.starts_with("HS-"), "slug was {slug}");

    hs(p)
        .arg("ls")
        .assert()
        .success()
        .stdout(predicate::str::contains("Fix flicker"));

    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("title: Fix flicker"))
        .stdout(predicate::str::contains("status: not_started"));

    // Edit: status + title + up_next.
    hs(p)
        .args([
            "edit",
            &slug,
            "--status",
            "started",
            "--title",
            "Fix the flicker",
            "--up-next",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Updated"));

    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: started"))
        .stdout(predicate::str::contains("up_next: true"))
        .stdout(predicate::str::contains("title: Fix the flicker"));

    // Close with a reason (orthogonal to status).
    hs(p)
        .args(["close", &slug, "--reason", "completed"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Closed"));

    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("close_reason: completed"))
        .stdout(predicate::str::contains("closed_at:"));

    // HS2-N11T22: "works as designed" is a first-class close reason; unknown ones list it.
    hs(p)
        .args(["close", &slug, "--reason", "works_as_designed"])
        .assert()
        .success();
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("close_reason: works_as_designed"));
    hs(p)
        .args(["close", &slug, "--reason", "working"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("works_as_designed"));
}

#[test]
fn init_standalone_creates_git_store_links_project_and_sets_remote() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("code-project");
    let store = root.path().join("tickets-project");
    let remote = root.path().join("tickets-remote.git");
    std::fs::create_dir(&project).unwrap();
    Command::from_std(hotsheet_ticketing::git::command())
        .args(["init", "--bare", remote.to_str().unwrap()])
        .assert()
        .success();

    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(&project)
        .args([
            "init",
            "--standalone",
            "--at",
            store.to_str().unwrap(),
            "--remote",
            remote.to_str().unwrap(),
            "--prefix",
            "ACME",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Initialized standalone"));

    let opened = hotsheet_ticketing::FsStore::open(&store).unwrap();
    assert_eq!(opened.metadata().unwrap().ticket_prefix, "ACME");
    assert!(
        store.join(".git").is_dir(),
        "standalone store is a git repo"
    );
    assert!(hotsheet_cli::merge_driver_registered(&store));

    let linked = std::fs::read_to_string(project.join(hotsheet_cli::STORE_LINK)).unwrap();
    assert_eq!(
        linked.trim(),
        hotsheet_sync::paths::canonicalize(&store)
            .unwrap()
            .to_str()
            .unwrap()
    );
    let ignore = std::fs::read_to_string(project.join(".gitignore")).unwrap();
    // HS2-61ZMVA: the managed `.hotsheet2/` block ignores the link.
    assert!(ignore.lines().any(|line| line == "/.hotsheet2/*"));
    assert!(!ignore.lines().any(|line| line == hotsheet_cli::STORE_LINK));

    let origin = Command::from_std(hotsheet_ticketing::git::command())
        .current_dir(&store)
        .args(["remote", "get-url", "origin"])
        .output()
        .unwrap();
    assert!(origin.status.success());
    assert_eq!(
        String::from_utf8(origin.stdout).unwrap().trim(),
        remote.to_str().unwrap()
    );

    // The link is immediately useful: a command from the code repo needs no -C.
    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(&project)
        .env("HOTSHEET_HOME", root.path().join("hotsheet-home"))
        .arg("ls")
        .assert()
        .success();

    // Creating a "new" standalone store never overwrites an existing destination.
    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(&project)
        .args(["init", "--standalone", "--at", store.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("destination already exists"));
}

#[test]
fn bootstrap_prepares_a_clean_project_headlessly_and_is_idempotent() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("code project");
    let store = root.path().join("tickets project.hs2");
    let remote = root.path().join("tickets-remote.git");
    let home = root.path().join("hotsheet-home");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(
        project.join("CLAUDE.md"),
        "# User instructions\n\nKeep this text.\n",
    )
    .unwrap();
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"user-server":{"command":"user-command"}}}"#,
    )
    .unwrap();
    Command::from_std(hotsheet_ticketing::git::command())
        .args(["init", "--bare", remote.to_str().unwrap()])
        .assert()
        .success();

    let args = [
        "bootstrap",
        "--project",
        project.to_str().unwrap(),
        "--store",
        store.to_str().unwrap(),
        "--prefix",
        "ACME",
        "--tool",
        "claude",
        "--remote",
        remote.to_str().unwrap(),
    ];
    // HS2-PN848F: the shared .mcp.json stays portable, so bootstrap also registers an
    // absolute override in Claude Code's local scope for this checkout.
    let claude_config = root.path().join("claude-user/.claude.json");
    let mcp_bin = root.path().join("bin/hotsheet-mcp");
    std::fs::create_dir_all(mcp_bin.parent().unwrap()).unwrap();
    std::fs::write(&mcp_bin, "").unwrap();
    let mut user_bytes = None;
    for expected in ["Initialized standalone", "Reused standalone"] {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .env("HOTSHEET_CLAUDE_USER_CONFIG", &claude_config)
            .env("HOTSHEET_MCP_BIN", &mcp_bin)
            .args(args)
            .assert()
            .success()
            .stdout(predicate::str::contains(expected))
            .stdout(predicate::str::contains("Set up Claude Code"))
            .stdout(predicate::str::contains("origin is configured"))
            .stdout(predicate::str::contains(
                "replace <url> with the configured origin URL",
            ))
            .stdout(predicate::str::contains(format!(
                "hotsheet-cli -C '{}' backup-remote <url>",
                hotsheet_sync::paths::canonicalize(&store)
                    .unwrap()
                    .display()
            )))
            .stdout(predicate::str::contains("Notice:").not());
        let bytes = std::fs::read(&claude_config).unwrap();
        if let Some(previous) = &user_bytes {
            assert_eq!(
                previous, &bytes,
                "a second bootstrap leaves the override as is"
            );
        }
        user_bytes = Some(bytes);
    }
    let user: serde_json::Value = serde_json::from_slice(&user_bytes.unwrap()).unwrap();
    let project_abs = hotsheet_sync::paths::canonicalize(&project).unwrap();
    let entry = &user["projects"][project_abs.to_str().unwrap()]["mcpServers"]["hotsheet"];
    assert_eq!(entry["command"], mcp_bin.to_str().unwrap());
    assert_eq!(
        entry["args"],
        serde_json::json!(["--project", project_abs.to_str().unwrap()])
    );
    let shared: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(project.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(shared["mcpServers"]["hotsheet"]["command"], "hotsheet-mcp");
    assert_eq!(
        shared["mcpServers"]["user-server"]["command"],
        "user-command"
    );

    assert_eq!(
        hotsheet_ticketing::FsStore::open(&store)
            .unwrap()
            .metadata()
            .unwrap()
            .ticket_prefix,
        "ACME"
    );
    let head = Command::from_std(hotsheet_ticketing::git::command())
        .args([
            "-C",
            store.to_str().unwrap(),
            "rev-parse",
            "--verify",
            "HEAD",
        ])
        .output()
        .unwrap();
    assert!(
        head.status.success(),
        "bootstrap must create a pushable initial commit: {}",
        String::from_utf8_lossy(&head.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(project.join(hotsheet_cli::STORE_LINK))
            .unwrap()
            .trim(),
        hotsheet_sync::paths::canonicalize(&store)
            .unwrap()
            .to_str()
            .unwrap()
    );
    let instructions = std::fs::read_to_string(project.join("CLAUDE.md")).unwrap();
    assert!(instructions.contains("Keep this text."));
    assert_eq!(
        instructions
            .matches("<!-- BEGIN hotsheet:claude -->")
            .count(),
        1
    );
    assert!(project.join(".claude/skills/hotsheet/SKILL.md").is_file());
    let mcp: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(project.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(mcp["mcpServers"]["user-server"]["command"], "user-command");
    assert_eq!(mcp["mcpServers"]["hotsheet"]["args"][0], "--project");
    assert_eq!(mcp["mcpServers"]["hotsheet"]["args"][1], ".");

    let origin = Command::from_std(hotsheet_ticketing::git::command())
        .args(["-C", store.to_str().unwrap(), "remote", "get-url", "origin"])
        .output()
        .unwrap();
    assert!(origin.status.success());
    assert_eq!(
        String::from_utf8(origin.stdout).unwrap().trim(),
        remote.to_str().unwrap()
    );

    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", &home)
        .args([
            "bootstrap",
            "--project",
            project.to_str().unwrap(),
            "--store",
            store.to_str().unwrap(),
            "--tool",
            "claude",
            "--remote",
            "git@example.com:other/tickets.git",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "refusing to replace existing user configuration",
        ));
}

#[test]
fn hs2_wcf6ny_bootstrap_and_init_share_the_default_ticket_prefix() {
    // The GUI passes no prefix, so these CLI defaults are what every created store gets.
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let store = root.path().join("project.hs2");
    let plain = root.path().join("plain-store");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&plain).unwrap();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", root.path().join("home"))
        .args([
            "bootstrap",
            "--project",
            project.to_str().unwrap(),
            "--store",
            store.to_str().unwrap(),
            "--tool",
            "claude",
        ])
        .assert()
        .success();
    hs(&plain).arg("init").assert().success();
    for created in [&store, &plain] {
        let metadata: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(created.join("hotsheet-store.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            metadata["ticketPrefix"],
            hotsheet_ticketing::DEFAULT_TICKET_PREFIX,
            "{}",
            created.display()
        );
    }
    assert_eq!(hotsheet_ticketing::DEFAULT_TICKET_PREFIX, "HS");
}

#[test]
fn bootstrap_prints_exact_remote_instructions_when_origin_is_absent() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project with spaces");
    let store = root.path().join("store with spaces.hs2");
    std::fs::create_dir(&project).unwrap();
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", root.path().join("home"))
        .args([
            "bootstrap",
            "--project",
            project.to_str().unwrap(),
            "--store",
            store.to_str().unwrap(),
            "--tool",
            "claude",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Ticket-store remote: not configured",
        ))
        .stdout(predicate::str::contains(
            "replace <url> with the URL of an existing Git remote",
        ))
        .stdout(predicate::str::contains(format!(
            "hotsheet-cli -C '{}' backup-remote <url>",
            hotsheet_sync::paths::canonicalize(&store)
                .unwrap()
                .display()
        )))
        .stdout(predicate::str::contains("push -u origin HEAD").not());
}

/// HS2-K2YHDE: the app registers a new project folder before it creates the ticket
/// store. Bootstrapping into that sourceless checkout must record the store identity so
/// the project can be resolved and opened afterward.
#[test]
fn bootstrap_into_a_registered_sourceless_checkout_records_the_store_identity() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let project = root.path().join("lecture");
    let store = root.path().join("lecture.hs2");
    std::fs::create_dir(&project).unwrap();
    let cli = || {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command.env("HOTSHEET_HOME", &home);
        command
    };
    cli()
        .args(["checkout", "register", project.to_str().unwrap()])
        .assert()
        .success();
    cli()
        .args([
            "bootstrap",
            "--project",
            project.to_str().unwrap(),
            "--store",
            store.to_str().unwrap(),
            "--tool",
            "claude",
        ])
        .assert()
        .success();
    let registry: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("checkouts.json")).unwrap()).unwrap();
    let checkout = &registry["checkouts"][0];
    let source_id = checkout["sources"][0]["connection_id"].as_str().unwrap();
    let metadata: serde_json::Value =
        serde_json::from_slice(&std::fs::read(store.join("hotsheet-store.json")).unwrap()).unwrap();
    assert_eq!(
        checkout["store_instance_ids"][source_id],
        metadata["instanceId"]
    );
    cli().args(["ls"]).current_dir(&project).assert().success();
}

#[test]
fn init_standalone_defaults_under_hs2_home_not_hs1_home() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("named-project");
    let home = root.path().join("hs2-home");
    std::fs::create_dir(&project).unwrap();

    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(&project)
        .env("HOTSHEET_HOME", &home)
        .args(["init", "--standalone", "--prefix", "NP"])
        .assert()
        .success();

    let store = home.join("stores").join("named-project");
    assert_eq!(
        hotsheet_ticketing::FsStore::open(&store)
            .unwrap()
            .metadata()
            .unwrap()
            .ticket_prefix,
        "NP"
    );
    assert_eq!(
        std::fs::read_to_string(project.join(hotsheet_cli::STORE_LINK))
            .unwrap()
            .trim(),
        hotsheet_sync::paths::canonicalize(&store)
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert!(!root.path().join(".hotsheet").join("stores").exists());
}

#[test]
fn edit_rejects_an_invalid_status() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "t");
    hs(p)
        .args(["edit", &slug, "--status", "bogus"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "invalid status 'bogus' \
             (not_started|started|completed|verified|backlog|archive|deleted|moved)",
        ));
}

#[test]
fn hs2_gva261_edit_preserves_the_invalid_priority_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path();
    hs(store).arg("init").assert().success();
    let slug = new_ticket(store, "Synthetic priority ticket");
    hs(store)
        .args(["edit", &slug, "--priority", "High"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "invalid priority 'High' (highest|high|default|low|lowest)",
        ));
}

#[test]
fn close_duplicate_requires_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "t");
    hs(p)
        .args(["close", &slug, "--reason", "duplicate"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("duplicate target is required"));
}

#[test]
fn ls_on_a_fresh_store_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path()).arg("init").assert().success();
    hs(dir.path())
        .arg("ls")
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));
}

#[test]
fn show_unknown_ticket_fails() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path()).arg("init").assert().success();
    hs(dir.path())
        .args(["show", "HS-NOPE00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no ticket matching"));
}

#[test]
fn commands_on_a_non_store_report_it() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .arg("ls")
        .assert()
        .failure()
        .stderr(predicate::str::contains("not a Hot Sheet store"));
}

#[test]
fn migrate_is_not_a_subcommand_of_the_main_cli() {
    // Migration lives in the separate `hotsheet-migrate` binary, not here.
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["migrate", "whatever"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unrecognized subcommand"));
}

#[test]
fn ls_filters_and_sort() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let a = new_ticket(p, "alpha bug");
    let b = new_ticket(p, "beta feature");
    hs(p)
        .args([
            "edit",
            &a,
            "--status",
            "started",
            "--tag",
            "urgent",
            "--up-next",
        ])
        .assert()
        .success();
    hs(p)
        .args(["edit", &b, "--priority", "high"])
        .assert()
        .success();

    // text filter
    hs(p)
        .args(["ls", "--text", "BETA"])
        .assert()
        .success()
        .stdout(predicate::str::contains("beta feature"))
        .stdout(predicate::str::contains("alpha").not());
    // status filter
    hs(p)
        .args(["ls", "--status", "started"])
        .assert()
        .success()
        .stdout(predicate::str::contains("alpha bug"))
        .stdout(predicate::str::contains("beta").not());
    // tag filter
    hs(p)
        .args(["ls", "--tag", "urgent"])
        .assert()
        .success()
        .stdout(predicate::str::contains("alpha bug"));
    // up_next only
    hs(p)
        .args(["ls", "--up-next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("alpha bug"))
        .stdout(predicate::str::contains("beta").not());
    // invalid sort errors
    hs(p)
        .args(["ls", "--sort", "bogus"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid sort"));
}

#[test]
fn work_drains_empty_queue_and_requires_setup_when_there_is_work() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();

    // 1) Empty Up Next → exits cleanly without needing setup or launching anything.
    hs(p)
        .args(["work", "claude"])
        .assert()
        .success()
        .stderr(predicate::str::contains("Nothing Up Next"));

    // 2) With work queued but the tool not set up, the shared HS2-103 preflight refuses
    //    (proving `work` inherits `trigger`'s launch safety) before any turn runs.
    let t = new_ticket(p, "do a thing");
    hs(p).args(["edit", &t, "--up-next"]).assert().success();
    hs(p)
        .args(["work", "claude"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("isn't set up"));
}

#[test]
fn trigger_preflight_blocks_hs1_and_requires_setup() {
    // Uses the built-in `claude` plugin (always embedded), so `trigger` gets past
    // `find(tool)` and reaches the HS2-103 preflight gates, which both bail before any
    // real tool is launched.
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    std::fs::create_dir(&store).unwrap();
    std::fs::create_dir(&project).unwrap();
    hs(&store).arg("init").assert().success();

    // 1) An HS1 store under the project is refused before anything launches.
    std::fs::create_dir_all(project.join(".hotsheet/db")).unwrap();
    std::fs::write(project.join(".hotsheet/db/PG_VERSION"), "17").unwrap();
    hs(&store)
        .args(["trigger", "claude", "--project"])
        .arg(&project)
        .assert()
        .failure()
        .stderr(predicate::str::contains("HS1 store"));
    // 2) The matching durable migration receipt lets trigger advance beyond the retained
    //    marker to the next safety gate. The strict HS1 gate remains fail-closed above.
    std::fs::write(
        store.join("hotsheet-hs1-import.json"),
        serde_json::json!({
            "$hotsheetSchema": 1,
            "sourceProject": hotsheet_sync::paths::canonicalize(&project).unwrap(),
            "tickets": 0,
            "attachments": 0,
        })
        .to_string(),
    )
    .unwrap();
    hs(&store)
        .args(["trigger", "claude", "--project"])
        .arg(&project)
        .assert()
        .failure()
        .stderr(predicate::str::contains("isn't set up"));
    std::fs::remove_dir_all(project.join(".hotsheet")).unwrap();

    // 3) Without an HS1 marker or tool setup (no .mcp.json), trigger still refuses at
    //    the MCP isolation gate.
    hs(&store)
        .args(["trigger", "claude", "--project"])
        .arg(&project)
        .assert()
        .failure()
        .stderr(predicate::str::contains("isn't set up"));
}

/// HS2-XYX602: `trigger` without a tool walks the saved AI order (skipping a limited tool and
/// one that cannot be prepared), while a named tool is used as given and never falls back.
#[cfg(unix)]
#[test]
fn hs2_xyx602_trigger_without_a_tool_walks_the_saved_order() {
    // HS2-MZNGVQ: provider/order words in a path are not fallback diagnostics.
    let root = tempfile::Builder::new()
        .prefix("codex-saved-order-")
        .tempdir()
        .unwrap();
    let home = root.path().join("home");
    let bin = root.path().join("bin");
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    for dir in [&home, &bin, &store, &project] {
        std::fs::create_dir_all(dir).unwrap();
    }
    // Only these two built-in tools are detected: their binaries are the only ones on PATH.
    for tool in ["claude", "codex"] {
        let path = bin.join(tool);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let cli = || {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .arg("--test-fixture-credentials")
            .env("HOTSHEET_HOME", &home)
            .env("PATH", &path)
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .arg("-C")
            .arg(&store);
        command
    };
    cli().arg("init").assert().success();
    cli()
        .args([
            "ai-settings",
            "set",
            "--tool",
            "claude",
            "--tool",
            "codex",
            "--global",
        ])
        .assert()
        .success();
    // Every run fails: Claude is not set up in the project, and the fake Codex exits at once.
    let trigger = |tool: Option<&str>| {
        let mut command = cli();
        command.arg("trigger");
        if let Some(tool) = tool {
            command.arg(tool);
        }
        let output = command.arg("--project").arg(&project).output().unwrap();
        assert!(!output.status.success(), "no fake tool completes a turn");
        String::from_utf8(output.stderr).unwrap()
    };
    let now_ms = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let limit = |tool: &str| {
        hotsheet_ticketing::orchestration::ToolCapacityRegistry::new(&home)
            .record(
                &hotsheet_ticketing::orchestration::LimitSignal {
                    tool: tool.into(),
                    account: None,
                    kind: hotsheet_ticketing::orchestration::SignalKind::UsageLimit,
                    at_ms: now_ms,
                    resets_at_ms: Some(now_ms + 3_600_000),
                    cost_cents: None,
                    session: None,
                },
                now_ms,
            )
            .unwrap();
    };

    // The default cannot be prepared, so its backup starts, and both facts are printed.
    let stderr = trigger(None);
    assert!(stderr.contains("Claude could not start:"), "{stderr}");
    assert!(stderr.contains("isn't set up"), "{stderr}");
    assert!(
        stderr.contains("Started Codex from the saved AI tool order."),
        "{stderr}"
    );
    assert!(stderr.contains("driving codex"), "{stderr}");

    // A usage limit on the default skips it without trying it, naming the reset.
    limit("claude");
    let stderr = trigger(None);
    assert!(
        stderr.contains("Claude is at its usage limit until"),
        "{stderr}"
    );
    assert!(!stderr.contains("could not start"), "{stderr}");
    assert!(stderr.contains("Started Codex"), "{stderr}");

    // A named tool is an explicit pick: its own error and no walk, even while it is limited.
    let stderr = trigger(Some("claude"));
    assert!(stderr.contains("isn't set up"), "{stderr}");
    assert!(!stderr.contains("saved AI tool order"), "{stderr}");
    assert!(!stderr.contains("driving codex"), "{stderr}");

    // With every tool limited the default is tried anyway; here it fails, so nothing starts.
    limit("codex");
    let stderr = trigger(None);
    assert!(
        stderr.contains("no AI tool in the saved order could start (codex: limited; claude:"),
        "{stderr}"
    );
    assert!(!stderr.contains("Started"), "{stderr}");
    assert!(!stderr.contains("driving codex"), "{stderr}");
}

#[test]
fn blocked_by_set_clear_and_reject() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let a = new_ticket(p, "blocker");
    let b = new_ticket(p, "blocked");

    // new --blocked-by resolves a slug at create time
    hs(p)
        .args(["new", "--title", "child", "--blocked-by", &a])
        .assert()
        .success();

    // edit --blocked-by sets it; show renders the frontmatter key
    hs(p)
        .args(["edit", &b, "--blocked-by", &a])
        .assert()
        .success();
    hs(p)
        .args(["show", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains("blocked_by"));

    // self-reference and unknown ticket are errors
    hs(p)
        .args(["edit", &b, "--blocked-by", &b])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cannot block itself"));
    hs(p)
        .args(["edit", &b, "--blocked-by", "HS-NOPE00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no ticket matching"));

    // --clear-blocked-by empties it (key drops from the file)
    hs(p)
        .args(["edit", &b, "--clear-blocked-by"])
        .assert()
        .success();
    hs(p)
        .args(["show", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains("blocked_by").not());
}

/// HS2-CHH28E: `--add-blocked-by` and `--remove-blocked-by` change one blocker at a time,
/// matching the Inspector's Add Blocker and Remove actions, and a dependency cycle is refused
/// with the same message the server and MCP return.
#[test]
fn hs2_chh28e_edit_adds_and_removes_single_blockers_and_refuses_cycles() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let a = new_ticket(p, "first blocker");
    let b = new_ticket(p, "second blocker");
    let target = new_ticket(p, "blocked ticket");
    let ulid = |slug: &str| {
        let out = hs(p).args(["show", slug]).assert().success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        stdout
            .lines()
            .find_map(|line| line.strip_prefix("id: "))
            .unwrap()
            .trim()
            .to_string()
    };
    let blockers = |slug: &str| {
        let out = hs(p).args(["show", slug]).assert().success();
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        stdout
            .lines()
            .skip_while(|line| !line.starts_with("blocked_by:"))
            .skip(1)
            .take_while(|line| line.starts_with("- "))
            .map(|line| line.trim_start_matches("- ").trim().to_string())
            .collect::<Vec<_>>()
    };
    let (a_id, b_id) = (ulid(&a), ulid(&b));

    hs(p)
        .args(["edit", &target, "--add-blocked-by", &a])
        .assert()
        .success();
    hs(p)
        .args([
            "edit",
            &target,
            "--add-blocked-by",
            &b,
            "--add-blocked-by",
            &a,
        ])
        .assert()
        .success();
    assert_eq!(blockers(&target), vec![a_id.clone(), b_id.clone()]);

    // a now waits on the target's own blocker chain: target -> a closes a cycle.
    hs(p)
        .args(["edit", &a, "--add-blocked-by", &target])
        .assert()
        .failure()
        .stderr(predicate::str::contains(format!(
            "{target} already depends on {a}, so it cannot also block {a} (dependency cycle)"
        )));
    assert!(blockers(&a).is_empty(), "a refused cycle writes nothing");

    hs(p)
        .args(["edit", &target, "--remove-blocked-by", &a])
        .assert()
        .success();
    assert_eq!(blockers(&target), vec![b_id.clone()]);
    // Removing a ticket that is not a blocker changes nothing.
    hs(p)
        .args(["edit", &target, "--remove-blocked-by", &a])
        .assert()
        .success();
    assert_eq!(blockers(&target), vec![b_id]);
    // Replacing and incrementing the set at once is ambiguous and refused by the parser.
    hs(p)
        .args(["edit", &target, "--blocked-by", &a, "--add-blocked-by", &b])
        .assert()
        .failure();
    hs(p)
        .args(["edit", &target, "--remove-blocked-by", "HS-NOPE00"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no ticket matching"));
}

#[test]
fn hs2_bsyw6f_blocked_filters_use_reason_not_dependency_completion() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let dependency = new_ticket(p, "open dependency");
    let dependent = new_ticket(p, "dependent ticket");
    hs(p)
        .args(["edit", &dependent, "--blocked-by", &dependency])
        .assert()
        .success();

    // An open dependency alone does not place a ticket in the blocked display filter.
    // Dispatcher reservation checks dependencies separately (coordination_dispatcher.rs).
    hs(p)
        .args(["ls", "--unblocked"])
        .assert()
        .success()
        .stdout(predicate::str::contains(dependent.clone()));
    hs(p)
        .args(["ls", "--blocked"])
        .assert()
        .success()
        .stdout(predicate::str::contains(dependent.clone()).not());

    hs(p)
        .args(["edit", &dependent, "--blocked-reason", "Waiting for review"])
        .assert()
        .success();
    hs(p)
        .args(["ls", "--blocked"])
        .assert()
        .success()
        .stdout(predicate::str::contains(dependent.clone()));
    hs(p)
        .args(["ls", "--unblocked"])
        .assert()
        .success()
        .stdout(predicate::str::contains(dependent.clone()).not());

    hs(p)
        .args(["edit", &dependent, "--clear-blocked-reason"])
        .assert()
        .success();
    hs(p)
        .args(["ls", "--unblocked"])
        .assert()
        .success()
        .stdout(predicate::str::contains(dependent));

    hs(p)
        .args(["ls", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("dependencies may still be open"));
}

#[test]
fn blocked_reason_set_clear_and_omission() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "blocked explanation");

    hs(p)
        .args(["edit", &slug, "--blocked-reason", "Waiting for access"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--title", "Still blocked"])
        .assert()
        .success();
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "blocked_reason: Waiting for access",
        ));
    hs(p)
        .args([
            "edit",
            &slug,
            "--blocked-reason",
            "replacement",
            "--clear-blocked-reason",
        ])
        .assert()
        .failure();
    hs(p)
        .args(["edit", &slug, "--clear-blocked-reason"])
        .assert()
        .success();
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("blocked_reason").not());
}

#[test]
fn ls_limit_caps_rows_after_sort() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    new_ticket(p, "alpha");
    new_ticket(p, "beta");
    new_ticket(p, "gamma");

    // --limit caps to the first N by the sort key (title): alpha, beta — not gamma.
    hs(p)
        .args(["ls", "--sort", "title", "--limit", "2"])
        .assert()
        .success()
        .stdout(predicate::str::contains("alpha"))
        .stdout(predicate::str::contains("beta"))
        .stdout(predicate::str::contains("gamma").not());
}

#[test]
fn doctor_reports_ok_on_a_healthy_store() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    new_ticket(p, "t");
    hs(p)
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("No issues found"));
}

#[test]
fn hs2_abv2j3_doctor_reports_a_store_its_enclosing_repository_does_not_own() {
    let parent = tempfile::tempdir().unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let status = hotsheet_ticketing::git::command_in(dir)
            .args([
                "-c",
                "user.name=Hot Sheet Test",
                "-c",
                "user.email=test@localhost",
            ])
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    };
    git(parent.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(parent.path().join(".gitignore"), "target/\n").unwrap();
    git(parent.path(), &["add", "--", ".gitignore"]);
    git(parent.path(), &["commit", "-q", "-m", "parent"]);
    let store = parent.path().join("target/store");
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();

    hs(&store)
        .arg("doctor")
        .assert()
        .failure()
        .stdout(predicate::str::contains("does not track it"))
        .stdout(predicate::str::contains("git -C"));

    // The diagnostic's own-repository recovery, then the ordinary init, is healthy.
    git(&store, &["init", "-q", "-b", "main"]);
    hs(&store).arg("init").assert().success();
    hs(&store)
        .arg("doctor")
        .assert()
        .success()
        .stdout(predicate::str::contains("does not track it").not());
}

#[test]
fn doctor_lists_corrupt_tickets_without_aborting_on_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    new_ticket(p, "healthy");

    // Plant an unparseable file straight on disk: a notes block with no closing marker —
    // the exact shape that used to make the whole store un-listable (HS2-9X9TZD).
    let bad = p.join("tickets/01/01ARZ3NDEKTSV4RRFFQ69G5FAV.md");
    std::fs::create_dir_all(bad.parent().unwrap()).unwrap();
    std::fs::write(
        &bad,
        "---\nid: 01ARZ3NDEKTSV4RRFFQ69G5FAV\nslug: HS-BROKEN\ntitle: broken\ncategory: bug\n\
         priority: default\nstatus: not_started\ncreated_at: 2026-09-01T00:00:00Z\n\
         updated_at: 2026-09-01T00:00:00Z\nschema: 1\n---\n\n<!-- hotsheet:body:begin -->\n\
         broken\n<!-- hotsheet:body:end -->\n\n<!-- hotsheet:notes:begin -->\n",
    )
    .unwrap();

    // doctor reports the corrupt file as an issue (non-zero exit) yet still enumerates the
    // healthy ticket rather than dying on the first bad file.
    hs(p)
        .arg("doctor")
        .assert()
        .failure()
        .stdout(predicate::str::contains("Tickets: 1"))
        .stdout(predicate::str::contains("Corrupt: 1"))
        .stdout(predicate::str::contains("corrupt ticket"))
        .stdout(predicate::str::contains("HS-BROKEN"));
}

#[test]
fn hs2_k4hpan_doctor_files_one_repair_ticket_in_the_selected_store() {
    let owned = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let owned_path = hotsheet_sync::paths::canonicalize(owned.path()).unwrap();
    let root = owned_path.as_path();
    hs(root).arg("init").assert().success();
    hs(other.path()).arg("init").assert().success();

    let store = hotsheet_ticketing::FsStore::open(root).unwrap();
    let foreign = hotsheet_ticketing::FsStore::open(other.path()).unwrap();
    let id = "01ARZ3NDEKTSV4RRFFQ69G5FAV".parse().unwrap();
    let corrupt = store.ticket_path(&id);
    let future_id = "01ARZ3NDEKTSV4RRFFQ69G5FB0";
    let newer = store.ticket_path(&future_id.parse().unwrap());
    std::fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
    std::fs::create_dir_all(newer.parent().unwrap()).unwrap();
    let corrupt_bytes = b"synthetic unreadable ticket";
    let newer_bytes = format!(
        "---\nid: {future_id}\nslug: HS-NEWER\ntitle: Synthetic newer ticket\ncategory: bug\n\
         created_at: 2026-09-02T00:00:00Z\nupdated_at: 2026-09-02T00:00:00Z\nschema: hotsheet/v99-future\n---\n"
    );
    std::fs::write(&corrupt, corrupt_bytes).unwrap();
    std::fs::write(&newer, &newer_bytes).unwrap();

    hs(other.path())
        .args(["doctor", "--create-repair-ticket"])
        .arg(&corrupt)
        .assert()
        .failure()
        .stderr(predicate::str::contains("no longer present in this store"));
    hs(root)
        .args(["doctor", "--create-repair-ticket"])
        .arg(&newer)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "requires a newer Hot Sheet 2 version",
        ));
    assert!(store.list_tickets_resilient().unwrap().tickets.is_empty());
    assert!(foreign.list_tickets().unwrap().is_empty());

    hs(root)
        .current_dir(root)
        .args(["--actor-role", "ai", "--actor-id", "synthetic-worker"])
        .args(["doctor", "--create-repair-ticket"])
        .arg(corrupt.strip_prefix(root).unwrap())
        .assert()
        .success()
        .stdout(predicate::str::contains("Filed repair ticket"));
    let first = store.list_tickets_resilient().unwrap().tickets;
    let [repair] = first.as_slice() else {
        panic!("one repair ticket was expected");
    };
    assert_eq!(repair.title, format!("Repair corrupt ticket {id}"));
    assert_eq!(repair.category, "bug");
    assert_eq!(repair.priority, hotsheet_model::Priority::High);
    assert!(repair.up_next);
    assert_eq!(
        repair.created_by.as_ref().unwrap().id.as_deref(),
        Some("synthetic-worker")
    );

    hs(root)
        .args(["doctor", "--create-repair-ticket"])
        .arg(&corrupt)
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Repair ticket already open: {}",
            repair.slug
        )));
    assert_eq!(store.list_tickets_resilient().unwrap().tickets, first);
    assert_eq!(std::fs::read(&corrupt).unwrap(), corrupt_bytes);
    assert_eq!(std::fs::read_to_string(&newer).unwrap(), newer_bytes);
    assert!(foreign.list_tickets().unwrap().is_empty());
}

/// HS2-Z8X4XP: a ticket whose stored attachment name HS2-SY15VS now refuses (an older
/// Unix upload kept a backslash) is listed as corrupt with the fix named, and
/// `doctor --repair-attachment-names` renames the entry and its payload, idempotently.
/// Synthetic ticket content only.
#[test]
fn hs2_z8x4xp_doctor_repairs_unsafe_attachment_names() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let attachment = "01ARZ3NDEKTSV4RRFFQ69G5FB0";
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket_path = store.ticket_path(&hotsheet_model::Ulid::from_string(id).unwrap());
    std::fs::create_dir_all(ticket_path.parent().unwrap()).unwrap();
    std::fs::write(
        &ticket_path,
        format!(
            "---\nid: {id}\nslug: HS-ATTACH\ntitle: attach\ncategory: bug\n\
             priority: default\nstatus: not_started\ncreated_at: 2026-09-01T00:00:00Z\n\
             updated_at: 2026-09-01T00:00:00Z\nschema: 1\nattachments:\n- id: {attachment}\n  \
             filename: 'shots\\a.png'\n  created_at: 2026-09-01T00:00:00Z\n---\n"
        ),
    )
    .unwrap();
    let payload_dir = p.join("attachments").join(id).join(attachment);
    std::fs::create_dir_all(&payload_dir).unwrap();
    let target_payload = payload_dir.join("a.png");
    let (old_payload, expected_report) = if cfg!(windows) {
        // A backslash is a separator here, so the path below is a different file.
        let sentinel = payload_dir.join("shots").join("a.png");
        std::fs::create_dir_all(sentinel.parent().unwrap()).unwrap();
        std::fs::write(&sentinel, b"unrelated nested payload").unwrap();
        std::fs::write(&target_payload, b"synthetic payload").unwrap();
        (sentinel, "-> 'a.png' (payload already in place)")
    } else {
        let legacy = payload_dir.join("shots\\a.png");
        std::fs::write(&legacy, b"synthetic payload").unwrap();
        (legacy, "-> 'a.png' (payload moved)")
    };
    let assert_payloads = || {
        assert_eq!(
            std::fs::read(&target_payload).unwrap(),
            b"synthetic payload"
        );
        if cfg!(windows) {
            assert_eq!(
                std::fs::read(&old_payload).unwrap(),
                b"unrelated nested payload"
            );
        } else {
            assert!(!old_payload.exists());
        }
    };

    hs(p)
        .arg("doctor")
        .assert()
        .failure()
        .stdout(predicate::str::contains("Corrupt: 1"))
        .stdout(predicate::str::contains(
            "hotsheet-cli doctor --repair-attachment-names",
        ));

    hs(p)
        .args(["doctor", "--repair-attachment-names"])
        .assert()
        .stdout(predicate::str::contains(
            "Repaired attachment names in HS-ATTACH",
        ))
        .stdout(predicate::str::contains(expected_report))
        .stdout(predicate::str::contains("Corrupt:").not());
    assert_payloads();
    hs(p)
        .args(["show", "HS-ATTACH"])
        .assert()
        .success()
        .stdout(predicate::str::contains("filename: a.png"));

    let before = std::fs::read(&ticket_path).unwrap();
    hs(p)
        .args(["doctor", "--repair-attachment-names"])
        .assert()
        .stdout(predicate::str::contains(
            "Attachment names: nothing to repair",
        ));
    assert_eq!(std::fs::read(&ticket_path).unwrap(), before);
    assert_payloads();
}

#[test]
fn claim_next_release_and_renew() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "claim me");

    hs(p)
        .args(["claim-next", "--worker", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Claimed"))
        .stdout(predicate::str::contains(&slug));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("claimed_by: w1"))
        .stdout(predicate::str::contains("status: started"))
        .stdout(predicate::str::contains("claim_count: 1"));

    // The only ticket is now claimed → nothing left to claim.
    hs(p)
        .args(["claim-next", "--worker", "w2"])
        .assert()
        .success()
        .stdout(predicate::str::contains("No claimable tickets"));

    // Renew: wrong worker rejected, holder accepted.
    hs(p)
        .args(["renew", &slug, "--worker", "w2"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("claimed by 'w1'"));
    hs(p)
        .args(["renew", &slug, "--worker", "w1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Renewed"));

    // Release: wrong worker is rejected (needs --force).
    hs(p)
        .args(["release", &slug, "--worker", "w2"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("claimed by 'w1'"));
    hs(p)
        .args(["release", &slug, "--worker", "w2", "--force"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Released"));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("claimed_by").not());
}

#[test]
fn active_codex_work_refresh_renew_release_and_restart_keep_exact_numeric_usage() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    hs(root).arg("init").assert().success();
    let slug = new_ticket(root, "Codex Work usage");
    let worker = "codex-fixture-worker";
    hs(root)
        .args(["claim", &slug, "--worker", worker])
        .assert()
        .success();

    let session = "00000000-0000-7000-8000-000000000099";
    let home = root.join("codex-home");
    let rollout = home
        .join("sessions/2026/10/21")
        .join(format!("rollout-2026-10-21T00-00-00-{session}.jsonl"));
    std::fs::create_dir_all(rollout.parent().unwrap()).unwrap();
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let rows = [
        serde_json::json!({"type":"session_meta","timestamp":now,"payload":{"id":session}}),
        serde_json::json!({"type":"turn_context","timestamp":now,"payload":{"root_turn_id":"turn-1","model":"gpt-6-sol"}}),
        serde_json::json!({"type":"response_item","timestamp":now,"payload":{"secret":"do-not-store-this"}}),
        serde_json::json!({"type":"token_usage_record","timestamp":now,"payload":{"response_id":"response-1","root_turn_id":"turn-1","usage":{"input_tokens":123,"output_tokens":12}}}),
    ];
    std::fs::write(
        &rollout,
        rows.iter()
            .map(serde_json::Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    let bound = |command: &mut assert_cmd::Command| {
        command
            .env("HOTSHEET_PROJECT", root)
            .env("HOTSHEET_WORKER_ID", worker)
            .env("CODEX_SESSION_ID", session)
            .env("CODEX_HOME", &home);
    };
    let code_project = root.join("code-project");
    std::fs::create_dir(&code_project).unwrap();
    let bound_project = |command: &mut assert_cmd::Command| {
        command
            .env("HOTSHEET_PROJECT", &code_project)
            .env(
                "HOTSHEET_USAGE_STORES",
                serde_json::json!([root]).to_string(),
            )
            .env("HOTSHEET_WORKER_ID", worker)
            .env("CODEX_SESSION_ID", session)
            .env("CODEX_HOME", &home);
    };
    let mut refresh = hs(root);
    refresh.args(["metrics", "--refresh-codex"]);
    bound(&mut refresh);
    refresh
        .assert()
        .success()
        .stderr(predicate::str::contains("Captured 1 Codex Work"));
    let store = hotsheet_ticketing::FsStore::open(root).unwrap();
    assert_eq!(
        hotsheet_ticketing::metrics::read_raw(&store).unwrap().len(),
        1
    );

    let next = serde_json::json!({"type":"token_usage_record","timestamp":now,"payload":{"response_id":"response-2","root_turn_id":"turn-1","usage":{"input_tokens":50,"output_tokens":5}}});
    std::fs::write(
        &rollout,
        format!(
            "{}\n{next}\n",
            rows.iter()
                .map(serde_json::Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        ),
    )
    .unwrap();
    let mut renew = hs(root);
    renew.args(["renew", &slug, "--worker", worker]);
    bound_project(&mut renew);
    renew.assert().success();
    assert_eq!(
        hotsheet_ticketing::metrics::read_raw(&store).unwrap().len(),
        2
    );

    let mut wrong_worker = hs(root);
    wrong_worker.args(["metrics", "--refresh-codex"]);
    bound_project(&mut wrong_worker);
    wrong_worker.env("HOTSHEET_WORKER_ID", "another-worker");
    wrong_worker
        .assert()
        .success()
        .stderr(predicate::str::contains("Captured 0 Codex Work"));
    hs(root)
        .args(["release", &slug, "--worker", worker])
        .env("HOTSHEET_PROJECT", &code_project)
        .env(
            "HOTSHEET_USAGE_STORES",
            serde_json::json!([root]).to_string(),
        )
        .env("HOTSHEET_WORKER_ID", worker)
        .env("CODEX_SESSION_ID", session)
        .env("CODEX_HOME", &home)
        .assert()
        .success();
    let after = serde_json::json!({"type":"token_usage_record","timestamp":time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap(),"payload":{"response_id":"after-release","root_turn_id":"turn-1","usage":{"input_tokens":99,"output_tokens":9}}});
    std::fs::write(
        &rollout,
        format!(
            "{}\n{next}\n{after}\n",
            rows.iter()
                .map(serde_json::Value::to_string)
                .collect::<Vec<_>>()
                .join("\n")
        ),
    )
    .unwrap();
    let mut refresh = hs(root);
    refresh.args(["metrics", "--refresh-codex"]);
    bound_project(&mut refresh);
    refresh
        .assert()
        .success()
        .stderr(predicate::str::contains("Captured 0 Codex Work"));
    let reopened = hotsheet_ticketing::FsStore::open(root).unwrap();
    let events = hotsheet_ticketing::metrics::read_raw(&reopened).unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].tokens_in, 123);
    assert_eq!(events[0].tokens_out, 12);
    assert_eq!(events[0].model.as_deref(), Some("gpt-6-sol"));
    assert_eq!(events[1].tokens_in, 50);
    assert_eq!(events[1].tokens_out, 5);
    assert!(events[0].ticket.is_some());
    assert!(
        !std::fs::read_to_string(root.join(format!("metrics/raw/{}.jsonl", &now[..10])))
            .unwrap()
            .contains("do-not-store-this")
    );
}

/// HS2-7GG5PY: `claim-next --checkout` claims across the project's linked local stores as
/// one merged queue (priority before source precedence), names the claiming source, and
/// reports a provider-only project's unsupported operation instead of an empty queue.
#[test]
fn hs2_7gg5py_claim_next_checkout_claims_across_linked_stores() {
    use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
    use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection};

    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let project = fixture.path().join("project");
    let anchor = fixture.path().join("anchor.hs2");
    let extra = fixture.path().join("extra.hs2");
    std::fs::create_dir_all(&project).unwrap();
    for (store, prefix) in [(&anchor, "AN"), (&extra, "EX")] {
        hotsheet_ticketing::FsStore::init_git(
            store,
            &hotsheet_ticketing::StoreMetadata::new(prefix),
        )
        .unwrap();
    }
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let checkout = registry
        .register(
            &project,
            Some("pair"),
            None,
            vec![anchor.clone(), extra.clone()],
        )
        .unwrap();
    let ordinary = new_ticket(&anchor, "ordinary in the default source");
    let urgent = new_ticket(&extra, "urgent in the second source");
    hs(&extra)
        .args(["edit", &urgent, "--priority", "high"])
        .assert()
        .success();
    let claim_next = |reference: &str, worker: &str| {
        let output = hs(&project)
            .env("HOTSHEET_HOME", &home)
            .current_dir(&project)
            .args(["claim-next", "--checkout", reference, "--worker", worker])
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    let extra_locator = hotsheet_sync::paths::canonicalize(&extra)
        .unwrap()
        .display()
        .to_string();

    // Priority wins over source precedence; the line names the claiming store.
    let (ok, stdout, stderr) = claim_next(".", "w1");
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains(&format!("Claimed {urgent} for w1")),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("Source: {extra_locator}")),
        "{stdout}"
    );
    // HS2-NHEJ10's assignment scope applies across the checkout too: nobody is assigned
    // the remaining ticket, so a person-scoped claim takes nothing.
    let scoped = hs(&project)
        .env("HOTSHEET_HOME", &home)
        .current_dir(&project)
        .args([
            "claim-next",
            "--checkout",
            ".",
            "--worker",
            "w9",
            "--assignee",
            "someone@example.com",
        ])
        .output()
        .unwrap();
    assert!(scoped.status.success());
    assert!(
        String::from_utf8_lossy(&scoped.stdout)
            .contains("No claimable tickets assigned to someone@example.com."),
        "{}",
        String::from_utf8_lossy(&scoped.stdout)
    );
    // The alias and the checkout id name the same project.
    let (ok, stdout, stderr) = claim_next("pair", "w2");
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains(&format!("Claimed {ordinary} for w2")),
        "{stdout}"
    );
    let (ok, stdout, stderr) = claim_next(&checkout.id, "w3");
    assert!(ok, "{stderr}");
    assert!(stdout.contains("No claimable tickets."), "{stdout}");
    hs(&extra)
        .args(["show", &urgent])
        .assert()
        .success()
        .stdout(predicate::str::contains("claimed_by: w1"));

    // A project that links only provider sources names the unsupported operation.
    let remote = fixture.path().join("remote");
    std::fs::create_dir(&remote).unwrap();
    let config = ProviderConfigRegistry::for_machine(&home);
    let connection = ProviderConnection {
        id: "synthetic".into(),
        provider: "github".into(),
        locator: "synthetic/repo".into(),
        name: None,
        default: false,
        settings: serde_json::Value::Null,
        disabled: false,
    };
    config.save(std::slice::from_ref(&connection)).unwrap();
    registry
        .register_registered_sources(
            &config,
            &remote,
            Some("remote-only"),
            None,
            vec![TicketSource {
                connection_id: connection.id.clone(),
                provider: connection.provider.clone(),
                locator: connection.locator.clone(),
            }],
            None,
        )
        .unwrap();
    let (ok, stdout, stderr) = claim_next("remote-only", "w4");
    assert!(!ok, "{stdout}");
    assert!(
        stderr.contains("claim-next is unsupported by github ticket sources"),
        "{stderr}"
    );
    // An unknown reference fails rather than claiming from the -C store.
    let (ok, _, stderr) = claim_next("no-such-project", "w5");
    assert!(!ok);
    assert!(stderr.contains("no-such-project"), "{stderr}");
}

#[test]
fn hs2_p3jfzw_cli_claims_respect_registered_project_milestone_focus() {
    use hotsheet_ticketing::checkouts::CheckoutRegistry;
    use hotsheet_ticketing::milestones::MilestoneRegistry;
    use hotsheet_ticketing::settings::FOCUSED_MILESTONES_SETTING;
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};
    let fixture = tempfile::tempdir().unwrap();
    let project = fixture.path().join("project");
    let store_path = fixture.path().join("tickets.hs2");
    let home = fixture.path().join("home");
    std::fs::create_dir(&project).unwrap();
    let store = FsStore::init_git(&store_path, &StoreMetadata::new("HS")).unwrap();
    let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, Some("focus"), None, vec![store_path.clone()])
        .unwrap();
    let milestones = MilestoneRegistry::for_checkout(&project);
    let beta = milestones.create("Beta", None, None).unwrap();
    let future = milestones.create("Future", None, None).unwrap();
    let create = |title: &str, milestone: Option<&str>| {
        ops::create(
            &store,
            hotsheet_model::Ulid::new(),
            "HS",
            hotsheet_model::Timestamp::new("2026-12-01T00:00:00Z"),
            NewTicket {
                title: title.into(),
                up_next: true,
                milestone: milestone.map(str::to_owned),
                ..Default::default()
            },
        )
        .unwrap()
        .slug
    };
    let other = create("Future work", Some(&future.id));
    let empty = create("No milestone", None);
    let ready = create("Beta work", Some(&beta.id));
    let configure = |value: &str| {
        hs(&project)
            .env("HOTSHEET_HOME", &home)
            .current_dir(&project)
            .args([
                "settings",
                "set",
                FOCUSED_MILESTONES_SETTING,
                value,
                "--scope",
                "shared",
            ])
            .assert()
    };
    configure(&serde_json::json!([beta.id]).to_string()).success();
    let claim = |args: &[&str]| {
        hs(&store_path)
            .env("HOTSHEET_HOME", &home)
            .args(args)
            .assert()
    };
    claim(&["claim", &other, "--worker", "agent"])
        .failure()
        .stderr(predicate::str::contains("outside focused milestones"));
    claim(&["claim", &empty, "--worker", "agent"])
        .failure()
        .stderr(predicate::str::contains("outside focused milestones"));
    claim(&[
        "claim-next",
        "--checkout",
        &checkout.id,
        "--worker",
        "agent",
    ])
    .success()
    .stdout(predicate::str::contains(format!("Claimed {ready}")));
    claim(&["claim-next", "--worker", "agent"])
        .success()
        .stdout(predicate::str::contains(
            "No claimable tickets in focused milestones",
        ));
    claim(&["claim", &other, "--worker", "agent", "--no-start"]).success();
    claim(&[
        "claim-run",
        &other,
        "--worker",
        "agent",
        "--lease-seconds",
        "60",
        "--",
        "focus-test-command-must-not-start",
    ])
    .failure()
    .stderr(predicate::str::contains("outside focused milestones"));
    claim(&["claim", &other, "--worker", "agent"])
        .failure()
        .stderr(predicate::str::contains("outside focused milestones"));
    claim(&["release", &other, "--worker", "agent"]).success();
    configure("[]").success();
    claim(&["claim", &other, "--worker", "agent"]).success();
    claim(&["edit", &other, "--started-phase", "final_testing"]).success();
    claim(&["release", &other, "--worker", "agent"]).success();
    configure(&serde_json::json!([beta.id]).to_string()).success();
    claim(&["claim", &other, "--worker", "ci-agent"]).success();
    claim(&[
        "claim",
        &empty,
        "--worker",
        "human",
        "--actor-role",
        "human",
        "--actor-id",
        "reviewer",
    ])
    .success();
}

#[test]
fn final_testing_phase_keeps_remote_ci_wait_out_of_claim_next() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    hs(root).arg("init").assert().success();
    let waiting = new_ticket(root, "Awaiting remote CI");
    let ready = new_ticket(root, "Ready to work");
    for slug in [&waiting, &ready] {
        hs(root)
            .args(["edit", slug, "--up-next"])
            .assert()
            .success();
    }
    hs(root)
        .args(["claim", &waiting, "--worker", "agent"])
        .assert()
        .success();
    hs(root)
        .args(["edit", &waiting, "--started-phase", "final_testing"])
        .assert()
        .success();
    hs(root)
        .args(["release", &waiting, "--worker", "agent"])
        .assert()
        .success();
    hs(root)
        .args(["claim-next", "--worker", "agent"])
        .assert()
        .success()
        .stdout(predicate::str::contains(&ready));
    hs(root)
        .args(["show", &waiting])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: started"))
        .stdout(predicate::str::contains("started_phase: final_testing"));
    hs(root)
        .args(["claim", &waiting, "--worker", "ci-agent"])
        .assert()
        .success();
    hs(root)
        .args(["edit", &waiting, "--status", "completed"])
        .assert()
        .success();
    hs(root)
        .args(["show", &waiting])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: completed"))
        .stdout(predicate::str::contains("started_phase: final_testing").not());
}

#[test]
fn exact_claim_accepts_slug_and_ulid_and_starts_without_changing_retry_count() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "assigned exact ticket");
    let shown = hs(p).args(["show", &slug]).output().unwrap();
    let text = String::from_utf8(shown.stdout).unwrap();
    let id = text
        .lines()
        .find_map(|line| line.strip_prefix("id: "))
        .unwrap()
        .to_string();

    hs(p)
        .args(["claim", &slug, "--worker", "agent-1", "--label", "Codex"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Claimed {slug} for agent-1"
        )));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: started"))
        .stdout(predicate::str::contains("claimed_by: agent-1"))
        .stdout(predicate::str::contains("worker_label: Codex"))
        .stdout(predicate::str::contains("claim_count: 1"));

    hs(p)
        .args(["claim", &id, "--worker", "agent-1", "--lease-minutes", "60"])
        .assert()
        .success();
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("claim_count: 1"));
    hs(p)
        .args(["claim", &slug, "--worker", "agent-2"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("claimed by 'agent-1'"));

    hs(p)
        .args([
            "edit",
            &slug,
            "--status",
            "completed",
            "--note",
            "Finished work",
        ])
        .assert()
        .success();
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: completed"))
        // The live claim fields are cleared; the append-only `claim_history` entries
        // (indented) legitimately keep the worker label that was claimed with.
        .stdout(predicate::function(|stdout: &str| {
            stdout.lines().all(|line| {
                !["claimed_by:", "claim_lease_expires_at:", "worker_label:"]
                    .iter()
                    .any(|field| line.starts_with(field))
            })
        }))
        .stdout(predicate::str::contains("worker_label: Codex"));
}

/// The headless ETA flow (HS2-DQQ0AX): claim with an estimate, keep it on a plain renew,
/// warn once it has passed, re-estimate on renew, reject nonsense, and clear on release.
#[test]
fn claim_eta_is_recorded_kept_reestimated_and_cleared_headlessly() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "estimated ticket");
    let eta_line = |p: &std::path::Path| {
        let shown = hs(p).args(["show", &slug]).output().unwrap();
        String::from_utf8(shown.stdout)
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("claim_eta_at: ").map(str::to_owned))
    };

    hs(p)
        .args(["claim", &slug, "--worker", "agent-1", "--eta", "soon"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("invalid ETA"));
    hs(p)
        .args(["claim", &slug, "--worker", "agent-1", "--eta", "2s"])
        .assert()
        .success()
        .stdout(predicate::str::contains(", ETA "));
    // Every claim touchpoint reminds the worker to record phase transitions (HS2-7P14DC).
    hs(p)
        .args(["edit", &slug, "--started-phase", "initial_testing"])
        .assert()
        .success();
    hs(p)
        .args(["renew", &slug, "--worker", "agent-1", "--eta", "2s"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Phase: initial_testing."))
        .stdout(predicate::str::contains(
            "set initial_testing before running tests",
        ));
    let first = eta_line(p).expect("renew keeps an ETA");

    // A plain renew keeps the estimate; once it has passed, renew asks for a new one.
    std::thread::sleep(std::time::Duration::from_millis(2500));
    hs(p)
        .args(["renew", &slug, "--worker", "agent-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "ETA passed; pass --eta with a new estimate.",
        ));
    assert_eq!(eta_line(p).as_deref(), Some(first.as_str()));

    // Re-estimating replaces it and the warning stops.
    hs(p)
        .args(["renew", &slug, "--worker", "agent-1", "--eta", "1h30m"])
        .assert()
        .success()
        .stdout(predicate::str::contains(", ETA "))
        .stdout(predicate::str::contains("ETA passed").not());
    let second = eta_line(p).expect("renew records the new ETA");
    assert_ne!(second, first);
    hs(p)
        .args(["renew", &slug, "--worker", "agent-1", "--eta", "30d"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("more than 14 days away"));
    assert_eq!(eta_line(p).as_deref(), Some(second.as_str()));

    // Release clears it; claim-next can set one too.
    hs(p)
        .args(["release", &slug, "--worker", "agent-1"])
        .assert()
        .success();
    assert_eq!(eta_line(p), None);
    hs(p)
        .args(["claim-next", "--worker", "agent-2", "--eta", "45m"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Claimed {slug} for agent-2"
        )))
        .stdout(predicate::str::contains(", ETA "));
    assert!(eta_line(p).is_some());
}

#[test]
fn exact_claim_can_atomically_start_a_ticket() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "claim and start");

    hs(p)
        .args(["claim", &slug, "--worker", "agent-1", "--start"])
        .assert()
        .success()
        .stdout(predicate::str::contains(format!(
            "Claimed {slug} for agent-1"
        )));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: started"))
        .stdout(predicate::str::contains("claimed_by: agent-1"))
        .stdout(predicate::str::contains("claim_count: 1"))
        .stdout(predicate::str::contains(
            "Status changed from Not Started to Started",
        ));
}

#[test]
fn new_accepts_positional_title_up_next_and_tags() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();

    // Positional title (no --title) + --up-next + repeated --tag.
    let out = hs(p)
        .args([
            "new",
            "Fix dashboard flicker",
            "--category",
            "bug",
            "--priority",
            "high",
            "--up-next",
            "--tag",
            "ui",
            "--tag",
            "urgent",
        ])
        .assert()
        .success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let slug = stdout.split_whitespace().nth(1).unwrap().to_string();

    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("title: Fix dashboard flicker"))
        .stdout(predicate::str::contains("priority: high"))
        .stdout(predicate::str::contains("up_next: true"))
        .stdout(predicate::str::contains("ui"))
        .stdout(predicate::str::contains("urgent"));

    // It shows up under the Up Next filter.
    hs(p)
        .args(["ls", "--up-next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Fix dashboard flicker"));
}

#[test]
fn new_extracts_leading_title_tags_through_the_cli() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();

    let out = hs(p)
        .args([
            "new",
            "[client] [Needs Review] Fix selection",
            "--tag",
            "client",
        ])
        .assert()
        .success();
    let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
    let slug = stdout.split_whitespace().nth(1).unwrap();

    hs(p)
        .args(["show", slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("title: Fix selection"))
        .stdout(predicate::str::contains("client"))
        .stdout(predicate::str::contains("Needs-Review"));
}

#[test]
fn new_without_a_title_errors() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    hs(p)
        .args(["new", "--category", "bug"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("a title is required"));
}

#[test]
fn edit_can_append_and_edit_an_activity_note() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Fix flicker");

    hs(p)
        .args([
            "edit",
            &slug,
            "--status",
            "started",
            "--note",
            "began investigating",
            "--note-kind",
            "activity",
            "--note-summary",
            "Started flicker investigation",
        ])
        .assert()
        .success();

    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("## Notes"))
        .stdout(predicate::str::contains("kind: activity"))
        .stdout(predicate::str::contains("summary_hex:"))
        .stdout(predicate::str::contains("created_at:"))
        .stdout(predicate::str::contains("edited_at:"))
        .stdout(predicate::str::contains("began investigating"));

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let activity = ticket
        .notes
        .iter()
        .find(|note| note.text == "began investigating")
        .unwrap();
    assert_eq!(
        activity.summary.as_deref(),
        Some("Started flicker investigation")
    );
    let note_id = activity.id.to_string();
    let created_at = activity.created_at.clone();
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "investigation complete",
            "--edit-note",
            &note_id,
        ])
        .assert()
        .success();
    let edited = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let edited_activity = edited
        .notes
        .iter()
        .find(|note| note.id.to_string() == note_id)
        .unwrap();
    assert_eq!(edited_activity.created_at, created_at);
    assert_eq!(edited_activity.text, "investigation complete");
    assert_eq!(
        edited_activity.summary.as_deref(),
        Some("Started flicker investigation")
    );
    hs(p)
        .args([
            "edit",
            &slug,
            "--edit-note",
            &note_id,
            "--note-summary",
            "Verified outcome",
        ])
        .assert()
        .success();
    assert_eq!(
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
            .notes
            .iter()
            .find(|note| note.id.to_string() == note_id)
            .unwrap()
            .summary
            .as_deref(),
        Some("Verified outcome")
    );
    hs(p)
        .args([
            "edit",
            &slug,
            "--edit-note",
            &note_id,
            "--clear-note-summary",
        ])
        .assert()
        .success();
    assert_eq!(
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
            .notes
            .iter()
            .find(|note| note.id.to_string() == note_id)
            .unwrap()
            .summary,
        None
    );
}

#[test]
fn batch_reports_partial_results_and_preserves_actor_note_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let first = new_ticket(p, "First");
    let second = new_ticket(p, "Second");
    let note_file = p.join("batch-note.md");
    std::fs::write(&note_file, "## Result\nBatch updated.\n").unwrap();
    let output = hs(p)
        .args(["--actor-role", "ai", "--actor-id", "batch-worker", "batch"])
        .args([&first, "missing-ticket", &second])
        .args(["--status", "started", "--note-file"])
        .arg(&note_file)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let result: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(result["updated"], serde_json::json!([first, second]));
    assert_eq!(result["errors"][0]["id"], "missing-ticket");
    assert_eq!(result["errors"].as_array().unwrap().len(), 1);
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    for slug in [&first, &second] {
        let ticket = hotsheet_ticketing::ops::resolve(&store, slug)
            .unwrap()
            .unwrap();
        assert_eq!(ticket.status, hotsheet_model::Status::Started);
        let note = ticket
            .notes
            .iter()
            .find(|note| note.text.contains("Batch updated."))
            .unwrap();
        assert_eq!(
            note.actor.as_ref().unwrap().id.as_deref(),
            Some("batch-worker")
        );
    }
    // Repeated and reversed updates still apply independently to each requested id.
    hs(p)
        .args(["batch", &second, &first, "--status", "not_started"])
        .assert()
        .success();
    for slug in [&first, &second] {
        assert_eq!(
            hotsheet_ticketing::ops::resolve(&store, slug)
                .unwrap()
                .unwrap()
                .status,
            hotsheet_model::Status::NotStarted
        );
    }
    let completion = hs(p)
        .args(["--actor-role", "ai", "--actor-id", "batch-worker", "batch"])
        .args([&first, &second])
        .args([
            "--status",
            "completed",
            "--note",
            "Completed together",
            "--note-confidence",
            "82",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let completion: serde_json::Value = serde_json::from_slice(&completion).unwrap();
    assert!(completion["errors"].as_array().unwrap().is_empty());
    for slug in [&first, &second] {
        let ticket = hotsheet_ticketing::ops::resolve(&store, slug)
            .unwrap()
            .unwrap();
        assert_eq!(ticket.status, hotsheet_model::Status::Completed);
        assert_eq!(
            ticket
                .notes
                .iter()
                .find(|note| note.text == "Completed together")
                .unwrap()
                .confidence
                .map(hotsheet_model::Confidence::get),
            Some(82)
        );
    }
}

#[test]
fn note_deletion_uses_git_and_provider_capabilities() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "Notes");
    hs(p)
        .args(["edit", &slug, "--note", "keep"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--note", "remove"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--note", "tail"])
        .assert()
        .success();
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let note_id = ticket.notes[1].id.to_string();
    hs(p)
        .args(["delete-note", &slug, &note_id])
        .assert()
        .success();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(
        ticket
            .notes
            .iter()
            .map(|note| note.text.as_str())
            .collect::<Vec<_>>(),
        ["keep", "tail"]
    );
    hs(p)
        .args(["delete-note", &slug, &note_id])
        .assert()
        .failure()
        .stderr(predicate::str::contains("note"));
    let git_connection = hotsheet_ticketing::provider::git_connection_id(&store);
    let kept_note = ticket.notes[0].id.to_string();
    hs(p)
        .args([
            "provider-delete-note",
            &git_connection,
            &ticket.id.to_string(),
            &kept_note,
        ])
        .assert()
        .success();
    assert_eq!(
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
            .notes
            .iter()
            .map(|note| note.text.as_str())
            .collect::<Vec<_>>(),
        ["tail"]
    );

    std::fs::write(
        p.join("providers.json"),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/repo","settings":{"api_base":"http://127.0.0.1:9","credential":{"secret":"cli-note-delete-fixture"}}}]}"#,
    )
    .unwrap();
    hs(p)
        .env("HOTSHEET_API_KEY_CLI_NOTE_DELETE_FIXTURE", "fixture-token")
        .args(["provider-delete-note", "github-main", "42", "remote-note"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not support note deletion"));
}

#[test]
fn provider_lifecycle_assign_restore_and_atomic_not_working_report() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    hs(path).arg("init").assert().success();
    let slug = new_ticket(path, "Provider lifecycle");
    let store = hotsheet_ticketing::FsStore::open(path).unwrap();
    let connection = hotsheet_ticketing::provider::git_connection_id(&store);
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let id = ticket.id.to_string();
    hs(path)
        .args([
            "provider-assign",
            &connection,
            &id,
            "--to",
            "dev@example.com",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("dev@example.com"));
    hs(path)
        .args(["provider-assign", &connection, &id, "--clear"])
        .assert()
        .success();
    assert!(store.read_ticket(&ticket.id).unwrap().assignees.is_empty());
    hs(path)
        .args(["edit", &slug, "--status", "completed"])
        .assert()
        .success();
    let token = store
        .read_ticket(&ticket.id)
        .unwrap()
        .updated_at
        .to_string();
    // HS2-NWM163: empty reports leave the completed ticket and its token untouched.
    let ticket_path = store.ticket_path(&ticket.id);
    let completed = std::fs::read(&ticket_path).unwrap();
    let report = [
        "provider-report-not-working",
        &connection,
        &id,
        "--expected-token",
        &token,
    ];
    for note in [&[][..], &["--note", " \t\n"][..]] {
        hs(path)
            .args(report)
            .args(note)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "a Not Working report requires a note or at least one evidence attachment",
            ));
        assert_eq!(std::fs::read(&ticket_path).unwrap(), completed);
    }
    let evidence = path.join("proof.txt");
    std::fs::write(&evidence, b"proof bytes").unwrap();
    hs(path)
        .args([
            "provider-report-not-working",
            &connection,
            &id,
            "--note",
            "fails after restart",
            "--evidence",
            evidence.to_str().unwrap(),
            "--expected-token",
            &token,
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("proof.txt"));
    let reopened = store.read_ticket(&ticket.id).unwrap();
    assert_eq!(reopened.status, hotsheet_model::Status::NotStarted);
    assert_eq!(reopened.attachments.len(), 1);
    assert!(
        reopened
            .notes
            .iter()
            .any(|note| note.text.contains("fails after restart"))
    );
    hs(path)
        .args([
            "provider-report-not-working",
            &connection,
            &id,
            "--note",
            "stale retry",
            "--expected-token",
            &token,
        ])
        .assert()
        .failure();
    assert_eq!(store.read_ticket(&ticket.id).unwrap().attachments.len(), 1);
    hs(path)
        .args(["edit", &slug, "--status", "deleted"])
        .assert()
        .success();
    hs(path)
        .args(["provider-restore", &connection, &id])
        .assert()
        .success()
        .stdout(predicate::str::contains(&slug));
    assert_ne!(
        store.read_ticket(&ticket.id).unwrap().status,
        hotsheet_model::Status::Deleted
    );

    std::fs::write(
        path.join("providers.json"),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/repo","settings":{"api_base":"http://127.0.0.1:9","credential":{"secret":"cli-provider-lifecycle-fixture"}}}]}"#,
    )
    .unwrap();
    // GH-5: GitHub Issues has its own Trash, so restore reaches the provider (here an
    // unreachable endpoint) instead of being refused by capability.
    hs(path)
        .env(
            "HOTSHEET_API_KEY_CLI_PROVIDER_LIFECYCLE_FIXTURE",
            "fixture-token",
        )
        .args(["provider-restore", "github-main", "42"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("does not support").not());
    for args in [
        vec![
            "provider-report-not-working",
            "github-main",
            "42",
            "--note",
            "broken",
        ],
        vec![
            "provider-assign",
            "github-main",
            "42",
            "--review",
            "dev@example.com:review",
        ],
    ] {
        hs(path)
            .env(
                "HOTSHEET_API_KEY_CLI_PROVIDER_LIFECYCLE_FIXTURE",
                "fixture-token",
            )
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains("does not support"));
    }
}

/// HS2-DWTJ43: `--note-confidence` records a validated score on the appended note,
/// the ticket's derived latest confidence follows the completion cycle, and invalid
/// or misplaced values fail explicitly without writing anything.
#[test]
fn edit_records_note_confidence_on_completion() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Scored completion");
    let note_file = p.join("completing-note.md");
    std::fs::write(
        &note_file,
        "## Result\nDone.\n\n## Confidence\n82 - verified end to end.\n",
    )
    .unwrap();
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let read = || {
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
    };

    for (args, message) in [
        (
            vec!["--note", "x", "--note-confidence", "101"],
            "integer from 0 to 100",
        ),
        (
            vec!["--note", "x", "--note-confidence=-1"],
            "integer from 0 to 100",
        ),
        (
            vec!["--note", "x", "--note-confidence", "82.5"],
            "integer from 0 to 100",
        ),
        (
            vec!["--note", "x", "--note-confidence", "high"],
            "integer from 0 to 100",
        ),
        (
            vec!["--note-confidence", "82"],
            "requires --note or --note-file when appending",
        ),
        (vec!["--clear-note-confidence"], "--edit-note"),
        (
            vec!["--edit-note", "01ARZ3NDEKTSV4RRFFQ69G5FAV"],
            "--edit-note requires --note, --note-file, --note-confidence,",
        ),
        (
            vec![
                "--note-confidence",
                "82",
                "--clear-note-confidence",
                "--edit-note",
                "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            ],
            "cannot be used with",
        ),
        (
            vec![
                "--note-confidence",
                "82",
                "--edit-note",
                "01ARZ3NDEKTSV4RRFFQ69G5FAV",
            ],
            "was not found",
        ),
    ] {
        hs(p)
            .args(["edit", &slug, "--status", "completed"])
            .args(&args)
            .assert()
            .failure()
            .stderr(predicate::str::contains(message));
    }
    assert_eq!(
        read().status,
        hotsheet_model::Status::NotStarted,
        "nothing written"
    );
    assert!(read().notes.is_empty());

    hs(p)
        .args(["edit", &slug, "--status", "completed", "--note-file"])
        .arg(&note_file)
        .args(["--note-confidence", "82"])
        .assert()
        .success();
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains(" confidence: 82 -->"));
    let ticket = read();
    let scored = ticket
        .notes
        .iter()
        .find(|note| note.confidence.is_some())
        .unwrap();
    assert!(scored.text.contains("## Confidence"));
    assert_eq!(
        hotsheet_ticketing::ops::latest_confidence(&ticket).map(hotsheet_model::Confidence::get),
        Some(82)
    );

    // HS2-CY4CWC: correct the score without resending the text, keep it across a
    // text-only edit, then clear it; the derived latest score follows every step.
    let scored_id = scored.id.to_string();
    let scored_text = scored.text.clone();
    let latest =
        || hotsheet_ticketing::ops::latest_confidence(&read()).map(hotsheet_model::Confidence::get);
    let scored_note = || {
        read()
            .notes
            .into_iter()
            .find(|note| note.id.to_string() == scored_id)
            .unwrap()
    };
    hs(p)
        .args(["edit", &slug, "--edit-note", &scored_id])
        .args(["--note-confidence", "71"])
        .assert()
        .success();
    assert_eq!(
        scored_note()
            .confidence
            .map(hotsheet_model::Confidence::get),
        Some(71)
    );
    assert_eq!(scored_note().text, scored_text, "text untouched");
    assert_eq!(latest(), Some(71));
    hs(p)
        .args(["edit", &slug, "--edit-note", &scored_id])
        .args(["--note-confidence", "101"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("integer from 0 to 100"));
    hs(p)
        .args([
            "edit",
            &slug,
            "--edit-note",
            &scored_id,
            "--note",
            "Reworded.",
        ])
        .assert()
        .success();
    assert_eq!(scored_note().text, "Reworded.");
    assert_eq!(latest(), Some(71), "a text-only edit keeps the score");
    hs(p)
        .args(["edit", &slug, "--edit-note", &scored_id])
        .arg("--clear-note-confidence")
        .assert()
        .success();
    assert_eq!(scored_note().confidence, None);
    assert_eq!(latest(), None);
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains(" confidence: ").not());
    hs(p)
        .args(["edit", &slug, "--edit-note", &scored_id, "--note-file"])
        .arg(&note_file)
        .args(["--note-confidence", "82"])
        .assert()
        .success();
    assert_eq!(latest(), Some(82), "a cleared score can be set again");

    // HS2-RD4M29: `ls` shows the derived score and filters/sorts by it.
    let unscored = new_ticket(p, "Unscored");
    hs(p)
        .args(["ls", "--max-confidence", "90"])
        .assert()
        .success()
        .stdout(predicate::str::contains(&slug))
        .stdout(predicate::str::contains("[82% confidence]"))
        .stdout(predicate::str::contains(&unscored).not());
    hs(p)
        .args(["ls", "--min-confidence", "83"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));
    let sorted = hs(p)
        .args(["ls", "--sort", "confidence"])
        .assert()
        .success();
    let sorted = String::from_utf8(sorted.get_output().stdout.clone()).unwrap();
    assert!(
        sorted.find(&slug).unwrap() < sorted.find(&unscored).unwrap(),
        "scored before unscored: {sorted}"
    );
    hs(p)
        .args(["ls", "--min-confidence", "101"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("101"));

    // Reopen and re-complete without a score: the old score no longer applies.
    hs(p)
        .args(["edit", &slug, "--status", "started"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--status", "completed", "--note", "redone"])
        .assert()
        .success();
    assert_eq!(hotsheet_ticketing::ops::latest_confidence(&read()), None);

    // The provider-native edit path accepts the same flag for the git provider.
    let connection = hotsheet_ticketing::provider::git_connection_id(&store);
    let native_id = read().id.to_string();
    hs(p)
        .args([
            "provider-edit",
            &connection,
            &native_id,
            "--note",
            "re-verified",
            "--note-confidence",
            "64",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"latest_confidence\": 64"))
        .stdout(predicate::str::contains("\"confidence\": 64"));
    let provider_note = read()
        .notes
        .into_iter()
        .find(|note| note.confidence.map(hotsheet_model::Confidence::get) == Some(64))
        .unwrap()
        .id
        .to_string();
    hs(p)
        .args(["provider-edit", &connection, &native_id])
        .args(["--edit-note", &provider_note, "--note-confidence", "58"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"latest_confidence\": 58"));
    hs(p)
        .args(["provider-edit", &connection, &native_id])
        .args(["--edit-note", &provider_note, "--clear-note-confidence"])
        .assert()
        .success()
        .stdout(predicate::str::contains("latest_confidence").not());
}

#[test]
fn edit_reads_multiline_markdown_note_from_stdin_without_shell_escaping() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Request feedback");
    let markdown = "FEEDBACK NEEDED: Choose a direction.\n\n1. **Keep** the current behavior\n2. Use the `new` behavior\n";

    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            r"FEEDBACK NEEDED: Choose a direction.\n\n1. Keep the current behavior",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--note-file"));

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    assert!(
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
            .notes
            .is_empty(),
        "escaped line breaks must be rejected before the note is persisted"
    );

    hs(p)
        .args([
            "edit",
            &slug,
            "--note-file",
            "-",
            "--note-kind",
            "feedback_needed",
        ])
        .write_stdin(markdown)
        .assert()
        .success();

    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    // Ticket formatting trims a terminal newline, but preserves every meaningful Markdown
    // line break instead of persisting shell/JSON escape text.
    assert_eq!(ticket.notes[0].text, markdown.trim_end());
    assert!(!ticket.notes[0].text.contains("\\n"));
    assert_eq!(
        ticket.notes[0].kind,
        hotsheet_model::NoteKind::FeedbackNeeded
    );

    let note_id = ticket.notes[0].id.to_string();
    let replacement = "FEEDBACK NEEDED: Revised question.\n\n- First choice\n- Second choice\n";
    let note_file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(note_file.path(), replacement).unwrap();
    hs(p)
        .arg("edit")
        .arg(&slug)
        .arg("--edit-note")
        .arg(note_id)
        .arg("--note-file")
        .arg(note_file.path())
        .assert()
        .success();

    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.notes[0].text, replacement.trim_end());
}

#[test]
fn edit_allows_literal_backslash_n_in_markdown_code_or_with_explicit_override() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Document escaped line breaks");

    let code_examples = "Inline `\\n` and fenced code:\n\n```text\nfirst\\nsecond\n```";
    hs(p)
        .args(["edit", &slug, "--note", code_examples])
        .assert()
        .success();

    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            r"Inline `\n` is code, but this prose \n is still rejected.",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--allow-literal-backslash-n"));

    let intentional_prose = r"The wire format intentionally contains \n between records.";
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            intentional_prose,
            "--allow-literal-backslash-n",
        ])
        .assert()
        .success();

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.notes[0].text, code_examples);
    assert_eq!(ticket.notes[1].text, intentional_prose);
}

/// HS2-C1CFSH: an explicit regular note with an unquoted marker is written, opens no
/// request, and warns; an omitted kind still infers a request without a warning.
#[test]
fn hs2_c1cfsh_edit_warns_when_explicit_regular_suppresses_a_feedback_marker() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Synthetic suppressed prompt");
    let warning = format!(
        "warning: {}",
        hotsheet_ticketing::ops::SUPPRESSED_FEEDBACK_MARKER_WARNING
    );
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "FEEDBACK NEEDED: which layout?",
            "--note-kind",
            "regular",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(warning.as_str()));
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert!(!ticket.feedback_needed());
    let note_id = ticket.notes[0].id.to_string();
    hs(p)
        .args([
            "edit",
            &slug,
            "--edit-note",
            &note_id,
            "--note",
            "FEEDBACK NEEDED: still?",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(warning.as_str()));
    hs(p)
        .args(["edit", &slug, "--note", "FEEDBACK NEEDED: inferred"])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:").not());
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "> FEEDBACK NEEDED",
            "--note-kind",
            "regular",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:").not());
}

/// HS2-4ZC8VT: an AI note with a CHOICE group under a heading that labels FEEDBACK NEEDED is
/// written as regular and unchanged, warns on stderr, and the note doctor reports it until
/// the note's kind is corrected. The same note from a person neither warns nor is flagged.
#[test]
fn hs2_4zc8vt_cli_ai_question_stored_as_regular_warns_and_doctor_flags_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Synthetic unflagged prompt");
    let question = "## Plan \u{2014} FEEDBACK NEEDED before building\n\n\
                    CHOICE: Which layout?\n- Wide\n- Narrow";
    let warning = format!(
        "warning: {}",
        hotsheet_ticketing::ops::UNFLAGGED_FEEDBACK_PROMPT_WARNING
    );
    let doctor = |slug: &str| -> Vec<String> {
        let output = hs(p)
            .args(["note", "doctor", slug, "--json"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|finding| finding["id"].as_str().unwrap().to_owned())
            .collect()
    };
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            question,
            "--actor-role",
            "ai",
            "--actor-id",
            "synthetic-worker",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(warning.as_str()));
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.notes[0].kind, hotsheet_model::NoteKind::Regular);
    assert_eq!(ticket.notes[0].text, question);
    assert!(!ticket.feedback_needed());
    assert_eq!(doctor(&slug), ["unflagged_feedback_prompt"]);
    let note_id = ticket.notes[0].id.to_string();
    hs(p)
        .args([
            "edit",
            &slug,
            "--edit-note",
            &note_id,
            "--note-kind",
            "feedback_needed",
            "--actor-role",
            "ai",
            "--actor-id",
            "synthetic-worker",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:").not());
    assert!(doctor(&slug).is_empty());

    let human = new_ticket(p, "Synthetic human question");
    hs(p)
        .args([
            "edit",
            &human,
            "--note",
            question,
            "--actor-role",
            "human",
            "--actor-id",
            "synthetic-person",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:").not());
    assert!(doctor(&human).is_empty());
}

/// HS2-AYSFZ1: `note doctor --all` sweeps every open ticket in one read-only call and lists
/// those with findings; `--finding` keeps one finding id. Closed tickets are never listed,
/// a repaired note drops out, and the ticket files are byte-identical after the sweep.
#[test]
fn hs2_aysfz1_cli_note_doctor_all_sweeps_open_tickets_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let ai_note = |slug: &str, text: &str, kind: Option<&str>| {
        let mut args = vec!["edit", slug, "--note", text];
        if let Some(kind) = kind {
            args.extend(["--note-kind", kind]);
        }
        args.extend(["--actor-role", "ai", "--actor-id", "synthetic-worker"]);
        hs(p).args(&args).assert().success();
    };
    let question = "CHOICE: Which layout?\n- Wide\n- Narrow";
    let unflagged = new_ticket(p, "Synthetic unflagged question");
    ai_note(&unflagged, question, None);
    let cites = new_ticket(p, "Synthetic cited note id");
    ai_note(
        &cites,
        "FEEDBACK NEEDED: answer the choices from note 01M94BB8BA8WXZAC5235DYZTAV.",
        Some("feedback_needed"),
    );
    let clean = new_ticket(p, "Synthetic clean ticket");
    hs(p)
        .args(["edit", &clean, "--note", "Plain progress."])
        .assert()
        .success();
    let closed = new_ticket(p, "Synthetic closed question");
    ai_note(&closed, question, None);
    hs(p)
        .args(["edit", &closed, "--status", "completed"])
        .assert()
        .success();

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let snapshot = || -> Vec<String> {
        store
            .list_tickets()
            .unwrap()
            .iter()
            .map(hotsheet_model::to_file_string)
            .collect()
    };
    let sweep = |extra: &[&str]| -> serde_json::Value {
        let mut args = vec!["note", "doctor", "--all", "--json"];
        args.extend(extra);
        let output = hs(p).args(&args).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let listed = |report: &serde_json::Value| -> Vec<(String, Vec<String>)> {
        report["tickets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|ticket| {
                (
                    ticket["slug"].as_str().unwrap().to_owned(),
                    ticket["findings"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|finding| finding["id"].as_str().unwrap().to_owned())
                        .collect(),
                )
            })
            .collect()
    };

    let before = snapshot();
    let all = sweep(&[]);
    assert_eq!(before, snapshot(), "the sweep never writes");
    assert_eq!(all["tickets_scanned"], 3);
    assert!(all["finding"].is_null());
    let mut entries = listed(&all);
    entries.sort();
    let mut expected = vec![
        (
            unflagged.clone(),
            vec!["unflagged_feedback_prompt".to_owned()],
        ),
        (
            cites.clone(),
            vec!["feedback_request_cites_note_id".to_owned()],
        ),
    ];
    expected.sort();
    assert_eq!(entries, expected);

    let filtered = sweep(&["--finding", "unflagged_feedback_prompt"]);
    assert_eq!(filtered["finding"], "unflagged_feedback_prompt");
    assert_eq!(
        listed(&filtered),
        [(
            unflagged.clone(),
            vec!["unflagged_feedback_prompt".to_owned()]
        )]
    );
    let cited = sweep(&["--finding", "feedback_request_cites_note_id"]);
    assert_eq!(
        listed(&cited),
        [(
            cites.clone(),
            vec!["feedback_request_cites_note_id".to_owned()]
        )]
    );

    // The text form names each ticket and the totals.
    hs(p)
        .args(["note", "doctor", "--all"])
        .assert()
        .success()
        .stdout(predicate::str::contains(unflagged.as_str()))
        .stdout(predicate::str::contains(
            "2 of 3 open tickets have note findings.",
        ));

    // Repairing the kind (the finding's proposed operation) drops it from the sweep.
    let note_id = hotsheet_ticketing::ops::resolve(&store, &unflagged)
        .unwrap()
        .unwrap()
        .notes[0]
        .id
        .to_string();
    hs(p)
        .args([
            "edit",
            &unflagged,
            "--edit-note",
            &note_id,
            "--note-kind",
            "feedback_needed",
        ])
        .assert()
        .success();
    assert!(listed(&sweep(&["--finding", "unflagged_feedback_prompt"])).is_empty());
    hs(p)
        .args([
            "note",
            "doctor",
            "--all",
            "--finding",
            "unflagged_feedback_prompt",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "No note findings in 3 open tickets.",
        ));

    // Invalid shapes fail: an unknown finding, --finding without --all, a ticket id with
    // --all, and no target at all.
    hs(p)
        .args(["note", "doctor", "--all", "--finding", "unflagged"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unflagged_feedback_prompt"));
    hs(p)
        .args([
            "note",
            "doctor",
            &cites,
            "--finding",
            "unflagged_feedback_prompt",
        ])
        .assert()
        .failure();
    hs(p)
        .args(["note", "doctor", &cites, "--all"])
        .assert()
        .failure();
    hs(p)
        .args(["note", "doctor", "--all", "--note", &note_id])
        .assert()
        .failure();
    hs(p).args(["note", "doctor"]).assert().failure();
}

/// HS2-ZD72B0: `note doctor --all --checkout <ref>` sweeps every Git store linked to the
/// checkout through the shipped CLI, labels each ticket with its connection and qualified
/// id, lists the GitHub source as unsupported, filters by
/// `--finding`, ignores the -C store, and never writes.
#[test]
fn hs2_zd72b0_cli_note_doctor_all_sweeps_checkout_linked_stores() {
    use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
    use hotsheet_ticketing::{ProviderConfigRegistry, ProviderConnection};

    let fixture = tempfile::tempdir().unwrap();
    let home = fixture.path().join("home");
    let project = fixture.path().join("project");
    let unrelated = fixture.path().join("unrelated.hs2");
    std::fs::create_dir_all(&project).unwrap();
    let stores: Vec<_> = [("first.hs2", "AA"), ("second.hs2", "BB")]
        .into_iter()
        .map(|(name, prefix)| {
            let path = fixture.path().join(name);
            hotsheet_ticketing::FsStore::init_git(
                &path,
                &hotsheet_ticketing::StoreMetadata::new(prefix),
            )
            .unwrap();
            path
        })
        .collect();
    hotsheet_ticketing::FsStore::init_git(
        &unrelated,
        &hotsheet_ticketing::StoreMetadata::new("UN"),
    )
    .unwrap();
    let ai_note = |store: &Path, slug: &str, text: &str, kind: Option<&str>| {
        let mut args = vec!["edit", slug, "--note", text];
        if let Some(kind) = kind {
            args.extend(["--note-kind", kind]);
        }
        args.extend(["--actor-role", "ai", "--actor-id", "synthetic-worker"]);
        hs(store).args(&args).assert().success();
    };
    let question = "CHOICE: Which layout?\n- Wide\n- Narrow";
    let unflagged = new_ticket(&stores[0], "Synthetic first-store question");
    ai_note(&stores[0], &unflagged, question, None);
    new_ticket(&stores[0], "Synthetic first-store clean");
    let cites = new_ticket(&stores[1], "Synthetic second-store cited note id");
    ai_note(
        &stores[1],
        &cites,
        "FEEDBACK NEEDED: answer the choices from note 01M94BB8BA8WXZAC5235DYZTAV.",
        Some("feedback_needed"),
    );
    // The -C store is not part of the checkout and is never swept.
    let outside = new_ticket(&unrelated, "Synthetic unrelated question");
    ai_note(&unrelated, &outside, question, None);

    let config = ProviderConfigRegistry::for_machine(&home);
    let github = ProviderConnection {
        id: "synthetic-github".into(),
        provider: "github".into(),
        locator: "synthetic/repo".into(),
        name: None,
        default: false,
        settings: serde_json::Value::Null,
        disabled: false,
    };
    config.save(std::slice::from_ref(&github)).unwrap();
    let sources = vec![
        TicketSource::git(&stores[0]),
        TicketSource::git(&stores[1]),
        TicketSource {
            connection_id: github.id.clone(),
            provider: github.provider.clone(),
            locator: github.locator.clone(),
        },
    ];
    let ids: Vec<String> = sources
        .iter()
        .map(|source| source.connection_id.clone())
        .collect();
    CheckoutRegistry::new(home.join("checkouts.json"))
        .register_registered_sources(&config, &project, Some("pair"), None, sources, None)
        .unwrap();

    let snapshot = || -> Vec<String> {
        stores
            .iter()
            .flat_map(|path| {
                hotsheet_ticketing::FsStore::open(path)
                    .unwrap()
                    .list_tickets()
                    .unwrap()
                    .iter()
                    .map(hotsheet_model::to_file_string)
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let doctor = |extra: &[&str]| {
        let mut args = vec!["note", "doctor", "--all", "--checkout"];
        args.extend(extra);
        hs(&unrelated)
            .env("HOTSHEET_HOME", &home)
            .current_dir(&project)
            .args(&args)
            .output()
            .unwrap()
    };
    let sweep = |extra: &[&str]| -> serde_json::Value {
        let output = doctor(extra);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    };

    let before = snapshot();
    let all = sweep(&[".", "--json"]);
    assert_eq!(before, snapshot(), "the sweep never writes");
    assert_eq!(all["tickets_scanned"], 3, "{all}");
    let labelled: Vec<(String, String, String)> = all["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ticket| {
            (
                ticket["slug"].as_str().unwrap().to_owned(),
                ticket["connection_id"].as_str().unwrap().to_owned(),
                ticket["findings"][0]["id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    // HS2-ZD72B0: the registry orders sources by connection id, a hash of each temp path.
    let mut expected = vec![
        (
            unflagged.clone(),
            ids[0].clone(),
            "unflagged_feedback_prompt".to_owned(),
        ),
        (
            cites.clone(),
            ids[1].clone(),
            "feedback_request_cites_note_id".to_owned(),
        ),
    ];
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(labelled, expected);
    let first = all["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|ticket| ticket["connection_id"] == ids[0].as_str())
        .unwrap();
    let first_id = first["ticket_id"].as_str().unwrap();
    assert_eq!(
        first["qualified_id"],
        format!("{}:{first_id}", ids[0]).as_str()
    );
    let statuses: std::collections::BTreeMap<_, _> = all["sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["connection_id"].as_str().unwrap().to_owned(),
                row["status"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        statuses,
        std::collections::BTreeMap::from([
            (ids[0].clone(), "swept".to_owned()),
            (ids[1].clone(), "swept".to_owned()),
            (ids[2].clone(), "unsupported".to_owned()),
        ])
    );

    let filtered = sweep(&[
        "pair",
        "--finding",
        "feedback_request_cites_note_id",
        "--json",
    ]);
    assert_eq!(
        filtered["tickets"].as_array().unwrap().len(),
        1,
        "{filtered}"
    );
    assert_eq!(filtered["tickets"][0]["slug"], cites.as_str());

    // The text form labels each ticket with its source and names every linked source.
    let text = doctor(&["pair"]);
    assert!(text.status.success(), "{text:?}");
    let stdout = String::from_utf8(text.stdout).unwrap();
    assert!(
        stdout.contains(&format!(
            "{unflagged} Synthetic first-store question [{}]",
            ids[0]
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains("Source synthetic-github (github): unsupported:"),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!("Source {} (git): 2 open tickets scanned.", ids[0])),
        "{stdout}"
    );
    assert!(
        stdout.contains("2 of 3 open tickets have note findings."),
        "{stdout}"
    );
    assert!(!stdout.contains(&outside), "{stdout}");

    // An unknown finding or checkout fails; --checkout needs --all.
    assert!(!doctor(&["pair", "--finding", "unflagged"]).status.success());
    let missing = doctor(&["no-such-project"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("no-such-project"));
    hs(&unrelated)
        .env("HOTSHEET_HOME", &home)
        .args(["note", "doctor", &outside, "--checkout", "pair"])
        .assert()
        .failure();
}

/// HS2-RG6Z9H: the reported shape. A note appended through the shipped CLI without
/// `--note-kind` that discusses the marker mid-line stays Regular in the stored file and
/// opens no request; a line-start marker still does. Neither warns.
#[test]
fn hs2_rg6z9h_cli_note_mentioning_the_marker_mid_line_stays_regular() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Synthetic marker discussion");
    let read = || {
        let store = hotsheet_ticketing::FsStore::open(p).unwrap();
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
    };
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "## Preliminary thoughts\n\nRoot cause: the FEEDBACK NEEDED rule matches mid-line.",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:").not());
    let ticket = read();
    assert_eq!(ticket.notes[0].kind, hotsheet_model::NoteKind::Regular);
    assert!(!ticket.notes[0].feedback_request);
    assert!(!ticket.feedback_needed());
    let file = std::fs::read_to_string(
        hotsheet_ticketing::FsStore::open(p)
            .unwrap()
            .ticket_path(&ticket.id),
    )
    .unwrap();
    assert!(!file.contains("kind: feedback_needed"));

    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "Context.\n\nFEEDBACK NEEDED: which layout?",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("warning:").not());
    let ticket = read();
    assert_eq!(
        ticket.notes[1].kind,
        hotsheet_model::NoteKind::FeedbackNeeded
    );
    assert!(ticket.feedback_needed());
}

#[test]
fn edit_accepts_notes_but_warns_about_unresolved_attachment_references() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Attachment reference warnings");

    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "Upload follows: attachment:proof.png.",
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "warning: attachment reference 'attachment:proof.png'",
        ));

    let proof = p.join("proof.png");
    std::fs::write(&proof, b"proof").unwrap();
    hs(p)
        .arg("attach")
        .arg(&slug)
        .arg(&proof)
        .assert()
        .success();
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            "Now attached: attachment:proof.png.",
        ])
        .assert()
        .success()
        .stderr(predicate::str::is_empty());

    let ticket =
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(p).unwrap(), &slug)
            .unwrap()
            .unwrap();
    assert_eq!(ticket.notes.len(), 2, "the warned note is still accepted");
}

#[test]
fn attach_adds_stable_metadata_and_nested_payload() {
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    let source_two = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"proof").unwrap();
    std::fs::write(source_two.path(), b"proof two").unwrap();
    hs(dir.path()).args(["init"]).assert().success();
    let slug = new_ticket(dir.path(), "Attachment metadata");
    hs(dir.path())
        .arg("attach")
        .arg(&slug)
        .args([
            "--batch-label",
            "Verification",
            "--purpose",
            "correctness_evidence",
        ])
        .env("HOTSHEET_ACTOR_ROLE", "ai")
        .env("HOTSHEET_ACTOR_ID", "codex")
        .arg(source.path())
        .arg(source_two.path())
        .assert()
        .success()
        .stdout(predicate::str::contains("Attached "));
    let store = hotsheet_ticketing::FsStore::open(dir.path()).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.attachments.len(), 2);
    assert!(ticket.attachments[0].created_at.is_valid());
    assert_eq!(
        ticket.attachments[0].batch_id,
        ticket.attachments[1].batch_id
    );
    assert_eq!(
        ticket.attachments[0].batch_label.as_deref(),
        Some("Verification")
    );
    assert_eq!(
        ticket.attachments[0].actor.as_ref().map(|actor| actor.role),
        Some(hotsheet_model::AttachmentActorRole::Ai)
    );
    assert_eq!(
        ticket.attachments[0].purpose,
        Some(hotsheet_model::AttachmentPurpose::CorrectnessEvidence)
    );
    let payload = store
        .attachment_dir(&ticket.id)
        .join(ticket.attachments[0].id.to_string())
        .join(source.path().file_name().unwrap());
    assert_eq!(std::fs::read(payload).unwrap(), b"proof");
}

#[test]
fn attach_prints_a_note_reference_and_edit_repairs_a_bare_attachment_id() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let proof = p.join("proof image.png");
    let unrepresentable = p.join("proof`quote.png");
    std::fs::write(&proof, b"proof").unwrap();
    std::fs::write(&unrepresentable, b"quoted proof").unwrap();
    hs(p).args(["init"]).assert().success();
    let slug = new_ticket(p, "Canonical attachment references");

    hs(p)
        .arg("attach")
        .arg(&slug)
        .arg(&proof)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Attached `attachment:proof image.png`",
        ))
        .stdout(predicate::str::contains("Durable attachment id:"));
    hs(p)
        .arg("attach")
        .arg(&slug)
        .arg(&unrepresentable)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Attached ``attachment:proof`quote.png``",
        ));

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let attachment_id = ticket
        .attachments
        .iter()
        .find(|attachment| attachment.filename == "proof image.png")
        .unwrap()
        .id
        .to_string();
    hs(p)
        .args([
            "edit",
            &slug,
            "--note",
            &format!("Correctness evidence: {attachment_id}."),
        ])
        .assert()
        .success();

    let repaired = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(
        repaired.notes[0].text,
        "Correctness evidence: `attachment:proof image.png`."
    );
}

#[test]
fn annotate_attachment_replaces_once_and_rejects_invalid_batches() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let git_output = |root: &Path, args: &[&str]| {
        String::from_utf8(
            hotsheet_ticketing::git::command_in(root)
                .args(args)
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };
    let proof = root.join("proof.png");
    let annotations = root.join("annotations.json");
    std::fs::write(&proof, b"proof").unwrap();
    std::fs::write(
        &annotations,
        r#"[{"id":"region-1","x":0,"y":0,"width":100,"height":100}]"#,
    )
    .unwrap();
    hs(root).args(["init"]).assert().success();
    let slug = new_ticket(root, "Annotation parity");
    let attached = hs(root)
        .arg("attach")
        .arg(&slug)
        .arg(&proof)
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let attached: serde_json::Value = serde_json::from_slice(&attached).unwrap();
    let attachment_id = attached[0]["id"].as_str().unwrap();
    assert_eq!(attached[0]["filename"], "proof.png");

    let before = git_output(root, &["rev-parse", "HEAD"]);
    let before_count: u64 = git_output(root, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    hs(root)
        .args([
            "--actor-role",
            "ai",
            "--actor-id",
            "annotator",
            "annotate",
            &slug,
            "proof.png",
            "--file",
        ])
        .arg(&annotations)
        .arg("--json")
        .assert()
        .success()
        .stdout(predicate::str::contains("region-1"));
    let after = git_output(root, &["rev-parse", "HEAD"]);
    assert_ne!(before, after);
    let after_count: u64 = git_output(root, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(after_count, before_count + 1);
    let ticket =
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(root).unwrap(), &slug)
            .unwrap()
            .unwrap();
    assert_eq!(ticket.attachments[0].annotations.len(), 1);
    assert_eq!(ticket.notes.len(), 1);
    assert_eq!(
        ticket.notes[0].actor.as_ref().unwrap().id.as_deref(),
        Some("annotator")
    );

    hs(root)
        .args(["annotate", &slug, attachment_id, "--file"])
        .arg(&annotations)
        .assert()
        .success();
    assert_eq!(after, git_output(root, &["rev-parse", "HEAD"]));
    std::fs::write(
        &annotations,
        r#"{"annotations":[{"id":"invalid","x":9999,"y":0,"width":2,"height":1}]}"#,
    )
    .unwrap();
    hs(root)
        .args(["annotate", &slug, "proof.png", "--file"])
        .arg(&annotations)
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "valid shape geometry and bounding boxes",
        ));
    assert_eq!(after, git_output(root, &["rev-parse", "HEAD"]));
    hs(root)
        .args(["annotate", &slug, attachment_id, "--clear"])
        .assert()
        .success();
    let cleared =
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(root).unwrap(), &slug)
            .unwrap()
            .unwrap();
    assert!(cleared.attachments[0].annotations.is_empty());
    assert_eq!(cleared.notes.len(), 2);
    hs(root)
        .args(["annotate", &slug, "proof.png", "--file", "-"])
        .write_stdin(r#"{"annotations":[{"id":"stdin","x":2,"y":3,"width":4,"height":5}]}"#)
        .assert()
        .success();
    assert_eq!(
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(root).unwrap(), &slug)
            .unwrap()
            .unwrap()
            .attachments[0]
            .annotations[0]
            .id,
        "stdin"
    );

    for (kind, payload) in [
        (
            "strike",
            r#"{"id":"strike","x":1000,"y":2000,"width":5000,"height":1,"shape":{"type":"strike"}}"#,
        ),
        (
            "freehand",
            r#"{"id":"freehand","x":1000,"y":2000,"width":5000,"height":1,"shape":{"type":"freehand","points":[{"x":1000,"y":2000},{"x":6000,"y":2000},{"x":3000,"y":2000}]}}"#,
        ),
        (
            "arrow",
            r#"{"id":"arrow","x":1000,"y":2000,"width":5000,"height":1,"shape":{"type":"arrow","points":[{"x":1000,"y":2000},{"x":6000,"y":2000}]}}"#,
        ),
        (
            "insertion",
            r#"{"id":"insertion","x":9999,"y":9999,"width":1,"height":1,"shape":{"type":"insertion","point":{"x":10000,"y":10000}}}"#,
        ),
    ] {
        hs(root)
            .args(["annotate", &slug, attachment_id, "--file", "-"])
            .write_stdin(format!("[{}]", payload))
            .assert()
            .success();
        let shaped = hotsheet_ticketing::ops::resolve(
            &hotsheet_ticketing::FsStore::open(root).unwrap(),
            &slug,
        )
        .unwrap()
        .unwrap();
        assert_eq!(shaped.schema, hotsheet_model::SHAPE_SCHEMA_VERSION);
        assert_eq!(
            serde_json::to_value(&shaped.attachments[0].annotations[0]).unwrap()["shape"]["type"],
            kind
        );
        assert!(
            hotsheet_model::to_file_string(&shaped)
                .contains("schema: hotsheet/v3-annotation-shapes")
        );
    }
    hs(root)
        .args(["annotate", &slug, attachment_id, "--clear"])
        .assert()
        .success();
    let cleared =
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(root).unwrap(), &slug)
            .unwrap()
            .unwrap();
    assert_eq!(cleared.schema, hotsheet_model::SHAPE_SCHEMA_VERSION);
    hs(root)
        .args(["annotate", &slug, attachment_id, "--file", "-"])
        .write_stdin(r#"[{"id":"intent","x":1000,"y":2000,"width":3000,"height":1000,"text":"Needs work","intents":["comment","bug","future_focus"]}]"#)
        .assert()
        .success();
    let intended =
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(root).unwrap(), &slug)
            .unwrap()
            .unwrap();
    assert_eq!(intended.schema, hotsheet_model::INTENT_SCHEMA_VERSION);
    assert_eq!(
        intended.attachments[0].annotations[0].intents,
        ["comment", "bug", "future_focus"]
    );
    assert!(
        intended
            .notes
            .last()
            .unwrap()
            .summary
            .as_ref()
            .unwrap()
            .contains("comment, bug, future_focus")
    );
    let before_invalid = git_output(root, &["rev-parse", "HEAD"]);
    hs(root)
        .args(["annotate", &slug, attachment_id, "--file", "-"])
        .write_stdin(
            r#"[{"id":"invalid","x":1,"y":2,"width":3,"height":4,"intents":["bug","bug"]}]"#,
        )
        .assert()
        .failure();
    assert_eq!(before_invalid, git_output(root, &["rev-parse", "HEAD"]));
    hs(root)
        .args(["annotate", &slug, attachment_id, "--clear"])
        .assert()
        .success();
    let cleared =
        hotsheet_ticketing::ops::resolve(&hotsheet_ticketing::FsStore::open(root).unwrap(), &slug)
            .unwrap()
            .unwrap();
    assert_eq!(cleared.schema, hotsheet_model::INTENT_SCHEMA_VERSION);
}

#[test]
fn attachment_actor_corrects_existing_provenance_without_losing_other_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let source = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(source.path(), b"diagnostics").unwrap();
    hs(dir.path()).args(["init"]).assert().success();
    let slug = new_ticket(dir.path(), "System diagnostics");
    hs(dir.path())
        .arg("attach")
        .arg(&slug)
        .args([
            "--batch-id",
            "diagnostic-run",
            "--purpose",
            "problem_evidence",
        ])
        .arg(source.path())
        .assert()
        .success();
    let store = hotsheet_ticketing::FsStore::open(dir.path()).unwrap();
    let original = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let attachment_id = original.attachments[0].id.to_string();

    hs(dir.path())
        .arg("attachment-actor")
        .arg(&slug)
        .arg(&attachment_id)
        .args([
            "--actor-role",
            "system",
            "--actor-id",
            "ui-stability-diagnostics",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("actor to system"));

    let corrected = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let attachment = &corrected.attachments[0];
    assert_eq!(attachment.batch_id.as_deref(), Some("diagnostic-run"));
    assert_eq!(
        attachment.purpose,
        Some(hotsheet_model::AttachmentPurpose::ProblemEvidence)
    );
    assert_eq!(
        attachment.actor.as_ref().map(|actor| actor.role),
        Some(hotsheet_model::AttachmentActorRole::System)
    );
    assert_eq!(
        attachment
            .actor
            .as_ref()
            .and_then(|actor| actor.identity.as_deref()),
        Some("ui-stability-diagnostics")
    );
}

#[test]
fn attachment_lifecycle_commands_persist_and_skip_unchanged_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let proof = root.join("proof.png");
    std::fs::write(&proof, b"proof").unwrap();
    hs(root).arg("init").assert().success();
    let slug = new_ticket(root, "Attachment lifecycle");
    let attached = hs(root)
        .args(["attach", &slug])
        .arg(&proof)
        .arg("--json")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let attached: serde_json::Value = serde_json::from_slice(&attached).unwrap();
    let attachment_id = attached[0]["id"].as_str().unwrap();
    let head = || {
        String::from_utf8(
            hotsheet_ticketing::git::command_in(root)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };
    let metadata = r#"{"batch_id":"run-1","batch_label":"Evidence","actor":{"role":"ai","identity":"worker"},"purpose":"correctness_evidence"}"#;
    hs(root)
        .args([
            "attachment-metadata",
            &slug,
            "--attachment",
            attachment_id,
            "--file",
            "-",
        ])
        .write_stdin(metadata)
        .assert()
        .success();
    let metadata_head = head();
    hs(root)
        .args([
            "attachment-metadata",
            &slug,
            "--attachment",
            attachment_id,
            "--file",
            "-",
        ])
        .write_stdin(metadata)
        .assert()
        .success();
    assert_eq!(head(), metadata_head);
    hs(root)
        .args([
            "attachment-metadata",
            &slug,
            "--attachment",
            attachment_id,
            "--file",
            "-",
        ])
        .write_stdin(r#"{"batch_label":"missing id"}"#)
        .assert()
        .failure()
        .stderr(predicate::str::contains("batch_label requires batch_id"));
    assert_eq!(head(), metadata_head);

    hs(root)
        .args(["attachment-rename", &slug, attachment_id, "renamed.png"])
        .assert()
        .success();
    let renamed_head = head();
    hs(root)
        .args(["attachment-rename", &slug, attachment_id, "renamed.png"])
        .assert()
        .success();
    assert_eq!(head(), renamed_head);
    let store = hotsheet_ticketing::FsStore::open(root).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    assert_eq!(ticket.attachments[0].filename, "renamed.png");
    assert_eq!(ticket.attachments[0].batch_id.as_deref(), Some("run-1"));
    assert_eq!(
        store
            .read_attachment(&ticket.id, &ticket.attachments[0].id)
            .unwrap()
            .1,
        b"proof"
    );
    hs(root)
        .args(["attachment-delete", &slug, attachment_id])
        .assert()
        .success();
    assert!(
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
            .attachments
            .is_empty()
    );
    hs(root)
        .args(["attachment-delete", &slug, attachment_id])
        .assert()
        .failure();
}

#[test]
fn settings_shared_and_local_scopes() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();

    hs(p)
        .args(["settings", "set", "categories", r#"["bug","task"]"#])
        .assert()
        .success()
        .stdout(predicate::str::contains("shared (committed)"));
    hs(p)
        .args([
            "settings",
            "set",
            "index_path",
            "/tmp/idx",
            "--scope",
            "local",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("local (gitignored)"));

    // effective get + list
    hs(p)
        .args(["settings", "get", "categories"])
        .assert()
        .success()
        .stdout(predicate::str::contains(r#"["bug","task"]"#));
    hs(p)
        .args(["settings", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("categories ="))
        .stdout(predicate::str::contains("index_path = /tmp/idx"));

    // local file is gitignored; shared file is committed (present, not ignored)
    let gi = std::fs::read_to_string(p.join(".gitignore")).unwrap();
    // HS2-61ZMVA: one managed block ignores `.hotsheet2/` except the shared files.
    assert!(gi.lines().any(|line| line == "/.hotsheet2/*"));
    assert!(gi.lines().any(|line| line == "!/.hotsheet2/settings.json"));
    assert!(p.join(".hotsheet2/settings.json").is_file());

    // an unknown key errors
    hs(p)
        .args(["settings", "get", "nope"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no setting 'nope'"));
}

#[test]
fn hs2_qagsjk_headless_permission_automation_is_local_and_validated() {
    let project = tempfile::tempdir().unwrap();
    hs(project.path()).args(["init"]).assert().success();
    hs(project.path())
        .args([
            "settings",
            "set",
            "permissions.automation",
            r#"{"action":"allow","delayMs":5000}"#,
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("local (gitignored)"));
    hs(project.path())
        .args(["settings", "get", "permissions.automation"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"action\":\"allow\""));
    hs(project.path())
        .args([
            "settings",
            "set",
            "permissions.automation",
            r#"{"action":"deny","delayMs":0}"#,
        ])
        .assert()
        .failure();
    hs(project.path())
        .args([
            "settings",
            "set",
            "permissions.automation",
            r#"{"action":"off","delayMs":60000}"#,
            "--scope",
            "shared",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("project-local"));
    assert!(
        project
            .path()
            .join(".hotsheet2/settings.local.json")
            .exists()
    );
}

#[test]
fn hs2_szf152_headless_project_time_zone_is_shared_validated_and_defaults_to_utc() {
    let project = tempfile::tempdir().unwrap();
    let p = project.path();
    hs(p).args(["init"]).assert().success();
    // Unset reads as UTC, never the device zone.
    hs(p)
        .env("TZ", "Asia/Tokyo")
        .args(["settings", "get", "time_zone"])
        .assert()
        .success()
        .stdout("UTC\n");
    hs(p)
        .args(["settings", "set", "time_zone", "Europe/Berlin"])
        .assert()
        .success()
        .stdout(predicate::str::contains("shared (committed)"));
    // Repeating the write is idempotent.
    hs(p)
        .args(["settings", "set", "time_zone", "Europe/Berlin"])
        .assert()
        .success();
    hs(p)
        .args(["settings", "get", "time_zone"])
        .assert()
        .success()
        .stdout("Europe/Berlin\n");
    let shared: serde_json::Value =
        serde_json::from_slice(&std::fs::read(p.join(".hotsheet2/settings.json")).unwrap())
            .unwrap();
    assert_eq!(shared["time_zone"], "Europe/Berlin");
    // Local and global scopes are refused with the stable code; nothing is written there.
    for scope in ["local", "global"] {
        hs(p)
            .args([
                "settings",
                "set",
                "time_zone",
                "America/New_York",
                "--scope",
                scope,
            ])
            .assert()
            .failure()
            .stderr(predicate::str::contains("time_zone_shared_only"));
        hs(p)
            .args(["settings", "get", "time_zone", "--scope", scope])
            .assert()
            .failure()
            .stderr(predicate::str::contains("time_zone_shared_only"));
    }
    // Unknown names are refused and leave the stored zone alone.
    for invalid in ["Mars/Olympus_Mons", "5", "+02:00"] {
        hs(p)
            .args(["settings", "set", "time_zone", invalid])
            .assert()
            .failure()
            .stderr(predicate::str::contains("invalid_time_zone"));
    }
    hs(p)
        .args(["settings", "get", "time_zone"])
        .assert()
        .success()
        .stdout("Europe/Berlin\n");
    // A hand-edited local value is ignored by list and get; a hand-edited bad shared value
    // reads as UTC with a warning naming it.
    std::fs::write(
        p.join(".hotsheet2/settings.local.json"),
        r#"{"$hotsheetSchema":1,"time_zone":"Asia/Tokyo"}"#,
    )
    .unwrap();
    hs(p)
        .args(["settings", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("time_zone = Europe/Berlin"));
    std::fs::write(
        p.join(".hotsheet2/settings.json"),
        r#"{"$hotsheetSchema":1,"time_zone":"Mars/Olympus_Mons"}"#,
    )
    .unwrap();
    hs(p)
        .args(["settings", "get", "time_zone"])
        .assert()
        .success()
        .stdout("UTC\n")
        .stderr(predicate::str::contains("Mars/Olympus_Mons"));
    // `utc` is stored canonically and clears the warning.
    hs(p)
        .args(["settings", "set", "time_zone", "utc"])
        .assert()
        .success();
    hs(p)
        .args(["settings", "get", "time_zone"])
        .assert()
        .success()
        .stdout("UTC\n")
        .stderr("");
}

#[test]
fn simultaneous_cli_settings_writers_keep_each_key() {
    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    hs(project.path()).args(["init"]).assert().success();
    let binary = workspace_bin::path("hotsheet-cli");
    let children = (0..16)
        .map(|index| {
            std::process::Command::new(&binary)
                .env("HOTSHEET_HOME", home.path())
                .arg("-C")
                .arg(project.path())
                .args([
                    "settings",
                    "set",
                    &format!("parallel-{index}"),
                    &index.to_string(),
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap()
        })
        .collect::<Vec<_>>();
    for child in children {
        assert!(child.wait_with_output().unwrap().status.success());
    }
    let map: serde_json::Value = serde_json::from_slice(
        &std::fs::read(project.path().join(".hotsheet2/settings.json")).unwrap(),
    )
    .unwrap();
    for index in 0..16 {
        assert_eq!(map[format!("parallel-{index}")], serde_json::json!(index));
    }
}

#[test]
fn settings_use_the_current_checkout_when_projects_share_a_store() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("shared.hs2");
    let first = root.path().join("first");
    let second = root.path().join("second");
    let home = root.path().join("home");
    for path in [&store, &first, &second, &home] {
        std::fs::create_dir(path).unwrap();
    }
    hs(&store)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    for (project, alias) in [(&first, "first"), (&second, "second")] {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["checkout", "register"])
            .arg(project)
            .args(["--alias", alias, "--store"])
            .arg(&store)
            .assert()
            .success();
    }
    for (project, value) in [(&first, "first"), (&second, "second")] {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .current_dir(project)
            .args(["settings", "set", "categories"])
            .arg(serde_json::to_string(&[value]).unwrap())
            .assert()
            .success();
    }
    let read = |project: &std::path::PathBuf| {
        serde_json::from_slice::<serde_json::Value>(
            &std::fs::read(project.join(".hotsheet2/settings.json")).unwrap(),
        )
        .unwrap()
    };
    assert_eq!(read(&first)["categories"], serde_json::json!(["first"]));
    assert_eq!(read(&second)["categories"], serde_json::json!(["second"]));
    assert!(!store.join(".hotsheet2/settings.json").exists());
}

/// LIVE, gated: a real `hotsheet-cli trigger codex` drives codex in an auto-built,
/// MCP-free isolated CODEX_HOME (HS2-YRDQNX) and completes a turn, leaving the user's
/// `~/.codex` and any HS1 instance untouched. Off by default; set `HOTSHEET_CODEX_LIVE=1`
/// (needs codex + creds; invokes the model).
#[test]
#[ignore = "live: needs a real codex + creds; set HOTSHEET_CODEX_LIVE=1"]
fn trigger_codex_isolates_codex_home_and_completes() {
    if std::env::var("HOTSHEET_CODEX_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CODEX_LIVE=1 to run the live codex trigger");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let t = new_ticket(p, "Create GREETING.txt containing hello");
    hs(p).args(["edit", &t, "--up-next"]).assert().success();

    // Bare `trigger codex` — no --env CODEX_HOME — must auto-isolate and NOT refuse.
    hs(p)
        .args([
            "trigger",
            "codex",
            "--prompt",
            "Create a file named GREETING.txt containing the word hello in this project, \
             then stop. If you use the shell, the CLI is hotsheet-cli (never a bare 'hotsheet').",
        ])
        .timeout(std::time::Duration::from_secs(180))
        .assert()
        .success();

    assert!(
        p.join("GREETING.txt").is_file(),
        "codex created GREETING.txt"
    );
    assert!(
        !p.join(".hotsheet").exists(),
        "no HS1 instance was launched (no .hotsheet)"
    );
}

/// LIVE, gated drift oracle for Codex's documented native PermissionRequest hook contract.
/// The temporary hook is explicitly vetted by this test, so this one invocation may bypass
/// persisted hook trust; production `hotsheet-cli launch codex` deliberately never does.
#[cfg(unix)]
#[test]
#[ignore = "live: needs a real codex + creds; set HOTSHEET_CODEX_LIVE=1"]
fn launch_codex_interactive_permission_contract() {
    if std::env::var("HOTSHEET_CODEX_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CODEX_LIVE=1 to run the live codex hook contract");
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join(".codex")).unwrap();
    let capture = dir.path().join("permission-request.json");
    let hook = dir.path().join("deny-hook.sh");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\ncat > '{}'\nprintf '%s\\n' '{{\"hookSpecificOutput\":{{\"hookEventName\":\"PermissionRequest\",\"decision\":{{\"behavior\":\"deny\",\"message\":\"live contract smoke\"}}}}}}'\n",
            capture.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        project.join(".codex/hooks.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "hooks": {
                "PermissionRequest": [{
                    "matcher": "Bash",
                    "hooks": [{"type": "command", "command": hook, "timeout": 30}]
                }]
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let status = std::process::Command::new("codex")
        .current_dir(&project)
        .args([
            "exec",
            "--dangerously-bypass-hook-trust",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check",
            "Run `touch SHOULD_NOT_EXIST` via Bash exactly once, then stop. Do not use any other tool.",
        ])
        .status()
        .unwrap();
    assert!(status.success(), "real Codex turn completed");
    let event: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&capture).expect("PermissionRequest hook ran"))
            .unwrap();
    assert_eq!(event["hook_event_name"], "PermissionRequest");
    assert_eq!(event["tool_name"], "Bash");
    assert!(
        !project.join("SHOULD_NOT_EXIST").exists(),
        "deny was honored"
    );
}

/// LIVE, gated: `hotsheet-cli trigger codex --shared-daemon` drives codex via a **daemon**
/// started for the isolated CODEX_HOME (HS2-B7C66H) — reusing one codex instance while
/// keeping MCP isolation — and completes a turn. Off by default; set `HOTSHEET_CODEX_LIVE=1`
/// (needs codex + creds; invokes the model).
#[test]
#[ignore = "live: needs a real codex + creds; set HOTSHEET_CODEX_LIVE=1"]
fn trigger_codex_shared_daemon_reuses_one_instance() {
    if std::env::var("HOTSHEET_CODEX_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CODEX_LIVE=1 to run the shared-daemon codex trigger");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let t = new_ticket(p, "Create GREETING.txt containing hello");
    hs(p).args(["edit", &t, "--up-next"]).assert().success();

    hs(p)
        .args([
            "trigger",
            "codex",
            "--shared-daemon",
            "--prompt",
            "Create a file named GREETING.txt containing the word hello in this project, \
             then stop. If you use the shell, the CLI is hotsheet-cli (never a bare 'hotsheet').",
        ])
        .timeout(std::time::Duration::from_secs(180))
        .assert()
        .success();

    assert!(
        p.join("GREETING.txt").is_file(),
        "codex created GREETING.txt"
    );
    assert!(
        !p.join(".hotsheet").exists(),
        "no HS1 instance was launched"
    );
}

/// LIVE, gated: `hotsheet-cli work codex --shared-daemon` drains a one-ticket queue via a
/// daemon started for the isolated CODEX_HOME (HS2-B7C66H) and, when the loop ends, leaves
/// **no orphaned daemon home** behind (HS2-9M6T68). Off by default; set HOTSHEET_CODEX_LIVE=1.
#[test]
#[ignore = "live: needs a real codex + creds; set HOTSHEET_CODEX_LIVE=1"]
fn work_shared_daemon_completes_and_leaves_no_orphan_home() {
    if std::env::var("HOTSHEET_CODEX_LIVE").as_deref() != Ok("1") {
        eprintln!("skipped: set HOTSHEET_CODEX_LIVE=1 to run the shared-daemon work loop");
        return;
    }
    let count_homes = || {
        std::fs::read_dir("/tmp")
            .map(|rd| {
                rd.filter_map(Result::ok)
                    .filter(|e| e.file_name().to_string_lossy().starts_with("hs2cx-"))
                    .count()
            })
            .unwrap_or(0)
    };
    let before = count_homes();

    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let t = new_ticket(p, "Create GREETING.txt containing hello");
    hs(p).args(["edit", &t, "--up-next"]).assert().success();
    // Seed the file-creation instruction into the ticket the loop will read.
    hs(p)
        .args([
            "edit",
            &t,
            "--details",
            "Create a file named GREETING.txt containing the word hello in this project.",
        ])
        .assert()
        .success();

    hs(p)
        .args(["work", "codex", "--shared-daemon", "--max", "3"])
        .timeout(std::time::Duration::from_secs(240))
        .assert()
        .success();

    assert!(
        !p.join(".hotsheet").exists(),
        "no HS1 instance was launched"
    );
    // The daemon home is torn down on loop exit — no NEW /tmp/hs2cx-* left behind.
    assert!(
        count_homes() <= before,
        "shared-daemon loop leaked an isolated CODEX_HOME under /tmp"
    );
}

/// End-to-end: `init` registers the semantic merge driver, and a real git merge of two
/// branches that edited the SAME ticket lands cleanly — frontmatter merged field-by-field,
/// tags unioned, both notes kept — with no conflict markers (HS2-18).
#[test]
fn merge_driver_resolves_concurrent_ticket_edits() {
    fn git(dir: &Path, args: &[&str]) {
        let ok = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?} failed");
    }
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    git(p, &["config", "user.email", "t@example.com"]);
    git(p, &["config", "user.name", "Tester"]);

    // Driver registered by init.
    let attrs = std::fs::read_to_string(p.join(".gitattributes")).unwrap();
    assert!(attrs.contains("tickets/**/*.md merge=hotsheet-ticket"));

    // `new`/`edit` auto-commit, so the base state is already committed on the base branch.
    let slug = new_ticket(p, "Concurrent edits");
    hs(p)
        .args(["edit", &slug, "--details", "shared body"])
        .assert()
        .success();
    let base_branch = String::from_utf8(
        hotsheet_ticketing::git::command()
            .current_dir(p)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let base_branch = base_branch.trim();

    // Branch A: priority high + tag alpha + a note (each edit auto-commits).
    git(p, &["checkout", "-q", "-b", "branch-a"]);
    hs(p)
        .args([
            "edit",
            &slug,
            "--priority",
            "high",
            "--tag",
            "alpha",
            "--note",
            "from A",
        ])
        .assert()
        .success();

    // Branch B off the base: status started + tag beta + a note.
    git(p, &["checkout", "-q", base_branch]);
    git(p, &["checkout", "-q", "-b", "branch-b"]);
    hs(p)
        .args([
            "edit", &slug, "--status", "started", "--tag", "beta", "--note", "from B",
        ])
        .assert()
        .success();

    // Merge A into B — must succeed with no conflict markers.
    let merged = hotsheet_ticketing::git::command()
        .current_dir(p)
        .args(["merge", "branch-a", "-m", "merge"])
        .status()
        .unwrap();
    assert!(
        merged.success(),
        "semantic merge should resolve automatically"
    );

    let show = hs(p).args(["show", &slug]).assert().success();
    let out = String::from_utf8(show.get_output().stdout.clone()).unwrap();
    assert!(
        out.contains("priority: high"),
        "A's priority merged in:\n{out}"
    );
    assert!(out.contains("status: started"), "B's status merged in");
    assert!(
        out.contains("alpha") && out.contains("beta"),
        "tags unioned"
    );
    assert!(
        out.contains("from A") && out.contains("from B"),
        "both notes kept"
    );
    assert!(
        !out.contains("<<<<<<<"),
        "no conflict markers in a clean merge"
    );
}

/// HS2-3154K8: a real git merge through the semantic driver keeps a note and an attachment
/// deleted on one branch while the other branch edited the ticket and that very note. The
/// attachment's metadata and payload stay consistent: both gone ("delete wins").
#[test]
fn hs2_3154k8_merge_driver_keeps_one_sided_note_and_attachment_deletes() {
    fn git(dir: &Path, args: &[&str]) -> String {
        let out = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?} failed");
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    git(p, &["config", "user.email", "t@example.com"]);
    git(p, &["config", "user.name", "Tester"]);
    let slug = new_ticket(p, "Concurrent delete");
    hs(p)
        .args(["edit", &slug, "--note", "kept note"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &slug, "--note", "doomed note"])
        .assert()
        .success();
    std::fs::write(p.join("proof.txt"), b"synthetic proof").unwrap();
    hs(p)
        .args(["attach", &slug, p.join("proof.txt").to_str().unwrap()])
        .assert()
        .success();
    std::fs::remove_file(p.join("proof.txt")).unwrap();
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let read = || {
        hotsheet_ticketing::ops::resolve(&store, &slug)
            .unwrap()
            .unwrap()
    };
    let base = read();
    let doomed = base
        .notes
        .iter()
        .find(|note| note.text == "doomed note")
        .unwrap()
        .id
        .to_string();
    let attachment = base.attachments[0].id;
    let base_branch = git(p, &["rev-parse", "--abbrev-ref", "HEAD"]);

    // Branch A deletes the note and the attachment (payload included).
    git(p, &["checkout", "-q", "-b", "branch-a"]);
    hs(p)
        .args(["delete-note", &slug, &doomed])
        .assert()
        .success();
    hs(p)
        .args(["attachment-delete", &slug, &attachment.to_string()])
        .assert()
        .success();

    // Branch B renames the ticket and edits that same note.
    git(p, &["checkout", "-q", &base_branch]);
    git(p, &["checkout", "-q", "-b", "branch-b"]);
    hs(p)
        .args(["edit", &slug, "--title", "Renamed concurrently"])
        .assert()
        .success();
    hs(p)
        .args([
            "edit",
            &slug,
            "--edit-note",
            &doomed,
            "--note",
            "doomed note, edited",
        ])
        .assert()
        .success();

    git(p, &["merge", "branch-a", "-m", "merge"]);
    let merged = read();
    assert_eq!(merged.title, "Renamed concurrently", "B's title merged in");
    let texts: Vec<_> = merged.notes.iter().map(|note| note.text.as_str()).collect();
    assert!(texts.contains(&"kept note"), "{texts:?}");
    assert!(
        !texts.iter().any(|text| text.starts_with("doomed note")),
        "the deleted note stays deleted despite B's edit: {texts:?}"
    );
    assert!(
        merged.attachments.is_empty(),
        "no dangling attachment metadata"
    );
    assert!(
        store.read_attachment(&merged.id, &attachment).is_err(),
        "and no payload"
    );
}

/// Cross-store copy & move (HS2-60): copy makes a fresh SEC-prefixed ticket (source
/// untouched); move keeps the ULID and leaves a `moved` tombstone; move refuses without
/// --yes (the retention/exposure gate).
#[test]
fn copy_and_move_between_stores() {
    let src = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    hs(src.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    hs(dest.path())
        .args(["init", "--prefix", "SEC"])
        .assert()
        .success();

    // Copy: new SEC ticket in dest, original still in src.
    let a = new_ticket(src.path(), "copy me");
    hs(src.path())
        .args(["copy", &a, "--to", dest.path().to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("Copied"));
    hs(dest.path())
        .arg("ls")
        .assert()
        .success()
        .stdout(predicate::str::contains("SEC-").and(predicate::str::contains("copy me")));
    // source keeps the original.
    hs(src.path()).args(["show", &a]).assert().success();

    // Move without --yes is refused (retention/exposure gate).
    let b = new_ticket(src.path(), "move me");
    hs(src.path())
        .args(["move", &b, "--to", dest.path().to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--yes"));

    // Move with --yes: same ULID in dest (SEC slug), tombstone in source.
    hs(src.path())
        .args(["move", &b, "--to", dest.path().to_str().unwrap(), "--yes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Moved"));
    // The source ticket is now a moved tombstone.
    hs(src.path())
        .args(["show", &b])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: moved"))
        .stdout(predicate::str::contains("moved_to_store:"));
    // HS2-TM3JDS: the committed pointer is the destination's instance id, never its path.
    let dest_metadata: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dest.path().join("hotsheet-store.json")).unwrap(),
    )
    .unwrap();
    let instance = dest_metadata["instanceId"].as_str().unwrap().to_owned();
    let tombstone = std::fs::read_dir(src.path().join("tickets"))
        .unwrap()
        .flat_map(|shard| std::fs::read_dir(shard.unwrap().path()).unwrap())
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .find(|text| text.contains("status: moved"))
        .unwrap();
    assert!(
        tombstone.contains(&format!("moved_to_store: {instance}")),
        "{tombstone}"
    );
    let dest_name = dest.path().file_name().unwrap().to_str().unwrap();
    assert!(!tombstone.contains(dest_name), "no path in {tombstone}");
    // The destination has it live under a SEC slug (same ULID → resolvable by the old ULID
    // is not asserted here since the CLI shows by slug; ls proves it landed).
    hs(dest.path())
        .arg("ls")
        .assert()
        .success()
        .stdout(predicate::str::contains("move me"));
}

/// End-to-end sync across two clones of a bare remote (HS2-19): each side pushes its own
/// ticket, and a sync on the other side pulls it in (rebase) and pushes — hands-off.
#[test]
fn sync_pulls_and_pushes_between_clones() {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();

    // Store A: init + remote + first ticket, then publish.
    let a = tempfile::tempdir().unwrap();
    hs(a.path()).arg("init").assert().success();
    git(a.path(), &["config", "user.email", "a@example.com"]);
    git(a.path(), &["config", "user.name", "A"]);
    git(a.path(), &["remote", "add", "origin", bare_url]);
    let tx = new_ticket(a.path(), "ticket X");
    hs(a.path()).arg("sync").assert().success();

    // Store B: clone the bare (inherits X).
    let bwrap = tempfile::tempdir().unwrap();
    let b = bwrap.path().join("clone");
    assert!(git(
        bwrap.path(),
        &["clone", "--quiet", bare_url, b.to_str().unwrap()]
    ));
    git(&b, &["config", "user.email", "b@example.com"]);
    git(&b, &["config", "user.name", "B"]);
    hs(&b).args(["show", &tx]).assert().success(); // B sees X

    // B adds Y and syncs (push).
    let ty = new_ticket(&b, "ticket Y");
    hs(&b).arg("sync").assert().success();

    // A adds Z and syncs — must PULL Y (rebase) and push Z.
    let tz = new_ticket(a.path(), "ticket Z");
    hs(a.path())
        .arg("sync")
        .assert()
        .success()
        .stdout(predicate::str::contains("pulled"));

    // A now holds all three tickets.
    for t in [&tx, &ty, &tz] {
        hs(a.path()).args(["show", t]).assert().success();
    }
}

/// HS2-ADHFKZ headless parity: a remote that refuses the push makes `sync` fail with the
/// remote's reason (not "unreachable"), `sync --status --json` reports the durable
/// `rejected` state with the local ticket still saved, a stalled rebase is reported and
/// aborted by `sync --abort-stalled-rebase`, and the store recovers to `up_to_date`.
#[cfg(unix)]
#[test]
fn hs2_adhfkz_sync_status_and_stalled_rebase_recovery_are_headless() {
    use std::os::unix::fs::PermissionsExt;
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    fn status_json(dir: &Path) -> serde_json::Value {
        let out = hs(dir)
            .args(["sync", "--status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&out).unwrap()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();
    let a = tempfile::tempdir().unwrap();
    hs(a.path()).arg("init").assert().success();
    git(a.path(), &["config", "user.email", "a@example.com"]);
    git(a.path(), &["config", "user.name", "A"]);
    git(a.path(), &["remote", "add", "origin", bare_url]);
    hs(a.path()).arg("sync").assert().success();
    assert_eq!(status_json(a.path())["state"], "synced");

    // The remote starts refusing pushes (a synthetic GitHub-style hook).
    let hook = bare.path().join("hooks").join("pre-receive");
    std::fs::write(
        &hook,
        "#!/bin/sh\necho 'error: GH001: Large files detected.' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let slug = new_ticket(a.path(), "saved locally");
    hs(a.path())
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("State: rejected"))
        .stderr(predicate::str::contains("GH001"))
        .stderr(predicate::str::contains("unreachable").not());
    let rejected = status_json(a.path());
    assert_eq!(rejected["state"], "rejected");
    assert!(rejected["unpublished_commits"].as_u64().unwrap() >= 1);
    assert!(rejected["last_success_at"].is_string());
    hs(a.path()).args(["show", &slug]).assert().success();
    hs(a.path())
        .args(["sync", "--status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Next step:"));

    // The remote accepts again: sync recovers.
    std::fs::remove_file(&hook).unwrap();
    hs(a.path()).arg("sync").assert().success();
    assert_eq!(status_json(a.path())["state"], "synced");

    // A rebase stopped on a conflicting plain file is detected and aborted headlessly.
    let peer_dir = tempfile::tempdir().unwrap();
    let peer = peer_dir.path().join("peer");
    assert!(git(
        peer_dir.path(),
        &["clone", "--quiet", bare_url, peer.to_str().unwrap()]
    ));
    git(&peer, &["config", "user.email", "p@example.com"]);
    git(&peer, &["config", "user.name", "P"]);
    std::fs::write(peer.join("notes.txt"), "peer\n").unwrap();
    assert!(git(&peer, &["add", "notes.txt"]));
    assert!(git(&peer, &["commit", "--quiet", "-m", "peer notes"]));
    assert!(git(&peer, &["push", "--quiet"]));
    std::fs::write(a.path().join("notes.txt"), "local\n").unwrap();
    assert!(git(a.path(), &["add", "notes.txt"]));
    assert!(git(a.path(), &["commit", "--quiet", "-m", "local notes"]));
    assert!(git(a.path(), &["fetch", "--quiet"]));
    assert!(!git(a.path(), &["rebase", "--quiet", "@{u}"]));
    hs(a.path())
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("State: rebase_in_progress"))
        .stderr(predicate::str::contains("--abort-stalled-rebase"));
    hs(a.path())
        .args(["sync", "--abort-stalled-rebase"])
        .assert()
        .success()
        .stdout(predicate::str::contains("refs/hotsheet/sync-backup/"));
    hs(a.path())
        .args(["sync", "--abort-stalled-rebase"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "no rebase or merge is in progress",
        ));
    // The plain-file conflict remains a real conflict; resolving it by taking the remote
    // side lets sync settle.
    hs(a.path()).arg("sync").assert().failure();
    assert_eq!(status_json(a.path())["state"], "conflict");
    assert!(git(a.path(), &["reset", "--quiet", "--hard", "@{u}"]));
    hs(a.path()).arg("sync").assert().success();
    assert_eq!(status_json(a.path())["state"], "up_to_date");
}

/// HS2-6ACT5Y headless parity: a stale Git `index.lock` makes `hotsheet-cli sync` fail as
/// `blocked`, naming the lock and the safe recovery, never as a ticket merge conflict or an
/// unreachable remote; `sync --status --json` reports the same state; and the first sync
/// after the lock is removed publishes the ticket saved meanwhile. Synthetic stores only.
#[cfg(unix)]
#[test]
fn hs2_6act5y_sync_reports_a_stale_git_lock_as_blocked_headlessly() {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    fn status_json(dir: &Path) -> serde_json::Value {
        let out = hs(dir)
            .args(["sync", "--status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        serde_json::from_slice(&out).unwrap()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let a = tempfile::tempdir().unwrap();
    hs(a.path()).arg("init").assert().success();
    git(a.path(), &["config", "user.email", "a@example.com"]);
    git(a.path(), &["config", "user.name", "A"]);
    git(
        a.path(),
        &["remote", "add", "origin", bare.path().to_str().unwrap()],
    );
    hs(a.path()).arg("sync").assert().success();
    let slug = new_ticket(a.path(), "saved before the lock");
    // An unpublished local commit the lock keeps from the remote.
    std::fs::write(a.path().join("notes.txt"), "local\n").unwrap();
    assert!(git(a.path(), &["add", "notes.txt"]));
    assert!(git(a.path(), &["commit", "--quiet", "-m", "local notes"]));

    let lock = a.path().join(".git").join("index.lock");
    std::fs::write(&lock, "stale\n").unwrap();
    hs(a.path())
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("State: blocked"))
        .stderr(predicate::str::contains(".git/index.lock"))
        .stderr(predicate::str::contains("no Git process is running"))
        .stderr(predicate::str::contains("body change").not())
        .stderr(predicate::str::contains("unreachable").not());
    let blocked = status_json(a.path());
    assert_eq!(blocked["state"], "blocked");
    assert!(blocked["unpublished_commits"].as_u64().unwrap() >= 1);
    assert!(
        blocked["reason"]
            .as_str()
            .unwrap()
            .contains(".git/index.lock")
    );
    assert!(
        lock.is_file(),
        "a young lock is never moved (HS2-T0V269 only moves provably stale ones)"
    );

    std::fs::remove_file(&lock).unwrap();
    hs(a.path()).arg("sync").assert().success();
    let synced = status_json(a.path());
    assert_eq!(synced["state"], "synced");
    assert_eq!(synced["unpublished_commits"], 0);
    hs(a.path()).args(["show", &slug]).assert().success();
}

/// HS2-T0V269: headless parity for stale-lock recovery. `sync --recover-stale-locks` moves
/// an abandoned lock aside (never deletes it) and prints exactly what it moved; it keeps
/// a young lock and exits non-zero naming it; and a plain `sync` moves an abandoned lock by
/// itself, says so, and publishes. Synthetic stores only.
#[cfg(unix)]
#[test]
fn hs2_t0v269_sync_recovers_stale_git_locks_headlessly() {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    fn plant(lock: &Path, age_seconds: u64) {
        std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
        std::fs::write(lock, "stale\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(lock)
            .unwrap()
            .set_modified(
                std::time::SystemTime::now() - std::time::Duration::from_secs(age_seconds),
            )
            .unwrap();
    }
    fn stashed(store: &Path) -> Vec<std::path::PathBuf> {
        let mut found = Vec::new();
        for dir in std::fs::read_dir(store.join(".git/hotsheet-stale-locks"))
            .map(|dirs| dirs.flatten().map(|dir| dir.path()).collect::<Vec<_>>())
            .unwrap_or_default()
        {
            for file in ["index.lock", "HEAD.lock"] {
                if dir.join(file).is_file() {
                    found.push(dir.join(file));
                }
            }
        }
        found
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let a = tempfile::tempdir().unwrap();
    hs(a.path()).arg("init").assert().success();
    git(a.path(), &["config", "user.email", "a@example.com"]);
    git(a.path(), &["config", "user.name", "A"]);
    git(
        a.path(),
        &["remote", "add", "origin", bare.path().to_str().unwrap()],
    );
    hs(a.path()).arg("sync").assert().success();
    hs(a.path())
        .args(["sync", "--recover-stale-locks"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "No Git lock that sync needs is held",
        ));

    // A ticket saved before the locks, which the recovered sync publishes.
    let slug = new_ticket(a.path(), "saved before the locks");
    // HS2-G9A2K2: saving launches its own detached `git push`, which outlives `new`. While
    // it runs it is a real Git process in this store (it also holds the remote-tracking
    // ref's lock), and the recovery rightly refuses to move anything. On a loaded machine
    // it was still running at the next step, so wait for it to exit first.
    let unique = a.path().file_name().unwrap().to_str().unwrap().to_owned();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        let listed = std::process::Command::new("ps")
            .args(["-axo", "command="])
            .output()
            .unwrap();
        let pushing = String::from_utf8_lossy(&listed.stdout)
            .lines()
            .any(|line| line.contains(&unique) && line.contains(" push --quiet"));
        if !pushing {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the ticket's own push never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // An abandoned index lock and a young HEAD lock.
    let index = a.path().join(".git/index.lock");
    plant(&index, 3600);
    let head = a.path().join(".git/HEAD.lock");
    plant(&head, 0);
    hs(a.path())
        .args(["sync", "--recover-stale-locks"])
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "Moved .git/index.lock to .git/hotsheet-stale-locks/",
        ))
        .stdout(predicate::str::contains(
            "Not moved automatically: .git/HEAD.lock is younger than 10 minutes",
        ))
        .stderr(predicate::str::contains("still held: .git/HEAD.lock"));
    assert!(!index.exists());
    assert!(head.is_file());
    assert_eq!(stashed(a.path()).len(), 1, "moved, never deleted");

    // A plain sync recovers it by itself once it is old, and publishes a new ticket.
    plant(&head, 3600);
    hs(a.path())
        .arg("sync")
        .assert()
        .success()
        .stderr(predicate::str::contains(
            "Moved a stale Git lock aside: .git/HEAD.lock to .git/hotsheet-stale-locks/",
        ));
    assert!(!head.exists());
    assert_eq!(stashed(a.path()).len(), 2);
    let out = hs(a.path())
        .args(["sync", "--status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let synced: serde_json::Value = serde_json::from_slice(&out).unwrap();
    // The ticket's own best-effort push may already have published it.
    assert!(
        synced["state"] == "synced" || synced["state"] == "up_to_date",
        "{synced}"
    );
    assert_eq!(synced["unpublished_commits"], 0);
    assert!(
        synced["reason"]
            .as_str()
            .unwrap_or_default()
            .starts_with("Moved a stale Git lock aside"),
        "{synced}"
    );
    hs(a.path()).args(["show", &slug]).assert().success();
}

/// A store `a` with a real sync `conflict` against its remote, whose default AI tool is the
/// `repair-fixture` plugin (a `/bin/sh` spawn drive that records its prompt to
/// `received-prompts.txt` in the isolated machine home and then runs `then`). No AI tool
/// runs. HS2-QR1K8R, HS2-SPVT6W.
#[cfg(unix)]
struct HeadlessRepairFixture {
    home: tempfile::TempDir,
    a: tempfile::TempDir,
    _bare: tempfile::TempDir,
    peer: tempfile::TempDir,
}

#[cfg(unix)]
impl HeadlessRepairFixture {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }

    fn cli(&self) -> Command {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.env("HOTSHEET_HOME", self.home.path())
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .arg("-C")
            .arg(self.a.path());
        cmd
    }

    fn received(&self) -> std::path::PathBuf {
        self.home.path().join("received-prompts.txt")
    }

    fn new(then: &str) -> Self {
        let git = Self::git;
        let home = tempfile::tempdir().unwrap();
        let plugin = home.path().join("plugins").join("repair-fixture");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("instructions.md"), "## Hot Sheet\n").unwrap();
        let script = format!(
            "printf '%s\\n----\\n' \"$0\" >> '{}'; {then}",
            home.path().join("received-prompts.txt").display()
        );
        std::fs::write(
            plugin.join("manifest.toml"),
            format!(
                "id = \"repair-fixture\"\ndisplay_name = \"Repair Fixture\"\nproduct_name = \"Repair \
                 Fixture\"\ntier = \"cli-agent\"\n[detection]\nbinaries = [\"sh\"]\n[instructions]\n\
                 target = \"AGENTS.md\"\nsection = \"instructions.md\"\n[mcp]\ntarget = \".mcp.json\"\n\
                 format = \"claude-json\"\nserver_name = \"hotsheet\"\ncommand = \"hotsheet-mcp\"\nargs = \
                 [\"--path\", \"{{store}}\"]\n[drive]\ntransport = \"spawn\"\nprogram = \"/bin/sh\"\nargs = \
                 [\"-c\", {script:?}]\ncontent = \"arg\"\ninterrupt = false\n"
            ),
        )
        .unwrap();

        let bare = tempfile::tempdir().unwrap();
        assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
        let bare_url = bare.path().to_str().unwrap().to_string();
        let fixture = Self {
            home,
            a: tempfile::tempdir().unwrap(),
            _bare: bare,
            peer: tempfile::tempdir().unwrap(),
        };
        let a = fixture.a.path();
        fixture.cli().arg("init").assert().success();
        git(a, &["config", "user.email", "a@example.com"]);
        git(a, &["config", "user.name", "A"]);
        git(a, &["remote", "add", "origin", &bare_url]);
        // The store is its own project; only the second configured tool is available.
        std::fs::write(
            a.join(".mcp.json"),
            r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[]}}}"#,
        )
        .unwrap();
        hotsheet_ticketing::Settings::for_project(a)
            .set(
                "ai.defaults",
                serde_json::json!({ "tool": ["missing-fixture", "repair-fixture"] }),
                hotsheet_ticketing::Scope::Shared,
            )
            .unwrap();
        fixture.cli().arg("sync").assert().success();
        let peer = fixture.peer.path().join("peer");
        assert!(git(
            fixture.peer.path(),
            &["clone", "--quiet", &bare_url, peer.to_str().unwrap()]
        ));
        git(&peer, &["config", "user.email", "p@example.com"]);
        git(&peer, &["config", "user.name", "P"]);
        std::fs::write(peer.join("notes.txt"), "peer\n").unwrap();
        assert!(git(&peer, &["add", "notes.txt"]));
        assert!(git(&peer, &["commit", "--quiet", "-m", "peer notes"]));
        assert!(git(&peer, &["push", "--quiet"]));
        std::fs::write(a.join("notes.txt"), "local\n").unwrap();
        assert!(git(a, &["add", "notes.txt"]));
        assert!(git(a, &["commit", "--quiet", "-m", "local notes"]));
        fixture
    }

    /// The `sync --status` text once the ask leaves `started`.
    fn status_after_session(&self) -> String {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let out = self.cli().args(["sync", "--status"]).output().unwrap();
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            if text.contains("AI asked: ") && !text.contains("AI asked: started") {
                return text;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the session end was never recorded:\n{text}"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

/// HS2-QR1K8R stage 2, headless with no server: a real `conflict` makes `hotsheet-cli sync`
/// start the project's default AI tool once, as a detached `hotsheet-cli sync --run-repair`
/// that outlives the command and receives the repair prompt; a second `sync` starts nothing.
/// HS2-SPVT6W: the detached process records the end, so the ask reads `finished`.
#[cfg(unix)]
#[test]
fn hs2_qr1k8r_headless_sync_starts_one_detached_session_with_the_prompt() {
    let fixture = HeadlessRepairFixture::new("exit 0");
    fixture
        .cli()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Hot Sheet started repair-fixture"));
    // The detached session outlives the command, receives the prompt, and records its end.
    let status = fixture.status_after_session();
    assert!(
        status.contains("AI asked: finished (start, repair-fixture"),
        "{status}"
    );
    assert!(
        status.contains("session Hot Sheet started has ended"),
        "{status}"
    );
    fixture
        .cli()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Hot Sheet started").not());
    let prompts = std::fs::read_to_string(fixture.received()).unwrap();
    assert_eq!(prompts.matches("\n----\n").count(), 1, "{prompts}");
    assert!(prompts.contains("State: conflict"), "{prompts}");
    assert!(prompts.contains("hotsheet-cli -C . show"), "{prompts}");
}

/// HS2-SPVT6W: a headless repair session that fails at once (here the tool exits 3, as
/// when it rejects its credentials) is recorded `failed` with the reason, and no second
/// session starts.
#[cfg(unix)]
#[test]
fn hs2_spvt6w_headless_sync_records_a_failed_repair_session() {
    let fixture = HeadlessRepairFixture::new("exit 3");
    fixture
        .cli()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Hot Sheet started repair-fixture"));
    let status = fixture.status_after_session();
    assert!(
        status.contains("AI asked: failed (start, repair-fixture"),
        "{status}"
    );
    assert!(
        status.contains("ended with an error: the tool exited with status 3"),
        "{status}"
    );
    let json = fixture
        .cli()
        .args(["sync", "--status", "--json"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(json["ai_help"]["outcome"], "failed", "{json}");
    assert!(json["ai_help"]["finished_at"].is_string(), "{json}");
    fixture
        .cli()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Hot Sheet started").not());
    let prompts = std::fs::read_to_string(fixture.received()).unwrap();
    assert_eq!(prompts.matches("\n----\n").count(), 1, "{prompts}");
}

/// HS2-ZX9CKC: a later headless sync resumes a typed usage-limited ask with the
/// next configured tool, retaining the repair ticket instead of creating another.
#[cfg(unix)]
#[test]
fn hs2_zx9ckc_headless_sync_retries_a_limited_repair_with_one_backup() {
    let fixture = HeadlessRepairFixture::new("exit 3");
    fixture.cli().arg("sync").assert().failure();
    fixture.status_after_session();
    let record_path = fixture.a.path().join(".git/hotsheet-sync-ai.json");
    let mut record: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    let ticket = record["ticket_id"].clone();
    let stall = record["stall"].clone();
    // Simulate the prior configured tool ending with a structured provider limit.
    // The fixture environment permits only repair-fixture to actually launch.
    record["tool"] = serde_json::json!("missing-fixture");
    record["attempted_tools"] = serde_json::json!(["missing-fixture"]);
    record["usage_limited"] = serde_json::json!(true);
    std::fs::write(&record_path, serde_json::to_vec_pretty(&record).unwrap()).unwrap();

    fixture
        .cli()
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Hot Sheet started repair-fixture"));
    fixture.status_after_session();
    let next: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record_path).unwrap()).unwrap();
    assert_eq!(next["stall"], stall);
    assert_eq!(next["ticket_id"], ticket);
    assert_eq!(
        next["attempted_tools"],
        serde_json::json!(["missing-fixture", "repair-fixture"])
    );
    assert_eq!(next["outcome"], "failed");
    assert!(
        next.get("usage_limited").is_none(),
        "a non-limit failure clears the retry flag"
    );
    let prompts = std::fs::read_to_string(fixture.received()).unwrap();
    assert_eq!(prompts.matches("\n----\n").count(), 2, "{prompts}");
}

/// HS2-SPVT6W: the hidden `--run-repair` runs only the store's current started ask, so a
/// stale or invented stall starts nothing and changes no record.
#[test]
fn hs2_spvt6w_run_repair_refuses_a_stall_that_is_not_the_started_ask() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path()).arg("init").assert().success();
    hs(dir.path())
        .args([
            "sync",
            "--run-repair",
            "conflict:invented",
            "--prompt",
            "repair",
            "--project",
        ])
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "conflict:invented is not this store's started repair session",
        ));
    // The internal flags travel together.
    hs(dir.path())
        .args(["sync", "--run-repair", "conflict:invented"])
        .assert()
        .failure();
}

/// HS2-QR1K8R stage 2, headless: a real `conflict` asks for help (here no AI tool is
/// configured, so the repair ticket waits and the health says why), the history is
/// resolved in a temporary worktree, and `sync --adopt` refuses histories that drop local
/// commits or keep conflict markers before adopting the right one; `sync` then publishes.
#[test]
fn hs2_qr1k8r_sync_adopt_takes_a_resolved_history_and_refuses_a_lossy_one() {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    fn git_out(dir: &Path, args: &[&str]) -> String {
        let out = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();
    let a_dir = tempfile::tempdir().unwrap();
    let a = a_dir.path();
    hs(a).arg("init").assert().success();
    git(a, &["config", "user.email", "a@example.com"]);
    git(a, &["config", "user.name", "A"]);
    git(a, &["remote", "add", "origin", bare_url]);
    hs(a).arg("sync").assert().success();
    let peer_dir = tempfile::tempdir().unwrap();
    let peer = peer_dir.path().join("peer");
    assert!(git(
        peer_dir.path(),
        &["clone", "--quiet", bare_url, peer.to_str().unwrap()]
    ));
    git(&peer, &["config", "user.email", "p@example.com"]);
    git(&peer, &["config", "user.name", "P"]);
    std::fs::write(peer.join("notes.txt"), "peer\n").unwrap();
    assert!(git(&peer, &["add", "notes.txt"]));
    assert!(git(&peer, &["commit", "--quiet", "-m", "peer notes"]));
    assert!(git(&peer, &["push", "--quiet"]));
    std::fs::write(a.join("notes.txt"), "local\n").unwrap();
    assert!(git(a, &["add", "notes.txt"]));
    assert!(git(a, &["commit", "--quiet", "-m", "local notes"]));
    let local_ticket = new_ticket(a, "kept through the repair");

    // The conflict asks for help once; with no default AI tool the ticket waits.
    hs(a)
        .arg("sync")
        .assert()
        .failure()
        .stderr(predicate::str::contains("Follow the repair procedure"));
    hs(a)
        .args(["sync", "--status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("State: conflict"))
        .stdout(predicate::str::contains("AI asked: ticket_only (start"))
        .stdout(predicate::str::contains("no default AI tool is configured"));
    let repair_tickets = || {
        let out = hs(a)
            .args(["ls", "--tag", "sync-repair"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        String::from_utf8(out)
            .unwrap()
            .matches("Finish syncing the ticket store")
            .count()
    };
    assert_eq!(repair_tickets(), 1);
    hs(a).arg("sync").assert().failure();
    assert_eq!(repair_tickets(), 1, "asked once");

    let before = git_out(a, &["rev-parse", "HEAD"]);
    // Refused: the upstream alone drops the local commits.
    hs(a)
        .args(["sync", "--adopt", "@{u}"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("is missing"))
        .stderr(predicate::str::contains("local commits"));
    // Refused: the local branch does not contain the upstream.
    hs(a)
        .args(["sync", "--adopt", "HEAD"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "does not contain the fetched upstream",
        ));
    assert_eq!(git_out(a, &["rev-parse", "HEAD"]), before);

    // Resolve in a temporary worktree, as the repair procedure says.
    let temp_dir = tempfile::tempdir().unwrap();
    let temp = temp_dir.path().join("resolve");
    assert!(git(
        a,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            temp.to_str().unwrap(),
            "HEAD"
        ]
    ));
    let upstream = git_out(a, &["rev-parse", "--abbrev-ref", "@{u}"]);
    assert!(!git(&temp, &["rebase", "--quiet", &upstream]));
    // Refused: a resolution that keeps conflict markers.
    assert!(git(&temp, &["add", "--", "notes.txt"]));
    assert!(git(
        &temp,
        &["-c", "core.editor=true", "rebase", "--continue"]
    ));
    let marked = git_out(&temp, &["rev-parse", "HEAD"]);
    hs(a)
        .args(["sync", "--adopt", &marked])
        .assert()
        .failure()
        .stderr(predicate::str::contains("conflict markers in: notes.txt"));
    // The real resolution.
    std::fs::write(temp.join("notes.txt"), "local\npeer\n").unwrap();
    assert!(git(
        &temp,
        &["commit", "--quiet", "-a", "--amend", "--no-edit"]
    ));
    let resolved = git_out(&temp, &["rev-parse", "HEAD"]);
    assert!(git(
        a,
        &["worktree", "remove", "--force", temp.to_str().unwrap()]
    ));
    hs(a)
        .args(["sync", "--adopt", &resolved])
        .assert()
        .success()
        .stdout(predicate::str::contains("refs/hotsheet/sync-backup/"));
    assert_eq!(git_out(a, &["rev-parse", "HEAD"]), resolved);
    assert!(git(a, &["symbolic-ref", "--quiet", "HEAD"]));
    hs(a).arg("sync").assert().success();
    hs(a)
        .args(["sync", "--status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("State: synced"))
        .stdout(predicate::str::contains("AI asked").not());
    assert!(git(&peer, &["pull", "--quiet"]));
    assert_eq!(
        std::fs::read_to_string(peer.join("notes.txt")).unwrap(),
        "local\npeer\n"
    );
    hs(&peer).args(["show", &local_ticket]).assert().success();
}

/// HS2-9TV6A2: a store whose shared history never had `.gitattributes`, cloned by plain Git
/// and never set up with `init`, still merges ticket files through the real semantic
/// driver: two frontmatter-only edits of one ticket on two machines publish cleanly,
/// because `sync` registers the driver in the checkout's local Git state first.
#[test]
fn hs2_9tv6a2_sync_registers_the_driver_and_publishes_concurrent_frontmatter_edits() {
    sync_repairs_the_merge_driver_before_replaying(false);
}

#[test]
fn hs2_tgpe3j_sync_reports_and_repairs_the_unsupported_migrator_command() {
    sync_repairs_the_merge_driver_before_replaying(true);
}

fn sync_repairs_the_merge_driver_before_replaying(configure_migrator: bool) {
    use hotsheet_ticketing::merge_driver::{ATTRIBUTE_LINE, driver_command};

    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    const DRIVER_KEY: &str = "merge.hotsheet-ticket.driver";
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();
    let a_dir = tempfile::tempdir().unwrap();
    let a = a_dir.path();
    hs(a).arg("init").assert().success();
    git(a, &["config", "user.email", "a@example.com"]);
    git(a, &["config", "user.name", "A"]);
    // Remove every trace of the driver from the shared history and from this checkout.
    let _ = std::fs::remove_file(a.join(".gitattributes"));
    git(a, &["add", "-A"]);
    git(a, &["commit", "--quiet", "-m", "no attributes"]);
    assert!(!git(a, &["cat-file", "-e", "HEAD:.gitattributes"]));
    git(a, &["config", "--unset", "merge.hotsheet-ticket.driver"]);
    let _ = std::fs::remove_file(a.join(".git/info/attributes"));
    git(a, &["remote", "add", "origin", bare_url]);
    let slug = new_ticket(a, "shared ticket");
    hs(a).arg("sync").assert().success();

    let b_dir = tempfile::tempdir().unwrap();
    let b = b_dir.path().join("b");
    assert!(git(
        b_dir.path(),
        &["clone", "--quiet", bare_url, b.to_str().unwrap()]
    ));
    git(&b, &["config", "user.email", "b@example.com"]);
    git(&b, &["config", "user.name", "B"]);
    assert!(!b.join(".gitattributes").exists());
    assert!(!hotsheet_cli::merge_driver_registered(&b));

    if configure_migrator {
        let info = b.join(".git/info");
        std::fs::create_dir_all(&info).unwrap();
        std::fs::write(info.join("attributes"), format!("{ATTRIBUTE_LINE}\n")).unwrap();
        let migrator = driver_command(&workspace_bin::path("hotsheet-migrate"));
        assert!(git(&b, &["config", DRIVER_KEY, &migrator]));
        let config_before = std::fs::read(b.join(".git/config")).unwrap();
        let text = hs(&b)
            .args(["sync", "--status"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let json = hs(&b)
            .args(["sync", "--status", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let text = String::from_utf8(text).unwrap();
        let health: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert!(
            text.lines().any(|line| line == "Merge driver: missing")
                && health["merge_driver"] == "missing",
            "text health: {text:?}, JSON merge driver: {}",
            health["merge_driver"]
        );
        assert_eq!(std::fs::read(b.join(".git/config")).unwrap(), config_before);
    }

    // Two machines edit different frontmatter fields of the same ticket.
    hs(a)
        .args(["edit", &slug, "--tag", "alpha"])
        .assert()
        .success();
    hs(a).arg("sync").assert().success();
    hs(&b)
        .args(["edit", &slug, "--priority", "high"])
        .assert()
        .success();
    hs(&b).arg("sync").assert().success();

    assert!(hotsheet_cli::merge_driver_registered(&b));
    assert!(
        std::fs::read_to_string(b.join(".git/info/attributes"))
            .unwrap()
            .contains("tickets/**/*.md merge=hotsheet-ticket")
    );
    assert!(
        !b.join(".gitattributes").exists(),
        "nothing was committed for it"
    );
    let status = hs(&b)
        .args(["sync", "--status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status: serde_json::Value = serde_json::from_slice(&status).unwrap();
    assert_eq!(status["state"], "synced");
    assert_eq!(status["merge_driver"], "registered");
    assert!(status["merge_driver_repaired_at"].is_string());
    hs(a).arg("sync").assert().success();
    for dir in [a, b.as_path()] {
        hs(dir)
            .args(["show", &slug])
            .assert()
            .success()
            .stdout(predicate::str::contains("alpha"))
            .stdout(predicate::str::contains("priority: high"))
            .stdout(predicate::str::contains("<<<<<<<").not());
    }

    if configure_migrator {
        // A custom command remains registered and is never invoked merely to check health.
        let marker = b_dir.path().join("custom-driver-invoked");
        let command = format!(
            "echo invoked > \"{}\" && git merge-file --union %A %O %B",
            marker.display()
        );
        assert!(git(&b, &["config", DRIVER_KEY, &command]));
        let config_before = std::fs::read(b.join(".git/config")).unwrap();
        hs(&b)
            .args(["sync", "--status"])
            .assert()
            .success()
            .stdout(predicate::str::contains("Merge driver: registered"));
        assert!(!marker.exists());
        assert_eq!(std::fs::read(b.join(".git/config")).unwrap(), config_before);
        hs(&b).arg("sync").assert().success();
        let config = hotsheet_ticketing::git::command()
            .current_dir(&b)
            .args(["config", "--get", DRIVER_KEY])
            .output()
            .unwrap();
        assert!(config.status.success());
        assert_eq!(String::from_utf8(config.stdout).unwrap().trim(), command);
        assert!(!marker.exists());
    }
}

/// HS2-9TV6A2: `doctor` repairs a missing local driver registration instead of only
/// warning about it.
#[test]
fn hs2_9tv6a2_doctor_repairs_a_missing_driver_registration() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    hotsheet_ticketing::git::command()
        .current_dir(p)
        .args(["config", "--unset", "merge.hotsheet-ticket.driver"])
        .status()
        .unwrap();
    let _ = std::fs::remove_file(p.join(".git/info/attributes"));
    assert!(!hotsheet_cli::merge_driver_registered(p));
    hs(p)
        .args(["doctor", "--project", p.to_str().unwrap()])
        .assert()
        .stdout(predicate::str::contains(
            "registered the semantic merge driver",
        ))
        .stdout(predicate::str::contains("semantic merge driver not registered").not());
    assert!(hotsheet_cli::merge_driver_registered(p));
}

/// HS2-WNPX98: Git never rewrites store files as CRLF. `init` commits `* -text`, so a
/// plain clone with `core.autocrlf=true` (the Git for Windows default) checks out LF. A
/// clone of a store made before the fix starts with CRLF copies; its first `sync` pins
/// the checkout, restores the committed LF bytes, commits nothing, and keeps pulling LF.
/// `doctor` pins and repairs the same way.
#[test]
fn hs2_wnpx98_stores_keep_lf_in_an_autocrlf_clone_and_old_clones_are_repaired() {
    fn git(dir: &Path, args: &[&str]) -> String {
        let out = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
    fn autocrlf_clone(parent: &Path, url: &str, name: &str) -> std::path::PathBuf {
        let clone = parent.join(name);
        git(
            parent,
            &[
                "-c",
                "core.autocrlf=true",
                "clone",
                "--quiet",
                "--config",
                "core.autocrlf=true",
                url,
                clone.to_str().unwrap(),
            ],
        );
        git(&clone, &["config", "user.email", "w@example.com"]);
        git(&clone, &["config", "user.name", "W"]);
        clone
    }
    fn has_crlf(path: &Path) -> bool {
        std::fs::read(path)
            .unwrap()
            .windows(2)
            .any(|w| w == b"\r\n")
    }
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "--bare", "--quiet"]);
    let bare_url = bare.path().to_str().unwrap();
    let a_dir = tempfile::tempdir().unwrap();
    let a = a_dir.path();
    hs(a).arg("init").assert().success();
    git(a, &["config", "user.email", "a@example.com"]);
    git(a, &["config", "user.name", "A"]);
    let attributes = std::fs::read_to_string(a.join(".gitattributes")).unwrap();
    assert!(attributes.lines().any(|l| l == "* -text"), "{attributes}");
    git(a, &["remote", "add", "origin", bare_url]);
    let slug = new_ticket(a, "line endings");
    hs(a).arg("sync").assert().success();
    let ticket = |root: &Path| {
        let out = git(root, &["ls-files", "--", "tickets"]);
        root.join(out.lines().find(|l| l.ends_with(".md")).unwrap())
    };

    // A plain clone of a store made after the fix is already right.
    let clones = tempfile::tempdir().unwrap();
    let fresh = autocrlf_clone(clones.path(), bare_url, "fresh");
    assert!(!has_crlf(&ticket(&fresh)));

    // A store made before the fix: no committed attribute, no local pin.
    std::fs::write(
        a.join(".gitattributes"),
        "tickets/**/*.md merge=hotsheet-ticket\n",
    )
    .unwrap();
    git(a, &["commit", "--quiet", "-am", "pre-fix attributes"]);
    hs(a).arg("sync").assert().success();
    let old = autocrlf_clone(clones.path(), bare_url, "old");
    assert!(has_crlf(&ticket(&old)), "the precondition did not convert");
    let before = git(&old, &["rev-parse", "HEAD"]);
    hs(&old).arg("sync").assert().success();
    assert_eq!(
        git(&old, &["rev-parse", "HEAD"]),
        before,
        "the repair committed"
    );
    assert!(!has_crlf(&ticket(&old)));
    assert!(git(&old, &["status", "--porcelain"]).is_empty());
    // Incoming edits keep LF, and so does the next sync.
    hs(a)
        .args(["edit", &slug, "--details", "first line\nsecond line"])
        .assert()
        .success();
    hs(a).arg("sync").assert().success();
    hs(&old).arg("sync").assert().success();
    hs(&old).arg("sync").assert().success();
    assert!(!has_crlf(&ticket(&old)));
    assert_eq!(
        std::fs::read(ticket(&old)).unwrap(),
        std::fs::read(ticket(a)).unwrap()
    );

    // `doctor` pins and repairs a pre-fix clone too.
    let doctored = autocrlf_clone(clones.path(), bare_url, "doctored");
    assert!(has_crlf(&ticket(&doctored)));
    hs(&doctored)
        .args(["doctor", "--project", doctored.to_str().unwrap()])
        .assert()
        .stdout(predicate::str::contains("pinned the store's line endings"));
    assert!(!has_crlf(&ticket(&doctored)));
    hs(&doctored)
        .args(["doctor", "--project", doctored.to_str().unwrap()])
        .assert()
        .stdout(predicate::str::contains("pinned the store's line endings").not());
}

/// HS2-QR1K8R: when both sides added the same ticket file (Git passes an empty base), the
/// driver takes the older version as the ancestor: the newer fields win, notes union, and
/// no conflict markers are written, whichever side is "ours".
#[test]
fn hs2_qr1k8r_merge_driver_merges_two_additions_of_one_ticket() {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    git(p, &["config", "user.email", "t@example.com"]);
    git(p, &["config", "user.name", "Tester"]);
    // A base commit without the ticket, whether or not init already committed.
    git(p, &["add", "-A"]);
    assert!(git(p, &["commit", "-q", "--allow-empty", "-m", "base"]));
    let root = String::from_utf8(
        hotsheet_ticketing::git::command()
            .current_dir(p)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let root = root.trim().to_string();
    let slug = new_ticket(p, "added twice");
    let file = String::from_utf8(
        hotsheet_ticketing::git::command()
            .current_dir(p)
            .args(["show", "--name-only", "--format=", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let file = file
        .lines()
        .find(|line| line.starts_with("tickets/") && line.ends_with(".md"))
        .unwrap()
        .to_string();
    let older = std::fs::read_to_string(p.join(&file)).unwrap();
    hs(p)
        .args([
            "edit",
            &slug,
            "--title",
            "added twice, retitled",
            "--note",
            "newer note",
        ])
        .assert()
        .success();
    let newer = std::fs::read_to_string(p.join(&file)).unwrap();
    assert_ne!(older, newer);

    for (ours, theirs) in [(&older, &newer), (&newer, &older)] {
        assert!(git(p, &["checkout", "-q", "--detach", &root]));
        for (branch, body) in [("ours-side", ours), ("theirs-side", theirs)] {
            assert!(git(p, &["checkout", "-q", "-B", branch, &root]));
            std::fs::create_dir_all(p.join(&file).parent().unwrap()).unwrap();
            std::fs::write(p.join(&file), body).unwrap();
            assert!(git(p, &["add", "--", &file]));
            assert!(git(p, &["commit", "-q", "-m", branch]));
        }
        assert!(git(p, &["checkout", "-q", "ours-side"]));
        assert!(
            git(p, &["merge", "-q", "theirs-side", "-m", "merge"]),
            "two additions of one ticket merge without a conflict"
        );
        let merged = std::fs::read_to_string(p.join(&file)).unwrap();
        assert!(!merged.contains("<<<<<<<"), "{merged}");
        hs(p)
            .args(["show", &slug])
            .assert()
            .success()
            .stdout(predicate::str::contains("added twice, retitled"))
            .stdout(predicate::str::contains("newer note"));
    }
}

/// HS2-QR1K8R end to end, with real CLI processes and the registered ticket merge driver:
/// a store left in the incident's state (a ticket rewritten while `git rebase` had its
/// file out of the tree, so the pick was rescheduled and the abort refused) accepts a new
/// ticket without committing onto the detached `HEAD`, and the next `sync` continues the
/// rebase, reattaches the branch, and publishes every change.
#[cfg(unix)]
#[test]
fn hs2_qr1k8r_sync_continues_an_unfinished_rebase_and_defers_commits_meanwhile() {
    use std::os::unix::fs::PermissionsExt;
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    fn git_out(dir: &Path, args: &[&str]) -> String {
        let out = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();
    let a = tempfile::tempdir().unwrap();
    let a = a.path();
    hs(a).arg("init").assert().success();
    git(a, &["config", "user.email", "a@example.com"]);
    git(a, &["config", "user.name", "A"]);
    git(a, &["remote", "add", "origin", bare_url]);
    hs(a).arg("sync").assert().success();
    let peer_dir = tempfile::tempdir().unwrap();
    let peer = peer_dir.path().join("peer");
    assert!(git(
        peer_dir.path(),
        &["clone", "--quiet", bare_url, peer.to_str().unwrap()]
    ));
    git(&peer, &["config", "user.email", "p@example.com"]);
    git(&peer, &["config", "user.name", "P"]);
    std::fs::write(peer.join("notes.txt"), "peer\n").unwrap();
    assert!(git(&peer, &["add", "notes.txt"]));
    assert!(git(&peer, &["commit", "--quiet", "-m", "peer notes"]));
    assert!(git(&peer, &["push", "--quiet"]));

    // Two unpublished local commits; the second creates the ticket that is rewritten.
    new_ticket(a, "first local ticket");
    let slug = new_ticket(a, "second local ticket");
    let ticket_file = git_out(a, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(ticket_file.ends_with(".md"), "{ticket_file}");
    // The rewrite another process lands mid-replay: the same ticket with a new title.
    hs(a)
        .env("HOTSHEET_NO_AUTOCOMMIT", "1")
        .args(["edit", &slug, "--title", "second ticket, retitled"])
        .assert()
        .success();
    let prepared = a.join(".git/hotsheet-test-rewrite");
    std::fs::copy(a.join(&ticket_file), &prepared).unwrap();
    assert!(git(a, &["checkout", "--quiet", "--", &ticket_file]));
    let hook = a.join(".git/hooks/post-commit");
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\nif [ -e .git/hotsheet-test-rewrite ]; then\n  mkdir -p \"$(dirname \
             '{ticket_file}')\"\n  mv .git/hotsheet-test-rewrite '{ticket_file}'\nfi\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(git(a, &["fetch", "--quiet"]));
    assert!(!git(a, &["rebase", "--quiet", "@{u}"]));
    assert!(!git(a, &["rebase", "--abort"]));
    std::fs::remove_file(&hook).unwrap();
    assert!(a.join(".git/rebase-merge").is_dir());
    assert!(!git(a, &["symbolic-ref", "--quiet", "HEAD"]));
    let detached = git_out(a, &["rev-parse", "HEAD"]);

    // A ticket created during the stall is saved but not committed onto the detached HEAD.
    let during = new_ticket(a, "created during the stall");
    assert_eq!(git_out(a, &["rev-parse", "HEAD"]), detached);
    hs(a).args(["show", &during]).assert().success();
    hs(a)
        .args(["sync", "--status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("State: rebase_in_progress"));

    // The next cycle finishes the rebase on its own and publishes.
    hs(a).arg("sync").assert().success();
    assert!(!a.join(".git/rebase-merge").exists());
    assert!(git(a, &["symbolic-ref", "--quiet", "HEAD"]));
    assert!(git_out(a, &["status", "--porcelain"]).is_empty());
    assert!(!git_out(a, &["for-each-ref", "refs/hotsheet/sync-backup"]).is_empty());
    let status = hs(a)
        .args(["sync", "--status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status: serde_json::Value = serde_json::from_slice(&status).unwrap();
    assert_eq!(status["state"], "synced");
    assert_eq!(status["unpublished_commits"], 0);
    assert!(git(&peer, &["pull", "--quiet"]));
    hs(&peer)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("second ticket, retitled"));
    hs(&peer).args(["show", &during]).assert().success();
}

/// HS2-RDPT34 end to end with real CLI processes: a recovery that set a ticket write aside
/// and died before writing it back leaves it only in its `-saved-writes` backup ref.
/// `sync --status` names it and the restore command, `sync --restore-saved-writes` writes
/// it back and commits it once, a second run changes nothing, and `sync` publishes it.
#[test]
fn hs2_rdpt34_restore_saved_writes_recovers_a_write_an_interrupted_recovery_stranded() {
    fn git(dir: &Path, args: &[&str]) -> String {
        let out = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    let bare = tempfile::tempdir().unwrap();
    git(bare.path(), &["init", "--bare", "--quiet"]);
    let a = tempfile::tempdir().unwrap();
    let a = a.path();
    hs(a).arg("init").assert().success();
    git(a, &["config", "user.email", "a@example.com"]);
    git(a, &["config", "user.name", "A"]);
    git(
        a,
        &["remote", "add", "origin", bare.path().to_str().unwrap()],
    );
    let slug = new_ticket(a, "saved during a stall");
    hs(a).arg("sync").assert().success();
    let file = git(
        a,
        &[
            "grep",
            "-l",
            &format!("slug: {slug}"),
            "HEAD",
            "--",
            "tickets",
        ],
    );
    let file = file.trim_start_matches("HEAD:").to_string();

    // The shape an interrupted recovery leaves: the saved write in a backup commit on the
    // HEAD it was saved on, under a `-saved-writes` ref; the branch's version in the tree.
    let original = std::fs::read_to_string(a.join(&file)).unwrap();
    let saved = original.replace("saved during a stall", "retitled during the stall");
    assert_ne!(saved, original);
    std::fs::write(a.join(&file), &saved).unwrap();
    git(a, &["add", "--", &file]);
    let tree = git(a, &["write-tree"]);
    let commit = git(
        a,
        &[
            "commit-tree",
            &tree,
            "-p",
            "HEAD",
            "-m",
            "Hot Sheet: changes saved while a rebase or merge was unfinished",
        ],
    );
    let backup_ref = "refs/hotsheet/sync-backup/1700000000000000000-saved-writes";
    git(a, &["update-ref", backup_ref, &commit]);
    git(a, &["reset", "--quiet", "--hard", "HEAD"]);
    assert_eq!(std::fs::read_to_string(a.join(&file)).unwrap(), original);

    let status = hs(a)
        .args(["sync", "--status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status: serde_json::Value = serde_json::from_slice(&status).unwrap();
    assert_eq!(
        status["stranded_saved_writes"],
        serde_json::json!([{ "backup_ref": backup_ref, "paths": [file] }])
    );
    assert!(
        status["next_action"]
            .as_str()
            .unwrap()
            .contains(&format!("--restore-saved-writes {backup_ref}")),
        "{status}"
    );
    hs(a)
        .args(["sync", "--status"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "1 change saved during an interrupted",
        ));

    let before = git(a, &["rev-parse", "HEAD"]);
    hs(a)
        .args(["sync", "--restore-saved-writes", backup_ref])
        .assert()
        .success()
        .stdout(predicate::str::contains("Restored 1 change saved under"));
    assert_eq!(git(a, &["rev-parse", "HEAD^"]), before);
    hs(a)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("retitled during the stall"));
    let status = hs(a)
        .args(["sync", "--status", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let status: serde_json::Value = serde_json::from_slice(&status).unwrap();
    assert!(status.get("stranded_saved_writes").is_none(), "{status}");

    // Idempotent, and the conflicting flags are refused.
    let after = git(a, &["rev-parse", "HEAD"]);
    hs(a)
        .args(["sync", "--restore-saved-writes", backup_ref])
        .assert()
        .success()
        .stdout(predicate::str::contains("Nothing to restore"));
    assert_eq!(git(a, &["rev-parse", "HEAD"]), after);
    hs(a)
        .args(["sync", "--status", "--restore-saved-writes", backup_ref])
        .assert()
        .failure();
    hs(a).arg("sync").assert().success();
    assert_eq!(git(a, &["rev-parse", "@{u}"]), after);
}

/// HS2-JGH11Q end to end with real CLI processes: a person pauses a rebase in the store;
/// ticket edits made meanwhile are saved but not committed onto the detached `HEAD`, the
/// status says so, `sync --abort-stalled-rebase` keeps and commits them on the branch,
/// and after another edit `sync` publishes everything.
#[cfg(unix)]
#[test]
fn hs2_jgh11q_abort_stalled_rebase_keeps_ticket_edits_saved_during_the_stall() {
    use std::os::unix::fs::PermissionsExt;
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    fn git_out(dir: &Path, args: &[&str]) -> String {
        let out = hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();
    let a = tempfile::tempdir().unwrap();
    let a = a.path();
    hs(a).arg("init").assert().success();
    git(a, &["config", "user.email", "a@example.com"]);
    git(a, &["config", "user.name", "A"]);
    git(a, &["remote", "add", "origin", bare_url]);
    let published = new_ticket(a, "published ticket");
    hs(a).arg("sync").assert().success();
    let peer_dir = tempfile::tempdir().unwrap();
    let peer = peer_dir.path().join("peer");
    assert!(git(
        peer_dir.path(),
        &["clone", "--quiet", bare_url, peer.to_str().unwrap()]
    ));
    git(&peer, &["config", "user.email", "p@example.com"]);
    git(&peer, &["config", "user.name", "P"]);
    std::fs::write(peer.join("notes.txt"), "peer\n").unwrap();
    assert!(git(&peer, &["add", "notes.txt"]));
    assert!(git(&peer, &["commit", "--quiet", "-m", "peer notes"]));
    assert!(git(&peer, &["push", "--quiet"]));

    // An unpublished local ticket, then a person's rebase paused at its pick.
    let local = new_ticket(a, "local ticket");
    assert!(git(a, &["fetch", "--quiet"]));
    let editor = a.join(".git/hotsheet-test-todo-editor.sh");
    std::fs::write(
        &editor,
        "#!/bin/sh\nsed '1s/^pick/edit/' \"$1\" > \"$1.new\" && mv \"$1.new\" \"$1\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).unwrap();
    let editor = format!("sequence.editor={}", editor.display());
    let _ = git(a, &["-c", &editor, "rebase", "-i", "--quiet", "@{u}"]);
    assert!(a.join(".git/rebase-merge").is_dir());
    let stopped = git_out(a, &["rev-parse", "HEAD"]);

    // Edits during the stall are saved, never committed onto the detached HEAD.
    hs(a)
        .args(["edit", &published, "--title", "retitled during the stall"])
        .assert()
        .success();
    let during = new_ticket(a, "created during the stall");
    assert_eq!(git_out(a, &["rev-parse", "HEAD"]), stopped);
    hs(a).arg("sync").assert().failure();
    assert_eq!(git_out(a, &["rev-parse", "HEAD"]), stopped);
    hs(a)
        .args(["sync", "--status"])
        .assert()
        .success()
        .stdout(predicate::str::contains("State: rebase_in_progress"))
        .stdout(predicate::str::contains(
            "saved in the store but not committed",
        ));

    hs(a)
        .args(["sync", "--abort-stalled-rebase"])
        .assert()
        .success()
        .stdout(predicate::str::contains("committed them on the branch"));
    assert!(!a.join(".git/rebase-merge").exists());
    assert!(git(a, &["symbolic-ref", "--quiet", "HEAD"]));
    assert!(git_out(a, &["status", "--porcelain"]).is_empty());
    hs(a)
        .args(["show", &published])
        .assert()
        .success()
        .stdout(predicate::str::contains("retitled during the stall"));
    hs(a).args(["show", &during]).assert().success();

    // Another edit commits normally, and sync publishes everything.
    hs(a)
        .args(["edit", &published, "--title", "retitled after the abort"])
        .assert()
        .success();
    assert!(git_out(a, &["status", "--porcelain"]).is_empty());
    hs(a).arg("sync").assert().success();
    assert!(git(&peer, &["pull", "--quiet"]));
    hs(&peer)
        .args(["show", &published])
        .assert()
        .success()
        .stdout(predicate::str::contains("retitled after the abort"));
    hs(&peer).args(["show", &during]).assert().success();
    hs(&peer).args(["show", &local]).assert().success();
}

/// Per-user read tracking via the gitignored local overlay (HS2-21): a fresh ticket lists
/// as unread (●); `read` clears it; the state lives in `local/reads.json`, gitignored.
#[test]
fn read_tracking_marks_and_is_gitignored() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "read me");

    // Unread → the ● marker appears.
    hs(p)
        .arg("ls")
        .assert()
        .success()
        .stdout(predicate::str::contains("●"));

    hs(p)
        .args(["read", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("Marked"));

    // Read → no ● marker for the single ticket.
    hs(p)
        .arg("ls")
        .assert()
        .success()
        .stdout(predicate::str::contains("●").not());

    // Durable on disk + gitignored (never committed).
    assert!(p.join("local/reads.json").is_file());
    let gi = std::fs::read_to_string(p.join(".gitignore")).unwrap();
    assert!(
        gi.lines().any(|l| l.trim() == "local/"),
        "local/ gitignored: {gi}"
    );
}

/// Human assignment + the people.json roster (HS2-20): add a person, assign a ticket + a
/// review request, filter by assignee, and clear.
#[test]
fn assign_and_people_roster() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "needs an owner");

    // Roster: add + list (committed people.json).
    hs(p)
        .args(["people", "add", "dana@example.com", "--name", "Dana"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Added"));
    hs(p)
        .args(["people", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("dana@example.com").and(predicate::str::contains("Dana")));
    assert!(p.join("people.json").is_file());

    // HS2-Q369J5: a malformed review rejects the pending assignment as well.
    let snapshot = || {
        hs(p)
            .args(["show", &slug])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone()
    };
    let before = snapshot();
    hs(p)
        .args([
            "assign",
            &slug,
            "--to",
            "dana@example.com",
            "--review",
            "sam@example.com:Review",
        ])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "invalid review kind 'Review' (work|feedback|review|fyi)",
        ));
    assert_eq!(snapshot(), before);

    // Assign a doer + a soft review request.
    hs(p)
        .args([
            "assign",
            &slug,
            "--to",
            "dana@example.com",
            "--review",
            "sam@example.com:review",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Assigned"));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("assignees").and(predicate::str::contains("dana@example.com")),
        )
        .stdout(predicate::str::contains("review_requests"));

    // Filter by assignee.
    hs(p)
        .args(["ls", "--assignee", "dana@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("needs an owner"));
    hs(p)
        .args(["ls", "--assignee", "nobody@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));

    // Clear assignees.
    hs(p).args(["assign", &slug, "--clear"]).assert().success();
    hs(p)
        .args(["ls", "--assignee", "dana@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));
}

/// HS2-GWT24J: `assign --remove-review` clears a person's review requests (by email or
/// request id), the review views empty, a repeat is a no-op, and `provider-assign` takes
/// the same flag on a Git connection.
#[test]
fn hs2_gwt24j_assign_removes_review_requests() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "wants feedback");
    hs(p)
        .args([
            "assign",
            &slug,
            "--review",
            "dana@example.com:feedback",
            "--review",
            "sam@example.com:review",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("2 review request(s)"));
    hs(p)
        .args(["ls", "--review-requested", "dana@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("wants feedback"));

    hs(p)
        .args(["assign", &slug, "--remove-review", "DANA@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1 review request(s)"));
    hs(p)
        .args(["ls", "--review-requested", "dana@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));
    hs(p)
        .args(["ls", "--review-requested", "sam@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("wants feedback"));
    // Idempotent: removing again succeeds and changes nothing.
    hs(p)
        .args(["assign", &slug, "--remove-review", "dana@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1 review request(s)"));

    // provider-assign removes by request id through the Git provider.
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let ticket = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let request = ticket.review_requests[0].by.to_string();
    let connection = hotsheet_ticketing::provider::git_connection_id(&store);
    hs(p)
        .args([
            "provider-assign",
            &connection,
            &ticket.id.to_string(),
            "--remove-review",
            &request,
        ])
        .assert()
        .success();
    assert!(
        store
            .read_ticket(&ticket.id)
            .unwrap()
            .review_requests
            .is_empty()
    );
    hs(p)
        .args(["ls", "--review-requested", "sam@example.com"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));
}

#[test]
fn reindex_rebuilds_the_index_from_disk() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    new_ticket(p, "first");
    new_ticket(p, "second");

    // Explicit --index into the tempdir so the test never touches the shared HOTSHEET_HOME.
    let index = p.join("idx.sqlite");
    hs(p)
        .args(["reindex", "--index"])
        .arg(&index)
        .assert()
        .success()
        .stdout(predicate::str::contains("reindexed 2 ticket"));
    assert!(index.exists(), "the index file was written");

    // Idempotent: a second reindex still reports both tickets (full rebuild).
    hs(p)
        .args(["reindex", "--index"])
        .arg(&index)
        .assert()
        .success()
        .stdout(predicate::str::contains("reindexed 2 ticket"));

    // HS2-WBSZKQ: an index that is not a database at all is deleted and rebuilt, so the
    // documented recovery command recovers instead of failing.
    std::fs::write(&index, vec![0x5a; 8192]).unwrap();
    hs(p)
        .args(["reindex", "--index"])
        .arg(&index)
        .assert()
        .success()
        .stdout(predicate::str::contains("reindexed 2 ticket"))
        .stderr(predicate::str::contains("is corrupt"));
}

/// HS2-Y0PAEM: `reindex` writes the current schema generation's index and prunes the files
/// older generations (and unversioned pre-HS2-8ZM4PT builds) left in the machine index dir,
/// keeping newer generations and unrelated files.
#[test]
fn reindex_prunes_index_files_from_older_schema_generations() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    new_ticket(p, "first");
    let home = tempfile::tempdir().unwrap();
    let index_dir = home.path().join("index");
    std::fs::create_dir_all(&index_dir).unwrap();
    let current = hotsheet_index::index_file_name("aaaa");
    let version: i64 = current
        .trim_end_matches(".sqlite")
        .rsplit_once(".v")
        .unwrap()
        .1
        .parse()
        .unwrap();
    // Real (closed) SQLite index files for each generation.
    let older = index_dir.join(format!("aaaa.v{}.sqlite", version - 1));
    let legacy = index_dir.join("bbbb.sqlite");
    let newer = index_dir.join(format!("aaaa.v{}.sqlite", version + 1));
    for path in [&older, &legacy, &newer] {
        drop(hotsheet_index::Index::open(path, "fixture").unwrap());
    }
    std::fs::write(index_dir.join("notes.txt"), "keep").unwrap();

    let reindex = || {
        let mut cmd = Command::new(workspace_bin::path("hotsheet-cli"));
        cmd.env("HOTSHEET_HOME", home.path())
            .arg("-C")
            .arg(p)
            .arg("reindex");
        cmd
    };
    reindex()
        .assert()
        .success()
        .stdout(predicate::str::contains("reindexed 1 ticket"))
        .stdout(predicate::str::contains(
            "pruned 2 index file(s) from older schema generations",
        ));
    assert!(
        !older.exists() && !legacy.exists(),
        "older generations pruned"
    );
    assert!(newer.exists(), "a newer build's index is never pruned");
    assert!(index_dir.join("notes.txt").exists());
    let names: Vec<String> = std::fs::read_dir(&index_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        names
            .iter()
            .any(|name| name.ends_with(&format!(".v{version}.sqlite"))),
        "the current generation's index was written: {names:?}"
    );

    // Nothing stale remains, so a second reindex reports no prune.
    reindex()
        .assert()
        .success()
        .stdout(predicate::str::contains("pruned").not());
}

#[test]
fn hs2_65x1kg_worklist_help_names_the_checkout_output_path() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["worklist", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Regenerate the checkout's `.hotsheet2/worklist.md` from its linked ticket sources.",
        ));
}

#[test]
fn mutations_keep_worklist_current_and_inactive_tickets_off_up_next() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let slug = new_ticket(p, "draft the readme");
    hs(p).args(["edit", &slug, "--up-next"]).assert().success();

    // No explicit `worklist` command and no watcher: the mutation itself refreshes it.
    let worklist = p.join(hotsheet_ticketing::worklist::CHECKOUT_WORKLIST);
    let body = std::fs::read_to_string(&worklist).unwrap();
    assert!(body.contains("# Hot Sheet — Up Next"));
    assert!(body.contains("## Workflow"));
    assert!(body.contains("## Tickets"));
    assert!(!body.contains("## Open"));
    assert!(body.contains("draft the readme"));
    assert!(
        body.contains("Clarify the problem and its impact before acting"),
        "default issue auto-context is injected"
    );

    // It is checkout-local and ignored without modifying committed `.gitignore`.
    let gi = std::fs::read_to_string(p.join(".git/info/exclude")).unwrap();
    assert!(
        gi.lines()
            .any(|l| l.trim() == hotsheet_ticketing::worklist::CHECKOUT_WORKLIST)
    );
    assert!(!p.join("worklist.md").exists());

    hs(p)
        .args(["edit", &slug, "--status", "archive", "--up-next"])
        .assert()
        .success();
    let archived = std::fs::read_to_string(&worklist).unwrap();
    assert!(!archived.contains("draft the readme"));
    hs(p)
        .args(["ls", "--up-next"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(no tickets)"));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains("status: archive"))
        .stdout(predicate::str::contains("up_next: true").not());
}

#[test]
fn worklist_is_not_written_into_a_ticket_store_backing_a_registered_checkout() {
    // HS2-00Q744: with a separate ticket store + code checkout, a mutation whose cwd resolves to the
    // store must refresh only the registered checkout's worklist, never write a second one into the
    // ticket store itself.
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets.hs2");
    let project = root.path().join("project");
    let home = root.path().join("home");
    for dir in [&store, &project, &home] {
        std::fs::create_dir(dir).unwrap();
    }
    Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", &home)
        .arg("-C")
        .arg(&store)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    // Register `project` as a checkout of `store` (writes the STORE_LINK + registry entry).
    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(&project)
        .env("HOTSHEET_HOME", &home)
        .arg("link")
        .arg(&store)
        .assert()
        .success();
    // Run a mutation with cwd = the ticket store (the bug trigger).
    Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(&store)
        .env("HOTSHEET_HOME", &home)
        .arg("-C")
        .arg(&store)
        .args(["new", "--title", "draft the readme", "--up-next"])
        .assert()
        .success();
    let worklist = hotsheet_ticketing::worklist::CHECKOUT_WORKLIST;
    assert!(
        project.join(worklist).exists(),
        "the registered code checkout still gets its worklist"
    );
    assert!(
        !store.join(worklist).exists(),
        "the ticket store must not also get a worklist (HS2-00Q744)"
    );
}

#[test]
fn headless_replay_and_history_changes_notify_all_running_servers() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let home = dir.path().join("home");
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": url,
            "secret": "test-secret",
            "store_path": store,
        })
        .to_string(),
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        (0..2)
            .map(|_| capture_one_request(listener.try_clone().unwrap()))
            .collect::<Vec<_>>()
    });
    let other_store = dir.path().join("other-store");
    hotsheet_ticketing::FsStore::init(&other_store, &hotsheet_ticketing::StoreMetadata::new("OT"))
        .unwrap();
    let other_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let other_instance = hotsheet_cli::external_launch::instance_path(&home, &other_store);
    std::fs::write(
        other_instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", other_listener.local_addr().unwrap()),
            "secret": "other-secret",
            "store_path": other_store,
        })
        .to_string(),
    )
    .unwrap();
    let other_server = std::thread::spawn(move || {
        (0..2)
            .map(|_| capture_one_request(other_listener.try_clone().unwrap()))
            .collect::<Vec<_>>()
    });
    for (key, value) in [
        ("terminal.replay_bytes", "131072"),
        ("terminal.history_lines", "1000"),
    ] {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["settings", "set", key, value])
            .assert()
            .success()
            .stderr(predicate::str::is_empty());
    }
    for (request, secret, body) in server.join().unwrap() {
        assert_eq!(request, "POST /terminal-limits/reconcile HTTP/1.1");
        assert_eq!(secret, "test-secret");
        assert!(body.is_empty());
    }
    for (request, secret, body) in other_server.join().unwrap() {
        assert_eq!(request, "POST /terminal-limits/reconcile HTTP/1.1");
        assert_eq!(secret, "other-secret");
        assert!(body.is_empty());
    }
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["settings", "set", "terminal.warm_terminals", "4"])
        .assert()
        .success();
}

#[test]
fn host_health_thresholds_are_set_headlessly_as_validated_machine_wide_settings() {
    // HS2-DTAVQA headless parity with PUT /host-health/thresholds.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "set", "host_health.disk_warning_free_gib", "40"])
        .assert()
        .success()
        .stdout(predicate::str::contains("global (machine-wide)"));
    let global: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(global["host_health.disk_warning_free_gib"], 40);
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "set",
            "host_health.cpu_warning_percent",
            "80",
            "--scope",
            "shared",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("machine-wide"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "set", "host_health.cpu_warning_percent", "0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("from 1 to 100"));
    let global: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap();
    assert!(global.get("host_health.cpu_warning_percent").is_none());
}

#[test]
fn host_disks_are_chosen_headlessly_with_rest_parity_hs2_kbvzv1() {
    // HS2-KBVZV1 headless parity with App Settings → General → Host health disks.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let settings = home.path().join("settings.json");
    std::fs::write(
        &settings,
        r#"{"host_health.disks":{"uuid:SYNTHETIC-1":{"monitor":true,"label":"Archive","mount":"/Volumes/Archive"}}}"#,
    )
    .unwrap();
    let disks = || -> serde_json::Value {
        let global: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        global["host_health.disks"].clone()
    };
    // The store's disk lists first and always included; a saved disk that is not connected keeps
    // its choice.
    let listed = hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let listed: serde_json::Value = serde_json::from_slice(&listed).unwrap();
    assert_eq!(listed[0]["id"], "store");
    assert_eq!(listed[0]["decision"], "included");
    let archive = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "uuid:SYNTHETIC-1")
        .expect("the saved disk is listed");
    assert_eq!(archive["present"], false);
    assert_eq!(archive["decision"], "included");

    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "ignore", "uuid:SYNTHETIC-1"])
        .assert()
        .success();
    assert_eq!(disks()["uuid:SYNTHETIC-1"]["monitor"], false);
    assert_eq!(disks()["uuid:SYNTHETIC-1"]["label"], "Archive");
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "monitor", "uuid:SYNTHETIC-1"])
        .assert()
        .success();
    assert_eq!(disks()["uuid:SYNTHETIC-1"]["monitor"], true);

    // An unknown disk and the store's own are refused without writing.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "monitor", "uuid:NOT-HERE"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("unknown disk"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "ignore", "store"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("always monitored"));
    // A path on the store's own volume is already monitored.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "add", p.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("always monitored"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "add", p.join("missing").to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no volume holds"));

    // Forget drops the choice; a second forget is a no-op, and the last one clears the setting.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "forget", "uuid:SYNTHETIC-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("forgot uuid:SYNTHETIC-1"));
    assert!(disks().is_null());
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["host-disks", "forget", "uuid:SYNTHETIC-1"])
        .assert()
        .success()
        .stdout(predicate::str::contains("no saved choice"));
}

#[test]
fn standby_settings_are_set_headlessly_as_validated_machine_wide_settings() {
    // HS2-EQVZTZ headless parity with PUT /standby-settings and App Settings → General.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    for (key, value) in [("standby.enabled", "false"), ("standby.idle_minutes", "30")] {
        hs(p)
            .env("HOTSHEET_HOME", home.path())
            .args(["settings", "set", key, value])
            .assert()
            .success()
            .stdout(predicate::str::contains("global (machine-wide)"));
    }
    let global: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(global["standby.enabled"], false);
    assert_eq!(global["standby.idle_minutes"], 30);
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "get", "standby.idle_minutes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("30"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "set",
            "standby.idle_minutes",
            "5",
            "--scope",
            "local",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("machine-wide"));
    for (key, value, message) in [
        ("standby.idle_minutes", "0", "from 1 to 1440"),
        ("standby.enabled", "maybe", "true or false"),
        ("standby.nope", "1", "unknown standby setting"),
    ] {
        hs(p)
            .env("HOTSHEET_HOME", home.path())
            .args(["settings", "set", key, value])
            .assert()
            .failure()
            .stderr(predicate::str::contains(message));
    }
    let global: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(global["standby.idle_minutes"], 30);
    assert!(global.get("standby.nope").is_none());
}

#[test]
fn feature_areas_are_set_headlessly_as_idempotent_machine_wide_settings() {
    // HS2-3GJZGG headless parity with PUT /feature-settings and App Settings › Features.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    let read_global = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap()
    };
    let get = |key: &str, expected: &str| {
        hs(p)
            .env("HOTSHEET_HOME", home.path())
            .args(["settings", "get", key])
            .assert()
            .success()
            .stdout(predicate::eq(format!("{expected}\n")));
    };
    // Unset features report their default.
    get("features.drive", "off");
    get("features.standby", "on");
    // Setting twice is idempotent and stores a machine-wide boolean.
    for _ in 0..2 {
        for (key, value) in [("features.drive", "on"), ("features.standby", "off")] {
            hs(p)
                .env("HOTSHEET_HOME", home.path())
                .args(["settings", "set", key, value])
                .assert()
                .success()
                .stdout(predicate::str::contains("global (machine-wide)"));
        }
    }
    let global = read_global();
    assert_eq!(global["features.drive"], true);
    assert_eq!(global["features.standby"], false);
    get("features.drive", "on");
    get("features.standby", "off");
    // `default` clears the choice, so the default applies again.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "set", "features.drive", "default"])
        .assert()
        .success();
    assert!(read_global().get("features.drive").is_none());
    get("features.drive", "off");
    for (args, message) in [
        (
            vec!["settings", "set", "features.drive", "maybe"],
            "on, off, or default",
        ),
        (
            vec!["settings", "set", "features.teleport", "on"],
            "unknown feature 'teleport'",
        ),
        (
            vec!["settings", "get", "features.teleport"],
            "unknown feature 'teleport'",
        ),
        (
            vec![
                "settings",
                "set",
                "features.drive",
                "on",
                "--scope",
                "shared",
            ],
            "machine-wide",
        ),
    ] {
        hs(p)
            .env("HOTSHEET_HOME", home.path())
            .args(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains(message));
    }
    assert!(read_global().get("features.teleport").is_none());
    assert_eq!(read_global()["features.standby"], false);
}

#[test]
fn hs2_3mkhvq_machine_feature_write_preserves_checkout_worklist_and_index() {
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops, worklist::CHECKOUT_WORKLIST};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    let checkout = root.path().join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    let store =
        FsStore::init_git(root.path().join("source.hs2"), &StoreMetadata::new("SYN")).unwrap();
    ops::create(
        &store,
        Ulid::new(),
        "SYN",
        Timestamp::new("2026-01-01T00:00:00Z"),
        NewTicket {
            title: "Synthetic Up Next work".into(),
            category: "issue".into(),
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap();
    hotsheet_cli::link_store(store.root(), &checkout).unwrap();
    let run = || {
        let mut command = hs(store.root());
        command.current_dir(&checkout).env("HOTSHEET_HOME", &home);
        command
    };
    run()
        .args(["checkout", "register"])
        .arg(&checkout)
        .arg("--store")
        .arg(store.root())
        .assert()
        .success();

    let worklist = checkout.join(CHECKOUT_WORKLIST);
    let sentinel = "synthetic feature worklist sentinel\n";
    std::fs::write(&worklist, sentinel).unwrap();
    let index = home.join("index");
    assert!(!index.exists());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, store.root());
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "synthetic-feature-secret",
            "store_path": store.root(),
        })
        .to_string(),
    )
    .unwrap();
    let server = std::thread::spawn(move || capture_one_request(listener));
    run()
        .args(["settings", "set", "features.workers-view", "on"])
        .assert()
        .success()
        .stderr(predicate::str::is_empty())
        .stdout("Set features.workers-view in global (machine-wide)\n");
    let (request, secret, body) = server.join().unwrap();
    assert_eq!(request, "POST /feature-settings/changed HTTP/1.1");
    assert_eq!(secret, "synthetic-feature-secret");
    assert!(body.is_empty());
    let global: serde_json::Value =
        serde_json::from_slice(&std::fs::read(home.join("settings.json")).unwrap()).unwrap();
    // HS2-06BG7M: the default-off Workers view turns on headlessly.
    assert_eq!(global["features.workers-view"], true);
    assert_eq!(std::fs::read_to_string(&worklist).unwrap(), sentinel);
    assert!(!index.exists());

    run()
        .args([
            "settings",
            "set",
            "auto_context",
            r#"[{"type":"category","key":"issue","text":"Synthetic worklist guidance"}]"#,
        ])
        .assert()
        .success();
    let refreshed = std::fs::read_to_string(&worklist).unwrap();
    assert!(refreshed.contains("Synthetic Up Next work"));
    assert!(refreshed.contains("Synthetic worklist guidance"));
    assert!(index.is_dir());
}

#[test]
fn headless_standby_settings_changes_notify_running_servers() {
    // HS2-A5BTTK: each `settings set standby.*` announces itself to every running server, which
    // pushes the `standby_settings` event open clients re-read on.
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("store");
    let home = dir.path().join("home");
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": url,
            "secret": "standby-secret",
            "store_path": store,
        })
        .to_string(),
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        (0..2)
            .map(|_| capture_one_request(listener.try_clone().unwrap()))
            .collect::<Vec<_>>()
    });
    for (key, value) in [("standby.enabled", "false"), ("standby.idle_minutes", "45")] {
        hs(&store)
            .env("HOTSHEET_HOME", &home)
            .args(["settings", "set", key, value])
            .assert()
            .success()
            .stderr(predicate::str::is_empty());
    }
    for (request, secret, body) in server.join().unwrap() {
        assert_eq!(request, "POST /standby-settings/changed HTTP/1.1");
        assert_eq!(secret, "standby-secret");
        assert!(body.is_empty());
    }
    // A rejected value is never saved, so nothing is announced; with no server listening any
    // more, an announcement would surface as a warning on stderr.
    hs(&store)
        .env("HOTSHEET_HOME", &home)
        .args(["settings", "set", "standby.idle_minutes", "0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("from 1 to 1440"))
        .stderr(predicate::str::contains("warning").not());
}

#[test]
fn terminal_limits_are_set_headlessly_as_validated_machine_wide_settings() {
    // HS2-Y5DYC0 headless parity with App Settings → Terminal memory.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "set", "terminal.history_lines", "12000"])
        .assert()
        .success()
        .stdout(predicate::str::contains("global (machine-wide)"));
    let global: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(home.path().join("settings.json")).unwrap())
            .unwrap();
    assert_eq!(global["terminal.history_lines"], 12000);
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "set",
            "terminal.warm_terminals",
            "4",
            "--scope",
            "global",
        ])
        .assert()
        .success();
    // A project scope or an out-of-range value is refused without writing anything.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "set",
            "terminal.warm_terminals",
            "8",
            "--scope",
            "local",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("machine-wide"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "set", "terminal.replay_bytes", "10"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("65536 to 67108864"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "get",
            "terminal.warm_terminals",
            "--scope",
            "global",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("4"));
    assert!(
        hs(p)
            .env("HOTSHEET_HOME", home.path())
            .args(["settings", "get", "terminal.replay_bytes"])
            .assert()
            .failure()
            .get_output()
            .status
            .code()
            .is_some()
    );
}

#[test]
fn settings_global_scope_is_machine_wide_and_lowest_precedence() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let home = tempfile::tempdir().unwrap();
    hs(p).args(["init", "--prefix", "HS"]).assert().success();

    // A global default, then a project (shared) override of the same key.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "set",
            "default_tool",
            "claude",
            "--scope",
            "global",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("global (machine-wide)"));
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args([
            "settings",
            "set",
            "default_tool",
            "codex",
            "--scope",
            "shared",
        ])
        .assert()
        .success();

    // Global lives under HOTSHEET_HOME, not the store.
    assert!(home.path().join("settings.json").is_file());
    assert!(!p.join("settings.json").exists());

    // Effective: shared beats global for the shared key.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "get", "default_tool"])
        .assert()
        .success()
        .stdout(predicate::str::contains("codex"));

    // A global-only key surfaces through the effective value.
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "set", "editor", "vim", "--scope", "global"])
        .assert()
        .success();
    hs(p)
        .env("HOTSHEET_HOME", home.path())
        .args(["settings", "get", "editor"])
        .assert()
        .success()
        .stdout(predicate::str::contains("vim"));
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[cfg(target_os = "linux")]
#[test]
fn key_registry_cli_uses_os_adapter_without_persisting_secret() {
    let hs = |dir: &Path| {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command.arg("-C").arg(dir);
        // HS2-XTQHPK: this Linux-only test drives a fake `secret-tool` shim on PATH,
        // never a real keyring, so it lifts the cargo-forced keychain deny.
        command.env_remove("HOTSHEET_NATIVE_SECRETS");
        command
    };
    use std::os::unix::fs::PermissionsExt;

    let project = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let bin = tempfile::tempdir().unwrap();
    let keychain_dir = home.path().join("fake-keychain");
    std::fs::create_dir(&keychain_dir).unwrap();
    std::fs::write(keychain_dir.join("openai"), "legacy-synthetic").unwrap();
    let program = if cfg!(target_os = "macos") {
        "security"
    } else {
        "secret-tool"
    };
    let script = if cfg!(target_os = "macos") {
        "#!/bin/sh\nfor arg do account=\"$arg\"; done\nfile=\"$FAKE_KEYCHAIN_DIR/$account\"\ncase \"$1\" in\nadd-generic-password) IFS= read -r value; printf %s \"$value\" > \"$file\";;\nfind-generic-password) test -f \"$file\" && cat \"$file\";;\ndelete-generic-password) test -f \"$file\" && rm \"$file\";;\nesac\n"
    } else {
        "#!/bin/sh\nfor arg do account=\"$arg\"; done\nfile=\"$FAKE_KEYCHAIN_DIR/$account\"\ncase \"$1\" in\nstore) IFS= read -r value; printf %s \"$value\" > \"$file\";;\nlookup) test -f \"$file\" && cat \"$file\";;\nclear) test -f \"$file\" && rm \"$file\";;\nesac\n"
    };
    let executable = bin.path().join(program);
    std::fs::write(&executable, script).unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );

    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "set", "openai"])
        .write_stdin("do-not-write-me\n")
        .assert()
        .success();
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "get", "openai"])
        .assert()
        .success()
        .stdout(predicate::str::contains("do-not-write-me"));
    let metadata = std::fs::read_to_string(home.path().join("keys.json")).unwrap();
    assert!(metadata.contains("openai"));
    assert!(!metadata.contains("do-not-write-me"));
    let envelope_dir = home.path().join("machine-secrets");
    let envelope = std::fs::read_dir(&envelope_dir)
        .unwrap()
        .filter_map(Result::ok)
        .find(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
        .unwrap();
    assert!(
        !std::fs::read(envelope.path())
            .unwrap()
            .windows(b"do-not-write-me".len())
            .any(|bytes| bytes == b"do-not-write-me")
    );
    let backup = home.path().join("master-backup");
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "master-export", "--output", backup.to_str().unwrap()])
        .assert()
        .success();
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "master-rotate"])
        .assert()
        .success();
    let rotated_backup = home.path().join("rotated-backup");
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args([
            "key",
            "master-export",
            "--output",
            rotated_backup.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert_ne!(
        std::fs::read(&backup).unwrap(),
        std::fs::read(&rotated_backup).unwrap()
    );
    std::fs::remove_file(keychain_dir.join("machine-secrets-v1-master")).unwrap();
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "get", "openai"])
        .assert()
        .failure();
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args([
            "key",
            "master-restore",
            "--input",
            rotated_backup.to_str().unwrap(),
        ])
        .assert()
        .success();
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "get", "openai"])
        .assert()
        .success()
        .stdout(predicate::str::contains("do-not-write-me"));
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args([
            "key",
            "master-cleanup-legacy",
            "--backup",
            rotated_backup.to_str().unwrap(),
        ])
        .assert()
        .success();
    assert!(!keychain_dir.join("openai").exists());
    hs(project.path())
        .env("HOTSHEET_HOME", home.path())
        .env("FAKE_KEYCHAIN_DIR", &keychain_dir)
        .env("PATH", &path)
        .args(["key", "delete", "openai"])
        .assert()
        .success();
}

#[test]
fn cert_issue_role_list_renew_export_and_revoke_flow() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let cert = |args: &[&str]| {
        let mut command = hs(dir.path());
        command
            .env("HOTSHEET_HOME", home.path())
            .arg("cert")
            .args(args);
        command
    };
    cert(&["init"]).assert().success();
    cert(&["issue", "laptop"])
        .assert()
        .success()
        .stdout(predicate::str::contains("BEGIN CERTIFICATE"));
    cert(&["issue", "laptop"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cert renew"));
    cert(&["role", "laptop", "read-only"])
        .assert()
        .success()
        .stdout(predicate::str::contains("ReadOnly"));
    // HS2-MSXYJN: list shows expiry and status; renew approves a renewal the device collects,
    // and export writes it for a device that cannot.
    cert(&["list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(host certificate)"))
        .stdout(predicate::str::contains("laptop"))
        .stdout(predicate::str::contains("read-only"))
        .stdout(predicate::str::contains(" ok"));
    cert(&["export", "laptop", "--bundle", "-"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("cert renew first"));
    cert(&["renew", "laptop"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"awaiting_device\""))
        .stdout(predicate::str::contains("PRIVATE KEY").not());
    let listed = cert(&["list", "--json"]).output().unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["certificates"][0]["state"], "awaiting_device");
    assert_eq!(listed["certificates"][0]["role"], "read_only");
    assert!(listed["host_certificate"]["expires_at"].is_i64());
    let bundle = dir.path().join("laptop-renewal.json");
    cert(&["export", "laptop", "--bundle", bundle.to_str().unwrap()])
        .assert()
        .success()
        .stdout(predicate::str::contains("remote review"));
    let written: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&bundle).unwrap()).unwrap();
    assert_eq!(written["format"], "hotsheet-pairing-bundle/v1");
    assert_eq!(written["device"], "laptop");
    cert(&["export", "laptop", "--bundle", bundle.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"));
    // HS2-6GZ1XX: the export is one-time, as App Settings → Devices → Download Renewal is; the
    // row then waits for the device, and only a fresh renewal exports again.
    let again = dir.path().join("laptop-renewal-again.json");
    cert(&["export", "laptop", "--bundle", again.to_str().unwrap()])
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exported"))
        .stderr(predicate::str::contains("PRIVATE KEY").not());
    assert!(!again.exists());
    let listed = cert(&["list", "--json"]).output().unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert!(listed["certificates"][0]["renewal_exported_at"].is_i64());
    cert(&["renew", "laptop", "--bundle", again.to_str().unwrap()])
        .assert()
        .success();
    assert!(again.exists());
    cert(&["renew-host"])
        .assert()
        .success()
        .stdout(predicate::str::contains("devices keep working"));
    cert(&["revoke", "laptop"])
        .assert()
        .success()
        .stdout(predicate::str::contains("next TLS connection"));
    let listed = cert(&["list", "--json"]).output().unwrap();
    let listed: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(listed["certificates"][0]["state"], "revoked");
}

#[test]
fn provider_remove_unlinks_checkouts_and_repeats_cleanly() {
    // HS2-724S9N: headless parity for permanently removing a data source.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    run(&["init"]).assert().success();
    std::fs::write(
        machine_providers(home.path(), dir.path()),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/repo","default":true,"settings":{"credential":{"secret":"cli-user-pat"}}}]}"#,
    )
    .unwrap();
    let project_path = project.path().to_str().unwrap();
    run(&["checkout", "register", project_path, "--alias", "linked"])
        .assert()
        .success();
    run(&[
        "checkout",
        "add-source",
        "linked",
        "github-main",
        "github",
        "acme/repo",
        "--default",
    ])
    .assert()
    .success();

    let report = run(&["provider-remove", "github-main", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let report: serde_json::Value = serde_json::from_slice(&report).unwrap();
    assert_eq!(report["removed_connection"], true);
    assert_eq!(report["unlinked_checkouts"].as_array().unwrap().len(), 1);
    // Accounts are machine-wide: removing a source never signs out (HS2-SM9PM8).
    assert_eq!(report["kept_credential"], "cli-user-pat");
    let providers = std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap();
    assert!(!providers.contains("github-main"), "{providers}");
    let checkout = run(&["checkout", "resolve", "linked"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let checkout: serde_json::Value = serde_json::from_slice(&checkout).unwrap();
    assert!(!checkout.to_string().contains("github-main"), "{checkout}");
    run(&[
        "checkout",
        "add-source",
        "linked",
        "github-main",
        "github",
        "acme/repo",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("not registered in providers.json"));

    run(&["provider-remove", "github-main"])
        .assert()
        .success()
        .stdout(predicate::str::contains("already removed"));
}

#[test]
fn account_list_reports_the_host_of_unused_sign_ins() {
    // HS2-16MYXN: an unused Hot Sheet GitHub sign-in reports the host it signed in to, from
    // the site recorded in keys.json, or, for a sign-in stored before sites were kept, from
    // its stored bundle (recorded once, then read from keys.json).
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    run(&["init"]).assert().success();
    std::fs::write(
        home.path().join("keys.json"),
        r#"{
            "github-app-01ghe":{"provider":"github-app-01ghe","env":"HOTSHEET_API_KEY_GITHUB_APP_01GHE","site":"https://ghe.corp.test"},
            "github-app-01old":{"provider":"github-app-01old","env":"HOTSHEET_API_KEY_GITHUB_APP_01OLD"}
        }"#,
    )
    .unwrap();
    let legacy = serde_json::json!({"kind":"github_app","client_id":"IvTest12345678","web_base":"https://github.com","obtained_at":1,"token":{"access_token":"a"}});
    let list = run(&["account", "list", "--json"])
        .env("HOTSHEET_API_KEY_GITHUB_APP_01OLD", legacy.to_string())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let accounts: serde_json::Value = serde_json::from_slice(&list).unwrap();
    let summary = accounts
        .as_array()
        .unwrap()
        .iter()
        .map(|account| {
            (
                account["id"].as_str().unwrap().to_owned(),
                account["host"].as_str().unwrap().to_owned(),
                account["base_url"].as_str().map(str::to_owned),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        summary,
        [
            (
                "github-app-01ghe".to_owned(),
                "ghe.corp.test".to_owned(),
                Some("https://ghe.corp.test/api/v3".to_owned())
            ),
            ("github-app-01old".to_owned(), "github.com".to_owned(), None),
        ]
    );
    // The legacy sign-in's site is now recorded, so no bundle read is needed again.
    let keys = std::fs::read_to_string(home.path().join("keys.json")).unwrap();
    assert!(keys.contains(r#""site": "https://github.com""#), "{keys}");
    assert!(!keys.contains("access_token"), "{keys}");
    run(&["account", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "github-app-01ghe (github · ghe.corp.test)",
        ))
        .stdout(predicate::str::contains(
            "endpoint: https://ghe.corp.test/api/v3",
        ))
        .stdout(predicate::str::contains(
            "github-app-01old (github · github.com)",
        ));
}

#[test]
fn account_backfill_logins_persists_legacy_username_without_slowing_plain_listing() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    run(&["init"]).assert().success();
    std::fs::write(
        home.path().join("keys.json"),
        serde_json::json!({"github-app-01old": {
            "provider":"github-app-01old", "env":"HOTSHEET_API_KEY_GITHUB_APP_01OLD", "site":origin
        }})
        .to_string(),
    )
    .unwrap();
    let token = serde_json::json!({
        "kind":"github_app", "client_id":"IvTest12345678", "web_base":origin,
        "obtained_at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        "token":{"access_token":"old-access", "expires_in":3600}
    });
    let list = run(&["account", "list", "--json"])
        .env("HOTSHEET_API_KEY_GITHUB_APP_01OLD", token.to_string())
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let accounts: serde_json::Value = serde_json::from_slice(&list).unwrap();
    assert!(accounts[0].get("identity").is_none());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        assert!(request.starts_with("GET /api/v3/user "), "{request}");
        assert!(request.contains("Bearer old-access"));
        let body = r#"{"login":"older-user"}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
    });
    run(&["account", "backfill-logins"])
        .env("HOTSHEET_API_KEY_GITHUB_APP_01OLD", token.to_string())
        .assert()
        .success()
        .stdout(predicate::str::contains("github-app-01old: older-user"));
    server.join().unwrap();
    let keys = std::fs::read_to_string(home.path().join("keys.json")).unwrap();
    assert!(keys.contains("older-user"), "{keys}");
    assert!(!keys.contains("old-access"), "{keys}");
    run(&["account", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("account: older-user"));
    run(&["account", "backfill-logins"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "No managed GitHub logins need backfilling",
        ));
}

#[test]
fn account_backfill_logins_reports_expired_and_offline_credentials() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    run(&["init"]).assert().success();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let valid_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let valid_origin = format!("http://{}", valid_listener.local_addr().unwrap());
    std::fs::write(
        home.path().join("keys.json"),
        serde_json::json!({
            "github-app-01expired": {"provider":"github-app-01expired", "env":"HOTSHEET_API_KEY_GITHUB_APP_01EXPIRED", "site":origin},
            "github-app-01offline": {"provider":"github-app-01offline", "env":"HOTSHEET_API_KEY_GITHUB_APP_01OFFLINE", "site":origin},
            "github-app-01valid": {"provider":"github-app-01valid", "env":"HOTSHEET_API_KEY_GITHUB_APP_01VALID", "site":valid_origin}
        })
        .to_string(),
    )
    .unwrap();
    let expired = serde_json::json!({
        "kind":"github_app", "client_id":"IvTest12345678", "web_base":origin,
        "obtained_at":1, "token":{"access_token":"expired", "expires_in":1}
    });
    let offline = serde_json::json!({
        "kind":"github_app", "client_id":"IvTest12345678", "web_base":origin,
        "obtained_at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        "token":{"access_token":"offline", "expires_in":3600}
    });
    let valid = serde_json::json!({
        "kind":"github_app", "client_id":"IvTest12345678", "web_base":valid_origin,
        "obtained_at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(),
        "token":{"access_token":"valid", "expires_in":3600}
    });
    let server = std::thread::spawn(move || {
        let (mut stream, _) = valid_listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        assert!(request.starts_with("GET /api/v3/user "), "{request}");
        let body = r#"{"login":"valid-user"}"#;
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
    });
    run(&[
        "account",
        "backfill-logins",
        "--after",
        "github-app-01expired",
        "--limit",
        "1",
    ])
    .env("HOTSHEET_API_KEY_GITHUB_APP_01OFFLINE", offline.to_string())
    .assert()
    .failure()
    .stderr(predicate::str::contains("1 of 1 login backfills failed"));
    run(&["account", "backfill-logins"])
        .env("HOTSHEET_API_KEY_GITHUB_APP_01EXPIRED", expired.to_string())
        .env("HOTSHEET_API_KEY_GITHUB_APP_01OFFLINE", offline.to_string())
        .env("HOTSHEET_API_KEY_GITHUB_APP_01VALID", valid.to_string())
        .assert()
        .failure()
        .stdout(predicate::str::contains("github-app-01valid: valid-user"))
        .stderr(predicate::str::contains("github-app-01expired:"))
        .stderr(predicate::str::contains("github-app-01offline:"))
        .stderr(predicate::str::contains("2 of 3 login backfills failed"));
    server.join().unwrap();
    let keys = std::fs::read_to_string(home.path().join("keys.json")).unwrap();
    assert!(keys.contains("valid-user"), "{keys}");
    assert_eq!(keys.matches("identity").count(), 1, "{keys}");
    run(&["account", "backfill-logins", "--limit", "0"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--limit must be between 1 and 10"));
}

#[test]
fn project_owned_sources_and_accounts_have_headless_parity() {
    // HS2-SM9PM8: `checkout remove-source` and `account list|sign-out` run the same workflows
    // as Project Settings → Ticket sources and App Settings → Accounts.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let projects = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    run(&["init"]).assert().success();
    std::fs::write(
        machine_providers(home.path(), dir.path()),
        r#"{"connections":[
            {"id":"github-acme-shared","provider":"github","locator":"acme/shared","name":"Shared","settings":{"credential":{"secret":"cli-team-pat"}}},
            {"id":"github-acme-old","provider":"github","locator":"acme/old","name":"Old","settings":{"credential":{"secret":"cli-team-pat"}}}
        ]}"#,
    )
    .unwrap();
    for (project, alias) in [(&projects[0], "procurement"), (&projects[1], "domotion")] {
        run(&[
            "checkout",
            "register",
            project.path().to_str().unwrap(),
            "--alias",
            alias,
        ])
        .assert()
        .success();
        // Attaching an existing connection to a second project stays a headless action.
        run(&[
            "checkout",
            "add-source",
            alias,
            "github-acme-shared",
            "github",
            "acme/shared",
        ])
        .assert()
        .success();
    }
    let list = run(&["account", "list", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let accounts: serde_json::Value = serde_json::from_slice(&list).unwrap();
    assert_eq!(accounts.as_array().unwrap().len(), 1, "{accounts}");
    assert_eq!(accounts[0]["id"], "cli-team-pat");
    assert_eq!(accounts[0]["projects"].as_array().unwrap().len(), 2);
    run(&["account", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("used by domotion, procurement"))
        .stdout(predicate::str::contains(
            "Old [github-acme-old] acme/old — used by no project",
        ));
    run(&["account", "sign-out", "cli-team-pat"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "still used by domotion, procurement",
        ));

    // Removing from one project keeps the shared connection; from the last one deletes it.
    run(&[
        "checkout",
        "remove-source",
        "procurement",
        "github-acme-shared",
    ])
    .assert()
    .success()
    .stdout(predicate::str::contains("Still used by:"));
    let report = run(&[
        "checkout",
        "remove-source",
        "domotion",
        "github-acme-shared",
        "--json",
    ])
    .assert()
    .success()
    .get_output()
    .stdout
    .clone();
    let report: serde_json::Value = serde_json::from_slice(&report).unwrap();
    assert_eq!(report["removed_connection"], true, "{report}");
    let providers = std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap();
    assert!(!providers.contains("github-acme-shared"), "{providers}");
    assert!(providers.contains("github-acme-old"), "{providers}");
    run(&[
        "checkout",
        "remove-source",
        "domotion",
        "github-acme-shared",
    ])
    .assert()
    .failure();
}

#[test]
fn github_connect_creates_and_links_one_connection_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_GITHUB", "fixture-token")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    run(&[
        "checkout",
        "register",
        project.path().to_str().unwrap(),
        "--alias",
        "linked",
    ])
    .assert()
    .success();
    let args = [
        "github-connect",
        "acme/repo",
        "--credential",
        "cli-github",
        "--default",
        "--checkout",
        "linked",
    ];
    run(&args)
        .assert()
        .success()
        .stdout(predicate::str::contains("github-acme-repo"));
    run(&args)
        .assert()
        .success()
        .stdout(predicate::str::contains("github-acme-repo"));
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap(),
    )
    .unwrap();
    let connections = file["connections"].as_array().unwrap();
    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0]["id"], "github-acme-repo");
    assert_eq!(connections[0]["name"], "GitHub Issues");
    assert_eq!(connections[0]["default"], true);
    let checkout: serde_json::Value = serde_json::from_slice(
        &run(&["checkout", "resolve", "linked"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(checkout["sources"].as_array().unwrap().len(), 1);
    assert_eq!(checkout["default_source"], "github-acme-repo");
    run(&[
        "github-connect",
        "acme/repo",
        "--credential",
        "cli-github",
        "--name",
        "Product issues",
    ])
    .assert()
    .success();
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap(),
    )
    .unwrap();
    assert_eq!(file["connections"].as_array().unwrap().len(), 1);
    assert_eq!(file["connections"][0]["name"], "Product issues");
    run(&["providers"])
        .assert()
        .success()
        .stdout(predicate::str::contains("github-acme-repo"));
    run(&["provider-disable", "github-acme-repo"])
        .assert()
        .success();
    run(&[
        "github-connect",
        "acme/repo",
        "--credential",
        "cli-github",
        "--name",
        "Updated issues",
    ])
    .assert()
    .success();
    run(&[
        "github-connect",
        "acme/other",
        "--credential",
        "cli-github",
        "--id",
        "github-acme-repo",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("cannot be retargeted"));
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap(),
    )
    .unwrap();
    assert_eq!(file["connections"][0]["name"], "Updated issues");
    assert_eq!(file["connections"][0]["disabled"], true);
    assert_eq!(file["connections"][0]["locator"], "acme/repo");
}

#[test]
fn hs2_6h8zy6_github_recover_resumes_and_compensates_saved_pending_links() {
    use hotsheet_ticketing::github_endpoint::{
        Endpoint, EndpointError, EndpointRegistry, Intent, Link, LinkObserver, Observation,
        Request, State,
    };
    struct NoLinks;
    impl LinkObserver for NoLinks {
        fn is_linked(&self, _: &str, _: &Link) -> Result<bool, EndpointError> {
            Ok(false)
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut command = hs(dir.path());
        command.env("HOTSHEET_HOME", home.path()).args(args);
        command
    };
    run(&["init"]).assert().success();
    run(&[
        "checkout",
        "register",
        project.path().to_str().unwrap(),
        "--alias",
        "linked",
    ])
    .assert()
    .success();
    let checkouts =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.path().join("checkouts.json"));
    let checkout = checkouts.resolve("linked").unwrap();
    let providers =
        hotsheet_ticketing::ProviderConfigRegistry::new(machine_providers(home.path(), dir.path()));
    for id in ["github-resume", "github-compensate"] {
        EndpointRegistry::new(&providers)
            .apply(
                &Request {
                    operation_id: hotsheet_model::Ulid::new(),
                    expected: None,
                    connection: hotsheet_ticketing::ProviderConnection {
                        id: id.into(),
                        provider: "github".into(),
                        locator: format!("synthetic/{id}"),
                        name: None,
                        default: false,
                        settings: serde_json::json!({"credential":{"secret":"synthetic-key"}}),
                        disabled: false,
                    },
                    intent: Intent::Explicit {
                        credential_ref: "synthetic-key".into(),
                        endpoint: Endpoint::Public,
                    },
                    link: Some(Link {
                        checkout_id: checkout.id.clone(),
                        make_default: false,
                    }),
                },
                &Observation::Unavailable,
                &NoLinks,
            )
            .unwrap();
    }
    run(&["github-recover", "github-resume"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Completed GitHub source"));
    let before = std::fs::read(providers.path()).unwrap();
    run(&["github-recover", "github-resume"]).assert().success();
    assert_eq!(std::fs::read(providers.path()).unwrap(), before);
    assert!(
        checkouts
            .resolve("linked")
            .unwrap()
            .source("github-resume")
            .is_some()
    );
    let resumed = providers
        .load()
        .unwrap()
        .into_iter()
        .find(|row| row.id == "github-resume")
        .unwrap();
    assert!(!State::load(&resumed).unwrap().unwrap().is_pending());
    run(&["github-recover", "github-compensate", "--compensate"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Removed the unlinked"));
    assert!(
        providers
            .load()
            .unwrap()
            .iter()
            .all(|row| row.id != "github-compensate")
    );
}

#[test]
fn hs2_0he7e4_github_connect_normalizes_saved_origins_and_preserves_precedence() {
    for (saved, inferred) in [
        (Some(" HTTPS://GITHUB.COM/// "), None),
        (
            Some(" HTTPS://GHE.SYNTHETIC.TEST/// "),
            Some("https://ghe.synthetic.test/api/v3"),
        ),
        (
            Some("https://github.com:443/"),
            Some("https://github.com:443/api/v3"),
        ),
        (None, None),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let raw = saved
            .map(|site| serde_json::json!({"kind":"github_app","web_base":site}).to_string())
            .unwrap_or_else(|| "synthetic-pat".into());
        let run = |args: &[&str], credential: &str| {
            let mut command = hs(dir.path());
            command
                .env("HOTSHEET_HOME", home.path())
                .env("HOTSHEET_API_KEY_CLI_ORIGIN", credential)
                .args(args);
            command
        };
        run(&["init"], &raw).assert().success();
        run(
            &[
                "checkout",
                "register",
                project.path().to_str().unwrap(),
                "--alias",
                "linked",
            ],
            &raw,
        )
        .assert()
        .success();
        let connect = [
            "github-connect",
            "synthetic/repo",
            "--credential",
            "cli-origin",
            "--checkout",
            "linked",
            "--default",
        ];
        run(&connect, &raw).assert().success();
        run(&connect, &raw).assert().success();
        let providers = machine_providers(home.path(), dir.path());
        let mut document: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&providers).unwrap()).unwrap();
        assert_eq!(document["connections"].as_array().unwrap().len(), 1);
        assert_eq!(
            document["connections"][0]["settings"]
                .get("api_base")
                .and_then(serde_json::Value::as_str),
            inferred
        );
        // An old unmarked endpoint with a known site requires explicit review;
        // an environment-only PAT retains legacy-unknown fallback.
        document["connections"][0]["settings"]["api_base"] =
            "https://previous.synthetic.test/api/v3".into();
        document["connections"][0]["settings"]
            .as_object_mut()
            .unwrap()
            .remove("github_endpoint");
        document["connections"][0]["disabled"] = true.into();
        std::fs::write(&providers, serde_json::to_vec(&document).unwrap()).unwrap();
        if saved.is_some() {
            let before = std::fs::read(&providers).unwrap();
            run(&connect, &raw)
                .assert()
                .failure()
                .stderr(predicate::str::contains("needs review"));
            assert_eq!(std::fs::read(&providers).unwrap(), before);
            let mut reviewed = connect.to_vec();
            if let Some(api_base) = inferred {
                reviewed.extend(["--api-base", api_base]);
            } else {
                reviewed.push("--public-api");
            }
            run(&reviewed, &raw).assert().success();
        } else {
            run(&connect, &raw).assert().success();
        }
        let document: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&providers).unwrap()).unwrap();
        let endpoint = &document["connections"][0]["settings"];
        if let Some(api_base) = inferred {
            assert_eq!(endpoint["api_base"], api_base);
        } else if saved.is_some() {
            assert!(endpoint.get("api_base").is_none());
        } else {
            assert_eq!(
                endpoint["api_base"],
                "https://previous.synthetic.test/api/v3"
            );
        }
        assert_eq!(
            endpoint["github_endpoint"]["decision"]["kind"],
            if saved.is_some() {
                "explicit"
            } else {
                "legacy_unknown"
            }
        );
        assert_eq!(document["connections"][0]["disabled"], true);
        let checkouts = home.path().join("checkouts.json");
        let before_providers = std::fs::read(&providers).unwrap();
        let before_checkouts = std::fs::read(&checkouts).unwrap();
        for invalid in [
            serde_json::json!("https://ghe.synthetic.test/path"),
            serde_json::json!(""),
            serde_json::json!(null),
        ] {
            let invalid = serde_json::json!({"kind":"github_app","web_base":invalid}).to_string();
            run(&connect, &invalid)
                .assert()
                .failure()
                .stderr(predicate::str::contains("GitHub web base"));
            assert_eq!(std::fs::read(&providers).unwrap(), before_providers);
            assert_eq!(std::fs::read(&checkouts).unwrap(), before_checkouts);
            run(
                &[
                    "github-connect",
                    "synthetic/new",
                    "--credential",
                    "cli-origin",
                    "--checkout",
                    "linked",
                ],
                &invalid,
            )
            .assert()
            .failure();
            assert_eq!(std::fs::read(&providers).unwrap(), before_providers);
            assert_eq!(std::fs::read(&checkouts).unwrap(), before_checkouts);
        }
        let checkout: serde_json::Value = serde_json::from_slice(
            &run(&["checkout", "resolve", "linked"], &raw)
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap();
        assert_eq!(checkout["sources"].as_array().unwrap().len(), 1);
        assert_eq!(checkout["default_source"], "github-synthetic-repo");
    }
}

#[test]
fn hs2_0he7e4_saved_enterprise_origin_drives_the_real_cli_provider_read() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let saved = format!(" HTTP://{}/// ", listener.local_addr().unwrap());
    let bundle = serde_json::json!({"kind":"github_app","web_base":saved,"token":{"access_token":"synthetic-access"}}).to_string();
    let run = |args: &[&str]| {
        let mut command = hs(dir.path());
        command
            .env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_ORIGIN", &bundle)
            .args(args);
        command
    };
    run(&["init"]).assert().success();
    run(&[
        "github-connect",
        "synthetic/repo",
        "--credential",
        "cli-origin",
    ])
    .assert()
    .success();
    let server = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "synthetic provider request missing"
                    );
                    std::thread::park_timeout(std::time::Duration::from_millis(5));
                }
                Err(error) => panic!("synthetic accept failed: {error}"),
            }
        };
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        stream
            .set_write_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let request = read_http_request(&mut stream);
        assert!(request.starts_with("GET /api/v3/repos/synthetic/repo/issues?"));
        assert!(request.contains("authorization: Bearer synthetic-access"));
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]").unwrap();
    });
    let output = run(&["provider-ls", "github-synthetic-repo"])
        .output()
        .unwrap();
    // Own the server cleanup even when the actual CLI fails before connecting.
    server.join().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("[]"));
}

#[test]
fn github_sign_in_prints_device_code_and_reports_denial_without_a_keychain_write() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    // HS2-K0D3TJ: headless sign-in shares the protocol/configuration origin contract.
    let supplied_origin = format!(" {}/// ", origin.to_ascii_uppercase());
    let server = std::thread::spawn(move || {
        for index in 0..2 {
            let (mut stream, _) = listener.accept().unwrap();
            let request = read_http_request(&mut stream);
            assert!(request.contains("IvTest12345678"));
            let body = if index == 0 {
                assert!(request.starts_with("POST /login/device/code "));
                r#"{"device_code":"device-secret","user_code":"ABCD-EFGH","verification_uri":"https://github.test/login/device","expires_in":30,"interval":1}"#
            } else {
                assert!(request.starts_with("POST /login/oauth/access_token "));
                assert!(request.contains("device-secret"));
                r#"{"error":"access_denied"}"#
            };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        }
    });
    hs(dir.path())
        .env(
            "HOTSHEET_GITHUB_ENTERPRISE_APP_CLIENT_IDS",
            format!(r#"{{"{origin}":"IvTest12345678"}}"#),
        )
        .env(
            "HOTSHEET_GITHUB_ENTERPRISE_APP_SLUGS",
            format!(r#"{{"{origin}":"enterprise-app"}}"#),
        )
        .args(["github-sign-in", "--web-base", &supplied_origin])
        .assert()
        .failure()
        .stdout(predicate::str::contains(
            "Open: https://github.test/login/device",
        ))
        .stdout(predicate::str::contains("Enter code: ABCD-EFGH"))
        .stdout(predicate::str::contains(format!(
            "{origin}/apps/enterprise-app/installations/new"
        )))
        .stdout(predicate::str::contains("then run github-connect"))
        .stderr(predicate::str::contains("GitHub sign-in was denied"));
    server.join().unwrap();
}

#[test]
fn provider_ls_unwraps_a_github_app_bundle_before_the_live_read() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    // HS2-VN29V5: provider ids are machine-global; a shared test home can retain
    // another parallel case's github-main endpoint after that case stops its server.
    let home = tempfile::tempdir().unwrap();
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .arg("init")
        .assert()
        .success();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::fs::write(dir.path().join("providers.json"), format!(
        r#"{{"connections":[{{"id":"github-main","provider":"github","locator":"acme/repo","settings":{{"api_base":"http://{addr}","credential":{{"secret":"cli-bundle"}}}}}}]}}"#
    )).unwrap();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let request = read_http_request(&mut stream);
        assert!(
            request.starts_with("GET /repos/acme/repo/issues?"),
            "{request}"
        );
        assert!(
            request.contains("authorization: Bearer fixture-access"),
            "{request}"
        );
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n[]").unwrap();
    });
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let bundle = serde_json::json!({"kind":"github_app","client_id":"IvTest12345678","web_base":"https://github.com","obtained_at":now,"token":{"access_token":"fixture-access","refresh_token":"fixture-refresh","expires_in":28800}});
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .env("HOTSHEET_API_KEY_CLI_BUNDLE", bundle.to_string())
        .args(["provider-ls", "github-main"])
        .assert()
        .success()
        .stdout(predicate::str::contains("[]"));
    server.join().unwrap();
}

#[test]
fn hs2_vn29v5_matching_provider_ids_stay_in_their_own_cli_homes() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let first_home = tempfile::tempdir().unwrap();
    let second_home = tempfile::tempdir().unwrap();
    for (store, home, locator) in [
        (first.path(), first_home.path(), "synthetic/first"),
        (second.path(), second_home.path(), "synthetic/second"),
    ] {
        hs(store)
            .env("HOTSHEET_HOME", home)
            .arg("init")
            .assert()
            .success();
        std::fs::write(
            store.join("providers.json"),
            format!(r#"{{"connections":[{{"id":"github-main","provider":"github","locator":"{locator}","settings":{{}}}}]}}"#),
        )
        .unwrap();
        let output = hs(store)
            .env("HOTSHEET_HOME", home)
            .args(["providers", "--json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let providers: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let text = providers.to_string();
        assert!(text.contains(locator), "{text}");
        let other = if locator.ends_with("first") {
            "synthetic/second"
        } else {
            "synthetic/first"
        };
        assert!(!text.contains(other), "{text}");
    }
}

#[test]
fn provider_disable_blocks_provider_access_until_enabled() {
    // HS2-SF6W34: headless parity for temporarily disabling a data source.
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    run(&["init"]).assert().success();
    std::fs::write(
        machine_providers(home.path(), dir.path()),
        r#"{"connections":[{"id":"github-main","provider":"github","locator":"acme/repo","settings":{"api_base":"http://127.0.0.1:9","credential":{"secret":"cli-github-fixture"}}}]}"#,
    )
    .unwrap();
    for _ in 0..2 {
        run(&["provider-disable", "github-main"])
            .assert()
            .success()
            .stdout(predicate::str::contains("is disabled"));
    }
    run(&["providers"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(disabled)"));
    // Refused before any credential lookup or network request.
    run(&["provider-ls", "github-main"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("is disabled"));
    run(&["provider-enable", "github-main"])
        .assert()
        .success()
        .stdout(predicate::str::contains("is enabled"));
    let providers = std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap();
    assert!(!providers.contains("disabled"), "{providers}");
    run(&["providers"])
        .assert()
        .success()
        .stdout(predicate::str::contains("(disabled)").not());
    run(&["provider-disable", "missing"]).assert().failure();
}

/// HS2-9FPHWY: `new` records its actor (flag or `HOTSHEET_ACTOR_ROLE`) as the ticket's
/// creator, `show` prints it, and an unspecified caller leaves it unknown.
#[test]
fn hs2_9fphwy_new_records_the_creating_actor() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let created = |out: assert_cmd::assert::Assert| {
        let stdout = String::from_utf8(out.get_output().stdout.clone()).unwrap();
        stdout.split_whitespace().nth(1).unwrap().to_string()
    };
    let by_flag = created(
        hs(p)
            .args([
                "--actor-role",
                "ai",
                "--actor-id",
                "codex-1",
                "new",
                "Agent filed",
            ])
            .assert()
            .success(),
    );
    let by_env = created(
        hs(p)
            .env("HOTSHEET_ACTOR_ROLE", "human")
            .args(["new", "Person filed"])
            .assert()
            .success(),
    );
    let unknown = new_ticket(p, "Unspecified");

    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let creator = |slug: &str| {
        hotsheet_ticketing::ops::resolve(&store, slug)
            .unwrap()
            .unwrap()
            .created_by
    };
    let ai = creator(&by_flag).unwrap();
    assert_eq!(ai.role, hotsheet_model::AttachmentActorRole::Ai);
    assert_eq!(ai.id.as_deref(), Some("codex-1"));
    assert_eq!(
        creator(&by_env).unwrap().role,
        hotsheet_model::AttachmentActorRole::Human
    );
    assert_eq!(creator(&unknown), None);

    // `show` prints the creator headlessly; an unknown creator prints nothing.
    hs(p)
        .args(["show", &by_flag])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "created_by:\n  role: ai\n  id: codex-1\n",
        ));
    hs(p)
        .args(["show", &unknown])
        .assert()
        .success()
        .stdout(predicate::str::contains("created_by").not());
}

/// HS2-BZQ5V6: `new --on-behalf-of human` records an AI creator acting for a person, `show`
/// prints it, and the option from a person, Hot Sheet, or an unspecified caller is refused
/// before anything is written.
#[test]
fn hs2_bzq5v6_new_records_ai_for_human_and_refuses_other_roles() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let out = hs(p)
        .args([
            "--actor-role",
            "ai",
            "--actor-id",
            "claude-1",
            "new",
            "Requested in chat",
            "--on-behalf-of",
            "human",
        ])
        .assert()
        .success();
    let slug = String::from_utf8(out.get_output().stdout.clone())
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_string();
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let creator = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap()
        .created_by
        .unwrap();
    assert!(creator.ai_for_human(), "{creator:?}");
    assert_eq!(creator.id.as_deref(), Some("claude-1"));
    hs(p)
        .args(["show", &slug])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "created_by:\n  role: ai\n  id: claude-1\n  on_behalf_of: human\n",
        ));
    let before = hotsheet_ticketing::ops::query(&store, &Default::default())
        .unwrap()
        .len();
    for role in [Some("human"), Some("system"), None] {
        let mut cmd = hs(p);
        cmd.env_remove("HOTSHEET_ACTOR_ROLE");
        if let Some(role) = role {
            cmd.args(["--actor-role", role]);
        }
        cmd.args(["new", "Refused", "--on-behalf-of", "human"])
            .assert()
            .failure()
            .stderr(predicate::str::contains("on_behalf_of_requires_ai"));
    }
    hs(p)
        .args([
            "--actor-role",
            "ai",
            "new",
            "Refused",
            "--on-behalf-of",
            "team",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("expected human"));
    assert_eq!(
        hotsheet_ticketing::ops::query(&store, &Default::default())
            .unwrap()
            .len(),
        before
    );
}

/// HS2-RD4M29: an `ai` actor (flag or `HOTSHEET_ACTOR_ROLE`) cannot complete a ticket
/// without a confidence score; humans, `system`, and unspecified callers are never held to
/// it. The refusal is AI-actionable and writes nothing.
#[test]
fn ai_actor_completion_requires_a_confidence_score() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let store = hotsheet_ticketing::FsStore::open(p).unwrap();
    let status = |slug: &str| {
        hotsheet_ticketing::ops::resolve(&store, slug)
            .unwrap()
            .unwrap()
            .status
    };
    let slug = new_ticket(p, "AI work");
    for args in [
        vec!["--actor-role", "ai", "edit", &slug, "--status", "completed"],
        vec![
            "edit",
            &slug,
            "--status",
            "completed",
            "--note",
            "done",
            "--actor-role",
            "ai",
        ],
        vec![
            "close",
            &slug,
            "--reason",
            "completed",
            "--actor-role",
            "ai",
            "--actor-id",
            "codex-1",
        ],
    ] {
        hs(p)
            .args(&args)
            .assert()
            .failure()
            .stderr(predicate::str::contains(
                "confidence_required: an AI actor cannot complete",
            ))
            .stderr(predicate::str::contains("--note-confidence <0-100>"))
            .stderr(predicate::str::contains("Nothing was changed"));
        assert_eq!(
            status(&slug),
            hotsheet_model::Status::NotStarted,
            "{args:?}"
        );
    }
    // The environment declares the role once for a whole AI session.
    hs(p)
        .env("HOTSHEET_ACTOR_ROLE", "ai")
        .args(["edit", &slug, "--status", "completed"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("confidence_required"));
    // Non-completing AI edits, and a not-planned close, are unaffected.
    hs(p)
        .args([
            "--actor-role",
            "ai",
            "edit",
            &slug,
            "--status",
            "started",
            "--note",
            "working",
        ])
        .assert()
        .success();
    // Scoring in the same call satisfies the rule.
    hs(p)
        .args(["--actor-role", "ai", "edit", &slug, "--status", "completed"])
        .args(["--note", "## Confidence\n80", "--note-confidence", "80"])
        .assert()
        .success();
    assert_eq!(status(&slug), hotsheet_model::Status::Completed);
    // HS2-32QDZ3: the note and its status transition record the AI author.
    let completed = hotsheet_ticketing::ops::resolve(&store, &slug)
        .unwrap()
        .unwrap();
    let ai = Some(hotsheet_model::NoteActor {
        role: hotsheet_model::AttachmentActorRole::Ai,
        id: None,
        on_behalf_of: None,
    });
    let authored = completed
        .notes
        .iter()
        .filter(|note| note.actor == ai)
        .map(|note| note.text.lines().next().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert!(
        authored.contains(&"## Confidence".to_owned()),
        "{authored:?}"
    );
    assert!(
        authored.iter().any(|line| line.ends_with("to Completed")),
        "{authored:?}"
    );

    // A score recorded earlier in the same cycle also satisfies it...
    let scored_first = new_ticket(p, "Scored first");
    hs(p)
        .args([
            "--actor-role",
            "ai",
            "edit",
            &scored_first,
            "--note",
            "## Confidence\n70",
        ])
        .args(["--note-confidence", "70"])
        .assert()
        .success();
    hs(p)
        .args([
            "--actor-role",
            "ai",
            "close",
            &scored_first,
            "--reason",
            "completed",
        ])
        .assert()
        .success();
    // ...but a reopen starts a new cycle that needs a new score.
    hs(p)
        .args(["edit", &scored_first, "--status", "started"])
        .assert()
        .success();
    hs(p)
        .args([
            "--actor-role",
            "ai",
            "edit",
            &scored_first,
            "--status",
            "completed",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("confidence_required"));

    // Humans, system actors, and unspecified callers never need a score.
    for role in [Some("human"), Some("system"), None] {
        let human = new_ticket(p, "Human work");
        let mut cmd = hs(p);
        if let Some(role) = role {
            cmd.args(["--actor-role", role]);
        }
        cmd.args(["edit", &human, "--status", "completed"])
            .assert()
            .success();
        assert_eq!(
            status(&human),
            hotsheet_model::Status::Completed,
            "{role:?}"
        );
    }
    let other = new_ticket(p, "Not planned");
    hs(p)
        .args([
            "--actor-role",
            "ai",
            "close",
            &other,
            "--reason",
            "not_planned",
        ])
        .assert()
        .success();

    // Invalid actor input fails explicitly.
    hs(p)
        .args(["--actor-role", "robot", "ls"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("expected human, ai, or system"));
    hs(p)
        .args(["--actor-id", "codex-1", "ls"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--actor-id requires --actor-role"));

    // The provider-native edit path applies the same rule.
    let connection = hotsheet_ticketing::provider::git_connection_id(&store);
    let native = hotsheet_ticketing::ops::resolve(&store, &new_ticket(p, "Provider AI work"))
        .unwrap()
        .unwrap()
        .id
        .to_string();
    hs(p)
        .args(["--actor-role", "ai", "provider-edit", &connection, &native])
        .args(["--status", "completed"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("confidence_required"));
    hs(p)
        .args(["--actor-role", "ai", "provider-edit", &connection, &native])
        .args([
            "--status",
            "completed",
            "--note",
            "## Confidence\n90",
            "--note-confidence",
            "90",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"latest_confidence\": 90"));
}

/// HS2-JS7E61: `phase-report` measures per-phase wall and live-claim time over completed
/// tickets from their real phase and claim history, filters by completion date, and a
/// completion that skipped `working`/`initial_testing` gets a reminder.
#[test]
fn phase_report_measures_phase_time_from_phase_and_claim_history() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    hs(p)
        .arg("phase-report")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "0 completed tickets (all time), 0 with phase history",
        ));
    let phase = |slug: &str, phase: &str| {
        hs(p)
            .args(["edit", slug, "--started-phase", phase])
            .assert()
            .success();
    };
    let full = new_ticket(p, "Full phases");
    hs(p)
        .args(["claim", &full, "--worker", "w1"])
        .assert()
        .success();
    phase(&full, "working");
    phase(&full, "initial_testing");
    hs(p)
        .args(["release", &full, "--worker", "w1"])
        .assert()
        .success();
    hs(p)
        .args(["edit", &full, "--status", "completed"])
        .assert()
        .success()
        .stderr(predicate::str::contains("completed without recording").not());

    let skipped = new_ticket(p, "Skipped phases");
    hs(p)
        .args(["claim", &skipped, "--worker", "w2"])
        .assert()
        .success();
    phase(&skipped, "integrating");
    hs(p)
        .args(["edit", &skipped, "--status", "completed"])
        .assert()
        .success()
        .stderr(predicate::str::contains(format!(
            "note: {skipped} completed without recording working or initial_testing."
        )));
    // A ticket that never recorded a phase is not nagged.
    let plain = new_ticket(p, "No phases");
    hs(p)
        .args(["edit", &plain, "--status", "completed"])
        .assert()
        .success()
        .stderr(predicate::str::contains("completed without recording").not());

    hs(p)
        .arg("phase-report")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "3 completed tickets (all time), 2 with phase history",
        ))
        .stdout(predicate::str::is_match(r"(?m)^Analyzing\s+2\s").unwrap())
        .stdout(predicate::str::is_match(r"(?m)^Working\s+1\s").unwrap())
        .stdout(predicate::str::is_match(r"(?m)^Initial testing\s+1\s").unwrap())
        .stdout(predicate::str::is_match(r"(?m)^Integrating\s+1\s").unwrap())
        .stdout(predicate::str::is_match(r"(?m)^Planning\s").unwrap().not());
    let json = hs(p).args(["phase-report", "--json"]).assert().success();
    let report: serde_json::Value = serde_json::from_slice(&json.get_output().stdout).unwrap();
    assert_eq!(report["completed_tickets"], 3);
    let rows = report["tickets"].as_array().unwrap();
    let row = |slug: &str| rows.iter().find(|row| row["slug"] == slug).unwrap();
    assert_eq!(
        row(&full)["phases"]
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["analyzing", "initial_testing", "working"]
    );
    for (_, time) in row(&skipped)["phases"].as_object().unwrap() {
        assert!(time["active_ms"].as_u64() <= time["wall_ms"].as_u64());
    }
    assert!(row(&plain)["phases"].as_object().unwrap().is_empty());

    hs(p)
        .args(["phase-report", "--since", "2999-01-01"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "0 completed tickets (2999-01-01T00:00:00Z to now)",
        ));
    hs(p)
        .args(["phase-report", "--until", "yesterday"])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "--until must be YYYY-MM-DD or an RFC 3339 timestamp, got 'yesterday'",
        ));
}

/// HS2-8N7QZ2: `close <slug> --reason completed` gets the same skipped-phase reminder as
/// `edit --status completed`; other close reasons and a whole phase history stay quiet.
#[test]
fn close_completed_reminds_about_skipped_core_phases() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    let started = |title: &str, phases: &[&str]| {
        let slug = new_ticket(p, title);
        hs(p)
            .args(["edit", &slug, "--status", "started"])
            .assert()
            .success();
        for phase in phases {
            hs(p)
                .args(["edit", &slug, "--started-phase", phase])
                .assert()
                .success();
        }
        slug
    };
    let skipped = started("Skipped", &["integrating"]);
    hs(p)
        .args(["close", &skipped, "--reason", "completed"])
        .assert()
        .success()
        .stderr(predicate::str::contains(format!(
            "note: {skipped} completed without recording working or initial_testing."
        )));
    let dropped = started("Dropped", &["integrating"]);
    hs(p)
        .args(["close", &dropped, "--reason", "not_planned"])
        .assert()
        .success()
        .stderr(predicate::str::contains("completed without recording").not());
    let whole = started("Whole", &["working", "initial_testing"]);
    hs(p)
        .args(["close", &whole, "--reason", "completed"])
        .assert()
        .success()
        .stderr(predicate::str::contains("completed without recording").not());
}

/// HS2-RD4M29: `confidence-report` compares reported completion confidence with what
/// happened next (reopened vs. verified) per rubric band, as text and JSON.
#[test]
fn confidence_report_compares_scores_with_reopen_and_verified_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).args(["init"]).assert().success();
    hs(p)
        .arg("confidence-report")
        .assert()
        .success()
        .stdout(predicate::str::contains("0 completions, 0 scored"));
    let complete = |slug: &str, score: &str| {
        hs(p)
            .args(["edit", slug, "--status", "completed", "--note"])
            .arg(format!("## Confidence\n{score}"))
            .args(["--note-confidence", score])
            .assert()
            .success();
    };
    let overconfident = new_ticket(p, "Overconfident");
    complete(&overconfident, "95");
    hs(p)
        .args(["edit", &overconfident, "--status", "started"])
        .assert()
        .success();
    complete(&overconfident, "65");
    hs(p)
        .args(["edit", &overconfident, "--status", "verified"])
        .assert()
        .success();
    let unscored = new_ticket(p, "Unscored");
    hs(p)
        .args(["edit", &unscored, "--status", "completed"])
        .assert()
        .success();

    hs(p)
        .arg("confidence-report")
        .assert()
        .success()
        .stdout(predicate::str::contains("3 completions, 2 scored"))
        .stdout(
            predicate::str::is_match(r"verified\s+90-100\s+1\s+0\s+1\s+0\s+100%\s+95\.0").unwrap(),
        )
        .stdout(predicate::str::is_match(r"partial\s+40-69\s+1\s+1\s+0\s+0\s+0%\s+65\.0").unwrap())
        .stdout(predicate::str::is_match(r"unscored\s+-\s+1\s+0\s+0\s+1\s+-\s+-").unwrap());
    let json = hs(p)
        .args(["confidence-report", "--json"])
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&json.get_output().stdout).unwrap();
    assert_eq!(report["completions"], 3);
    assert_eq!(report["scored"], 2);
    let outcomes = report["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| {
            (
                event["confidence"].as_u64(),
                event["outcome"].as_str().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes,
        [
            (Some(95), "reopened"),
            (Some(65), "verified"),
            (None, "pending")
        ]
    );
}

/// HS2-HSA64D: the GitHub assets repository is configured headlessly, survives a plain
/// reconnect, is validated, can be removed, and drives the reported capability.
#[test]
fn github_connect_configures_the_attachment_repository_headlessly() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_GITHUB", "fixture-token")
            .args(args);
        cmd
    };
    let connection = || -> serde_json::Value {
        let file: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(machine_providers(home.path(), dir.path())).unwrap(),
        )
        .unwrap();
        file["connections"][0].clone()
    };
    run(&["init"]).assert().success();
    let connect = ["github-connect", "acme/repo", "--credential", "cli-github"];
    run(&connect)
        .assert()
        .success()
        .stdout(predicate::str::contains("Attachments: off"));
    // Without a repository the provider refuses attachments before any network call.
    let evidence = dir.path().join("proof.txt");
    std::fs::write(&evidence, "evidence").unwrap();
    run(&[
        "provider-attach",
        "github-acme-repo",
        "42",
        evidence.to_str().unwrap(),
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("--attachment-repo"));
    let mut with_repo = connect.to_vec();
    with_repo.extend([
        "--attachment-repo",
        "acme/assets",
        "--attachment-branch",
        "media",
    ]);
    run(&with_repo)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Attachments: acme/assets (hotsheet-attachments/ on media)",
        ));
    let settings = connection()["settings"].clone();
    assert_eq!(settings["attachment_repo"], "acme/assets");
    assert_eq!(settings["attachment_folder"], "hotsheet-attachments");
    assert_eq!(settings["attachment_branch"], "media");
    assert_eq!(settings["credential"]["secret"], "cli-github");
    // A plain reconnect (for example a credential refresh) keeps the repository.
    run(&connect).assert().success();
    assert_eq!(connection()["settings"]["attachment_repo"], "acme/assets");
    let providers = run(&["providers", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let providers = String::from_utf8(providers).unwrap();
    assert!(providers.contains("\"attachments\": true"), "{providers}");
    assert!(
        providers.contains("\"attachment_edit\": false"),
        "{providers}"
    );
    // Invalid values fail without touching the saved connection.
    let mut invalid = connect.to_vec();
    invalid.extend(["--attachment-repo", "not-a-repo"]);
    run(&invalid)
        .assert()
        .failure()
        .stderr(predicate::str::contains("owner/repository"));
    assert_eq!(connection()["settings"]["attachment_branch"], "media");
    let mut folder_only = connect.to_vec();
    folder_only.extend(["--attachment-folder", "x"]);
    run(&folder_only).assert().failure();
    let mut remove = connect.to_vec();
    remove.push("--no-attachments");
    run(&remove)
        .assert()
        .success()
        .stdout(predicate::str::contains("Attachments: off"));
    assert!(connection()["settings"].get("attachment_repo").is_none());
}

/// HS2-10T048: headless parity for the server's quiescence report and safe restart.
#[test]
fn lifecycle_cli_reports_quiescence_and_requests_safe_restart() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "lifecycle-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let requests = [
        (
            "GET",
            "/lifecycle/quiescence",
            200,
            r#"{"quiescing":false,"report":{"quiescent":false,"blockers":[{"kind":"commands","count":1}]}}"#,
        ),
        (
            "POST",
            "/lifecycle/restart",
            409,
            r#"{"error":"server is not quiescent; active work was preserved"}"#,
        ),
        ("POST", "/lifecycle/restart", 202, r#"{"restarting":true}"#),
    ];
    let server = std::thread::spawn(move || {
        for (method, path, status, body) in requests {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line.trim_end(), format!("{method} {path} HTTP/1.1"));
            let mut secret = None;
            loop {
                line.clear();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("x-hotsheet-secret:") {
                    secret = Some(value.trim().to_string());
                }
            }
            assert_eq!(secret.as_deref(), Some("lifecycle-secret"));
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let cli = |arg: &str| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .args(["-C", store.to_str().unwrap(), "lifecycle", arg])
            .output()
            .unwrap()
    };
    let status = cli("status");
    assert!(status.status.success());
    assert!(String::from_utf8_lossy(&status.stdout).contains("\"commands\""));
    let busy = cli("restart");
    assert!(!busy.status.success());
    assert!(String::from_utf8_lossy(&busy.stderr).contains("active work was preserved"));
    let accepted = cli("restart");
    assert!(accepted.status.success());
    assert!(String::from_utf8_lossy(&accepted.stdout).contains("restarting"));
    server.join().unwrap();

    // Once the server is gone the CLI fails explicitly instead of hanging or retrying.
    let none = cli("status");
    assert!(!none.status.success());
}

#[test]
fn hs2_769ppz_remote_device_update_requires_a_field_before_host_discovery() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    let run = |args: &[&str]| {
        std::process::Command::new(workspace_bin::path("hotsheet-cli"))
            .current_dir(root.path())
            .env("HOTSHEET_HOME", &home)
            .env_remove("HOTSHEET_STORE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .arg("-C")
            .arg(root.path().join("store"))
            .args(["remote", "sessions"])
            .args(args)
            .output()
            .unwrap()
    };

    let empty = run(&["update", "synthetic-device"]);
    assert!(!empty.status.success());
    assert!(empty.stdout.is_empty());
    let message = String::from_utf8_lossy(&empty.stderr);
    assert!(
        message.contains("pass at least one of --role, --admin or --local"),
        "{message}"
    );
    assert!(
        !message.contains("no running Hot Sheet host found"),
        "{message}"
    );

    let status = run(&["status"]);
    assert!(!status.status.success());
    let message = String::from_utf8_lossy(&status.stderr);
    assert!(
        message.contains("no running Hot Sheet host found"),
        "{message}"
    );

    let explicit_false = run(&["update", "synthetic-device", "--admin", "false"]);
    assert_eq!(explicit_false.status.code(), status.status.code());
    assert_eq!(explicit_false.stderr, status.stderr);
    assert!(explicit_false.stdout.is_empty());
}

/// HS2-VG3E8N: a project store with no per-store host reaches the machine host anchored on
/// `<home>/server-bootstrap.hs2`; with no host at all the error names the machine host.
/// Project reads through the machine host are covered by
/// `hs2_82a7a7_ticket_flow_and_activity_read_the_project_through_the_machine_host`.
#[test]
fn hs2_vg3e8n_cli_reaches_the_machine_host_from_a_project_store() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let cli = |args: &[&str]| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .args(["-C", store.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };

    // Neither a per-store nor a machine host.
    let none = cli(&["lifecycle", "status"]);
    assert!(!none.status.success());
    let message = String::from_utf8_lossy(&none.stderr);
    assert!(message.contains("machine host"), "{message}");

    let machine = home.join("server-bootstrap.hs2");
    std::fs::create_dir_all(&machine).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &machine);
    std::fs::create_dir_all(instance.parent().unwrap()).unwrap();
    std::fs::write(
        instance,
        serde_json::json!({
            "pid": std::process::id(),
            "url": format!("http://{}", listener.local_addr().unwrap()),
            "secret": "machine-secret",
            "store_path": hotsheet_sync::paths::canonicalize(&machine).unwrap(),
        })
        .to_string(),
    )
    .unwrap();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "GET /lifecycle/quiescence HTTP/1.1");
        let mut secret = None;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("x-hotsheet-secret:") {
                secret = Some(value.trim().to_string());
            }
        }
        assert_eq!(secret.as_deref(), Some("machine-secret"));
        let body = r#"{"quiescing":false,"report":{"quiescent":true,"blockers":[]}}"#;
        write!(
            reader.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    // The host-wide command reaches the bootstrap-only machine host.
    let status = cli(&["lifecycle", "status"]);
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stderr)
    );
    assert!(String::from_utf8_lossy(&status.stdout).contains("\"quiescent\": true"));
    server.join().unwrap();
}

/// HS2-82A7A7: against a real machine host anchored on the empty bootstrap store,
/// `ticket-flow` and `activity` print the selected project's data through the store-scoped
/// routes, a store no checkout links is refused by the host, and a host-wide command needs
/// no `-C` store.
#[cfg(unix)]
#[test]
fn hs2_82a7a7_ticket_flow_and_activity_read_the_project_through_the_machine_host() {
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{ActivityEvent, ActivityKind, FsStore, StoreMetadata};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let mut host = TemporaryLaunchHost::new(&home);
    let bootstrap = home.join("server-bootstrap.hs2");
    FsStore::init(&bootstrap, &StoreMetadata::new("BT")).unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let store_path = root.path().join("project.hs2");
    let store = FsStore::init_git(&store_path, &StoreMetadata::new("PJ")).unwrap();
    for (title, category) in [("first", "bug"), ("second", "task"), ("third", "task")] {
        hotsheet_ticketing::ops::create(
            &store,
            Ulid::new(),
            "PJ",
            Timestamp::new("2026-11-01T00:00:00Z"),
            hotsheet_ticketing::NewTicket {
                title: title.into(),
                category: category.into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let ts = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let mut event = ActivityEvent::new(
        "project-activity-1",
        ts,
        "fake-tool",
        ActivityKind::Note,
        serde_json::json!({}),
    );
    event.session = Some("agent-1".into());
    hotsheet_ticketing::activity::record(&store, &event).unwrap();
    hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
        .register(&project, None, None, vec![store_path.clone()])
        .unwrap();
    // A store that no registered checkout links: the host does not serve it.
    let stray = root.path().join("stray.hs2");
    FsStore::init_git(&stray, &StoreMetadata::new("ST")).unwrap();

    // The machine host, anchored on the bootstrap store, exactly as headless launch starts it.
    let cli_bin = workspace_bin::path("hotsheet-cli");
    let serve_log = root.path().join("serve.stderr");
    let mut serve = std::process::Command::new(&cli_bin)
        .arg("--test-fixture-credentials")
        .arg("-C")
        .arg(&bootstrap)
        .args(["serve", "--bind", "127.0.0.1:0"])
        .env("HOTSHEET_HOME", &home)
        .env(
            "HOTSHEET_TEST_SERVER_OWNER_PID",
            std::process::id().to_string(),
        )
        .env("CODEX_HOME", home.join("codex-home"))
        .env("CLAUDE_CONFIG_DIR", home.join("claude-home"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        // HS2-TX1AZ7: keep the host's diagnostics, so an exit during startup says why.
        .stderr(std::fs::File::create(&serve_log).unwrap())
        .spawn()
        .unwrap();
    let mut ready = false;
    for _ in 0..200 {
        if hotsheet_cli::external_launch::discover_running_server(&bootstrap, &home).is_ok() {
            ready = true;
            break;
        }
        if let Some(status) = serve.try_wait().unwrap() {
            panic!(
                "machine host exited during startup ({status}): {}",
                std::fs::read_to_string(&serve_log).unwrap_or_default()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready, "machine host did not become ready");
    assert!(
        hotsheet_cli::external_launch::discover_running_server(&store_path, &home).is_err(),
        "the project store must have no per-store host"
    );

    let cli = |store: &Path, args: &[&str]| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .current_dir(root.path())
            .args(["-C", store.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };
    let json = |output: std::process::Output| -> serde_json::Value {
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };

    let flow = json(cli(&store_path, &["ticket-flow"]));
    assert_eq!(flow["total"], 3, "{flow}");
    assert_eq!(flow["open"], 3, "{flow}");
    assert_eq!(flow["current_by_category"]["task"], 2, "{flow}");
    assert_eq!(flow["current_by_category"]["bug"], 1, "{flow}");

    let activity = json(cli(&store_path, &["activity", "--session", "agent-1"]));
    let ids: Vec<&str> = activity
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|event| event["id"].as_str())
        .collect();
    assert_eq!(ids, ["project-activity-1"], "{activity}");
    let filtered = json(cli(&store_path, &["activity", "--session", "someone-else"]));
    assert_eq!(filtered, serde_json::json!([]));

    for args in [&["ticket-flow"][..], &["activity"][..]] {
        let refused = cli(&stray, args);
        assert!(!refused.status.success(), "{args:?}");
        let message = String::from_utf8_lossy(&refused.stderr);
        assert!(message.contains("does not serve store"), "{message}");
    }

    // A host-wide command needs no store: no -C, no link, no $HOTSHEET_STORE.
    let elsewhere = root.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let status = Command::new(workspace_bin::path("hotsheet-cli"))
        .env("HOTSHEET_HOME", &home)
        .env_remove("HOTSHEET_STORE")
        .current_dir(&elsewhere)
        .args(["lifecycle", "status"])
        .output()
        .unwrap();
    assert!(
        json(status).get("quiescing").is_some(),
        "lifecycle status must answer from the machine host"
    );

    host.stop();
    let _ = serve.wait();
}

/// HS2-XG3RP6: a person's note written by `hotsheet-cli edit --note` is routed by the running
/// machine host with the app's rules, and the CLI prints the outcome: before the host runs it
/// says no server is running; with the host and no AI session it says none is running and names
/// the ticket's last session that is not connected; an AI's own note asks nothing.
#[cfg(unix)]
#[test]
fn hs2_xg3rp6_a_cli_note_by_a_person_is_routed_by_the_running_host() {
    use hotsheet_model::{Timestamp, Ulid};
    use hotsheet_ticketing::{FsStore, StoreMetadata};

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let mut host = TemporaryLaunchHost::new(&home);
    let bootstrap = home.join("server-bootstrap.hs2");
    FsStore::init(&bootstrap, &StoreMetadata::new("BT")).unwrap();
    let project = root.path().join("project");
    std::fs::create_dir_all(&project).unwrap();
    let store_path = root.path().join("project.hs2");
    let store = FsStore::init_git(&store_path, &StoreMetadata::new("PJ")).unwrap();
    let ticket = hotsheet_ticketing::ops::create(
        &store,
        Ulid::new(),
        "PJ",
        Timestamp::new("2026-11-01T00:00:00Z"),
        hotsheet_ticketing::NewTicket {
            title: "Synthetic routed note".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let checkout =
        hotsheet_ticketing::checkouts::CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&project, None, None, vec![store_path.clone()])
            .unwrap();
    let cli = |role: &str, args: &[&str]| {
        let output = Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .env("HOTSHEET_ACTOR_ROLE", role)
            .env("HOTSHEET_ACTOR_ID", format!("synthetic-{role}"))
            .current_dir(&project)
            .args(["-C", store_path.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let slug = ticket.slug.as_str();
    // An AI works the ticket and releases it: it is the ticket's last session.
    let claimed = cli("ai", &["claim", slug, "--worker", "claude-synthetic-last"]);
    assert!(claimed.contains("Claimed"), "{claimed}");
    cli(
        "ai",
        &["release", slug, "--worker", "claude-synthetic-last"],
    );

    // No host yet: the note is saved and the CLI says nobody was notified.
    let out = cli(
        "human",
        &["edit", slug, "--note", "Synthetic answer, no host"],
    );
    assert!(out.contains(&format!("Updated {slug}")), "{out}");
    assert!(
        out.contains("No AI session was notified: no Hot Sheet server is running."),
        "{out}"
    );

    let serve_log = root.path().join("serve.stderr");
    let mut serve = std::process::Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("--test-fixture-credentials")
        .arg("-C")
        .arg(&bootstrap)
        .args(["serve", "--bind", "127.0.0.1:0"])
        .env("HOTSHEET_HOME", &home)
        .env(
            "HOTSHEET_TEST_SERVER_OWNER_PID",
            std::process::id().to_string(),
        )
        .env("CODEX_HOME", home.join("codex-home"))
        .env("CLAUDE_CONFIG_DIR", home.join("claude-home"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create(&serve_log).unwrap())
        .spawn()
        .unwrap();
    let mut ready = false;
    for _ in 0..200 {
        if hotsheet_cli::external_launch::discover_running_server(&bootstrap, &home).is_ok() {
            ready = true;
            break;
        }
        if let Some(status) = serve.try_wait().unwrap() {
            panic!(
                "machine host exited during startup ({status}): {}",
                std::fs::read_to_string(&serve_log).unwrap_or_default()
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(ready, "machine host did not become ready");
    // The host serves the project once it has hosted the checkout's store after startup.
    let server = hotsheet_cli::external_launch::discover_running_server(&bootstrap, &home).unwrap();
    let listing = format!(
        "{}/checkouts/{}/tickets",
        server.url.trim_end_matches('/'),
        checkout.id
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let served = hotsheet_http::agent()
            .get(&listing)
            .header("X-Hotsheet-Secret", server.secret.expose())
            .call()
            .ok()
            .and_then(|mut response| response.body_mut().read_to_string().ok())
            .is_some_and(|body| body.contains(slug));
        if served {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the host never served the project's ticket"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // With the host and no AI session: routed, and the ticket's last session is named.
    let out = cli(
        "human",
        &["edit", slug, "--note", "Synthetic answer, with host"],
    );
    assert!(
        out.contains("No AI session was notified: none is running in this project."),
        "{out}"
    );
    assert!(
        out.contains("The ticket's last session (claude-synthetic-last) is not connected."),
        "{out}"
    );
    // An AI's own note asks the host nothing.
    let out = cli("ai", &["edit", slug, "--note", "Synthetic AI note"]);
    assert_eq!(out.trim(), format!("Updated {slug}"), "{out}");

    host.stop();
    let _ = serve.wait();
}

/// Headless parity for Ticket sources' "review its location" recovery (HS2-47AFBK): a Git
/// source linked before identities were recorded is reviewed read-only, recorded only on
/// --yes, idempotent afterwards, and a moved store relinks through the same command.
#[test]
fn checkout_review_source_records_a_missing_store_identity_only_on_confirmation() {
    let checkout = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let stores = tempfile::tempdir().unwrap();
    std::fs::create_dir(stores.path().join("tickets")).unwrap();
    let store = hotsheet_sync::paths::canonicalize(stores.path().join("tickets")).unwrap();
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let cli = || {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command.env("HOTSHEET_HOME", home.path());
        command
    };
    cli()
        .args(["checkout", "register", checkout.path().to_str().unwrap()])
        .args(["--alias", "web", "--store", store.to_str().unwrap()])
        .assert()
        .success();
    // Simulate a link made before store identities were recorded.
    let registry_path = home.path().join("checkouts.json");
    let mut registry: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&registry_path).unwrap()).unwrap();
    let entry = &mut registry["checkouts"][0];
    let source_id = entry["sources"][0]["connection_id"]
        .as_str()
        .unwrap()
        .to_owned();
    entry["store_instance_ids"] = serde_json::json!({});
    std::fs::write(&registry_path, registry.to_string()).unwrap();
    let recorded = || {
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&registry_path).unwrap()).unwrap();
        value["checkouts"][0]["store_instance_ids"][&source_id].clone()
    };

    cli()
        .args(["checkout", "review-source", "web", &source_id])
        .assert()
        .success()
        .stdout(predicate::str::contains("Recorded identity: none"))
        .stdout(predicate::str::contains("rerun with --yes"));
    assert!(recorded().is_null(), "review without --yes must not write");

    cli()
        .args(["checkout", "review-source", "web", &source_id, "--yes"])
        .assert()
        .success();
    assert!(recorded().is_string());

    cli()
        .args(["checkout", "review-source", "web", &source_id, "--yes"])
        .assert()
        .success()
        .stdout(predicate::str::contains("nothing to do"));

    let moved = stores.path().join("moved");
    std::fs::rename(&store, &moved).unwrap();
    cli()
        .args([
            "checkout",
            "review-source",
            "web",
            &source_id,
            "--yes",
            "--store",
        ])
        .arg(&moved)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            hotsheet_sync::paths::canonicalize(&moved)
                .unwrap()
                .to_str()
                .unwrap(),
        ));

    cli()
        .args(["checkout", "review-source", "web", "missing-source"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("no linked Git source"));
}

/// A fake provider API that answers every request with `body` and reports each request
/// on the returned channel (HS2-65KYVP).
fn fake_provider_api(body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let request = read_http_request(&mut stream);
            let _ = sender.send(request);
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (origin, receiver)
}

fn connection_records(home: &std::path::Path, store: &std::path::Path) -> Vec<serde_json::Value> {
    let file: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(machine_providers(home, store)).unwrap())
            .unwrap();
    file["connections"].as_array().unwrap().clone()
}

#[test]
fn provider_connect_creates_a_gitlab_source_idempotently_and_reuses_its_account() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (origin, requests) = fake_provider_api("[]");
    let api_base = format!("{origin}/api/v4");
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_GITLAB", "fixture-gitlab")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    run(&[
        "checkout",
        "register",
        project.path().to_str().unwrap(),
        "--alias",
        "linked",
    ])
    .assert()
    .success();
    let connect = [
        "provider-connect",
        "gitlab",
        "acme/app",
        "--credential",
        "cli-gitlab",
        "--api-base",
        api_base.as_str(),
        "--checkout",
        "linked",
        "--default",
    ];
    for _ in 0..2 {
        run(&connect)
            .assert()
            .success()
            .stdout(predicate::str::contains("as 'gitlab-acme-app'"));
    }
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["provider"], "gitlab");
    assert_eq!(records[0]["name"], "GitLab Issues");
    assert_eq!(records[0]["default"], false);
    assert_eq!(records[0]["settings"]["api_base"], api_base.as_str());
    assert_eq!(records[0]["settings"]["credential"]["secret"], "cli-gitlab");
    let checkout: serde_json::Value = serde_json::from_slice(
        &run(&["checkout", "resolve", "linked"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(checkout["sources"].as_array().unwrap().len(), 1);
    assert_eq!(checkout["default_source"], "gitlab-acme-app");
    // The created source is usable: it reads the fake GitLab with the stored token.
    run(&["provider-ls", "gitlab-acme-app"]).assert().success();
    let request = requests.recv().unwrap();
    assert!(
        request.starts_with("GET /api/v4/projects/acme%2Fapp/issues?"),
        "{request}"
    );
    assert!(request.contains("fixture-gitlab"), "{request}");
    // Another source reuses the signed-in account: its credential and API base.
    run(&[
        "provider-connect",
        "gitlab",
        "acme/other",
        "--account",
        "cli-gitlab",
    ])
    .assert()
    .success();
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 2);
    let other = records
        .iter()
        .find(|record| record["locator"] == "acme/other")
        .unwrap();
    assert_eq!(other["settings"]["api_base"], api_base.as_str());
    assert_eq!(other["settings"]["credential"]["secret"], "cli-gitlab");
    // Explicit failures write nothing.
    let failures: [(&[&str], &str); 6] = [
        (
            &[
                "provider-connect",
                "gitlab",
                "acme/x",
                "--credential",
                "cli-gitlab",
                "--site",
                "https://a.test",
            ],
            "--site, --email, and --up-next-label apply to Jira",
        ),
        (
            &[
                "provider-connect",
                "gitlab",
                "no-namespace",
                "--credential",
                "cli-gitlab",
            ],
            "namespace/project",
        ),
        (
            &[
                "provider-connect",
                "gitlab",
                "acme/x",
                "--credential",
                "missing-ref",
            ],
            "credential reference 'missing-ref' was not found",
        ),
        (
            &["provider-connect", "jira", "OPS", "--account", "cli-gitlab"],
            "signs in to gitlab, not jira",
        ),
        (
            &[
                "provider-connect",
                "gitlab",
                "acme/x",
                "--account",
                "nobody",
            ],
            "no account named 'nobody'",
        ),
        (
            &[
                "provider-connect",
                "gitlab",
                "acme/x",
                "--credential",
                "cli-gitlab",
                "--checkout",
                "unknown",
            ],
            "no checkout matches",
        ),
    ];
    for (args, message) in failures {
        run(args)
            .assert()
            .failure()
            .stderr(predicate::str::contains(message));
    }
    assert_eq!(connection_records(home.path(), dir.path()).len(), 2);
    run(&["provider-connect", "gitlab", "acme/x"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--credential"));
}

#[test]
fn provider_connect_creates_a_jira_source_and_fills_site_and_email_from_its_account() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (site, requests) = fake_provider_api(r#"{"issues":[],"isLast":true}"#);
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_JIRA", "fixture-jira")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    run(&[
        "checkout",
        "register",
        project.path().to_str().unwrap(),
        "--alias",
        "linked",
    ])
    .assert()
    .success();
    run(&[
        "provider-connect",
        "jira",
        "APP",
        "--credential",
        "cli-jira",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("Jira needs --site"));
    let connect = [
        "provider-connect",
        "jira",
        "APP",
        "--credential",
        "cli-jira",
        "--site",
        site.as_str(),
        "--email",
        "dev@example.com",
        "--checkout",
        "linked",
        "--name",
        "App tracker",
    ];
    for _ in 0..2 {
        run(&connect)
            .assert()
            .success()
            .stdout(predicate::str::contains("as 'jira-app'"));
    }
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["name"], "App tracker");
    assert_eq!(records[0]["settings"]["base_url"], site.as_str());
    assert_eq!(records[0]["settings"]["email"], "dev@example.com");
    run(&["provider-ls", "jira-app"]).assert().success();
    // HS2-50WV61: the serverless CLI has no durable outbox, so neither the store's nor
    // the checkout's provider list advertises queued (write-behind) Jira edits.
    for listing in [
        &["providers", "--json"][..],
        &["providers", "--linked", "--json"],
    ] {
        let mut cmd = run(listing);
        if listing.contains(&"--linked") {
            cmd.current_dir(project.path());
        }
        let out = cmd.assert().success().get_output().stdout.clone();
        let descriptors: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let jira = descriptors
            .as_array()
            .unwrap()
            .iter()
            .find(|descriptor| descriptor["connection_id"] == "jira-app")
            .unwrap_or_else(|| panic!("{listing:?}: {descriptors}"));
        assert_eq!(jira["capabilities"]["write_behind"], false, "{listing:?}");
        assert_eq!(jira["capabilities"]["update"], true, "{listing:?}");
    }
    let request = requests.recv().unwrap();
    assert!(
        request.starts_with("POST /rest/api/3/search/jql "),
        "{request}"
    );
    assert!(request.contains("project = APP"), "{request}");
    // A reconnect without --name keeps the name; another source reuses the account.
    run(&connect[..connect.len() - 2]).assert().success();
    assert_eq!(
        connection_records(home.path(), dir.path())[0]["name"],
        "App tracker"
    );
    run(&["provider-connect", "jira", "OPS", "--account", "cli-jira"])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Connected Jira Cloud 'OPS' as 'jira-ops'",
        ));
    let records = connection_records(home.path(), dir.path());
    let ops = records
        .iter()
        .find(|record| record["locator"] == "OPS")
        .unwrap();
    assert_eq!(ops["settings"]["base_url"], site.as_str());
    assert_eq!(ops["settings"]["email"], "dev@example.com");
    assert_eq!(ops["settings"]["credential"]["secret"], "cli-jira");
    run(&[
        "provider-connect",
        "jira",
        "OPS",
        "--account",
        "cli-jira",
        "--api-base",
        "https://x.test",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("--api-base applies to GitLab"));
}

/// HS2-HP35HT: a `jira-sign-in` credential connects headlessly without an email, records
/// its site and cloud id, and reads through the (fake) Atlassian API gateway with a bearer
/// access token. The bundle is a synthetic persisted grant injected through the explicit
/// key override, so the test never touches the OS keychain or a real Atlassian app.
#[test]
fn hs2_hp35ht_provider_connect_uses_a_jira_sign_in_through_the_api_gateway() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (gateway, requests) = fake_provider_api(r#"{"issues":[],"isLast":true}"#);
    let cloud = "11111111-2222-3333-4444-555555555555";
    let site = "https://synthetic.atlassian.example";
    let bundle = serde_json::json!({
        "kind": "jira_oauth",
        "client_id": "synthetic-client-id",
        "redirect_uri": "https://hotsheet.example/callback",
        "auth_base": gateway.as_str(),
        "api_base": gateway.as_str(),
        "site": site,
        "cloud_id": cloud,
        "refresh_token": "synthetic-refresh",
        "access_token": "synthetic-access",
        "expires_at": 4_102_444_800_i64
    })
    .to_string();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_JIRA_OAUTH", &bundle)
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    run(&[
        "provider-connect",
        "jira",
        "APP",
        "--credential",
        "cli-jira-oauth",
        "--email",
        "dev@example.com",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains(
        "--email applies to pasted Jira API tokens",
    ));
    run(&[
        "provider-connect",
        "jira",
        "APP",
        "--credential",
        "cli-jira-oauth",
        "--site",
        "https://elsewhere.atlassian.example",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("run jira-sign-in --site"));
    for _ in 0..2 {
        run(&[
            "provider-connect",
            "jira",
            "APP",
            "--credential",
            "cli-jira-oauth",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("as 'jira-app'"));
    }
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    let settings = &records[0]["settings"];
    assert_eq!(settings["base_url"], site);
    assert_eq!(settings["cloud_id"], cloud);
    assert_eq!(settings["api_base"], gateway.as_str());
    assert!(settings.get("email").is_none(), "{settings}");
    assert!(!records[0].to_string().contains("synthetic-access"));
    run(&["provider-ls", "jira-app"]).assert().success();
    let request = requests.recv().unwrap();
    assert!(
        request.starts_with(&format!("POST /ex/jira/{cloud}/rest/api/3/search/jql ")),
        "{request}"
    );
    assert!(
        request
            .to_ascii_lowercase()
            .contains("authorization: bearer synthetic-access"),
        "{request}"
    );
}

/// HS2-HP35HT: without a registered app the headless sign-in names what to configure
/// instead of opening a half-configured flow.
#[test]
fn hs2_hp35ht_jira_sign_in_requires_a_registered_app() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_ATLASSIAN_CLIENT_ID")
        .env_remove("HOTSHEET_ATLASSIAN_REDIRECT_URI")
        .args(["jira-sign-in"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("HOTSHEET_ATLASSIAN_CLIENT_ID"));
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_ATLASSIAN_REDIRECT_URI")
        .args(["jira-sign-in", "--client-id", "synthetic-client-id"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--redirect-uri"));
}

/// HS2-TQJBTF: a `gitlab-sign-in` credential connects headlessly, records its instance's API
/// root and the OAuth mode, and reads the (fake) GitLab with a bearer access token. A
/// conflicting `--api-base` is refused, and reconnecting with a pasted token drops the OAuth
/// mode. The bundle is a synthetic persisted grant injected through the explicit key
/// override, so the test never touches the OS keychain or a real GitLab application.
#[test]
fn hs2_tqjbtf_provider_connect_uses_a_gitlab_sign_in_with_bearer() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (origin, requests) = fake_provider_api("[]");
    let api_base = format!("{origin}/api/v4");
    let bundle = serde_json::json!({
        "kind": "gitlab_oauth",
        "client_id": "synthetic-application-id",
        "redirect_uri": "https://hotsheet.example/callback",
        "instance": origin.as_str(),
        "api_base": api_base.as_str(),
        "username": "synthetic-user",
        "refresh_token": "synthetic-refresh",
        "access_token": "synthetic-access",
        "expires_at": 4_102_444_800_i64
    })
    .to_string();
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_GITLAB_OAUTH", &bundle)
            .env("HOTSHEET_API_KEY_CLI_GITLAB_PASTED", "glpat-synthetic")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    run(&[
        "provider-connect",
        "gitlab",
        "acme/app",
        "--credential",
        "cli-gitlab-oauth",
        "--api-base",
        "https://gitlab.com/api/v4",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("run gitlab-sign-in --instance"));
    for _ in 0..2 {
        run(&[
            "provider-connect",
            "gitlab",
            "acme/app",
            "--credential",
            "cli-gitlab-oauth",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("as 'gitlab-acme-app'"));
    }
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    let settings = &records[0]["settings"];
    assert_eq!(settings["api_base"], api_base.as_str());
    assert_eq!(settings["auth"], "oauth");
    assert!(!records[0].to_string().contains("synthetic-access"));
    run(&["provider-ls", "gitlab-acme-app"]).assert().success();
    let request = requests.recv().unwrap();
    assert!(
        request.starts_with("GET /api/v4/projects/acme%2Fapp/issues?"),
        "{request}"
    );
    let lower = request.to_ascii_lowercase();
    assert!(
        lower.contains("authorization: bearer synthetic-access"),
        "{request}"
    );
    assert!(!lower.contains("private-token"), "{request}");
    // Reconnecting the same source with a pasted token falls back to PRIVATE-TOKEN.
    run(&[
        "provider-connect",
        "gitlab",
        "acme/app",
        "--credential",
        "cli-gitlab-pasted",
        "--api-base",
        api_base.as_str(),
    ])
    .assert()
    .success();
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    assert!(records[0]["settings"].get("auth").is_none(), "{records:?}");
    while requests.try_recv().is_ok() {}
    run(&["provider-ls", "gitlab-acme-app"]).assert().success();
    let request = requests.recv().unwrap().to_ascii_lowercase();
    assert!(
        request.contains("private-token: glpat-synthetic"),
        "{request}"
    );
}

/// HS2-TQJBTF: without a registered application the headless sign-in names what to
/// configure, and a clear-text instance is refused before any URL is printed.
#[test]
fn hs2_tqjbtf_gitlab_sign_in_requires_a_registered_application() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_GITLAB_CLIENT_ID")
        .env_remove("HOTSHEET_GITLAB_REDIRECT_URI")
        .args(["gitlab-sign-in"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("HOTSHEET_GITLAB_CLIENT_ID"));
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .env_remove("HOTSHEET_GITLAB_REDIRECT_URI")
        .args(["gitlab-sign-in", "--client-id", "synthetic-application-id"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--redirect-uri"));
    hs(dir.path())
        .env("HOTSHEET_HOME", home.path())
        .args([
            "gitlab-sign-in",
            "--instance",
            "http://git.synthetic.example",
            "--client-id",
            "synthetic-application-id",
            "--redirect-uri",
            "https://hotsheet.example/callback",
        ])
        .assert()
        .failure()
        .stdout(predicate::str::contains("oauth/authorize").not())
        .stderr(predicate::str::contains("must be https"));
}

/// HS2-W95F5Z: the headless path sets a Jira source's Up Next label, keeps it across
/// repeated runs, and refuses an invalid one without writing. Synthetic project, site, and
/// credential only.
#[test]
fn hs2_w95f5z_provider_connect_sets_the_jira_up_next_label_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (site, _requests) = fake_provider_api(r#"{"issues":[],"isLast":true}"#);
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_JIRA", "fixture-jira")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    let base = [
        "provider-connect",
        "jira",
        "APP",
        "--credential",
        "cli-jira",
        "--site",
        site.as_str(),
        "--email",
        "dev@example.com",
    ];
    let label =
        || connection_records(home.path(), dir.path())[0]["settings"]["up_next_label"].clone();
    // Without the flag the default applies and nothing extra is stored.
    run(&base)
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Issues labeled 'up-next' are Up Next.",
        ));
    assert!(label().is_null());
    let with = |value: &'static str| {
        let mut args = base.to_vec();
        args.extend(["--up-next-label", value]);
        args
    };
    for _ in 0..2 {
        run(&with("ready-for-ai"))
            .assert()
            .success()
            .stdout(predicate::str::contains(
                "Issues labeled 'ready-for-ai' are Up Next.",
            ));
        assert_eq!(label(), "ready-for-ai");
    }
    // A repeated run without the flag keeps the chosen label.
    run(&base)
        .assert()
        .success()
        .stdout(predicate::str::contains("'ready-for-ai'"));
    assert_eq!(label(), "ready-for-ai");
    // Invalid labels, and the flag on GitLab, fail before anything is written.
    for bad in ["two words", "hotsheet-trash", ""] {
        run(&with(bad))
            .assert()
            .failure()
            .stderr(predicate::str::contains("Up Next label"));
    }
    run(&[
        "provider-connect",
        "gitlab",
        "acme/app",
        "--credential",
        "cli-jira",
        "--up-next-label",
        "queued",
    ])
    .assert()
    .failure()
    .stderr(predicate::str::contains("--up-next-label apply to Jira"));
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(records[0]["settings"]["up_next_label"], "ready-for-ai");
    // The source now advertises Up Next.
    let out = run(&["providers", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let descriptors: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let jira = descriptors
        .as_array()
        .unwrap()
        .iter()
        .find(|descriptor| descriptor["connection_id"] == "jira-app")
        .unwrap();
    assert_eq!(jira["capabilities"]["up_next"], true);
}

/// HS2-PQ4A2C: the headless path turns a source's `hs-group:<id>` labels on and off, keeps
/// the choice across repeated runs without the flag, and the source then reports groups.
/// Synthetic project, site, and credential only.
#[test]
fn hs2_pq4a2c_provider_connect_switches_group_labels_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let (site, _requests) = fake_provider_api(r#"{"issues":[],"isLast":true}"#);
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_JIRA", "fixture-jira")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    let base = [
        "provider-connect",
        "jira",
        "APP",
        "--credential",
        "cli-jira",
        "--site",
        site.as_str(),
        "--email",
        "dev@example.com",
    ];
    let switch =
        || connection_records(home.path(), dir.path())[0]["settings"]["group_labels"].clone();
    let groups = || {
        let out = run(&["providers", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone();
        let descriptors: serde_json::Value = serde_json::from_slice(&out).unwrap();
        descriptors
            .as_array()
            .unwrap()
            .iter()
            .find(|descriptor| descriptor["connection_id"] == "jira-app")
            .unwrap()["capabilities"]["groups"]
            .clone()
    };
    // Off by default, and nothing extra is stored.
    run(&base)
        .assert()
        .success()
        .stdout(predicate::str::contains("Groups: off"));
    assert!(switch().is_null());
    assert_eq!(groups(), false);
    let with = |value: &'static str| {
        let mut args = base.to_vec();
        args.extend(["--group-labels", value]);
        args
    };
    for _ in 0..2 {
        run(&with("on"))
            .assert()
            .success()
            .stdout(predicate::str::contains("Groups: hs-group:<id> labels"));
        assert_eq!(switch(), true);
    }
    // A repeated run without the flag keeps it on.
    run(&base)
        .assert()
        .success()
        .stdout(predicate::str::contains("Groups: hs-group:<id> labels"));
    assert_eq!(switch(), true);
    assert_eq!(groups(), true);
    run(&with("off")).assert().success();
    assert_eq!(switch(), false);
    assert_eq!(groups(), false);
    run(&with("maybe")).assert().failure();
    assert_eq!(switch(), false);
}

#[test]
fn doctor_reports_repository_size_for_the_checkout_or_the_store_alone() {
    let store = tempfile::tempdir().unwrap();
    let code = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let cli = |args: &[&str]| {
        let mut cmd = hs(store.path());
        cmd.env("HOTSHEET_HOME", home.path()).args(args);
        cmd
    };
    cli(&["init"]).assert().success();
    let project = code.path().to_str().unwrap();
    // Unregistered project: the store alone (or "not measured" outside a repository).
    let alone = cli(&["doctor", "--project", project]).assert().success();
    let alone = String::from_utf8_lossy(&alone.get_output().stdout).into_owned();
    assert!(
        alone.contains("of git objects in this store)")
            || alone.contains("Repository size: not measured"),
        "{alone}"
    );
    let status = hotsheet_ticketing::git::command_in(code.path())
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(status.success());
    cli(&["checkout", "register", project, "--alias", "sized"])
        .arg("--store")
        .arg(store.path())
        .assert()
        .success();
    cli(&["doctor", "--project", project])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Repository size: ok (checkout sized; `checkout repo-size` for details)",
        ))
        .stdout(predicate::str::contains("warning:").not());
}

#[test]
fn hs2_cv5nmc_explicit_regular_and_kind_only_correction_flow() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let slug = new_ticket(dir.path(), "Synthetic explicit kind");
    let body = "FEEDBACK NEEDED: implementation prerequisite, not a decision.";
    hs(dir.path())
        .args(["edit", &slug, "--note", body, "--note-kind", "regular"])
        .assert()
        .success();
    let providers = hs(dir.path())
        .args(["providers", "--json"])
        .assert()
        .success();
    let providers: serde_json::Value =
        serde_json::from_slice(&providers.get_output().stdout).unwrap();
    let connection = providers[0]["connection_id"].as_str().unwrap();
    let read = || {
        let out = hs(dir.path())
            .args(["provider-get", connection, &slug])
            .assert()
            .success();
        serde_json::from_slice::<serde_json::Value>(&out.get_output().stdout).unwrap()
    };
    let explicit = read();
    assert_eq!(explicit["feedback_needed"], false);
    assert_eq!(explicit["notes"][0]["kind"], "regular");
    assert_eq!(explicit["notes"][0]["kind_explicit"], true);
    hs(dir.path())
        .args(["edit", &slug, "--note", body])
        .assert()
        .success();
    let legacy = read();
    assert_eq!(legacy["feedback_needed"], true);
    let note = legacy["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "feedback_needed")
        .unwrap();
    let id = note["id"].as_str().unwrap();
    hs(dir.path())
        .args(["edit", &slug, "--edit-note", id, "--note-kind", "regular"])
        .assert()
        .success();
    let corrected = read();
    assert_eq!(corrected["feedback_needed"], false);
    let fixed = corrected["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == id)
        .unwrap();
    for field in ["id", "text", "created_at"] {
        assert_eq!(fixed[field], note[field]);
    }
    assert_ne!(
        fixed.get("feedback_request"),
        Some(&serde_json::json!(true))
    );
    hs(dir.path())
        .args(["edit", &slug, "--edit-note", id, "--note-kind", "regular"])
        .assert()
        .success();
    assert_eq!(read()["notes"], corrected["notes"]);
    hs(dir.path())
        .args([
            "edit",
            &slug,
            "--title",
            "must not write",
            "--edit-note",
            id,
            "--note-kind",
            "bogus",
        ])
        .assert()
        .failure();
    assert_eq!(read()["title"], "Synthetic explicit kind");
}

/// HS2-J4G9GB: `edit --edit-note --response-to` links an existing note idempotently, the
/// provider command matches it, an invalid link writes nothing, and the link can be cleared.
#[test]
fn hs2_j4g9gb_cli_links_relinks_and_clears_an_existing_note_response() {
    let dir = tempfile::tempdir().unwrap();
    hs(dir.path())
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let slug = new_ticket(dir.path(), "Synthetic response link");
    for (text, kind) in [
        (
            "FEEDBACK NEEDED: first synthetic question",
            "feedback_needed",
        ),
        (
            "FEEDBACK NEEDED: second synthetic question",
            "feedback_needed",
        ),
        ("Synthetic decision: option A", "regular"),
    ] {
        hs(dir.path())
            .args(["edit", &slug, "--note", text, "--note-kind", kind])
            .assert()
            .success();
    }
    let providers = hs(dir.path())
        .args(["providers", "--json"])
        .assert()
        .success();
    let providers: serde_json::Value =
        serde_json::from_slice(&providers.get_output().stdout).unwrap();
    let connection = providers[0]["connection_id"].as_str().unwrap().to_owned();
    assert_eq!(
        providers[0]["capabilities"]["note_response_link"], true,
        "{providers}"
    );
    let read = || {
        let out = hs(dir.path())
            .args(["provider-get", &connection, &slug])
            .assert()
            .success();
        serde_json::from_slice::<serde_json::Value>(&out.get_output().stdout).unwrap()
    };
    let initial = read();
    let id_of = |text: &str| {
        initial["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["text"] == text)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let first = id_of("FEEDBACK NEEDED: first synthetic question");
    let second = id_of("FEEDBACK NEEDED: second synthetic question");
    let decision = id_of("Synthetic decision: option A");
    let link_of = |ticket: &serde_json::Value| {
        ticket["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["id"] == decision.as_str())
            .unwrap()
            .get("response_to")
            .cloned()
    };

    hs(dir.path())
        .args([
            "edit",
            &slug,
            "--edit-note",
            &decision,
            "--response-to",
            &first,
        ])
        .assert()
        .success();
    let linked = read();
    assert_eq!(link_of(&linked), Some(serde_json::json!(first)));
    assert_eq!(linked["notes"].as_array().unwrap().len(), 3);
    // Already linked: idempotent.
    hs(dir.path())
        .args([
            "edit",
            &slug,
            "--edit-note",
            &decision,
            "--response-to",
            &first,
        ])
        .assert()
        .success();
    assert_eq!(read(), linked);
    let token = linked["concurrency_token"].as_str().unwrap().to_owned();
    // A provider edit cannot link a missing note or apply another change in the same request.
    hs(dir.path())
        .args([
            "provider-edit",
            &connection,
            &slug,
            "--title",
            "must not write",
            "--response-to",
            &second,
            "--expected-token",
            &token,
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains(
            "--response-to requires --note or --note-file",
        ));
    assert_eq!(read(), linked);

    // Relink through the provider command with the same optimistic token.
    hs(dir.path())
        .args([
            "provider-edit",
            &connection,
            &slug,
            "--edit-note",
            &decision,
            "--response-to",
            &second,
            "--expected-token",
            &token,
        ])
        .assert()
        .success();
    assert_eq!(link_of(&read()), Some(serde_json::json!(second)));
    // A stale token is refused and leaves the link alone.
    hs(dir.path())
        .args([
            "provider-edit",
            &connection,
            &slug,
            "--edit-note",
            &decision,
            "--response-to",
            &first,
            "--expected-token",
            &token,
        ])
        .assert()
        .failure();
    assert_eq!(link_of(&read()), Some(serde_json::json!(second)));
    // An invalid link (a request cannot answer another request) refuses the whole edit.
    hs(dir.path())
        .args([
            "edit",
            &slug,
            "--title",
            "must not write",
            "--edit-note",
            &first,
            "--response-to",
            &second,
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("requires a regular note"));
    assert_eq!(read()["title"], "Synthetic response link");
    // --clear-response-to needs --edit-note and conflicts with --response-to.
    hs(dir.path())
        .args(["edit", &slug, "--clear-response-to"])
        .assert()
        .failure();
    hs(dir.path())
        .args(["edit", &slug, "--response-to", &first])
        .assert()
        .failure()
        .stderr(predicate::str::contains("--response-to requires --note"));
    hs(dir.path())
        .args([
            "edit",
            &slug,
            "--edit-note",
            &decision,
            "--clear-response-to",
        ])
        .assert()
        .success();
    assert_eq!(link_of(&read()), None);
}

fn hs2_4j6v46_command(home: &Path, source: &Path, capability: bool) -> Command {
    for directory in [
        "user-home",
        "codex-home",
        "config",
        "data",
        "state",
        "cache",
        "tmp",
    ] {
        std::fs::create_dir_all(home.join(directory)).unwrap();
    }
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .timeout(std::time::Duration::from_secs(20))
        .current_dir(home)
        .env("HOME", home.join("user-home"))
        .env("CODEX_HOME", home.join("codex-home"))
        .env("XDG_CONFIG_HOME", home.join("config"))
        .env("XDG_DATA_HOME", home.join("data"))
        .env("XDG_STATE_HOME", home.join("state"))
        .env("XDG_CACHE_HOME", home.join("cache"))
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_CACHE_DIR", home.join("cache"))
        .env("TMPDIR", home.join("tmp"))
        .env("HOTSHEET_AI_TOOL_PROBES", "off")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_SERVER")
        .env_remove("HOTSHEET_SECRET")
        .env_remove("HOTSHEET_TERMINAL_ID")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID");
    if capability {
        command.arg("--test-fixture-capabilities");
    } else {
        command
            .args(["--test-fixture-credentials", "-C"])
            .arg(source)
            .args(["orchestration", "target"]);
    }
    command
}
fn hs2_4j6v46_capability(home: &Path) {
    let output = hs2_4j6v46_command(home, home, true).output().unwrap();
    assert!(output.status.success());
    let capability: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        capability["isolated_native_credentials"], true,
        "build owned debug CLI with explicit test-permission-vault feature"
    );
}
fn hs2_4j6v46_value(home: &Path, source: &Path, owner: &str, args: &[&str]) -> serde_json::Value {
    let output = hs2_4j6v46_command(home, source, false)
        .args(args)
        .args(["--project", owner])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
#[test]
fn hs2_4j6v46_actual_cli_provider_only_setup_and_orphan_cleanup_bypass_missing_corrupt_host_source()
{
    use hotsheet_ticketing::{
        ProviderConfigRegistry, ProviderConnection,
        checkouts::{CheckoutRegistry, TicketSource},
    };
    use serde_json::json;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("host-config");
    let project = root.path().join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&project).unwrap();
    hs2_4j6v46_capability(&home);
    let providers = ProviderConfigRegistry::new(source.join("providers.json"));
    providers
        .save(&[ProviderConnection {
            id: "synthetic".into(),
            provider: "github".into(),
            locator: "synthetic/repo".into(),
            name: None,
            default: false,
            disabled: false,
            settings: serde_json::Value::Null,
        }])
        .unwrap();
    let registry = CheckoutRegistry::new(home.join("checkouts.json"));
    let owner = registry
        .register_registered_sources(
            &providers,
            &project,
            None,
            None,
            vec![TicketSource {
                connection_id: "synthetic".into(),
                provider: "github".into(),
                locator: "synthetic/repo".into(),
            }],
            None,
        )
        .unwrap();
    let candidate = hs2_4j6v46_value(&home, &source, &owner.id, &["inspect", &owner.id]);
    assert_eq!(candidate["usable"], false);
    assert!(!home.join("orchestration-bindings.json").exists());
    assert!(!project.join(".hotsheet2/orchestration.json").exists());
    let id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let added = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &["add", "--target-id", id, "--label", "Synthetic"],
    );
    let before = std::fs::read(project.join(".hotsheet2/orchestration.json")).unwrap();
    hs2_4j6v46_command(&home, &source, false)
        .args([
            "add",
            "--project",
            &owner.id,
            "--target-id",
            id,
            "--label",
            "Synthetic",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("conflict"));
    assert_eq!(
        std::fs::read(project.join(".hotsheet2/orchestration.json")).unwrap(),
        before
    );
    let renamed = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "rename",
            id,
            "--expected-revision",
            added["revision"].as_str().unwrap(),
            "--label",
            "Renamed",
            "--expected-repository-identity",
            "https://repo.example.test/group/project",
        ],
    );
    assert_eq!(renamed["targets"][0]["target_id"], id);
    assert_eq!(renamed["targets"][0]["label"], "Renamed");
    assert_eq!(
        renamed["targets"][0]["expected_repository_identity"],
        "https://repo.example.test/group/project"
    );
    assert_ne!(renamed["revision"], added["revision"]);
    assert_eq!(
        hs2_4j6v46_value(&home, &source, &owner.id, &["list"]),
        renamed
    );
    let manifest = project.join(".hotsheet2/orchestration.json");
    let before = std::fs::read(&manifest).unwrap();
    hs2_4j6v46_command(&home, &source, false)
        .args([
            "rename",
            id,
            "--project",
            &owner.id,
            "--expected-revision",
            renamed["revision"].as_str().unwrap(),
            "--label",
            "Wrong",
            "--expected-repository-identity",
            "https://repo.example.test/other",
            "--clear-expected-repository-identity",
        ])
        .assert()
        .failure();
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
    let cleared = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "rename",
            id,
            "--expected-revision",
            renamed["revision"].as_str().unwrap(),
            "--label",
            "Renamed",
            "--clear-expected-repository-identity",
        ],
    );
    assert_eq!(cleared["targets"][0]["target_id"], id);
    assert_eq!(cleared["targets"][0]["label"], "Renamed");
    assert!(
        cleared["targets"][0]
            .get("expected_repository_identity")
            .is_none()
    );
    assert_ne!(cleared["revision"], renamed["revision"]);
    assert_eq!(
        hs2_4j6v46_value(&home, &source, &owner.id, &["list"]),
        cleared
    );
    let before = std::fs::read(&manifest).unwrap();
    hs2_4j6v46_command(&home, &source, false)
        .args([
            "rename",
            id,
            "--project",
            &owner.id,
            "--expected-revision",
            renamed["revision"].as_str().unwrap(),
            "--label",
            "Stale",
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("conflict"));
    assert_eq!(std::fs::read(&manifest).unwrap(), before);
    assert_eq!(
        hs2_4j6v46_value(
            &home,
            &source,
            &owner.id,
            &[
                "rename",
                id,
                "--expected-revision",
                cleared["revision"].as_str().unwrap(),
                "--label",
                "Renamed",
                "--clear-expected-repository-identity",
            ]
        ),
        cleared
    );
    let after_clear = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "rename",
            id,
            "--expected-revision",
            cleared["revision"].as_str().unwrap(),
            "--label",
            "After clear",
        ],
    );
    assert_eq!(after_clear["targets"][0]["target_id"], id);
    assert_eq!(after_clear["targets"][0]["label"], "After clear");
    assert!(
        after_clear["targets"][0]
            .get("expected_repository_identity")
            .is_none()
    );
    assert_ne!(after_clear["revision"], cleared["revision"]);
    let cleared = after_clear;
    assert!(!home.join("orchestration-bindings.json").exists());
    let destination = candidate["destination"].to_string();
    let bound = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "bind",
            id,
            "--expected-manifest-revision",
            cleared["revision"].as_str().unwrap(),
            "--expected-binding-revision",
            "0",
            "--destination",
            &destination,
        ],
    );
    assert_eq!(bound["usable"], true);
    assert_eq!(
        hs2_4j6v46_value(&home, &source, &owner.id, &["resolve", id])["usable"],
        true
    );
    assert_eq!(
        hs2_4j6v46_value(&home, &source, &owner.id, &["list"])["targets"][0]["target_id"],
        id
    );
    let removed = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "remove",
            id,
            "--expected-revision",
            cleared["revision"].as_str().unwrap(),
        ],
    );
    assert_eq!(removed["targets"][0]["state"], "removed");
    std::fs::write(registry.path(), b"corrupt registry").unwrap();
    std::fs::write(home.join("server-identity.json"), b"corrupt identity").unwrap();
    std::fs::remove_file(providers.path()).unwrap();
    std::fs::remove_dir_all(&source).unwrap();
    assert_eq!(
        hs2_4j6v46_value(&home, &source, &owner.id, &["list", "--target-id", id])["revision"],
        1
    );
    std::fs::write(&source, b"corrupt host source").unwrap();
    assert_eq!(
        hs2_4j6v46_value(
            &home,
            &source,
            &owner.id,
            &[
                "unbind",
                id,
                "--expected-binding-revision",
                "1",
                "--previous-destination",
                &destination
            ]
        )["revision"],
        2
    );
    assert_eq!(std::fs::read(&source).unwrap(), b"corrupt host source");
    assert_eq!(
        std::fs::read(home.join("server-identity.json")).unwrap(),
        b"corrupt identity"
    );
    assert_eq!(std::fs::read(registry.path()).unwrap(), b"corrupt registry");
    assert!(!source.join(".git").exists());
    assert!(!project.join(".git").exists());
    assert!(!home.join("test-native-credentials").exists());
    let wire = std::fs::read_to_string(home.join("orchestration-bindings.json")).unwrap();
    assert!(!wire.contains("credential"));
    assert!(!wire.contains(&home.to_string_lossy().to_string()));
    assert_eq!(removed["targets"][0]["target_id"], json!(id));
}
#[test]
fn hs2_4j6v46_cli_missing_host_config_is_actionable_without_creating_identity_or_sources() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("missing-host");
    hs2_4j6v46_capability(&home);
    hs2_4j6v46_command(&home, &source, false)
        .args(["list", "--project", "owner-0123456789ab"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("-C <existing-host-source>"));
    assert!(!source.exists());
    assert!(!home.join("server-identity.json").exists());
    assert!(!home.join("checkouts.json").exists());
}

/// HS2-SHH7WW: the actual CLI declares a target as another site of a project, lists
/// the project with its sites, separates it again, and writes manifest version 2 only
/// while a site is declared.
#[test]
fn hs2_shh7ww_actual_cli_declares_lists_and_separates_sites_of_one_project() {
    use hotsheet_ticketing::{
        ProviderConfigRegistry, ProviderConnection,
        checkouts::{CheckoutRegistry, TicketSource},
    };
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let source = root.path().join("host-config");
    let project = root.path().join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir(&source).unwrap();
    std::fs::create_dir(&project).unwrap();
    hs2_4j6v46_capability(&home);
    let providers = ProviderConfigRegistry::new(source.join("providers.json"));
    providers
        .save(&[ProviderConnection {
            id: "synthetic".into(),
            provider: "github".into(),
            locator: "synthetic/repo".into(),
            name: None,
            default: false,
            disabled: false,
            settings: serde_json::Value::Null,
        }])
        .unwrap();
    let owner = CheckoutRegistry::new(home.join("checkouts.json"))
        .register_registered_sources(
            &providers,
            &project,
            None,
            None,
            vec![TicketSource {
                connection_id: "synthetic".into(),
                provider: "github".into(),
                locator: "synthetic/repo".into(),
            }],
            None,
        )
        .unwrap();
    let version = || {
        let bytes = std::fs::read(project.join(".hotsheet2/orchestration.json")).unwrap();
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["schema_version"].clone()
    };
    let project_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let site_id = "01ARZ3NDEKTSV4RRFFQ69G5FAW";
    let added = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &["add", "--target-id", project_id, "--label", "Widgets"],
    );
    assert_eq!(version(), 1);
    let grouped = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "add",
            "--target-id",
            site_id,
            "--label",
            "Widgets on the build host",
            "--site-of",
            project_id,
            "--expected-revision",
            added["revision"].as_str().unwrap(),
        ],
    );
    assert_eq!(grouped["targets"][1]["site_of"], project_id);
    assert_eq!(version(), 2);
    let sites = hs2_4j6v46_value(&home, &source, &owner.id, &["sites"]);
    assert_eq!(sites["projects"][0]["project_id"], project_id);
    assert_eq!(sites["projects"][0]["sites"][1]["target_id"], site_id);
    assert_eq!(sites["projects"][0]["sites"][1]["project"], false);
    // HS2-D4G81Q: --capabilities reads each bound site's machine; neither is bound here,
    // so the view is the same and names no machine.
    // HS2-BVGWK6: the read passes the target gate, so an unidentified reader is refused
    // up front with the flags to pass, not with `invalid_request` for every site.
    hs2_4j6v46_command(&home, &source, false)
        .args(["sites", "--capabilities", "--project", &owner.id])
        .assert()
        .failure()
        .stderr(predicate::str::contains("needs an identified actor"))
        .stderr(predicate::str::contains("--actor-id"));
    // A role without an id identifies nobody either.
    hs2_4j6v46_command(&home, &source, false)
        .args(["sites", "--capabilities", "--project", &owner.id])
        .args(["--actor-role", "human"])
        .assert()
        .failure()
        .stderr(predicate::str::contains("needs an identified actor"));
    let read = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "sites",
            "--capabilities",
            "--actor-role",
            "human",
            "--actor-id",
            "maintainer",
        ],
    );
    assert_eq!(read, sites);
    // Removing the project while its site is active fails with the site's code.
    hs2_4j6v46_command(&home, &source, false)
        .args([
            "remove",
            project_id,
            "--project",
            &owner.id,
            "--expected-revision",
            grouped["revision"].as_str().unwrap(),
        ])
        .assert()
        .failure()
        .stderr(predicate::str::contains("site_project_has_sites"));
    let separated = hs2_4j6v46_value(
        &home,
        &source,
        &owner.id,
        &[
            "rename",
            site_id,
            "--label",
            "Widgets on the build host",
            "--clear-site-of",
            "--expected-revision",
            grouped["revision"].as_str().unwrap(),
        ],
    );
    assert!(separated["targets"][1].get("site_of").is_none());
    assert_eq!(version(), 1);
    let sites = hs2_4j6v46_value(&home, &source, &owner.id, &["sites"]);
    assert_eq!(sites["projects"].as_array().unwrap().len(), 2);
}

/// HS2-7QPJ05: the machine's provider configuration file under `home`, which the CLI
/// reads and writes, after the same migration as the CLI's own first resolve of `store`.
fn machine_providers(home: &std::path::Path, store: &std::path::Path) -> std::path::PathBuf {
    hotsheet_ticketing::ProviderConfigRegistry::for_store_in(home, store)
        .unwrap()
        .path()
        .to_path_buf()
}

/// HS2-ZTG8FD: the headless prune reads ticket status from the selected store and only
/// deletes an integrated branch whose ticket is closed; a rerun changes nothing.
#[test]
fn hs2_ztg8fd_merge_pending_prune_cli_uses_store_ticket_status() {
    fn git(dir: &Path, args: &[&str]) {
        let status = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let remote = root.path().join("remote.git");
    let project = root.path().join("project");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::create_dir_all(&remote).unwrap();
    hs(&store)
        .args(["init", "--prefix", "HS"])
        .assert()
        .success();
    let done = new_ticket(&store, "Integrated and completed");
    let open = new_ticket(&store, "Integrated but open");
    hs(&store)
        .args(["edit", &done, "--status", "completed"])
        .assert()
        .success();
    git(
        &remote,
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    git(
        root.path(),
        &["clone", "--quiet", remote.to_str().unwrap(), "project"],
    );
    std::fs::write(project.join("base.txt"), "base").unwrap();
    git(&project, &["add", "base.txt"]);
    git(&project, &["commit", "--quiet", "-m", "base"]);
    git(&project, &["push", "--quiet", "origin", "HEAD:main"]);
    for slug in [&done, &open] {
        std::fs::write(project.join(format!("{slug}.txt")), slug).unwrap();
        git(&project, &["add", "."]);
        git(&project, &["commit", "--quiet", "-m", slug]);
        git(
            &project,
            &[
                "push",
                "--quiet",
                "origin",
                &format!("HEAD:refs/heads/merge-pending/{slug}"),
            ],
        );
    }
    git(&project, &["push", "--quiet", "origin", "HEAD:main"]);
    let prune = |apply: bool| -> serde_json::Value {
        let mut cmd = hs(&store);
        cmd.args(["coordination", "--project"])
            .arg(&project)
            .arg("merge-pending-prune");
        if apply {
            cmd.arg("--apply");
        }
        let output = cmd.assert().success().get_output().stdout.clone();
        serde_json::from_slice(&output).unwrap()
    };
    let action = |report: &serde_json::Value, slug: &str| -> String {
        report["branches"]
            .as_array()
            .unwrap()
            .iter()
            .find(|branch| branch["slug"] == *slug)
            .map(|branch| branch["action"].as_str().unwrap().to_owned())
            .unwrap_or_else(|| "absent".into())
    };
    let dry = prune(false);
    assert_eq!(dry["shipping"], "origin/main");
    assert_eq!(action(&dry, &done), "would_delete");
    assert_eq!(action(&dry, &open), "kept");
    let applied = prune(true);
    assert_eq!(action(&applied, &done), "deleted");
    assert_eq!(action(&applied, &open), "kept");
    let rerun = prune(true);
    assert_eq!(action(&rerun, &done), "absent");
    assert_eq!(
        rerun["branches"][0]["reason"], "ticket_open",
        "the open ticket's integrated branch stays"
    );
}

/// HS2-R8ZH4K: the CLI refuses an AI completion whose slug-first commit is only local,
/// names the push to run, and completes once the commit is on `merge-pending/<SLUG>`;
/// `--no-commit` records the opt-out, and a human completion is never checked.
#[test]
fn hs2_r8zh4k_cli_ai_completion_requires_commits_on_the_remote() {
    fn git(dir: &Path, args: &[&str]) {
        let ok = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let store = root.path().join("store");
    let remote = root.path().join("remote.git");
    let code = root.path().join("code");
    for dir in [&home, &store, &remote] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let cli = || {
        let mut cmd = hs(&store);
        cmd.env("HOTSHEET_HOME", &home);
        cmd
    };
    cli().args(["init", "--prefix", "HS"]).assert().success();
    git(&remote, &["init", "--quiet", "--bare"]);
    git(
        root.path(),
        &["clone", "--quiet", remote.to_str().unwrap(), "code"],
    );
    std::fs::write(code.join("base.txt"), "base").unwrap();
    git(&code, &["add", "."]);
    git(&code, &["commit", "--quiet", "-m", "base"]);
    git(&code, &["push", "--quiet", "origin", "HEAD:main"]);
    cli()
        .args(["checkout", "register"])
        .arg(&code)
        .arg("--store")
        .arg(&store)
        .assert()
        .success();
    let slug = {
        let out = cli().args(["new", "--title", "Coded"]).assert().success();
        String::from_utf8(out.get_output().stdout.clone())
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_owned()
    };
    let complete = |extra: &[&str]| {
        let mut cmd = cli();
        cmd.args(["--actor-role", "ai", "--actor-id", "worker"])
            .args(["edit", &slug, "--status", "completed"])
            .args(["--note", "## Confidence\n80", "--note-confidence", "80"])
            .args(extra);
        cmd.assert()
    };
    complete(&[])
        .failure()
        .stderr(predicates::str::contains("commits_not_found"));
    std::fs::write(code.join("work.txt"), "work").unwrap();
    git(&code, &["add", "."]);
    git(&code, &["checkout", "--quiet", "-b", "worker-branch"]);
    git(
        &code,
        &["commit", "--quiet", "-m", &format!("{slug} the work")],
    );
    complete(&[])
        .failure()
        .stderr(predicates::str::contains("commit_not_on_remote"))
        .stderr(predicates::str::contains(format!(
            "git push origin worker-branch:merge-pending/{slug}"
        )));
    let shown = cli().args(["show", &slug]).assert().success();
    assert!(
        String::from_utf8_lossy(&shown.get_output().stdout).contains("not_started")
            || String::from_utf8_lossy(&shown.get_output().stdout).contains("Not Started"),
        "a refused completion changes nothing"
    );
    git(
        &code,
        &[
            "push",
            "--quiet",
            "origin",
            &format!("worker-branch:merge-pending/{slug}"),
        ],
    );
    complete(&[]).success();

    let docs = {
        let out = cli()
            .args(["new", "--title", "Decision"])
            .assert()
            .success();
        String::from_utf8(out.get_output().stdout.clone())
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_owned()
    };
    cli()
        .args(["--actor-role", "ai", "edit", &docs, "--status", "completed"])
        .args([
            "--note",
            "## Confidence\n90",
            "--note-confidence",
            "90",
            "--no-commit",
        ])
        .assert()
        .success();
    let shown = cli().args(["show", &docs]).assert().success();
    assert!(
        String::from_utf8_lossy(&shown.get_output().stdout).contains("no-commit opt-out"),
        "the opt-out is recorded in history"
    );
    let human = {
        let out = cli().args(["new", "--title", "Human"]).assert().success();
        String::from_utf8(out.get_output().stdout.clone())
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .to_owned()
    };
    cli()
        .args(["edit", &human, "--status", "completed"])
        .assert()
        .success();
}

/// HS2-50ZV9P: the merge driver called the way Git calls it for two additions of one
/// ticket (an empty base file). When each side carries notes, tags, blockers, follow-ups
/// and assignees the other lacks, the merged file keeps all of them in either order and
/// exits clean; two different bodies exit 1 with the body conflict marked.
#[test]
fn hs2_50zv9p_merge_driver_unions_two_diverged_additions_of_one_ticket() {
    use hotsheet_model::{ProjectTicketRef, parse_file, to_file_string};
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    hs(p).arg("init").assert().success();
    let slug = new_ticket(p, "added on two histories");
    let file = std::fs::read_dir(p.join("tickets"))
        .unwrap()
        .flat_map(|shard| std::fs::read_dir(shard.unwrap().path()).unwrap())
        .map(|entry| entry.unwrap().path())
        .find(|path| path.extension().is_some_and(|ext| ext == "md"))
        .unwrap();
    let created = parse_file(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let side = |n: u8, at: &str| {
        let mut t = created.clone();
        t.title = format!("title {n}");
        t.updated_at = hotsheet_model::Timestamp::new(at);
        t.tags = vec![format!("tag-{n}")];
        t.blocked_by = vec![hotsheet_model::Ulid::new()];
        t.follow_ups = vec![ProjectTicketRef {
            project_id: format!("project-{n}"),
            connection_id: "local".into(),
            native_id: hotsheet_model::Ulid::new().to_string(),
        }];
        t.assignees = vec![format!("person-{n}")];
        t
    };
    let older = side(1, "2026-08-19T02:00:00Z");
    let newer = side(2, "2026-08-19T03:00:00Z");
    // Each side's own note, added through the CLI's own serializer.
    let with_note = |t: &hotsheet_model::Ticket, text: &str| {
        let mut t = t.clone();
        t.notes.push(hotsheet_model::Note {
            id: hotsheet_model::Ulid::new(),
            kind: hotsheet_model::NoteKind::Regular,
            created_at: t.updated_at.clone(),
            edited_at: t.updated_at.clone(),
            summary: None,
            confidence: None,
            feedback_for: None,
            kind_explicit: false,
            feedback_request: false,
            response_to: None,
            ai_feedback: None,
            human_edited: false,
            actor: None,
            text: text.into(),
        });
        t
    };
    let older = with_note(&older, "only on the older side");
    let newer = with_note(&newer, "only on the newer side");
    let base = p.join("merge-base");
    std::fs::write(&base, "").unwrap();
    for (ours, theirs) in [(&older, &newer), (&newer, &older)] {
        let (ours_path, theirs_path) = (p.join("merge-ours"), p.join("merge-theirs"));
        std::fs::write(&ours_path, to_file_string(ours)).unwrap();
        std::fs::write(&theirs_path, to_file_string(theirs)).unwrap();
        hs(p)
            .args(["merge-driver"])
            .arg(&base)
            .arg(&ours_path)
            .arg(&theirs_path)
            .assert()
            .success();
        let merged = parse_file(&std::fs::read_to_string(&ours_path).unwrap()).unwrap();
        assert_eq!(merged.title, "title 2", "the newer scalar wins");
        for one in [&older, &newer] {
            for note in &one.notes {
                assert!(merged.notes.iter().any(|kept| kept.id == note.id), "{slug}");
            }
            assert!(merged.tags.contains(&one.tags[0]));
            assert!(merged.blocked_by.contains(&one.blocked_by[0]));
            assert!(merged.follow_ups.contains(&one.follow_ups[0]));
            assert!(merged.assignees.contains(&one.assignees[0]));
        }
    }

    // Two different bodies: exit 1, with only the body marked.
    let mut rewritten = newer.clone();
    rewritten.details = "rewritten on the newer side".into();
    let mut other = older.clone();
    other.details = "rewritten on the older side".into();
    let (ours_path, theirs_path) = (p.join("merge-ours"), p.join("merge-theirs"));
    std::fs::write(&ours_path, to_file_string(&other)).unwrap();
    std::fs::write(&theirs_path, to_file_string(&rewritten)).unwrap();
    hs(p)
        .args(["merge-driver"])
        .arg(&base)
        .arg(&ours_path)
        .arg(&theirs_path)
        .assert()
        .code(1);
    let conflicted = std::fs::read_to_string(&ours_path).unwrap();
    assert!(conflicted.contains("<<<<<<<"), "{conflicted}");
    assert!(conflicted.contains("rewritten on the newer side"));
    assert!(conflicted.contains("rewritten on the older side"));
    assert!(conflicted.contains("only on the older side"));
    assert!(conflicted.contains("only on the newer side"));
}

/// HS2-WWH6Q3: two clones each add a person to the committed `people.json` roster and
/// sync. The roster's semantic driver merges both adds instead of stopping the sync with a
/// conflict, so both people reach both clones. Clone B starts as a store registered before
/// the roster driver existed (no roster attribute or command); its sync adds the driver.
#[test]
fn hs2_wwh6q3_concurrent_roster_adds_merge_across_clones() {
    fn git(dir: &Path, args: &[&str]) -> bool {
        hotsheet_ticketing::git::command()
            .current_dir(dir)
            .args(args)
            .status()
            .unwrap()
            .success()
    }
    let bare = tempfile::tempdir().unwrap();
    assert!(git(bare.path(), &["init", "--bare", "--quiet"]));
    let bare_url = bare.path().to_str().unwrap();
    let a = tempfile::tempdir().unwrap();
    hs(a.path()).arg("init").assert().success();
    git(a.path(), &["config", "user.email", "a@example.com"]);
    git(a.path(), &["config", "user.name", "A"]);
    git(a.path(), &["remote", "add", "origin", bare_url]);
    hs(a.path())
        .args(["people", "add", "seed@example.com", "--name", "Seed"])
        .assert()
        .success();
    hs(a.path()).arg("sync").assert().success();

    let bwrap = tempfile::tempdir().unwrap();
    let b = bwrap.path().join("clone");
    assert!(git(
        bwrap.path(),
        &["clone", "--quiet", bare_url, b.to_str().unwrap()]
    ));
    git(&b, &["config", "user.email", "b@example.com"]);
    git(&b, &["config", "user.name", "B"]);
    // An older registration: no roster driver in config or info/attributes.
    git(
        &b,
        &["config", "--unset-all", "merge.hotsheet-roster.driver"],
    );
    let info = b.join(".git/info/attributes");
    if let Ok(text) = std::fs::read_to_string(&info) {
        let kept: String = text
            .lines()
            .filter(|line| !line.contains("hotsheet-roster") && !line.contains("HS2-WWH6Q3"))
            .map(|line| format!("{line}\n"))
            .collect();
        std::fs::write(&info, kept).unwrap();
    }

    hs(a.path())
        .args(["people", "add", "dana@example.com", "--name", "Dana"])
        .assert()
        .success();
    hs(&b)
        .args(["people", "add", "sam@example.com", "--name", "Sam"])
        .assert()
        .success();
    hs(a.path()).arg("sync").assert().success();
    hs(&b).arg("sync").assert().success();
    hs(a.path()).arg("sync").assert().success();
    for clone in [a.path(), b.as_path()] {
        let listed = hs(clone).args(["people", "list"]).assert().success();
        let out = String::from_utf8(listed.get_output().stdout.clone()).unwrap();
        for who in ["seed@example.com", "dana@example.com", "sam@example.com"] {
            assert!(
                out.contains(who),
                "{who} missing in {}: {out}",
                clone.display()
            );
        }
    }
    let info = std::fs::read_to_string(b.join(".git/info/attributes")).unwrap();
    assert!(info.contains("people.json merge=hotsheet-roster"), "{info}");
}

/// HS2-7WVW4B: `setup --refresh` for a project that is gone fails and writes nothing, so a
/// refresh racing the removal of a test fixture cannot recreate its directory.
#[test]
fn hs2_7wvw4b_a_refresh_never_recreates_a_removed_project() {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("tickets");
    std::fs::create_dir(&store).unwrap();
    hs(&store).arg("init").assert().success();
    let gone = root.path().join("project");
    hs(&store)
        .args(["setup", "--refresh", "--project"])
        .arg(&gone)
        .assert()
        .failure()
        .stderr(predicate::str::contains("no longer exists"));
    assert!(!gone.exists(), "the removed project must not be recreated");
}

/// HS2-J3N1TR: the headless half of the shared Jira/GitLab webhook setup is
/// idempotent, stores only a key reference and prints the remote steps.
#[test]
fn hs2_j3n1tr_provider_webhook_setup_records_a_key_reference_and_prints_steps() {
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let (origin, _requests) = fake_provider_api("[]");
    let api_base = format!("{origin}/api/v4");
    let run = |args: &[&str]| {
        let mut cmd = hs(dir.path());
        cmd.env("HOTSHEET_HOME", home.path())
            .env("HOTSHEET_API_KEY_CLI_J3N1TR_GITLAB", "fixture-gitlab")
            .env("HOTSHEET_API_KEY_CLI_J3N1TR_HOOK", "fixture-hook")
            .args(args);
        cmd
    };
    run(&["init"]).assert().success();
    run(&[
        "checkout",
        "register",
        project.path().to_str().unwrap(),
        "--alias",
        "linked",
    ])
    .assert()
    .success();
    run(&[
        "provider-connect",
        "gitlab",
        "acme/app",
        "--credential",
        "cli-j3n1tr-gitlab",
        "--api-base",
        api_base.as_str(),
        "--checkout",
        "linked",
    ])
    .assert()
    .success();
    for _ in 0..2 {
        run(&[
            "provider-webhook-setup",
            "gitlab-acme-app",
            "--secret-ref",
            "cli-j3n1tr-hook",
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "Configured GitLab webhook key reference for gitlab-acme-app.",
        ))
        .stdout(predicate::str::contains("/webhooks/gitlab/gitlab-acme-app"))
        .stdout(predicate::str::contains("cli-j3n1tr-hook"))
        .stdout(predicate::str::contains("fixture-hook").not());
    }
    let records = connection_records(home.path(), dir.path());
    assert_eq!(records.len(), 1, "{records:?}");
    assert_eq!(
        records[0]["settings"]["webhook"]["secret"],
        "cli-j3n1tr-hook"
    );
    assert_eq!(
        records[0]["settings"]["credential"]["secret"],
        "cli-j3n1tr-gitlab"
    );
    // The provider credential is never reused as the webhook key.
    run(&[
        "provider-webhook-setup",
        "gitlab-acme-app",
        "--secret-ref",
        "cli-j3n1tr-gitlab",
    ])
    .assert()
    .failure();
    run(&[
        "provider-webhook-setup",
        "unknown-source",
        "--secret-ref",
        "cli-j3n1tr-hook",
    ])
    .assert()
    .failure();
}
