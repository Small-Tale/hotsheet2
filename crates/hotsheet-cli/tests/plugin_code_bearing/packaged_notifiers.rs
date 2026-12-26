//! HS2-4JVJEV: an installed CLI delivers built-in notifications through the packaged
//! `notifiers` plugin only after that package's exact bytes are approved, and in process
//! before approval and after the executable goes missing. The provider sees the same
//! request and the person the same output either way. `plugin verify` runs the
//! account-free notifier conformance. The provider is a loopback HTTP server; synthetic
//! data only.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use super::{stage_bin, workspace_bin};

const OK_ID: &str =
    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 11\r\n\r\n{\"id\":\"n1\"}";

struct Install {
    _root: tempfile::TempDir,
    cli: PathBuf,
    home: PathBuf,
    package: PathBuf,
    program: PathBuf,
}

impl Install {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("isolated install");
        let root = hotsheet_sync::paths::canonicalize(temp.path()).expect("canonical root");
        let bin = root.join("prefix/bin");
        let package = root.join("prefix/share/hotsheet2/notifiers/notifiers");
        fs::create_dir_all(&bin).expect("bin");
        fs::create_dir_all(package.join("bin")).expect("package bin");
        let real_cli = workspace_bin::path("hotsheet-cli");
        let cli = bin.join(real_cli.file_name().expect("cli name"));
        stage_bin::stage(&real_cli, &cli).expect("stage cli");
        let real_notifier = workspace_bin::path("hs-notifier");
        let program = package
            .join("bin")
            .join(real_notifier.file_name().expect("notifier name"));
        stage_bin::stage(&real_notifier, &program).expect("stage hs-notifier");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../hotsheet-notifiers/bundled/notifiers/manifest.toml"),
            package.join("manifest.toml"),
        )
        .expect("stage manifest");
        let home = root.join("home");
        fs::create_dir_all(&home).expect("home");
        Self {
            cli,
            home,
            package,
            program,
            _root: temp,
        }
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(&self.cli)
            .args(args)
            .env("HOTSHEET_HOME", &self.home)
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .output()
            .expect("run isolated CLI")
    }

    /// `notify channel test phone` against a fresh loopback provider; returns the CLI's
    /// stdout and the request the provider saw (without `Host`).
    fn test_send(&self) -> (String, String) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut head = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).expect("read line");
                if !line.to_ascii_lowercase().starts_with("host:") {
                    head.push_str(&line);
                }
                if line == "\r\n" || line.is_empty() {
                    break;
                }
            }
            let length = head
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(|v| v.trim().parse::<usize>().expect("length"))
                })
                .unwrap_or(0);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).expect("body");
            stream.write_all(OK_ID.as_bytes()).expect("reply");
            head + &String::from_utf8_lossy(&body)
        });
        // `channel add` replaces the channel, so each send targets the new provider.
        let server_setting = format!("server={url}");
        let out = self.run(&[
            "notify",
            "channel",
            "add",
            "phone",
            "--notifier",
            "ntfy",
            "--set",
            &server_setting,
            "--set",
            "topic=synthetic-topic",
        ]);
        assert!(out.status.success(), "{}", stderr(&out));
        let out = self.run(&["notify", "channel", "test", "phone"]);
        assert!(out.status.success(), "{}", stderr(&out));
        (
            String::from_utf8_lossy(&out.stdout).into_owned(),
            server.join().expect("provider"),
        )
    }

    fn plugin_data(&self) -> PathBuf {
        self.home
            .join(hotsheet_plugin_host::PLUGIN_DATA_DIR)
            .join("notifiers")
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn hs2_4jvjev_installed_cli_delivers_only_through_the_approved_package() {
    let install = Install::new();

    // Upgrade without approval: the packaged plugin is discovered but never started.
    let native = install.test_send();
    assert!(native.0.contains("delivered"), "{native:?}");
    assert!(native.1.contains("synthetic-topic"), "{native:?}");
    assert!(
        !install.plugin_data().exists(),
        "unapproved package is unused"
    );
    let listed = install.run(&["notify", "notifiers", "--json"]);
    assert!(listed.status.success(), "{}", stderr(&listed));

    // Approval is the ordinary headless install of the packaged directory.
    let package = install.package.to_str().expect("utf8 package");
    let out = install.run(&["plugin", "install", package, "--yes"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        install.test_send(),
        native,
        "the routed delivery looks the same"
    );
    assert!(
        install.plugin_data().is_dir(),
        "the approved package delivered"
    );
    let relisted = install.run(&["notify", "notifiers", "--json"]);
    assert_eq!(relisted.stdout, listed.stdout, "the listing is unchanged");

    // The account-free notifier conformance over both transports.
    let out = install.run(&["plugin", "verify", "notifiers"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{}", stderr(&out));
    for wire in ["json", "protobuf"] {
        assert!(
            stdout.contains(&format!("speaks {wire} and passed notifier conformance")),
            "{stdout}"
        );
    }

    // A package whose executable is gone falls back to in-process delivery.
    fs::remove_dir_all(install.plugin_data()).expect("reset the proof marker");
    fs::remove_file(&install.program).expect("remove packaged executable");
    assert_eq!(
        install.test_send(),
        native,
        "native fallback looks the same"
    );
    assert!(
        !install.plugin_data().exists(),
        "nothing started the plugin"
    );
}
