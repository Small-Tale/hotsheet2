//! HS2-4JVJEV: a `notifier` plugin inherits the session variables speech and desktop
//! notifiers need (X11, Wayland, D-Bus, the XDG runtime and the Windows program-lookup
//! variables), as the in-process notifiers did; any other plugin still does not.
//!
//! This is the only test in its integration binary, so setting the process environment
//! cannot interfere with a parallel test.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::time::Duration;

use hotsheet_plugin_host::{
    ALLOWED_ENV, HostConfig, NOTIFIER_SESSION_ENV, PluginHost, plugin_inherits,
};
use hotsheet_plugin_protocol::diagnostics::method;
use hotsheet_plugin_protocol::v1;

fn environment_names(capabilities: &[&str]) -> Vec<String> {
    let root = tempfile::tempdir().expect("temp dir");
    let home = root.path().join("home");
    let dir = root.path().join("plugins/diag");
    std::fs::create_dir_all(&home).expect("home");
    std::fs::create_dir_all(dir.join("bin")).expect("plugin dir");
    let exe = workspace_bin::path("hs-plugin-diagnostics");
    let target = dir.join("bin").join(exe.file_name().expect("exe name"));
    std::fs::copy(&exe, &target).expect("copy plugin binary");
    let args = capabilities
        .iter()
        .flat_map(|c| ["\"--capability\"".to_owned(), format!("{c:?}")])
        .collect::<Vec<_>>()
        .join(", ");
    let declared = capabilities
        .iter()
        .map(|c| format!("{c:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"diag\"\ndisplay_name = \"Diagnostics\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [{declared}]\n\n[executable]\nprogram = \"bin/{}\"\nargs = [{args}]\n",
            target.file_name().expect("name").to_string_lossy(),
        ),
    )
    .expect("manifest");
    let mut config = HostConfig::new(home, "hotsheet-test", "0.0.0");
    config.default_deadline = Duration::from_secs(20);
    config.shutdown_grace = Duration::from_secs(2);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register");
    host.trust_store().approve("diag", &dir).expect("approve");
    let env: v1::EnvironmentResponse = host
        .call("diag", method::ENVIRONMENT, &v1::Empty {}, None)
        .expect("environment");
    host.shutdown_all();
    env.names
}

#[test]
fn hs2_4jvjev_only_notifier_plugins_inherit_the_session_variables() {
    for name in NOTIFIER_SESSION_ENV {
        assert!(
            !ALLOWED_ENV.contains(name),
            "{name} is already for every plugin"
        );
        assert!(!plugin_inherits(name, &["diagnostics".to_owned()]));
        assert!(plugin_inherits(name, &["notifier".to_owned()]));
        // SAFETY: the only test in this binary; no other thread reads the environment.
        unsafe { std::env::set_var(name, "synthetic-session-value") };
    }
    assert!(!plugin_inherits(
        "HOTSHEET_API_KEY_X",
        &["notifier".to_owned()]
    ));

    let notifier = environment_names(&["diagnostics", "notifier"]);
    let other = environment_names(&["diagnostics"]);
    for name in NOTIFIER_SESSION_ENV {
        assert!(notifier.iter().any(|n| n == name), "{name}: {notifier:?}");
        assert!(!other.iter().any(|n| n == name), "{name} leaked: {other:?}");
    }
    assert!(!notifier.iter().any(|n| n == "HOTSHEET_HOME"));
}
