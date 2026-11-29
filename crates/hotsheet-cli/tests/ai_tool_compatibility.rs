//! HS2-PMWY37: real CLI coverage for the bundled providers' version inventory.

#[cfg(unix)]
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

#[cfg(unix)]
#[test]
fn hs2_pmwy37_reports_resolved_version_and_keeps_user_state_out_of_probes() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    use serde_json::Value;

    fn executable(path: &Path, script: &str) {
        fs::write(path, script).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    let original_home = temp.path().join("original-home");
    let project = temp.path().join("synthetic-project");
    for directory in [&bin, &original_home, &project] {
        fs::create_dir(directory).unwrap();
    }
    let opencode = bin.join("opencode");
    for (release, status) in [
        ("2.4.1", "previously_verified"),
        ("2.10.0", "newer_than_verified"),
    ] {
        executable(
            &opencode,
            &format!(
                "#!/bin/sh\n\
                 test \"$1\" = --version || exit 10\n\
                 test -z \"$OPENAI_API_KEY\" || exit 11\n\
                 test -d \"$HOME\" && test -d \"$PWD\" || exit 12\n\
                 test \"$HOME\" -ef \"$PWD/home\" || exit 13\n\
                 test \"$CODEX_HOME\" = \"$HOME/.codex\" || exit 14\n\
                 echo \"opencode v{release} synthetic-account-label\"\n"
            ),
        );
        executable(
            &bin.join("claude"),
            "#!/bin/sh\necho 'synthetic-sensitive-output' >&2\nexit 17\n",
        );
        let output = Command::new(workspace_bin::path("hotsheet-cli"))
            .args(["ai-tools", "--compatibility", "--json"])
            .current_dir(&project)
            .env("PATH", &bin)
            .env("HOME", &original_home)
            .env("CODEX_HOME", &original_home)
            .env("OPENAI_API_KEY", "synthetic-inherited-key")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let printed = String::from_utf8(output.stdout).unwrap();
        for forbidden in [
            "synthetic-account-label",
            "synthetic-sensitive-output",
            "synthetic-inherited-key",
        ] {
            assert!(
                !printed.contains(forbidden),
                "probe output leaked {forbidden}"
            );
        }
        let rows: Vec<Value> = serde_json::from_str(&printed).unwrap();
        let by_tool = |tool: &str| rows.iter().find(|row| row["tool"] == tool).unwrap();
        let observed = by_tool("opencode");
        assert_eq!(observed["launch_status"], status, "report: {observed}");
        assert_eq!(observed["executables"].as_array().unwrap().len(), 1);
        assert_eq!(
            observed["executables"][0]["path"],
            opencode.to_str().unwrap()
        );
        assert_eq!(observed["executables"][0]["version"], release);
        assert_eq!(observed["drive"]["transport"], "acp");
        assert_eq!(observed["session_push"]["mechanism"], "opencode-http");
        assert_eq!(by_tool("claude")["executables"][0]["exit_code"], 17);
        assert_eq!(by_tool("codex")["executables"][0]["probe"], "missing");
        assert_eq!(fs::read_dir(&project).unwrap().count(), 0);
    }
}

#[cfg(unix)]
#[test]
fn hs2_yydtgs_reports_only_catalog_stages_and_keeps_existing_outputs() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;

    use serde_json::Value;

    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("synthetic-bin");
    let home = root.path().join("synthetic-user-home");
    fs::create_dir(&bin).unwrap();
    fs::create_dir(&home).unwrap();
    let program = bin.join("codex");
    let write = |model_reply: &str| {
        fs::write(
            &program,
            format!(
                r#"#!/bin/sh
if [ "$1" = --version ]; then
    printf '%s\n' 'codex-cli 0.172.0 private-version-marker'
    exit 0
fi
[ "$1" = app-server ] || exit 11
read -r init
printf '%s\n' '{{"id":1,"result":{{}}}}'
read -r initialized
read -r request
printf '%s\n' '{model_reply}'
while read -r message; do :; done
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    };
    let run = |args: &[&str], probes: &str| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env_clear()
            .env("PATH", &bin)
            .env("HOME", &home)
            .env("HOTSHEET_HOME", home.join(".hotsheet2"))
            .env("CODEX_HOME", home.join(".codex"))
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HOTSHEET_AI_TOOL_PROBES", probes)
            .env("OPENAI_API_KEY", "synthetic-key-marker")
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap()
    };
    let diagnostics = ["ai-tools", "--catalog-diagnostics", "--json"];
    let json = |out: std::process::Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };

    write(r#"{"id":2,"result":{"data":[{"model":"private-model-marker","isDefault":true}]}}"#);
    let report = json(run(&diagnostics, "on"));
    assert_eq!(report["status"], "measured");
    let stages = report["tools"][0]["stages"].as_array().unwrap();
    assert_eq!(report["tools"].as_array().unwrap().len(), 1);
    assert_eq!(report["tools"][0]["tool"], "codex");
    assert_eq!(report["tools"][0]["source"], "runtime");
    let names = stages
        .iter()
        .map(|stage| stage["stage"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        names,
        [
            "executable_version",
            "launch",
            "initialize",
            "model_list",
            "cleanup"
        ]
    );
    for stage in stages {
        assert_eq!(stage.as_object().unwrap().len(), 3);
        assert_eq!(stage["outcome"], "succeeded");
        assert!(stage["elapsed_ms"].as_u64().is_some());
    }
    let report_text = report.to_string();
    for forbidden in [
        "synthetic-bin",
        "synthetic-user-home",
        "synthetic-key-marker",
        "private-version-marker",
        "private-model-marker",
    ] {
        assert!(
            !report_text.contains(forbidden),
            "diagnostics exposed {forbidden}"
        );
    }
    let live = json(run(&["ai-tools", "--json"], "on"));
    assert!(live.is_array());
    assert!(live.to_string().contains("private-model-marker"));
    let compatibility = json(run(&["ai-tools", "--compatibility", "--json"], "off"));
    assert!(compatibility.is_array());
    assert!(compatibility[0].get("executables").is_some());
    assert!(
        !run(&["ai-tools", "--catalog-diagnostics"], "on")
            .status
            .success()
    );
    assert!(
        !run(
            &[
                "ai-tools",
                "--catalog-diagnostics",
                "--compatibility",
                "--json"
            ],
            "on"
        )
        .status
        .success()
    );

    write(r#"{"id":2,"result":{"other":"private-malformed-marker"}}"#);
    let fallback = json(run(&diagnostics, "on"));
    assert_eq!(fallback["tools"][0]["source"], "manifest");
    assert_eq!(
        fallback["tools"][0]["stages"][3]["outcome"],
        "protocol_error"
    );
    assert_eq!(fallback["tools"][0]["stages"][4]["outcome"], "succeeded");
    assert!(!fallback.to_string().contains("private-malformed-marker"));
    assert_eq!(
        json(run(&["ai-tools", "--json"], "on")),
        json(run(&["ai-tools", "--json"], "off"))
    );
    assert_eq!(
        json(run(&diagnostics, "off")),
        serde_json::json!({"status":"probes_disabled","tools":[]})
    );
}
