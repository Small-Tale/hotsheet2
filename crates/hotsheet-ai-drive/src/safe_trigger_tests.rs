//! The app-server launch home through the host's `SafeTrigger` (HS2-2KNVV0), moved with the
//! Codex home out of `hotsheet-aitools` (HS2-45SNE9).

use hotsheet_aitools::{TriggerOptions, prepare_trigger_with_home};

#[test]
fn hs2_2knvv0_trigger_pins_explicit_home_in_codex_and_claude_mcp_configs() {
    crate::install();
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let store = root.path().join("project.hs2");
    let codex_source = root.path().join("codex-source");
    let selected_home = root.path().join("selected-home");
    std::fs::create_dir(&project).unwrap();
    std::fs::create_dir(&codex_source).unwrap();
    hotsheet_ticketing::FsStore::init(&store, &hotsheet_ticketing::StoreMetadata::new("TST"))
        .unwrap();
    let git = hotsheet_ticketing::git::launch("git")
        .args(["init", "--quiet"])
        .current_dir(&store)
        .output()
        .unwrap();
    assert!(git.status.success());
    std::fs::write(
        project.join(".mcp.json"),
        r#"{"mcpServers":{"hotsheet":{"command":"hotsheet-mcp","args":[],"env":{}}}}"#,
    )
    .unwrap();

    for tool in ["codex", "claude"] {
        let trigger = prepare_trigger_with_home(
            &store,
            tool,
            TriggerOptions {
                project: Some(project.clone()),
                envs: vec![format!("HOTSHEET_HOME={}", selected_home.display())],
                journal_home: Some(root.path().join("wrong-journal-home")),
                source_tool_home: Some(codex_source.clone()),
                ..TriggerOptions::default()
            },
        )
        .unwrap();
        assert!(trigger.launch_env().iter().any(|(key, value)| {
            key == "HOTSHEET_HOME" && value == selected_home.to_str().unwrap()
        }));
        if tool == "codex" {
            let home = trigger
                .launch_env()
                .iter()
                .rev()
                .find_map(|(key, value)| (key == "CODEX_HOME").then_some(value))
                .unwrap();
            let config: toml::Value =
                std::fs::read_to_string(std::path::Path::new(home).join("config.toml"))
                    .unwrap()
                    .parse()
                    .unwrap();
            assert_eq!(
                config["mcp_servers"]["hotsheet"]["env"]["HOTSHEET_HOME"].as_str(),
                selected_home.to_str()
            );
            assert_eq!(
                config["mcp_servers"]["hotsheet"]["env"]["HOTSHEET_ACTOR_ID"].as_str(),
                Some("codex")
            );
        } else {
            let config: serde_json::Value =
                serde_json::from_slice(&std::fs::read(trigger.mcp_config().unwrap()).unwrap())
                    .unwrap();
            assert_eq!(
                config["mcpServers"]["hotsheet"]["env"]["HOTSHEET_HOME"].as_str(),
                selected_home.to_str()
            );
            assert_eq!(
                config["mcpServers"]["hotsheet"]["env"]["HOTSHEET_ACTOR_ID"].as_str(),
                Some("claude")
            );
        }
    }

    let trigger = prepare_trigger_with_home(
        &store,
        "codex",
        TriggerOptions {
            project: Some(project),
            journal_home: Some(selected_home.clone()),
            source_tool_home: Some(codex_source),
            ..TriggerOptions::default()
        },
    )
    .unwrap();
    assert!(trigger.launch_env().iter().any(|(key, value)| {
        key == "HOTSHEET_HOME" && value == selected_home.to_str().unwrap()
    }));
}
