use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use serde_json::{Value, json};

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

fn command(root: &Path) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .args(["native-auth-profile"])
        .current_dir(root)
        .env("HOTSHEET_HOME", root.join("machine"))
        .env("HOTSHEET_STORE", root.join("absent-store"))
        .env("CODEX_HOME", root.join("default-native"))
        .env("CLAUDE_CONFIG_DIR", root.join("default-native"));
    command
}

fn profiles(root: &Path, args: &[&str]) -> Output {
    command(root).args(args).output().unwrap()
}

fn successful_json(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn hs2_aa5f0f_cli_rejects_the_effective_ambient_codex_home() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let home = root.join("home");
    let user_profile = root.join("user-profile");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(user_profile.join(".codex")).unwrap();
    fs::create_dir(root.join(".codex")).unwrap();

    for ambient_home in [Some(home.as_path()), None] {
        let actual_default = ambient_home.unwrap_or(root).join(".codex");
        let mut cli = command(root);
        cli.env_remove("CODEX_HOME")
            .env("USERPROFILE", &user_profile);
        match ambient_home {
            Some(home) => cli.env("HOME", home),
            None => cli.env_remove("HOME"),
        };
        let output = cli
            .args(["register", "codex", "other"])
            .arg(&actual_default)
            .output()
            .unwrap();
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("default native context"), "{stderr}");
        assert!(!stderr.contains(actual_default.to_str().unwrap()));
    }
}

#[cfg(unix)]
#[test]
fn hs2_aa5f0f_cli_rejects_cwd_when_codex_home_is_explicitly_empty() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let output = command(root)
        .env("CODEX_HOME", "")
        .args(["register", "codex", "other"])
        .arg(root)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("default native context"), "{stderr}");
    assert!(!stderr.contains(root.to_str().unwrap()));
}

#[test]
fn hs2_aa5f0f_local_cli_registers_lists_and_unbinds_without_a_store() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let codex = root.join("codex");
    let claude = root.join("claude");
    let default = root.join("default-native");
    for directory in [&codex, &claude, &default] {
        fs::create_dir(directory).unwrap();
    }
    let codex_status = json!({"provider":"codex", "alias":"team", "directory_available":true});
    let claude_status = json!({"provider":"claude", "alias":"team", "directory_available":true});

    assert_eq!(successful_json(profiles(root, &["list"])), json!([]));
    assert_eq!(
        successful_json(profiles(
            root,
            &["register", "codex", "team", codex.to_str().unwrap()]
        )),
        codex_status
    );
    assert_eq!(
        successful_json(profiles(
            root,
            &["register", "claude", "team", claude.to_str().unwrap()]
        )),
        claude_status
    );
    assert_eq!(
        successful_json(profiles(root, &["list"])),
        json!([codex_status, claude_status])
    );
    for provider in ["codex", "claude"] {
        let blocked = profiles(
            root,
            &["register", provider, "other", default.to_str().unwrap()],
        );
        assert!(!blocked.status.success());
        let stderr = String::from_utf8_lossy(&blocked.stderr);
        assert!(stderr.contains("default native context"), "{stderr}");
        assert!(!stderr.contains(default.to_str().unwrap()));
    }

    fs::remove_dir(&codex).unwrap();
    let unmounted = json!({"provider":"codex", "alias":"team", "directory_available":false});
    assert_eq!(
        successful_json(profiles(root, &["list"])),
        json!([unmounted, claude_status])
    );
    for removed in [true, false] {
        assert_eq!(
            successful_json(profiles(root, &["unbind", "codex", "team"])),
            json!({"provider":"codex", "alias":"team", "removed":removed})
        );
    }
    assert_eq!(
        successful_json(profiles(root, &["list"])),
        json!([claude_status])
    );
    assert!(!root.join("absent-store").exists());
}

#[test]
fn hs2_6hq3tj_cli_rejects_noncanonical_and_untrusted_profile_providers() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    let plugin = root.join("machine/plugins/native-profile-fixture");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(
        plugin.join("instructions.md"),
        "Synthetic tool instructions",
    )
    .unwrap();
    fs::write(
        plugin.join("manifest.toml"),
        r#"
id = "native-profile-fixture"
display_name = "Synthetic tool"
product_name = "Synthetic tool"
tier = "cli-agent"
native_auth_profile = "codex"

[instructions]
target = "AGENTS.md"
section = "instructions.md"

[mcp]
target = ".mcp.json"
format = "claude-json"
server_name = "hotsheet"
command = "hotsheet-mcp"
args = []
"#,
    )
    .unwrap();
    let loaded = hotsheet_plugins::Plugin::from_fs_dir(&plugin).unwrap();
    assert_eq!(
        loaded.manifest.native_auth_profile,
        Some(hotsheet_ticketing::provider_auth_profiles::NativeAuthProvider::Codex)
    );

    for provider in ["Codex", "opencode", loaded.id()] {
        let rejected = [
            profiles(
                root,
                &["register", provider, "alias", root.to_str().unwrap()],
            ),
            profiles(root, &["unbind", provider, "alias"]),
        ];
        for output in rejected {
            assert!(!output.status.success());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("choose native auth provider codex or claude"),
                "{stderr}"
            );
        }
    }
    assert!(!root.join("machine/native-auth-profiles.json").exists());
}

#[test]
fn hs2_62m866_terminal_open_sends_only_the_explicit_local_profile_alias() {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("machine");
    let store = root.path().join("tickets");
    hotsheet_ticketing::FsStore::init_git(&store, &hotsheet_ticketing::StoreMetadata::new("HS"))
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let instance = hotsheet_cli::external_launch::instance_path(&home, &store);
    fs::create_dir_all(instance.parent().unwrap()).unwrap();
    fs::write(instance, json!({
        "pid": std::process::id(), "url": format!("http://{}", listener.local_addr().unwrap()),
        "secret": "synthetic-secret", "store_path": hotsheet_sync::paths::canonicalize(&store).unwrap(),
    }).to_string()).unwrap();
    let expected_cwd = root.path().to_path_buf();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "POST /terminals HTTP/1.1");
        let mut length = 0;
        let mut authorized = false;
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            let lower = line.to_ascii_lowercase();
            if let Some(value) = lower.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if let Some(value) = lower.strip_prefix("x-hotsheet-secret:") {
                authorized = value.trim() == "synthetic-secret";
            }
        }
        assert!(authorized);
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&body).unwrap(),
            json!({"connect":"claude","native_auth_profile":"team","cwd":expected_cwd})
        );
        let response = r#"{"id":"synthetic-terminal","alive":true}"#;
        write!(reader.get_mut(), "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
    });
    let output = Command::new(workspace_bin::path("hotsheet-cli"))
        .current_dir(root.path())
        .env("HOTSHEET_HOME", &home)
        .args([
            "-C",
            store.to_str().unwrap(),
            "terminal",
            "open",
            "--tool",
            "claude",
            "--native-auth-profile",
            "team",
            "--cwd",
            root.path().to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        successful_json(output),
        json!({"id":"synthetic-terminal","alive":true})
    );
    server.join().unwrap();
}
