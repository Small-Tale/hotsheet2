use std::process::Command;

use hotsheet_ticketing::checkouts::CheckoutRegistry;
use hotsheet_ticketing::orchestration::{
    DispatchMode, NewRun, RunRegistry, RunTarget, RunTicket, Transaction,
};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::Value;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

struct FixtureClock;

impl hotsheet_ticketing::Clock for FixtureClock {
    fn now_ms(&self) -> u64 {
        1
    }
}

struct FixtureIds;

impl hotsheet_ticketing::Rng for FixtureIds {
    fn next_u128(&mut self) -> u128 {
        1
    }
}

#[test]
fn hs2_a7qxh9_cli_reports_run_journal_failure_on_stderr_only() {
    const REASON: &str = "synthetic-pause-context";
    for (filter, warned) in [(None, true), (Some("error"), false)] {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("home");
        let project = root.path().join("project");
        let store = root.path().join("store");
        std::fs::create_dir_all(&project).unwrap();
        FsStore::init_git(&store, &StoreMetadata::new("SYN")).unwrap();
        let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&project, None, None, vec![store.clone()])
            .unwrap();
        let runs = RunRegistry::new(&home);
        let (run, _) = runs
            .begin(
                &checkout.id,
                NewRun {
                    operation_id: "synthetic-operation".into(),
                    ticket: RunTicket {
                        connection_id: "synthetic-owner-store".into(),
                        native_id: "SYN-OWNER".into(),
                    },
                    target: RunTarget {
                        target_id: "01ARZ3NDEKTSV4RRFFQ69G5FA1".into(),
                        connection_id: "synthetic-target-store".into(),
                        native_id: "SYN-TARGET".into(),
                    },
                    mode: DispatchMode::Dispatcher,
                    worker_id: None,
                },
                Some("synthetic-worker".into()),
                &mut Transaction {
                    clock: &FixtureClock,
                    rng: &mut FixtureIds,
                },
            )
            .unwrap();
        std::fs::write(home.join("orchestration-run-events"), b"unavailable").unwrap();

        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        command
            .env("HOTSHEET_HOME", &home)
            .env_remove("RUST_LOG")
            .arg("-C")
            .arg(&store)
            .args([
                "--actor-role",
                "human",
                "--actor-id",
                "synthetic-worker",
                "orchestration",
                "run",
                "--project",
                &checkout.id,
                "pause",
                &run.run_id,
                "--reason",
                REASON,
            ]);
        if let Some(filter) = filter {
            command.env("RUST_LOG", filter);
        }
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{stderr}");
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(response["run_id"], run.run_id);
        assert_eq!(response["paused"]["reason"], REASON);
        assert!(
            runs.get(&checkout.id, &run.run_id)
                .unwrap()
                .paused
                .is_some()
        );
        assert_eq!(
            stderr.contains("run event journal entry not written"),
            warned,
            "{stderr}"
        );
        if warned {
            for expected in [
                "operation=\"run_event_record\"",
                "event=Paused",
                "error=\"storage_unavailable\"",
                "failures=1",
                &checkout.id,
                &run.run_id,
            ] {
                assert!(stderr.contains(expected), "{expected}: {stderr}");
            }
        }
        assert!(!stderr.contains(REASON), "{stderr}");
        assert!(!stderr.contains(root.path().to_str().unwrap()), "{stderr}");
    }
}
