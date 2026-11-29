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
