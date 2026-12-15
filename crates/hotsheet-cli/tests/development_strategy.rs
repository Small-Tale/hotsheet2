//! Headless project policy commands (HS2-BF79YX).

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::process::Command;

use hotsheet_ticketing::Settings;

fn run(project: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(workspace_bin::path("hotsheet-cli"))
        .arg("coordination")
        .arg("--project")
        .arg(project)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn hs2_kw2r9t_cli_configures_preserves_and_clears_the_ci_first_breaker() {
    let project = tempfile::tempdir().unwrap();
    let set = |flags: &[&str]| {
        let mut args = vec!["development-strategy-set", "--preset", "ci-first"];
        args.extend_from_slice(flags);
        run(project.path(), &args)
    };
    let configured = set(&[
        "--ci-first-max-red-batches",
        "3",
        "--ci-first-max-red-minutes",
        "60",
    ]);
    assert!(
        configured.status.success(),
        "{}",
        String::from_utf8_lossy(&configured.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&configured.stdout).unwrap();
    let expected = serde_json::json!({"max_red_batches": 3, "max_red_minutes": 60});
    assert_eq!(value["policy"]["ci_first_circuit_breaker"], expected);
    assert_eq!(value["effective"]["ci_first_circuit_breaker"], expected);
    assert!(!set(&["--ci-first-max-red-minutes", "0"]).status.success());
    let unchanged = set(&["--best-effort-budget-minutes", "8"]);
    assert!(unchanged.status.success());
    let unchanged: serde_json::Value = serde_json::from_slice(&unchanged.stdout).unwrap();
    assert_eq!(unchanged["policy"]["ci_first_circuit_breaker"], expected);
    let cleared = set(&["--clear-ci-first-circuit-breaker"]);
    assert!(cleared.status.success());
    let cleared: serde_json::Value = serde_json::from_slice(&cleared.stdout).unwrap();
    assert!(cleared["policy"].get("ci_first_circuit_breaker").is_none());
    assert!(
        cleared["effective"]
            .get("ci_first_circuit_breaker")
            .is_none()
    );
}

#[test]
fn hs2_bf79yx_cli_reads_validates_updates_and_resolves_shared_policy() {
    let project = tempfile::tempdir().unwrap();
    let project = project.path();
    let default = run(project, &["development-strategies"]);
    assert!(
        default.status.success(),
        "{}",
        String::from_utf8_lossy(&default.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&default.stdout).unwrap();
    assert_eq!(value["effective"]["preset"], "ticket-assured");
    assert_eq!(value["effective"]["integration"], "serial");
    assert_eq!(value["effective"]["source"], "unconfigured-project");
    assert_eq!(value["effective"]["local_gate"], "risk-selected");
    let refused = run(
        project,
        &["development-strategy-set", "--preset", "steady-main"],
    );
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("conflicts with project integration policy")
    );
    let settings = Settings::for_project(project);
    assert_eq!(
        hotsheet_cli::coordination::DevelopmentPolicy::read(&settings).unwrap(),
        Default::default()
    );
    let allowed = run(
        project,
        &[
            "strategy-allow",
            "--strategy",
            "ci-staged",
            "--reason",
            "synthetic staging",
        ],
    );
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let batch = run(
        project,
        &[
            "strategy-allow",
            "--strategy",
            "batch",
            "--reason",
            "reviewed existing batch policy",
        ],
    );
    assert!(
        batch.status.success(),
        "{}",
        String::from_utf8_lossy(&batch.stderr)
    );
    let batch_default = run(project, &["strategy-default", "--strategy", "batch"]);
    assert!(
        batch_default.status.success(),
        "{}",
        String::from_utf8_lossy(&batch_default.stderr)
    );
    let migrated = run(project, &["development-strategies"]);
    assert!(migrated.status.success());
    let migrated: serde_json::Value = serde_json::from_slice(&migrated.stdout).unwrap();
    assert_eq!(migrated["effective"]["source"], "unconfigured-project");
    assert_eq!(migrated["effective"]["integration"], "batch");
    assert_eq!(migrated["effective"]["local_gate"], "risk-selected");
    for preset in ["ci-first", "steady-main", "risk-guided", "ticket-assured"] {
        let saved = run(
            project,
            &[
                "development-strategy-set",
                "--preset",
                preset,
                "--green-main-goal-minutes",
                "420",
            ],
        );
        assert!(
            saved.status.success(),
            "{}",
            String::from_utf8_lossy(&saved.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&saved.stdout).unwrap();
        assert_eq!(value["effective"]["preset"], preset);
        assert_eq!(value["policy"]["green_main_goal_minutes"], 420);
        if preset == "ticket-assured" {
            assert_eq!(value["effective"]["integration"], "serial");
            assert_eq!(value["effective"]["local_gate"], "full-local");
        } else if preset == "ci-first" {
            // HS2-ZGS7JP: serial, best-effort local checks, and CI as the gate.
            assert_eq!(value["effective"]["integration"], "serial");
            assert_eq!(value["effective"]["local_gate"], "best-effort");
            assert_eq!(value["effective"]["local_budget_minutes"], 10);
            assert_eq!(value["effective"]["push_without_receipt"], true);
            assert_eq!(value["effective"]["require_green_main_sha"], false);
            assert_eq!(
                value["effective"]["attribute_red_ci_before_completion"],
                true
            );
            assert_eq!(value["presets"].as_array().unwrap().len(), 4);
        } else if preset == "steady-main" {
            assert_eq!(value["effective"]["integration"], "ci-staged");
            assert_eq!(value["effective"]["local_gate"], "targeted");
        } else {
            assert_eq!(value["effective"]["integration"], "ci-staged");
            assert_eq!(value["effective"]["local_gate"], "risk-selected");
        }
    }
    let resolved = run(
        project,
        &[
            "development-strategy-resolve",
            "--session",
            "steady-main",
            "--ticket",
            "risk-guided",
        ],
    );
    assert!(
        resolved.status.success(),
        "{}",
        String::from_utf8_lossy(&resolved.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&resolved.stdout).unwrap();
    assert_eq!(value["preset"], "risk-guided");
    assert_eq!(value["source"], "ticket");
    assert_eq!(value["integration"], "ci-staged");
    assert_eq!(value["require_green_main_sha"], true);
    assert_eq!(value["attribute_red_ci_before_completion"], true);
    let session_only = run(
        project,
        &["development-strategy-resolve", "--session", "steady-main"],
    );
    assert!(session_only.status.success());
    let session_only: serde_json::Value = serde_json::from_slice(&session_only.stdout).unwrap();
    assert_eq!(session_only["source"], "session");
    assert_eq!(session_only["preset"], "steady-main");
    assert_eq!(session_only["green_main_goal_minutes"], 420);
    let project_only = run(project, &["development-strategy-resolve"]);
    assert!(project_only.status.success());
    let project_only: serde_json::Value = serde_json::from_slice(&project_only.stdout).unwrap();
    assert_eq!(project_only["source"], "project");
    assert_eq!(project_only["preset"], "ticket-assured");
    assert_eq!(project_only["push_without_receipt"], false);

    // HS2-ZGS7JP: a configurable best-effort budget, then session and ticket precedence.
    let ci_first = run(
        project,
        &[
            "development-strategy-set",
            "--preset",
            "ci-first",
            "--best-effort-budget-minutes",
            "7",
        ],
    );
    assert!(
        ci_first.status.success(),
        "{}",
        String::from_utf8_lossy(&ci_first.stderr)
    );
    let ci_first: serde_json::Value = serde_json::from_slice(&ci_first.stdout).unwrap();
    assert_eq!(ci_first["policy"]["best_effort_budget_minutes"], 7);
    assert_eq!(ci_first["effective"]["local_budget_minutes"], 7);
    let invalid = run(
        project,
        &[
            "development-strategy-set",
            "--preset",
            "ci-first",
            "--best-effort-budget-minutes",
            "0",
        ],
    );
    assert!(!invalid.status.success());
    let session = run(
        project,
        &[
            "development-strategy-resolve",
            "--session",
            "ticket-assured",
        ],
    );
    let session: serde_json::Value = serde_json::from_slice(&session.stdout).unwrap();
    assert_eq!(session["source"], "session");
    assert_eq!(session["push_without_receipt"], false);
    let ticket = run(
        project,
        &[
            "development-strategy-resolve",
            "--session",
            "ticket-assured",
            "--ticket",
            "ci-first",
        ],
    );
    let ticket: serde_json::Value = serde_json::from_slice(&ticket.stdout).unwrap();
    assert_eq!(ticket["source"], "ticket");
    assert_eq!(ticket["local_gate"], "best-effort");
    assert_eq!(ticket["local_budget_minutes"], 7);
    assert_eq!(ticket["push_without_receipt"], true);
}

#[test]
fn hs2_arjnjv_headless_custom_policy_round_trip_precedence_and_rollback() {
    let project = tempfile::tempdir().unwrap();
    let project = project.path();
    let definition = project.join("strict.json");
    std::fs::write(
        &definition,
        r#"{"integration":"serial","local_gate":"full-local","minimum_tier":"T2","browser":true,"platform":true,"test_plan_timing":"before-work","ci_gate":"CI","red_ci_recovery":"attribute-and-retry"}"#,
    )
    .unwrap();
    let args = [
        "development-custom-set",
        "--name",
        "strict-review",
        "--file",
        definition.to_str().unwrap(),
        "--select-default",
    ];
    let missing_ci = run(project, &args);
    assert!(!missing_ci.status.success());
    assert!(String::from_utf8_lossy(&missing_ci.stderr).contains("ci.yml CI workflow"));
    std::fs::create_dir_all(project.join(".github/workflows")).unwrap();
    std::fs::write(
        project.join(".github/workflows/ci.yml"),
        "name: CI\non: push\n",
    )
    .unwrap();
    let missing_remote = run(project, &args);
    assert!(!missing_remote.status.success());
    assert!(String::from_utf8_lossy(&missing_remote.stderr).contains("origin remote"));
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args(["init", "-q"])
            .arg(project)
            .status()
            .unwrap()
            .success()
    );
    assert!(
        hotsheet_ticketing::git::launch("git")
            .args([
                "-C",
                project.to_str().unwrap(),
                "remote",
                "add",
                "origin",
                "https://example.invalid/synthetic.git"
            ])
            .status()
            .unwrap()
            .success()
    );
    let set = run(project, &args);
    assert!(
        set.status.success(),
        "{}",
        String::from_utf8_lossy(&set.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&set.stdout).unwrap();
    assert_eq!(report["policy"]["version"], 2);
    assert_eq!(report["effective"]["preset"], "strict-review");
    assert_eq!(report["effective"]["source"], "project");
    assert_eq!(report["effective"]["custom"]["minimum_tier"], "T2");
    let allowed = run(
        project,
        &[
            "strategy-allow",
            "--strategy",
            "ci-staged",
            "--reason",
            "synthetic staged policy",
        ],
    );
    assert!(
        allowed.status.success(),
        "{}",
        String::from_utf8_lossy(&allowed.stderr)
    );
    let staged_file = project.join("staged.json");
    std::fs::write(&staged_file,
        r#"{"integration":"ci-staged","local_gate":"targeted","minimum_tier":"T1","budget_minutes":5,"test_plan_timing":"before-handoff","ci_gate":"CI","staging_branch":"integration","red_ci_recovery":"fallback-to-serial"}"#,
    ).unwrap();
    let staged = run(
        project,
        &[
            "development-custom-set",
            "--name",
            "fast-staged",
            "--file",
            staged_file.to_str().unwrap(),
        ],
    );
    assert!(
        staged.status.success(),
        "scratch integration branch need not exist: {}",
        String::from_utf8_lossy(&staged.stderr)
    );
    let staged_override = run(
        project,
        &["development-strategy-resolve", "--ticket", "fast-staged"],
    );
    assert!(staged_override.status.success());
    let staged_override: serde_json::Value =
        serde_json::from_slice(&staged_override.stdout).unwrap();
    assert_eq!(staged_override["source"], "ticket");
    assert_eq!(staged_override["integration"], "ci-staged");
    assert_eq!(staged_override["custom"]["budget_minutes"], 5);
    assert_eq!(
        staged_override["custom"]["test_plan_timing"],
        "before-handoff"
    );
    assert_eq!(staged_override["custom"]["staging_branch"], "integration");
    assert_eq!(
        staged_override["custom"]["red_ci_recovery"],
        "fallback-to-serial"
    );
    let unsafe_file = project.join("unsafe.json");
    std::fs::write(
        &unsafe_file,
        r#"{"integration":"serial","local_gate":"targeted","minimum_tier":"T1","test_plan_timing":"before-handoff","ci_gate":"Skip","red_ci_recovery":"attribute-and-retry"}"#,
    )
    .unwrap();
    let unsafe_set = run(
        project,
        &[
            "development-custom-set",
            "--name",
            "unsafe",
            "--file",
            unsafe_file.to_str().unwrap(),
        ],
    );
    assert!(!unsafe_set.status.success());
    assert!(String::from_utf8_lossy(&unsafe_set.stderr).contains("connected CI gate"));
    let overridden = run(
        project,
        &[
            "development-strategy-resolve",
            "--session",
            "strict-review",
            "--ticket",
            "ticket-assured",
        ],
    );
    assert!(
        overridden.status.success(),
        "{}",
        String::from_utf8_lossy(&overridden.stderr)
    );
    let resolved: serde_json::Value = serde_json::from_slice(&overridden.stdout).unwrap();
    assert_eq!(resolved["preset"], "ticket-assured");
    assert_eq!(resolved["source"], "ticket");
    let custom_session = run(
        project,
        &["development-strategy-resolve", "--session", "strict-review"],
    );
    assert!(custom_session.status.success());
    let custom_session: serde_json::Value = serde_json::from_slice(&custom_session.stdout).unwrap();
    assert_eq!(custom_session["source"], "session");
    assert_eq!(custom_session["preset"], "strict-review");
    assert_eq!(custom_session["custom"]["minimum_tier"], "T2");
    assert_eq!(custom_session["custom"]["test_plan_timing"], "before-work");
    assert_eq!(custom_session["custom"]["browser"], true);
    assert_eq!(custom_session["custom"]["platform"], true);
    let restored = run(
        project,
        &["development-strategy-set", "--preset", "ticket-assured"],
    );
    assert!(
        restored.status.success(),
        "{}",
        String::from_utf8_lossy(&restored.stderr)
    );
    let restored: serde_json::Value = serde_json::from_slice(&restored.stdout).unwrap();
    assert_eq!(
        restored["policy"]["default_custom"],
        serde_json::Value::Null
    );
    assert_eq!(restored["effective"]["preset"], "ticket-assured");
    assert_eq!(
        restored["policy"]["custom"]["strict-review"]["ci_gate"],
        "CI"
    );
    let re_resolved = run(project, &["development-strategy-resolve"]);
    assert!(re_resolved.status.success());
    let re_resolved: serde_json::Value = serde_json::from_slice(&re_resolved.stdout).unwrap();
    assert_eq!(re_resolved["source"], "project");
    assert_eq!(re_resolved["preset"], "ticket-assured");
    let explicit_ticket = run(
        project,
        &["development-strategy-resolve", "--ticket", "strict-review"],
    );
    assert!(explicit_ticket.status.success());
    let explicit_ticket: serde_json::Value =
        serde_json::from_slice(&explicit_ticket.stdout).unwrap();
    assert_eq!(explicit_ticket["source"], "ticket");
    assert_eq!(explicit_ticket["preset"], "strict-review");
}

#[test]
fn hs2_0h90r3_a_conflicting_integrator_strategy_names_the_development_flag() {
    let project = tempfile::tempdir().unwrap();
    let project = project.path();
    assert!(
        hotsheet_ticketing::git::command_in(project)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    for args in [
        &[
            "strategy-allow",
            "--strategy",
            "ci-staged",
            "--reason",
            "synthetic staging",
        ][..],
        &["development-strategy-set", "--preset", "ci-first"][..],
    ] {
        let out = run(project, args);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let refused = run(
        project,
        &[
            "register",
            "--id",
            "synthetic-integrator",
            "--session",
            "synthetic-session",
            "--role",
            "integrator",
            "--strategy",
            "ci-staged",
            "--all-participants-upgraded",
        ],
    );
    assert!(!refused.status.success());
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(
        message.contains(
            "explicit integration strategy ci-staged conflicts with development strategy \
             ci-first, which integrates with serial; pass --development-strategy steady-main \
             or --development-strategy risk-guided instead of --strategy, or omit --strategy"
        ),
        "{message}"
    );
}
