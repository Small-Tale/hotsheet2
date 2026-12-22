//! HS2-0VVX4W: headless setup installs and reuses a durable hook CLI.
//!
//! Every case drives the real CLI binary against an isolated machine home, project and store.
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = std::env::consts::EXE_SUFFIX;

struct Fixture {
    root: tempfile::TempDir,
    store: PathBuf,
    project: PathBuf,
    home: PathBuf,
    /// `PATH` with a stand-in `codex` first, so tool detection never depends on the host
    /// (HS2-0VVX4W: CI runners have no Codex installed; a developer Mac usually does).
    path: std::ffi::OsString,
}

fn fixture(enabled: &str) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let store = root.path().join("store");
    let project = root.path().join("project");
    let home = root.path().join("home");
    let tools = root.path().join("tools");
    for path in [&store, &project, &home, &tools] {
        std::fs::create_dir_all(path).unwrap();
    }
    std::fs::write(
        tools.join(format!("codex{EXE}")),
        "fake executable for detection",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tools.join("codex"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    let path = std::env::join_paths(std::iter::once(tools).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    std::fs::create_dir_all(project.join(".git/info")).unwrap();
    std::fs::write(project.join(".git/info/exclude"), "").unwrap();
    std::fs::write(
        project.join("hotsheet-settings.json"),
        format!(r#"{{"enabled_plugins":{enabled}}}"#),
    )
    .unwrap();
    let fixture = Fixture {
        root,
        path,
        store,
        project,
        home,
    };
    let init = fixture
        .command(&workspace_bin::path("hotsheet-cli"))
        .args(["init", "--prefix", "HS"])
        .output()
        .unwrap();
    assert!(init.status.success(), "{init:?}");
    fixture
}

impl Fixture {
    fn command(&self, cli: &Path) -> Command {
        let mut command = Command::new(cli);
        command
            .env("HOTSHEET_HOME", &self.home)
            .env("PATH", &self.path)
            .env_remove("HOTSHEET_HOOK_CLI_BIN")
            .env_remove("HOTSHEET_LOCAL_HOST_SNAPSHOT")
            .env_remove("HOTSHEET_PROJECT")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_TERMINAL_ID")
            .arg("-C")
            .arg(&self.store);
        command
    }

    fn setup(&self, cli: &Path, args: &[&str]) -> std::process::Output {
        let output = self
            .command(cli)
            .arg("setup")
            .args(args)
            .arg("--project")
            .arg(&self.project)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        output
    }

    fn hooks(&self) -> Vec<u8> {
        std::fs::read(self.project.join(".codex/hooks.json")).unwrap()
    }

    fn namespace(&self) -> PathBuf {
        self.home.join("bin").join("hook-cli-v1")
    }
}

/// Every generated hook command's executable.
fn hook_executables(hooks: &[u8]) -> Vec<String> {
    let hooks: serde_json::Value = serde_json::from_slice(hooks).unwrap();
    let mut executables = Vec::new();
    for groups in hooks["hooks"].as_object().unwrap().values() {
        for group in groups.as_array().unwrap() {
            for hook in group["hooks"].as_array().unwrap() {
                let command = hook["command"].as_str().unwrap();
                // Paths in fixtures contain no spaces; the arguments follow the executable.
                executables.push(command.split(' ').next().unwrap().to_string());
            }
        }
    }
    assert!(!executables.is_empty());
    executables
}

fn digest(path: &Path) -> String {
    format!("{:x}", Sha256::digest(std::fs::read(path).unwrap()))
}

fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn would_change_hooks(fixture: &Fixture) -> bool {
    let output = fixture.setup(
        &workspace_bin::path("hotsheet-cli"),
        &["--diagnose", "--tool", "codex", "--json"],
    );
    let diagnosis: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    diagnosis["would_change"]
        .as_array()
        .unwrap()
        .iter()
        .any(|change| {
            change["path"]
                .as_str()
                .is_some_and(|path| path.ends_with(".codex/hooks.json"))
        })
}

#[test]
fn hs2_0vvx4w_headless_setup_installs_once_and_repeats_byte_identically() {
    let cli = workspace_bin::path("hotsheet-cli");
    let f = fixture(r#"["codex"]"#);
    // Diagnosis predicts the hook but installs nothing.
    assert!(would_change_hooks(&f));
    assert!(!f.home.join("bin").exists());

    f.setup(&cli, &["codex"]);
    let installed = f
        .namespace()
        .join(digest(&cli))
        .join(format!("hotsheet-cli{EXE}"));
    let hooks = f.hooks();
    for executable in hook_executables(&hooks) {
        assert_eq!(Path::new(&executable), installed);
    }
    assert_eq!(digest(&installed), digest(&cli));
    let before = std::fs::metadata(&installed).unwrap();
    let files = listing(&f.namespace());

    // Setup, refresh and diagnosis are idempotent: same config bytes, same file, no writes.
    f.setup(&cli, &["codex"]);
    f.setup(&cli, &["--refresh"]);
    assert!(!would_change_hooks(&f));
    assert_eq!(f.hooks(), hooks);
    assert_eq!(listing(&f.namespace()), files);
    let after = std::fs::metadata(&installed).unwrap();
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(before.ino(), after.ino());
    }
}

/// The desktop bridge's project-open refresh runs `setup --refresh --on-open` through the same
/// CLI workflow; under the default automatic mode it installs and selects the same artifact.
#[test]
fn hs2_0vvx4w_project_open_refresh_uses_the_same_install() {
    let cli = workspace_bin::path("hotsheet-cli");
    let f = fixture(r#"["codex"]"#);
    f.setup(&cli, &["--refresh", "--on-open", "--json"]);
    let installed = f
        .namespace()
        .join(digest(&cli))
        .join(format!("hotsheet-cli{EXE}"));
    let hooks = f.hooks();
    for executable in hook_executables(&hooks) {
        assert_eq!(Path::new(&executable), installed);
    }
    // Explicit setup afterwards converges on the identical command and bytes.
    f.setup(&cli, &["codex"]);
    assert_eq!(f.hooks(), hooks);
}

#[test]
fn hs2_0vvx4w_override_and_no_hook_setups_install_nothing() {
    let cli = workspace_bin::path("hotsheet-cli");
    // A valid explicit absolute override keeps its meaning and is never copied.
    let f = fixture(r#"["codex"]"#);
    let provisioned = f
        .root
        .path()
        .join("provisioned")
        .join(format!("hotsheet-cli{EXE}"));
    std::fs::create_dir_all(provisioned.parent().unwrap()).unwrap();
    std::fs::write(&provisioned, b"already installed").unwrap();
    let output = f
        .command(&cli)
        .env("HOTSHEET_HOOK_CLI_BIN", &provisioned)
        .args(["setup", "codex", "--project"])
        .arg(&f.project)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    for executable in hook_executables(&f.hooks()) {
        assert_eq!(Path::new(&executable), provisioned);
    }
    assert!(!f.namespace().exists());

    // A held project-open refresh (Ask) writes nothing, the machine home included.
    let held = fixture(r#"["codex"]"#);
    let ask = held
        .command(&cli)
        .args(["settings", "set", "--scope", "global"])
        .args(["ai_setup.refresh_on_open", "ask"])
        .output()
        .unwrap();
    assert!(ask.status.success(), "{ask:?}");
    held.setup(&cli, &["--refresh", "--on-open"]);
    assert!(!held.project.join(".codex/hooks.json").exists());
    assert!(!held.namespace().exists());

    // No enabled hook integration: refresh writes no hook and installs no CLI.
    let none = fixture("[]");
    none.setup(&cli, &["--refresh"]);
    assert!(!none.project.join(".codex/hooks.json").exists());
    assert!(!none.namespace().exists());
}

#[test]
fn hs2_0vvx4w_recovers_broken_installs_replaces_older_ones_and_outlives_the_profile() {
    let f = fixture(r#"["codex"]"#);
    // An initiating profile that will be retired after setup.
    let profile = f.root.path().join("profile");
    std::fs::create_dir_all(&profile).unwrap();
    let cli = profile.join(format!("hotsheet-cli{EXE}"));
    std::fs::copy(workspace_bin::path("hotsheet-cli"), &cli).unwrap();
    f.setup(&cli, &["codex"]);
    let key = digest(&cli);
    let installed = f.namespace().join(&key).join(format!("hotsheet-cli{EXE}"));
    let hooks = f.hooks();

    // An older installed hook CLI: the config names it until setup selects the current one,
    // and the older artifact stays for sessions that still hold its command.
    let older = f.namespace().join("0".repeat(64));
    std::fs::create_dir_all(&older).unwrap();
    std::fs::write(older.join(format!("hotsheet-cli{EXE}")), b"older").unwrap();
    let stale = String::from_utf8(hooks.clone())
        .unwrap()
        .replace(&key, &"0".repeat(64));
    std::fs::write(f.project.join(".codex/hooks.json"), stale).unwrap();
    f.setup(&cli, &["codex"]);
    assert_eq!(f.hooks(), hooks);
    assert_eq!(
        std::fs::read(older.join(format!("hotsheet-cli{EXE}"))).unwrap(),
        b"older"
    );

    // A truncated install is moved aside and republished at the same command path.
    std::fs::write(&installed, b"truncated").unwrap();
    f.setup(&cli, &["codex"]);
    assert_eq!(digest(&installed), key);
    assert_eq!(f.hooks(), hooks);
    assert!(
        listing(&f.namespace())
            .iter()
            .any(|name| name.starts_with(&format!(".broken-{key}-")))
    );

    // A missing install is recovered too.
    std::fs::remove_dir_all(installed.parent().unwrap()).unwrap();
    f.setup(&cli, &["codex"]);
    assert_eq!(digest(&installed), key);
    assert_eq!(f.hooks(), hooks);

    // Retire the initiating profile: the configured hook executable still runs.
    std::fs::remove_dir_all(&profile).unwrap();
    for executable in hook_executables(&f.hooks()) {
        let run = Command::new(&executable).arg("--help").output().unwrap();
        assert!(run.status.success(), "{executable}: {run:?}");
        assert!(String::from_utf8_lossy(&run.stdout).contains("permission-hook"));
    }
}

/// HS2-3ZBFXX: setup records the hook config it writes, and publication prunes old entries
/// that no recorded config names once their grace period has passed, keeping the rest.
#[test]
fn hs2_3zbfxx_setup_records_its_hook_config_and_prunes_unreferenced_old_entries() {
    let cli = workspace_bin::path("hotsheet-cli");
    let f = fixture(r#"["codex"]"#);
    f.setup(&cli, &["codex"]);
    let key = digest(&cli);
    let references_path = f.namespace().join("references.json");
    let read_references = || -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&references_path).unwrap()).unwrap()
    };
    let references = read_references();
    assert_eq!(references["tracked"], serde_json::json!([key]));
    let configs = references["configs"].as_object().unwrap();
    assert_eq!(configs.len(), 1, "{references}");
    let (config, record) = configs.iter().next().unwrap();
    assert!(Path::new(config).is_absolute());
    // HS2-W485AT: compare path components, so a Windows backslash separator matches.
    assert!(Path::new(config).ends_with(".codex/hooks.json"), "{config}");
    assert_eq!(record["digests"], serde_json::json!([key]));

    // Two older builds this home published, both unreferenced since well before the grace
    // period: one another project's hook config still names, one nothing names.
    let named = "a".repeat(64);
    let unnamed = "b".repeat(64);
    for old in [&named, &unnamed] {
        let dir = f.namespace().join(old);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("hotsheet-cli{EXE}")), b"older").unwrap();
    }
    let other = f.root.path().join("other/.codex/hooks.json");
    std::fs::create_dir_all(other.parent().unwrap()).unwrap();
    let other_hooks = String::from_utf8(f.hooks()).unwrap().replace(&key, &named);
    std::fs::write(&other, other_hooks).unwrap();
    let mut seeded = read_references();
    seeded["tracked"] = serde_json::json!([key, named, unnamed]);
    seeded["unreferenced_since"] = serde_json::json!({ named.clone(): 0, unnamed.clone(): 0 });
    seeded["configs"][other.to_string_lossy().as_ref()] =
        serde_json::json!({ "digests": [named], "recorded_at": 0 });
    std::fs::write(&references_path, seeded.to_string()).unwrap();

    // The next setup reuses the current entry and prunes only the unnamed one.
    let hooks = f.hooks();
    f.setup(&cli, &["codex"]);
    assert_eq!(f.hooks(), hooks);
    let mut expected = vec![
        ".publish.lock".to_string(),
        key.clone(),
        named.clone(),
        "references.json".to_string(),
    ];
    expected.sort();
    assert_eq!(listing(&f.namespace()), expected);
    let references = read_references();
    assert!(references["unreferenced_since"].get(&named).is_none());
    // A repeat is a no-op.
    let record = std::fs::read(&references_path).unwrap();
    f.setup(&cli, &["codex"]);
    assert_eq!(listing(&f.namespace()), expected);
    assert_eq!(std::fs::read(&references_path).unwrap(), record);
}
