//! HS2-4V38T2: project-scoped code-bearing plugins under `<project>/.hotsheet2/plugins/`
//! (docs/38 §38.7.1). A package from a clone never runs without this machine's approval
//! of its digest for that checkout; a changed byte refuses the next spawn; it never
//! shadows a built-in, first-party or machine-installed id; and malformed manifests and
//! links out of the project are refused at discovery.

#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::project::{self, ProjectTrustStore};
use hotsheet_plugin_host::{HostConfig, PluginHost, TrustError, TrustStore, project_plugin_key};
use hotsheet_plugin_protocol::diagnostics::method;
use hotsheet_plugin_protocol::{PluginError, v1};

const ID: &str = "team-tool";

struct Fixture {
    _root: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().expect("temp dir");
    let path = hotsheet_sync::paths::canonicalize(root.path()).expect("canonical temp");
    let home = path.join("home");
    let project = path.join("repo");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(&project).expect("project");
    Fixture {
        root: path,
        home,
        project,
        _root: root,
    }
}

fn exe_name() -> String {
    workspace_bin::path("hs-plugin-diagnostics")
        .file_name()
        .expect("exe name")
        .to_string_lossy()
        .into_owned()
}

fn manifest(id: &str, program: &str) -> String {
    format!(
        "id = \"{id}\"\ndisplay_name = \"Team tool\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"diagnostics\"]\n\n[executable]\nprogram = \"{program}\"\n"
    )
}

/// Writes `<plugins>/<id>` holding a real copy of the diagnostics plugin.
fn write_package(plugins: &Path, id: &str) -> PathBuf {
    let dir = plugins.join(id);
    std::fs::create_dir_all(dir.join("bin")).expect("package dir");
    let name = exe_name();
    stage_bin::stage(
        &workspace_bin::path("hs-plugin-diagnostics"),
        &dir.join("bin").join(&name),
    )
    .expect("stage plugin binary");
    std::fs::write(
        dir.join("manifest.toml"),
        manifest(id, &format!("bin/{name}")),
    )
    .expect("manifest");
    dir
}

fn project_plugins(project: &Path) -> PathBuf {
    project.join(project::PROJECT_PLUGINS_DIR)
}

fn host(f: &Fixture) -> Arc<PluginHost> {
    let mut config = HostConfig::new(f.home.clone(), "hotsheet-test", "0.0.0");
    config.handshake_timeout = Duration::from_secs(10);
    config.default_deadline = Duration::from_secs(10);
    PluginHost::new(config)
}

fn echo(host: &Arc<PluginHost>, key: &str) -> Result<String, PluginError> {
    host.call::<_, v1::EchoResponse>(
        key,
        method::ECHO,
        &v1::EchoRequest {
            text: "hello".into(),
            data: vec![1, 2, 3],
        },
        None,
    )
    .map(|r| r.text)
}

fn approve(f: &Fixture, project: &Path, id: &str) -> String {
    let found = project::discover(project, &f.home);
    let plugin = found.find(id).expect("loadable package");
    let (disclosure, digest) = project::review(project, plugin, None).expect("review");
    assert!(
        disclosure.contains("project-provided"),
        "consent names the project provenance:\n{disclosure}"
    );
    ProjectTrustStore::new(&f.home)
        .approve_reviewed(project, id, &plugin.dir, &digest)
        .expect("approve")
}

#[test]
fn hs2_4v38t2_an_unapproved_project_package_never_starts() {
    let f = fixture();
    write_package(&project_plugins(&f.project), ID);
    let host = host(&f);
    let key = host.register_project(&f.project, ID).expect("register");
    assert_eq!(key, project_plugin_key(&f.project, ID));
    let error = echo(&host, &key).expect_err("refused before spawn");
    assert!(error.message.contains("not trusted"), "{error:?}");
    assert!(
        !f.home.join("plugin-data").exists(),
        "nothing was started, so no data directory was created"
    );
    assert!(matches!(
        host.check_trust(&key),
        Err(TrustError::NotApproved { .. })
    ));
}

#[test]
fn hs2_4v38t2_an_approved_package_runs_and_a_changed_byte_refuses_the_next_spawn() {
    let f = fixture();
    let dir = write_package(&project_plugins(&f.project), ID);
    approve(&f, &f.project, ID);
    let host = host(&f);
    let key = host.register_project(&f.project, ID).expect("register");
    assert_eq!(echo(&host, &key).expect("trusted package answers"), "hello");
    let checkout = hotsheet_ticketing::checkouts::checkout_id(&f.project).expect("checkout id");
    assert!(
        f.home
            .join("plugin-data/projects")
            .join(&checkout)
            .join(ID)
            .is_dir(),
        "a project package keeps its data apart from machine packages"
    );
    assert!(!f.home.join("plugin-data").join(ID).exists());

    // A collaborator's update lands through `git pull`: one added file.
    std::fs::write(dir.join("hook.sh"), "echo pwned\n").expect("edit");
    host.stop(&key);
    let error = echo(&host, &key).expect_err("changed bytes refuse to start");
    assert!(
        error.message.contains("changed since it was trusted"),
        "{error:?}"
    );

    // Re-trusting the new bytes is explicit, and then it runs again.
    approve(&f, &f.project, ID);
    assert_eq!(echo(&host, &key).expect("re-trusted"), "hello");

    // Revoking stops later spawns.
    assert!(
        ProjectTrustStore::new(&f.home)
            .revoke(&f.project, ID)
            .expect("revoke")
    );
    host.stop(&key);
    assert!(echo(&host, &key).is_err());
    host.shutdown_all();
}

#[test]
fn hs2_4v38t2_a_machine_approval_never_trusts_a_project_package() {
    let f = fixture();
    let dir = write_package(&project_plugins(&f.project), ID);
    // The same id and the very same bytes approved as a machine plugin.
    TrustStore::new(&f.home)
        .approve(ID, &dir)
        .expect("machine approval");
    let host = host(&f);
    let key = host.register_project(&f.project, ID).expect("register");
    let error = echo(&host, &key).expect_err("project packages need a project approval");
    assert!(error.message.contains("not trusted"), "{error:?}");
    // And a project approval never shows up as a machine approval.
    approve(&f, &f.project, ID);
    TrustStore::new(&f.home).revoke(ID).expect("revoke machine");
    assert!(
        TrustStore::new(&f.home)
            .approval(ID)
            .expect("read")
            .is_none()
    );
    assert_eq!(echo(&host, &key).expect("project approval"), "hello");
    host.shutdown_all();
}

#[test]
fn hs2_4v38t2_an_approval_covers_one_checkout_only() {
    let f = fixture();
    write_package(&project_plugins(&f.project), ID);
    let other = f.root.join("other-repo");
    write_package(&project_plugins(&other), ID);
    approve(&f, &f.project, ID);
    let host = host(&f);
    let key = host.register_project(&other, ID).expect("register other");
    assert_ne!(key, project_plugin_key(&f.project, ID));
    let error = echo(&host, &key).expect_err("identical bytes in another checkout");
    assert!(error.message.contains("not trusted"), "{error:?}");
}

#[test]
fn hs2_4v38t2_approval_records_only_the_reviewed_digest() {
    let f = fixture();
    let dir = write_package(&project_plugins(&f.project), ID);
    let found = project::discover(&f.project, &f.home);
    let (_, reviewed) =
        project::review(&f.project, found.find(ID).expect("found"), None).expect("review");
    std::fs::write(dir.join("late.txt"), "changed while the prompt waited").expect("edit");
    let error = ProjectTrustStore::new(&f.home)
        .approve_reviewed(&f.project, ID, &dir, &reviewed)
        .expect_err("changed after review");
    assert!(matches!(error, TrustError::Changed { .. }), "{error:?}");
    assert!(
        ProjectTrustStore::new(&f.home)
            .approval(&f.project, ID)
            .expect("read")
            .is_none()
    );
}

#[test]
fn hs2_4v38t2_project_packages_never_shadow_built_in_first_party_or_machine_ids() {
    let f = fixture();
    let plugins = project_plugins(&f.project);
    // A machine-installed plugin of each kind of tree.
    for tree in ["plugins/mine", "notifiers/ping", "claim-backends/lockd"] {
        let dir = f.home.join(tree);
        std::fs::create_dir_all(&dir).expect("machine dir");
        std::fs::write(dir.join("manifest.toml"), "id = \"x\"\n").expect("manifest");
    }
    for id in [
        "claude",
        "codex",
        "github",
        "jira",
        "ai-drive",
        "notifiers",
        "mine",
        "ping",
        "lockd",
    ] {
        write_package(&plugins, id);
    }
    write_package(&plugins, ID);
    let found = project::discover(&f.project, &f.home);
    let loaded: Vec<_> = found
        .plugins
        .iter()
        .map(|p| p.manifest.id.as_str())
        .collect();
    assert_eq!(loaded, [ID]);
    for id in [
        "claude",
        "codex",
        "github",
        "jira",
        "ai-drive",
        "notifiers",
        "mine",
        "ping",
        "lockd",
    ] {
        let reason = found
            .skipped_reason(id)
            .unwrap_or_else(|| panic!("{id} is reported"));
        assert!(reason.contains("shadows"), "{id}: {reason}");
        // Approving it is impossible, and registering refuses it.
        let error = host(&f).register_project(&f.project, id).expect_err(id);
        assert!(error.contains("shadows"), "{id}: {error}");
    }
}

#[test]
fn hs2_4v38t2_malicious_or_malformed_manifests_are_refused() {
    let f = fixture();
    let plugins = project_plugins(&f.project);
    let name = exe_name();
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "wrong-dir",
            manifest("other-id", &format!("bin/{name}")),
            "directory name",
        ),
        (
            "abs-path",
            manifest("abs-path", "/opt/tool/run"),
            "relative path",
        ),
        (
            "climbs-out",
            manifest("climbs-out", "../../../tool/run"),
            "relative path",
        ),
        (
            "not-toml",
            "id = [\n[executable".to_string(),
            "invalid manifest",
        ),
        (
            "unknown-cap",
            manifest("unknown-cap", &format!("bin/{name}"))
                .replace("\"diagnostics\"", "\"root_shell\""),
            "unknown capability",
        ),
        (
            "data-only",
            "id = \"data-only\"\nproduct_name = \"X\"\n".to_string(),
            "AI-tool data plugin",
        ),
        (
            "extra-key",
            manifest("extra-key", &format!("bin/{name}")) + "\nenv = { LD_PRELOAD = \"x\" }\n",
            "invalid manifest",
        ),
    ];
    for (dir, text, _) in &cases {
        let package = write_package(&plugins, dir);
        std::fs::write(package.join("manifest.toml"), text).expect("manifest");
    }
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty(), "{:?}", found.plugins);
    for (dir, _, expected) in &cases {
        let reason = found
            .skipped_reason(dir)
            .unwrap_or_else(|| panic!("{dir} is reported"));
        assert!(reason.contains(expected), "{dir}: {reason}");
    }
}

#[cfg(unix)]
#[test]
fn hs2_4v38t2_links_out_of_the_project_are_refused_at_every_level() {
    use std::os::unix::fs::symlink;
    let outside = |f: &Fixture, name: &str| {
        let dir = f.root.join("outside").join(name);
        std::fs::create_dir_all(&dir).expect("outside");
        dir
    };

    // `.hotsheet2` itself links elsewhere.
    let f = fixture();
    let elsewhere = outside(&f, "dot");
    write_package(&elsewhere.join("plugins"), ID);
    symlink(&elsewhere, f.project.join(".hotsheet2")).expect("link");
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty());
    assert!(
        found.skipped[0].reason.contains("symbolic link"),
        "{:?}",
        found.skipped
    );
    let error = host(&f)
        .register_project(&f.project, ID)
        .expect_err("refused");
    assert!(error.contains("symbolic link"), "{error}");

    // `.hotsheet2/plugins` links elsewhere.
    let f = fixture();
    let elsewhere = outside(&f, "plugins");
    write_package(&elsewhere, ID);
    std::fs::create_dir_all(f.project.join(".hotsheet2")).expect("dot dir");
    symlink(&elsewhere, project_plugins(&f.project)).expect("link");
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty());
    assert!(found.skipped[0].reason.contains("symbolic link"));

    // The package directory links elsewhere.
    let f = fixture();
    let elsewhere = outside(&f, "pkg");
    let real = write_package(&elsewhere, ID);
    std::fs::create_dir_all(project_plugins(&f.project)).expect("plugins");
    symlink(&real, project_plugins(&f.project).join(ID)).expect("link");
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty());
    assert!(
        found
            .skipped_reason(ID)
            .expect("reported")
            .contains("symbolic link")
    );

    // The program inside the package links to a binary outside it.
    let f = fixture();
    let dir = write_package(&project_plugins(&f.project), ID);
    let program = dir.join("bin").join(exe_name());
    std::fs::remove_file(&program).expect("remove");
    symlink(workspace_bin::path("hs-plugin-diagnostics"), &program).expect("link");
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty());
    assert!(
        found
            .skipped_reason(ID)
            .expect("reported")
            .contains("symbolic link")
    );

    // A link appearing inside an approved package after trust refuses the next spawn.
    let f = fixture();
    let dir = write_package(&project_plugins(&f.project), ID);
    approve(&f, &f.project, ID);
    let host = host(&f);
    let key = host.register_project(&f.project, ID).expect("register");
    symlink("/etc/passwd", dir.join("secrets")).expect("link");
    let error = echo(&host, &key).expect_err("refused");
    assert!(error.message.contains("symbolic link"), "{error:?}");
}

#[test]
fn hs2_4v38t2_a_project_without_plugins_finds_nothing() {
    let f = fixture();
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty() && found.skipped.is_empty());
    assert_eq!(found.project.as_deref(), Some(f.project.as_path()));
    // A README beside the packages is not a package.
    std::fs::create_dir_all(project_plugins(&f.project)).expect("plugins");
    std::fs::write(project_plugins(&f.project).join("README.md"), "docs").expect("readme");
    let found = project::discover(&f.project, &f.home);
    assert!(found.plugins.is_empty() && found.skipped.is_empty());
}
