//! HS2-PMWY37: real CLI coverage for the bundled providers' version inventory.

#[cfg(any(unix, windows))]
#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;

#[cfg(any(unix, windows))]
#[path = "../../test-support/first_launch.rs"]
mod first_launch;

#[cfg(any(unix, windows))]
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

#[cfg(any(unix, windows))]
#[test]
fn hs2_apv5x0_machine_inventory_leaves_linked_worklists_untouched() {
    use std::{fs, time::Duration};

    use assert_cmd::Command;
    use hotsheet_ticketing::{FsStore, StoreMetadata, worklist::CHECKOUT_WORKLIST};
    use serde_json::Value;

    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("checkout");
    let home = root.path().join("machine");
    for directory in [
        "checkout", "user", "tmp", "cache", "config", "data", "state",
    ] {
        fs::create_dir(root.path().join(directory)).unwrap();
    }
    let store =
        FsStore::init_git(root.path().join("source.hs2"), &StoreMetadata::new("SYN")).unwrap();
    hotsheet_cli::link_store(store.root(), &checkout).unwrap();
    let worklist = checkout.join(CHECKOUT_WORKLIST);
    let sentinel = "synthetic inventory worklist sentinel\n";
    fs::write(&worklist, sentinel).unwrap();

    let executable = first_launch::launched(workspace_bin::path("hotsheet-cli"), &["--version"]);
    let run = |args: &[&str]| {
        let mut command = Command::new(&executable);
        command.env_clear();
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        let output = command
            .current_dir(&checkout)
            .env(
                coverage_profile::ENV,
                coverage_profile::child_path(root.path().join("ai-inventory-%p-%m.profraw")),
            )
            .env("HOME", root.path().join("user"))
            .env("USERPROFILE", root.path().join("user"))
            .env("HOTSHEET_HOME", &home)
            .env("CODEX_HOME", root.path().join("codex"))
            .env("XDG_CACHE_HOME", root.path().join("cache"))
            .env("XDG_CONFIG_HOME", root.path().join("config"))
            .env("XDG_DATA_HOME", root.path().join("data"))
            .env("XDG_STATE_HOME", root.path().join("state"))
            .env("HOTSHEET_CACHE_DIR", root.path().join("cache"))
            .env("TMPDIR", root.path().join("tmp"))
            .env("TMP", root.path().join("tmp"))
            .env("TEMP", root.path().join("tmp"))
            .env("HOTSHEET_AI_TOOL_PROBES", "off")
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .args(args)
            .timeout(Duration::from_secs(20))
            .assert()
            .success();
        assert_eq!(fs::read_to_string(&worklist).unwrap(), sentinel, "{args:?}");
        assert!(!home.join("index").exists(), "{args:?}");
        output.get_output().stdout.clone()
    };

    for args in [["plugin", "list"].as_slice(), &["plugin", "info", "codex"]] {
        assert!(String::from_utf8(run(args)).unwrap().contains("codex"));
    }
    let json = |args: &[&str]| serde_json::from_slice::<Value>(&run(args)).unwrap();
    assert!(json(&["ai-tools", "--json"]).is_array());
    assert!(json(&["ai-tools", "--compatibility", "--json"])[0]["executables"].is_array());
    assert_eq!(
        json(&["ai-tools", "--catalog-diagnostics", "--json"])["status"],
        "probes_disabled"
    );
}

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
            .env(
                coverage_profile::ENV,
                coverage_profile::child_path(root.path().join("ai-diagnostics-%p-%m.profraw")),
            )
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

/// HS2-4PJNHM: the deterministic half of the AI CLI compatibility matrix. Each bundled
/// tool gets an accepted fixture whose help documents every declared launch, model, drive,
/// resume, catalog, usage, sign-in and session-push word, and an incompatible fixture
/// that drifts the way real releases do: a removed flag, a deprecated flag, a renamed
/// subcommand, and help that fails. The report must name each affected capability and
/// word, and keep the fixtures' own output private.
#[cfg(unix)]
#[test]
fn hs2_4pjnhm_flag_matrix_accepts_documented_clis_and_names_incompatible_words() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    use serde_json::Value;

    type Row = (String, String, Vec<String>);

    // `help` answers `--help`; `help_on_stderr` mirrors agy 1.5, which prints help on
    // stderr; `help_exit` makes the help command fail.
    struct Fixture {
        program: &'static str,
        version: &'static str,
        help: &'static str,
        help_on_stderr: bool,
        help_exit: u8,
    }

    fn fixture(program: &'static str, version: &'static str, help: &'static str) -> Fixture {
        Fixture {
            program,
            version,
            help,
            help_on_stderr: program == "agy",
            help_exit: 0,
        }
    }

    fn install(bin: &Path, fixture: &Fixture) {
        // PATH holds only the fixtures, so the script uses shell builtins alone.
        let help_file = bin.join(format!("{}.help", fixture.program));
        fs::write(
            &help_file,
            format!("synthetic-help-marker\n{}\n", fixture.help),
        )
        .unwrap();
        let stream = if fixture.help_on_stderr { " >&2" } else { "" };
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$1\" = --version ]; then echo '{version} synthetic-version-marker'; exit 0; fi\n\
             if [ \"$1\" = --help ]; then\n\
             while IFS= read -r line; do printf '%s\\n' \"$line\"{stream}; done < '{help}'\n\
             exit {code}\nfi\n\
             exit 64\n",
            version = fixture.version,
            help = help_file.display(),
            code = fixture.help_exit,
        );
        let path = bin.join(fixture.program);
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    const CLAUDE_HELP: &str = "Usage: claude [options]\n  -p, --print   Print\n  --input-format <f>\n  --output-format <f>\n  --model <m>\n  --effort <e>\nCommands:\n  auth   Manage authentication";
    const CODEX_HELP: &str = "Commands:\n  app-server  Run the app server\n  login       Sign in\nOptions:\n  -c, --config <key=value>\n          Override a configuration key.\n  -m, --model <MODEL>\n      --no-daemon\n          Run without the shared server";
    const CODEX_DRIFTED: &str = "Commands:\n  app-server  Run the app server\n  login       Sign in\nOptions:\n  -c, --config <key=value>\n          Deprecated. Override a legacy configuration key.\n  -m, --model <MODEL>";
    const OPENCODE_HELP: &str = "Commands:\n  opencode acp      Start the ACP server\n  opencode models   List models\nOptions:\n  -m, --model  Model\n      --port   Port";
    const OPENCODE_DRIFTED: &str = "Commands:\n  opencode agent    Start the agent server\n  opencode models   List models\nOptions:\n  -m, --model  Model\n      --port   Port";
    const AGY_HELP: &str = "  --conversation   Resume\n  --effort   Effort\n  -i   Interactive prompt\n  --model   Model\n  --output-format   Format\n  -p   Alias\n  --print   Print\n  models   List models";
    const AGY_DRIFTED: &str = "  --resume   Resume\n  --effort   Effort\n  -i   Interactive prompt\n  --model   Model\n  --output-format   Format\n  -p   Alias\n  --print   Print\n  models   List models";

    let accepted = [
        fixture("claude", "2.1.352 (Claude Code)", CLAUDE_HELP),
        fixture("codex", "codex-cli 0.179.0", CODEX_HELP),
        fixture("opencode", "2.4.1", OPENCODE_HELP),
        fixture("agy", "1.5.10", AGY_HELP),
    ];
    let incompatible = [
        Fixture {
            help_exit: 2,
            ..fixture("claude", "2.1.352 (Claude Code)", CLAUDE_HELP)
        },
        fixture("codex", "codex-cli 0.179.0", CODEX_DRIFTED),
        fixture("opencode", "2.4.1", OPENCODE_DRIFTED),
        fixture("agy", "1.5.10", AGY_DRIFTED),
    ];

    let report = |fixtures: &[Fixture]| -> Vec<Value> {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        let home = temp.path().join("home");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&home).unwrap();
        for fixture in fixtures {
            install(&bin, fixture);
        }
        let output = Command::new(workspace_bin::path("hotsheet-cli"))
            .env_clear()
            .env(
                coverage_profile::ENV,
                coverage_profile::child_path(temp.path().join("ai-flags-%p-%m.profraw")),
            )
            .env("PATH", &bin)
            .env("HOME", &home)
            .env("HOTSHEET_HOME", home.join(".hotsheet2"))
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .current_dir(temp.path())
            .args(["ai-tools", "--compatibility", "--json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let printed = String::from_utf8(output.stdout).unwrap();
        for forbidden in ["synthetic-help-marker", "synthetic-version-marker"] {
            assert!(
                !printed.contains(forbidden),
                "the report leaked {forbidden}"
            );
        }
        serde_json::from_str(&printed).unwrap()
    };
    let tool = |report: &[Value], id: &str| -> Value {
        report.iter().find(|row| row["tool"] == id).unwrap().clone()
    };
    let rows = |report: &[Value], id: &str| -> Vec<Row> {
        tool(report, id)["declared_flags"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let flagged = row["flagged"]
                    .as_array()
                    .map(|words| {
                        words
                            .iter()
                            .map(|word| word.as_str().unwrap().to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                (
                    row["capability"].as_str().unwrap().to_string(),
                    row["status"].as_str().unwrap().to_string(),
                    flagged,
                )
            })
            .collect()
    };
    let next_action = |report: &[Value], id: &str| -> String {
        tool(report, id)["next_action"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let row = |rows: &[Row], capability: &str| -> Row {
        rows.iter()
            .find(|row| row.0 == capability)
            .cloned()
            .unwrap_or_else(|| panic!("no {capability} row in {rows:?}"))
    };
    let flagged = |capability: &str, status: &str, words: &[&str]| -> Row {
        (
            capability.to_string(),
            status.to_string(),
            words.iter().map(|word| word.to_string()).collect(),
        )
    };

    let good = report(&accepted);
    for (id, capabilities) in [
        (
            "claude",
            &["launch_model", "launch_effort", "drive", "auth_status"][..],
        ),
        (
            "codex",
            &[
                "launch",
                "launch_model",
                "launch_effort",
                "drive",
                "auth_status",
            ],
        ),
        (
            "opencode",
            &["launch_model", "drive", "model_catalog", "session_push"],
        ),
        (
            "antigravity",
            &[
                "launch_prompt",
                "drive",
                "drive_model",
                "drive_resume",
                "model_catalog",
                "usage_query",
            ],
        ),
    ] {
        let observed = rows(&good, id);
        assert_eq!(
            observed
                .iter()
                .map(|row| row.0.as_str())
                .collect::<Vec<_>>(),
            capabilities,
            "{id}: {observed:?}"
        );
        for (capability, status, words) in &observed {
            assert_eq!(
                (status.as_str(), words.len()),
                ("documented", 0),
                "{id} {capability} {words:?}"
            );
        }
        assert!(
            !next_action(&good, id).contains("Update the plugin manifest"),
            "{id}: {}",
            next_action(&good, id)
        );
    }

    let bad = report(&incompatible);
    for (capability, status, words) in rows(&bad, "claude") {
        assert_eq!(
            (status.as_str(), words.len()),
            ("help_unavailable", 0),
            "{capability}"
        );
    }
    assert!(next_action(&bad, "claude").contains("gave no help to check drive"));
    let codex = rows(&bad, "codex");
    assert_eq!(
        row(&codex, "launch"),
        flagged("launch", "undocumented", &["--no-daemon"])
    );
    assert_eq!(
        row(&codex, "launch_effort"),
        flagged("launch_effort", "deprecated", &["--config"])
    );
    assert_eq!(row(&codex, "drive").1, "documented");
    assert!(
        next_action(&bad, "codex").starts_with(
            "Installed codex 0.179.0 does not document --no-daemon used by launch; marks --config used by launch_effort as deprecated."
        ),
        "{}",
        next_action(&bad, "codex")
    );
    let opencode = rows(&bad, "opencode");
    assert_eq!(
        row(&opencode, "drive"),
        flagged("drive", "undocumented", &["acp"])
    );
    assert_eq!(row(&opencode, "session_push").1, "documented");
    let agy = rows(&bad, "antigravity");
    assert_eq!(
        row(&agy, "drive_resume"),
        flagged("drive_resume", "undocumented", &["--conversation"])
    );
    assert_eq!(row(&agy, "drive_model").1, "documented");
    assert!(next_action(&bad, "antigravity").contains("--conversation used by drive_resume"));
}
