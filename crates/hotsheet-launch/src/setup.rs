//! `hotsheet-cli setup <tool>` — a thin wrapper over the **core** setup impl
//! (`hotsheet_plugins::run_setup`, HS2-91). The one-shot writers (managed instruction
//! section, worklist skill, MCP-config entry) live in the core plugins crate so the CLI
//! (headless) and the server (`POST /setup/<tool>`) share one implementation. The CLI's
//! only extra job is to supply the project's **enabled-plugin** set (a `Settings` value the
//! server also reads) so `--detect` honors it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::Result;

pub use hotsheet_plugins::{RefreshReport, RemovalReport, SetupReport};

/// Compute the refresh result without migrating settings or writing setup artifacts.
pub fn plan_refresh_setup(
    store_path: &Path,
    project_dir: &Path,
) -> Result<hotsheet_plugins::setup::SetupPlan> {
    let enabled = enabled_plugin_ids(project_dir);
    Ok(hotsheet_plugins::setup::plan_refresh_setup_in(
        store_path,
        project_dir,
        enabled.as_ref(),
        &hotsheet_plugins::default_dirs(),
    )?)
}

/// Set up one named `tool`, or every detected (and enabled) tool when `detect` is set.
pub fn run_setup(
    store_path: &Path,
    project_dir: &Path,
    tool: Option<&str>,
    detect: bool,
) -> Result<Vec<SetupReport>> {
    run_setup_in(
        store_path,
        project_dir,
        tool,
        detect,
        &hotsheet_plugins::default_dirs(),
    )
}

/// [`run_setup`] with an explicit machine plugin search path. Tests pass their own (or no)
/// directory so they never read the process-wide machine home other test binaries share
/// (HS2-SDPD95).
pub fn run_setup_in(
    store_path: &Path,
    project_dir: &Path,
    tool: Option<&str>,
    detect: bool,
    plugin_dirs: &[PathBuf],
) -> Result<Vec<SetupReport>> {
    hotsheet_ticketing::Settings::with_legacy_stores(project_dir, [store_path])
        .migrate_existing()?;
    let enabled = enabled_plugin_ids(project_dir);
    Ok(hotsheet_plugins::run_setup_in(
        store_path,
        project_dir,
        tool,
        detect,
        enabled.as_ref(),
        plugin_dirs,
    )?)
}

/// Explicit native-profile terminal setup uses the same project migration and setup core,
/// while the selected profile owns its per-checkout MCP override (HS2-62M866).
pub fn run_setup_for_native_profile(
    store_path: &Path,
    project_dir: &Path,
    plugin: hotsheet_plugins::Plugin,
    profile_dir: &Path,
) -> Result<Vec<SetupReport>> {
    hotsheet_ticketing::Settings::with_legacy_stores(project_dir, [store_path])
        .migrate_existing()?;
    Ok(hotsheet_plugins::setup::run_setup_for_native_profile(
        store_path,
        project_dir,
        plugin,
        profile_dir,
    )?)
}

/// Migrate existing settings and refresh every detected or previously managed tool using
/// the same core writers as explicit setup and bootstrap. The report also lists what was
/// removed from tools the project disabled (HS2-CAM9J5).
pub fn refresh_setup(store_path: &Path, project_dir: &Path) -> Result<RefreshReport> {
    refresh_setup_in(store_path, project_dir, &hotsheet_plugins::default_dirs())
}

/// [`refresh_setup`] with an explicit machine plugin search path (HS2-SDPD95).
pub fn refresh_setup_in(
    store_path: &Path,
    project_dir: &Path,
    plugin_dirs: &[PathBuf],
) -> Result<RefreshReport> {
    let settings = hotsheet_ticketing::Settings::with_legacy_stores(project_dir, [store_path]);
    settings.migrate_existing()?;
    let enabled = enabled_plugin_ids(project_dir);
    Ok(hotsheet_plugins::refresh_setup_in(
        store_path,
        project_dir,
        enabled.as_ref(),
        plugin_dirs,
    )?)
}

/// What the project-open refresh did under the project's `ai_setup.refresh_on_open`
/// setting (HS2-K99RB5).
pub enum OnOpenRefresh {
    /// Automatic: the refresh ran.
    Applied(RefreshReport),
    /// Ask or Off: nothing was written. Under Ask, `changes` lists what the refresh would
    /// write or remove; under Off it is not planned and stays empty.
    Held {
        mode: hotsheet_ticketing::setup_refresh::RefreshOnOpen,
        changes: Vec<hotsheet_plugins::PlannedChange>,
    },
}

/// The project-open refresh the desktop and development bridges run (HS2-K99RB5): settings
/// migration as [`refresh_setup`], then the refresh only when the effective
/// `ai_setup.refresh_on_open` (this project on this machine, else every project on it)
/// is automatic. An explicit [`refresh_setup`] always applies; it is the headless Allow.
pub fn refresh_setup_on_open(store_path: &Path, project_dir: &Path) -> Result<OnOpenRefresh> {
    let settings = hotsheet_ticketing::Settings::with_legacy_stores(project_dir, [store_path]);
    settings.migrate_existing()?;
    let mode = settings.refresh_on_open()?;
    match mode {
        hotsheet_ticketing::setup_refresh::RefreshOnOpen::Automatic => Ok(OnOpenRefresh::Applied(
            refresh_setup(store_path, project_dir)?,
        )),
        hotsheet_ticketing::setup_refresh::RefreshOnOpen::Ask => Ok(OnOpenRefresh::Held {
            mode,
            changes: plan_refresh_setup(store_path, project_dir)?.changes,
        }),
        hotsheet_ticketing::setup_refresh::RefreshOnOpen::Off => Ok(OnOpenRefresh::Held {
            mode,
            changes: Vec::new(),
        }),
    }
}

/// The project's `enabled_plugins` shared setting as a set of ids: `None` when unset (no
/// restriction), `Some(empty)` for an explicit empty list (no tool enabled). Resolution is
/// shared with the server's project-open refresh through
/// [`hotsheet_plugins::enabled_plugins_from_setting`] (HS2-94, HS2-8B3VJP).
fn enabled_plugin_ids(project: &Path) -> Option<HashSet<String>> {
    use hotsheet_ticketing::{Scope, Settings};
    let value = Settings::for_project(project)
        .get("enabled_plugins", Scope::Shared)
        .ok()
        .flatten();
    hotsheet_plugins::enabled_plugins_from_setting(value.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hotsheet_ticketing::{FsStore, StoreMetadata};

    /// A temp dir that is both the store and the project.
    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
        std::fs::create_dir_all(dir.path().join(".git/info")).unwrap();
        std::fs::write(dir.path().join(".git/info/exclude"), "").unwrap();
        dir
    }

    /// Set up against the built-in plugins only. Never the shared machine plugin dir under
    /// the process-wide `HOTSHEET_HOME`: another test binary may be writing it (HS2-SDPD95).
    fn setup(
        store: &Path,
        project: &Path,
        tool: Option<&str>,
        detect: bool,
    ) -> Result<Vec<SetupReport>> {
        run_setup_in(store, project, tool, detect, &[])
    }

    fn read(dir: &Path, rel: &str) -> String {
        std::fs::read_to_string(dir.join(rel)).unwrap()
    }

    #[test]
    fn hs2_dvzxsd_setup_renders_sandbox_recovery_for_launched_agents() {
        for (tool, skill_path) in [
            ("claude", ".claude/skills/hotsheet/SKILL.md"),
            ("codex", ".agents/skills/hotsheet/SKILL.md"),
        ] {
            let d = project();
            setup(d.path(), d.path(), Some(tool), false).unwrap();
            let instructions = read(d.path(), "AGENTS.md");
            let skill = read(d.path(), skill_path);
            for guidance in [instructions, skill] {
                assert!(guidance.contains("Operation not permitted (os error 1)"));
                assert!(guidance.contains("hotsheet_*"));
                assert!(guidance.contains("EPERM"));
                assert!(guidance.contains("mach-port"));
                assert!(guidance.contains("unsandboxed"));
                assert!(guidance.contains("blocked"));
            }
        }
    }

    #[test]
    fn setup_claude_writes_canonical_guidance_native_import_and_integrations() {
        let d = project();
        let reports = setup(d.path(), d.path(), Some("claude"), false).unwrap();
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0].tool, "Claude Code");

        let claude_md = read(d.path(), "CLAUDE.md");
        assert!(claude_md.contains("<!-- BEGIN hotsheet:claude -->"));
        assert!(claude_md.contains("<!-- END hotsheet:claude -->"));
        assert!(claude_md.contains("@AGENTS.md"));
        assert!(!claude_md.contains("hotsheet-cli claim <slug> --worker <id>"));
        let agents_md = read(d.path(), "AGENTS.md");
        assert!(agents_md.contains("hotsheet-cli claim <slug> --worker <id>"));
        assert!(agents_md.contains("File follow-ups immediately, without asking"));
        assert!(agents_md.contains("Use repo-relative paths or `<repo-root>`"));
        assert!(agents_md.contains("`FEEDBACK NEEDED` is only"));
        // The default guidance must ticket direct-terminal work and carry testing, docs, and
        // commit-hygiene sections while leaving the push decision to each repo (HS2-3JMMAZ).
        assert!(agents_md.contains("Create tickets for features, bugs, refactors"));
        assert!(agents_md.contains("Cover each feature with isolated unit tests"));
        assert!(agents_md.contains("Update them in the same change"));
        assert!(agents_md.contains("one commit per ticket"));
        assert!(agents_md.contains("Push policy: `push-per-ticket`"));

        let skill = read(d.path(), ".claude/skills/hotsheet/SKILL.md");
        assert!(skill.contains("name: hotsheet"));
        assert!(skill.contains("not a stopping condition"));
        assert!(skill.contains("Priority is an important guidance signal"));
        assert!(skill.contains("Completion checklist"));
        assert!(skill.contains("attachment:filename"));
        assert!(skill.contains("FEEDBACK NEEDED is not deferred-work tracking"));
        assert!(skill.contains("Never copy a developer-specific"));
        assert!(skill.contains("--note-file -"));
        assert!(skill.contains("Activity is timeline history"));
        assert!(skill.contains("CLI rejects likely escaped line breaks"));
        assert!(skill.contains("--allow-literal-backslash-n"));

        let mcp: serde_json::Value = serde_json::from_str(&read(d.path(), ".mcp.json")).unwrap();
        let hs = &mcp["mcpServers"]["hotsheet"];
        assert_eq!(hs["command"], "hotsheet-mcp");
        // External AI clients identify every MCP mutation as the `ai` actor (HS2-28DM8B).
        assert_eq!(hs["env"]["HOTSHEET_ACTOR_ROLE"], "ai");
        let args: Vec<&str> = hs["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap())
            .collect();
        assert_eq!(args[0], "--project");
        assert_eq!(
            args[1],
            hotsheet_sync::paths::canonicalize(d.path())
                .unwrap()
                .to_string_lossy()
        );
    }

    #[test]
    fn setup_claude_registers_the_permission_hook_idempotently() {
        let d = project();
        // A user's shared settings stay untouched; local hooks are merge-preserved.
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        std::fs::write(
            d.path().join(".claude/settings.json"),
            r#"{"model":"opus"}"#,
        )
        .unwrap();
        std::fs::write(
            d.path().join(".claude/settings.local.json"),
            r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"my-own-hook"}]},{"matcher":"*","hooks":[{"type":"command","command":"old/hotsheet-cli permission-hook"}]}],"PermissionRequest":[{"matcher":"Bash","hooks":[{"type":"command","command":"my-own-request-hook"}]}],"PostToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"old/hotsheet-cli permission-hook"}]},{"matcher":"Bash","hooks":[{"type":"command","command":"my-post-hook"}]}],"PostToolUseFailure":[{"matcher":"*","hooks":[{"type":"command","command":"old/hotsheet-cli permission-hook"}]}]}}"#,
        )
        .unwrap();

        setup(d.path(), d.path(), Some("claude"), false).unwrap();
        setup(d.path(), d.path(), Some("claude"), false).unwrap(); // twice → no dupes

        assert_eq!(
            read(d.path(), ".claude/settings.json"),
            r#"{"model":"opus"}"#
        );
        let s: serde_json::Value =
            serde_json::from_str(&read(d.path(), ".claude/settings.local.json")).unwrap();
        let pre = s["hooks"]["PreToolUse"].as_array().unwrap();
        // The user's own hook survives; the headless fallback is registered once.
        assert!(
            pre.iter()
                .any(|e| e["hooks"][0]["command"] == "my-own-hook"),
            "user's hook kept"
        );
        let ours: Vec<_> = pre
            .iter()
            .filter(|e| {
                e["hooks"][0]["command"]
                    .as_str()
                    .is_some_and(|c| c.contains("permission-hook --agent claude"))
            })
            .collect();
        assert_eq!(ours.len(), 1, "exactly one Hot Sheet hook, no duplicates");
        assert_eq!(ours[0]["matcher"], "*");
        let permission_requests = s["hooks"]["PermissionRequest"].as_array().unwrap();
        assert!(
            permission_requests
                .iter()
                .any(|e| e["hooks"][0]["command"] == "my-own-request-hook"),
            "user PermissionRequest hooks must survive setup"
        );
        let ours: Vec<_> = permission_requests
            .iter()
            .filter(|e| {
                e["hooks"][0]["command"]
                    .as_str()
                    .is_some_and(|c| c.contains("permission-hook --agent claude"))
            })
            .collect();
        assert_eq!(ours.len(), 1, "one interactive permission hook");
        assert_eq!(ours[0]["matcher"], "*");
        assert_eq!(ours[0]["hooks"][0]["timeout"], 86_430);
        for event in ["PostToolUse", "PostToolUseFailure"] {
            let entries = s["hooks"][event].as_array().unwrap();
            let ours: Vec<_> = entries
                .iter()
                .filter(|entry| {
                    entry["hooks"][0]["command"]
                        .as_str()
                        .is_some_and(|command| command.contains("permission-hook --agent claude"))
                })
                .collect();
            assert_eq!(
                ours.len(),
                1,
                "exactly one question-resolution hook for {event}"
            );
            assert_eq!(ours[0]["matcher"], "AskUserQuestion");
        }
        assert!(
            s["hooks"]["PostToolUse"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["hooks"][0]["command"] == "my-post-hook"),
            "unrelated user post hooks survive setup"
        );
        // Codex declares its own native PermissionRequest hook in its own config.
        let d2 = project();
        let reports = setup(d2.path(), d2.path(), Some("codex"), false).unwrap();
        assert!(reports[0].wrote.iter().any(|w| w == ".codex/hooks.json"));
        let codex: serde_json::Value =
            serde_json::from_str(&read(d2.path(), ".codex/hooks.json")).unwrap();
        let requests = codex["hooks"]["PermissionRequest"].as_array().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["matcher"], ".*");
        assert!(
            requests[0]["hooks"][0]["command"]
                .as_str()
                .is_some_and(|command| command.contains("permission-hook --agent codex"))
        );
        assert_eq!(requests[0]["hooks"][0]["timeout"], 86_430);
        assert_eq!(codex["hooks"]["SessionStart"][0]["hooks"][0]["timeout"], 30);
        assert_eq!(codex["hooks"]["SessionEnd"][0]["hooks"][0]["timeout"], 3);
    }

    #[test]
    fn hs2_x0zsz8_setup_installs_subagent_hooks_once_and_doctor_finds_them_missing() {
        let d = project();
        let claude = hotsheet_plugins::builtin_plugins()
            .into_iter()
            .find(|plugin| plugin.manifest.id == "claude")
            .unwrap();
        // Never set up: nothing to report.
        assert_eq!(
            hotsheet_plugins::setup::missing_hook_events(d.path(), &claude),
            None
        );
        // A project set up before the subagent events existed, with a user's own hook.
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        std::fs::write(
            d.path().join(".claude/settings.local.json"),
            r#"{"hooks":{"PermissionRequest":[{"matcher":"*","hooks":[{"type":"command","command":"/old/hotsheet-cli permission-hook --agent claude"}]}],"SubagentStop":[{"hooks":[{"type":"command","command":"my-subagent-log"}]}]}}"#,
        )
        .unwrap();
        let missing = hotsheet_plugins::setup::missing_hook_events(d.path(), &claude).unwrap();
        for event in ["SubagentStart", "SubagentStop", "SessionStart"] {
            assert!(missing.iter().any(|m| m == event), "{event}: {missing:?}");
        }
        assert!(!missing.iter().any(|m| m == "PermissionRequest"));

        setup(d.path(), d.path(), Some("claude"), false).unwrap();
        setup(d.path(), d.path(), Some("claude"), false).unwrap();
        assert_eq!(
            hotsheet_plugins::setup::missing_hook_events(d.path(), &claude),
            Some(Vec::new())
        );
        let s: serde_json::Value =
            serde_json::from_str(&read(d.path(), ".claude/settings.local.json")).unwrap();
        for event in ["SubagentStart", "SubagentStop"] {
            let entries = s["hooks"][event].as_array().unwrap();
            let ours: Vec<_> = entries
                .iter()
                .filter(|entry| {
                    entry["hooks"][0]["command"]
                        .as_str()
                        .is_some_and(|c| c.contains("permission-hook --agent claude"))
                })
                .collect();
            assert_eq!(ours.len(), 1, "exactly one Hot Sheet {event} hook");
            assert!(
                ours[0].get("matcher").is_none(),
                "{event} matches every agent"
            );
            assert_eq!(ours[0]["hooks"][0]["timeout"], 5);
        }
        assert!(
            s["hooks"]["SubagentStop"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["hooks"][0]["command"] == "my-subagent-log"),
            "the user's own subagent hook survives"
        );
    }

    #[test]
    fn setup_codex_writes_agents_skill_and_toml_idempotently() {
        let d = project();
        std::fs::create_dir_all(d.path().join(".codex")).unwrap();
        std::fs::write(
            d.path().join(".codex/hooks.json"),
            r#"{"description":"user hooks","hooks":{"PermissionRequest":[{"matcher":"Bash","hooks":[{"type":"command","command":"my-policy"}]}]}}"#,
        )
        .unwrap();
        let custom_skill = d.path().join(".agents/skills/custom/SKILL.md");
        std::fs::create_dir_all(custom_skill.parent().unwrap()).unwrap();
        std::fs::write(&custom_skill, "user-authored custom skill\n").unwrap();
        let reports = setup(d.path(), d.path(), Some("codex"), false).unwrap();
        assert_eq!(reports[0].tool, "Codex CLI");

        let agents = read(d.path(), "AGENTS.md");
        assert!(agents.contains("<!-- BEGIN hotsheet:codex -->"));
        assert!(agents.contains("hotsheet-cli claim <slug> --worker <id>"));
        assert!(agents.contains("File follow-ups immediately, without asking"));
        assert!(agents.contains("Use repo-relative paths or `<repo-root>`"));
        assert!(agents.contains("`FEEDBACK NEEDED` is only"));
        // Same expanded default guidance reaches Codex's AGENTS.md block (HS2-3JMMAZ).
        assert!(agents.contains("Create tickets for features, bugs, refactors"));
        assert!(agents.contains("Cover each feature with isolated unit tests"));
        assert!(agents.contains("Push policy: `push-per-ticket`"));
        assert!(!d.path().join(".claude").exists());
        assert!(
            reports[0]
                .wrote
                .iter()
                .any(|w| w == ".agents/skills/hotsheet/SKILL.md")
        );

        let skill = read(d.path(), ".agents/skills/hotsheet/SKILL.md");
        assert!(skill.contains("Push policy: `push-per-ticket`"));
        assert!(!skill.contains("{{HOTSHEET_PUSH_POLICY}}"));
        assert!(skill.contains("name: hotsheet"));
        assert!(skill.contains("not a stopping condition"));
        assert_eq!(
            read(d.path(), ".agents/skills/custom/SKILL.md"),
            "user-authored custom skill\n"
        );

        let cfg: toml::Table = toml::from_str(&read(d.path(), ".codex/config.toml")).unwrap();
        let hs = cfg["mcp_servers"]["hotsheet"].as_table().unwrap();
        assert_eq!(hs["command"].as_str().unwrap(), "hotsheet-mcp");
        assert_eq!(
            hs["env"]["HOTSHEET_ACTOR_ROLE"].as_str(),
            Some("ai"),
            "codex MCP entry declares the ai actor (HS2-28DM8B)"
        );
        assert!(
            read(d.path(), ".git/info/exclude")
                .lines()
                .any(|line| line == "/.codex/config.toml")
        );
        assert!(
            read(d.path(), ".git/info/exclude")
                .lines()
                .any(|line| line == "/.codex/hooks.json")
        );
        let hooks: serde_json::Value =
            serde_json::from_str(&read(d.path(), ".codex/hooks.json")).unwrap();
        assert_eq!(hooks["description"], "user hooks");
        let requests = hooks["hooks"]["PermissionRequest"].as_array().unwrap();
        assert!(
            requests
                .iter()
                .any(|entry| entry["hooks"][0]["command"] == "my-policy")
        );
        assert_eq!(
            requests
                .iter()
                .filter(|entry| {
                    entry["hooks"][0]["command"]
                        .as_str()
                        .is_some_and(|command| command.contains("permission-hook --agent codex"))
                })
                .count(),
            1
        );

        setup(d.path(), d.path(), Some("codex"), false).unwrap();
        assert_eq!(read(d.path(), "AGENTS.md"), agents);
        assert_eq!(read(d.path(), ".agents/skills/hotsheet/SKILL.md"), skill);
        assert_eq!(
            read(d.path(), ".agents/skills/custom/SKILL.md"),
            "user-authored custom skill\n"
        );
    }

    #[test]
    fn setup_is_idempotent_and_preserves_user_content() {
        let d = project();
        std::fs::write(
            d.path().join("CLAUDE.md"),
            "# My project\n\nHand-written notes.\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join(".mcp.json"),
            r#"{"mcpServers":{"other":{"command":"x"}}}"#,
        )
        .unwrap();

        setup(d.path(), d.path(), Some("claude"), false).unwrap();
        setup(d.path(), d.path(), Some("claude"), false).unwrap(); // twice

        let claude_md = read(d.path(), "CLAUDE.md");
        assert!(claude_md.contains("# My project"), "user content kept");
        assert_eq!(
            claude_md.matches("<!-- BEGIN hotsheet:claude -->").count(),
            1
        );

        let mcp: serde_json::Value = serde_json::from_str(&read(d.path(), ".mcp.json")).unwrap();
        assert_eq!(
            mcp["mcpServers"]["other"]["command"], "x",
            "other server kept"
        );
        assert_eq!(mcp["mcpServers"]["hotsheet"]["command"], "hotsheet-mcp");
        assert!(
            !read(d.path(), ".git/info/exclude")
                .lines()
                .any(|line| line == "/.mcp.json"),
            "a mixed user-owned config stays visible to git"
        );
    }

    #[test]
    fn enabled_plugins_setting_gates_detect() {
        use hotsheet_ticketing::{Scope, Settings};
        let d = project();
        assert!(enabled_plugin_ids(d.path()).is_none());
        Settings::for_project(d.path())
            .set(
                "enabled_plugins",
                serde_json::json!(["claude"]),
                Scope::Shared,
            )
            .unwrap();
        let set = enabled_plugin_ids(d.path()).unwrap();
        assert!(set.contains("claude") && !set.contains("codex"));
        // An explicit empty list is authoritative: no tool is enabled (HS2-8B3VJP).
        Settings::for_project(d.path())
            .set("enabled_plugins", serde_json::json!([]), Scope::Shared)
            .unwrap();
        assert_eq!(enabled_plugin_ids(d.path()), Some(HashSet::new()));
        // A malformed value never restricts (and so never removes) anything.
        Settings::for_project(d.path())
            .set(
                "enabled_plugins",
                serde_json::json!("claude"),
                Scope::Shared,
            )
            .unwrap();
        assert!(enabled_plugin_ids(d.path()).is_none());
    }

    #[test]
    fn unknown_tool_errors() {
        let d = project();
        let err = setup(d.path(), d.path(), Some("nope"), false).unwrap_err();
        assert!(err.to_string().contains("unknown tool 'nope'"));
    }

    #[test]
    fn no_tool_and_no_detect_errors() {
        let d = project();
        let err = setup(d.path(), d.path(), None, false).unwrap_err();
        assert!(err.to_string().contains("detect"));
    }
}
