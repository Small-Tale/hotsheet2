//! HS2-747RTD: `hotsheet-cli remote serve` as a real process, against a stand-in Tailscale CLI
//! (`HOTSHEET_TAILSCALE_BIN`) and a real loopback HTTP host. The live tailnet is never touched.

#[cfg(unix)]
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

// A shell-scripted Tailscale stand-in keeps its Serve configuration in a file between
// invocations, the way tailscaled does; the portable fixture program has no such state.
#[cfg(unix)]
mod unix {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::{Command, Output};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::{Value, json};

    use super::workspace_bin;

    const NODE: &str = "host.example-tailnet.ts.net";

    fn fake_tailscale(directory: &Path) -> std::path::PathBuf {
        let script = directory.join("tailscale");
        let config = directory.join("serve.json");
        let log = directory.join("calls.log");
        std::fs::write(&config, "").unwrap();
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
echo "$*" >> '{log}'
echo 'Warning: client version "1.0" != tailscaled server version "1.1"' >&2
case "$*" in
  "status --json") printf '%s' '{{"BackendState":"Running","Self":{{"DNSName":"{NODE}."}},"CertDomains":["{NODE}"]}}' ;;
  "serve status --json") cat '{config}' ;;
  "serve --bg --yes --https=443 http://127.0.0.1:"*)
    target="${{5}}"
    printf '{{"TCP":{{"443":{{"HTTPS":true}}}},"Web":{{"{NODE}:443":{{"Handlers":{{"/":{{"Proxy":"%s"}}}}}}}}}}' "$target" > '{config}' ;;
  "serve --https=443 off") : > '{config}' ;;
  *) echo "unexpected: $*" >&2; exit 1 ;;
esac
"#,
                log = log.display(),
                config = config.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    /// A loopback host answering every request with `html` until dropped.
    struct Host {
        port: u16,
        stop: Arc<AtomicBool>,
    }

    impl Host {
        fn start(html: &'static str) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let flag = stop.clone();
            std::thread::spawn(move || {
                while !flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream.set_nonblocking(false).unwrap();
                            let mut request = [0_u8; 4096];
                            let _ = stream.read(&mut request);
                            let _ = write!(
                                stream,
                                "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{html}",
                                html.len()
                            );
                        }
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    }
                }
            });
            Self { port, stop }
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    fn serve(home: &Path, tailscale: &Path, action: &str, port: u16) -> Output {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .current_dir(home)
            .env("HOME", home)
            .env("HOTSHEET_HOME", home.join("hs-home"))
            .env("HOTSHEET_NATIVE_SECRETS", "deny")
            .env("HOTSHEET_TAILSCALE_BIN", tailscale)
            .args(["remote", "serve", action, "--port", &port.to_string()])
            .output()
            .unwrap()
    }

    fn json_of(output: &Output) -> Value {
        assert!(
            output.status.success(),
            "stdout: {}\nstderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    #[test]
    fn hs2_747rtd_remote_serve_start_status_stop_through_the_cli() {
        let root = tempfile::tempdir().unwrap();
        let tailscale = fake_tailscale(root.path());
        let host = Host::start(
            r#"<!doctype html><html><head><meta name="hotsheet-browser-auth" content="remote"></head></html>"#,
        );

        let started = json_of(&serve(root.path(), &tailscale, "start", host.port));
        assert_eq!(started["url"], format!("https://{NODE}/"));
        assert_eq!(started["changed"], true);
        let again = json_of(&serve(root.path(), &tailscale, "start", host.port));
        assert_eq!(again["changed"], false);

        let status = json_of(&serve(root.path(), &tailscale, "status", host.port));
        assert_eq!(status["host"]["mode"], "remote");
        assert_eq!(status["route"]["state"], "served");
        assert_eq!(status["route"]["added_by_hot_sheet"], true);
        assert_eq!(status["url"], format!("https://{NODE}/"));
        assert_eq!(status["next_steps"], json!([]));

        let stopped = json_of(&serve(root.path(), &tailscale, "stop", host.port));
        assert_eq!(stopped["changed"], true);
        let calls = std::fs::read_to_string(root.path().join("calls.log")).unwrap();
        let mutations: Vec<&str> = calls
            .lines()
            .filter(|line| line.starts_with("serve") && !line.starts_with("serve status"))
            .collect();
        assert_eq!(
            mutations,
            [
                format!(
                    "serve --bg --yes --https=443 http://127.0.0.1:{}",
                    host.port
                ),
                "serve --https=443 off".to_owned(),
            ]
        );
    }

    #[test]
    fn hs2_747rtd_remote_serve_refuses_a_local_mode_host_without_touching_tailscale() {
        let root = tempfile::tempdir().unwrap();
        let tailscale = fake_tailscale(root.path());
        let host = Host::start(
            r#"<html><head><meta name="hotsheet-browser-auth" content="local"></head></html>"#,
        );
        let output = serve(root.path(), &tailscale, "start", host.port);
        assert!(!output.status.success());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("HOTSHEET_BROWSER_AUTH_MODE=remote"),
            "{stderr}"
        );
        let calls = std::fs::read_to_string(root.path().join("calls.log")).unwrap();
        assert!(
            !calls.lines().any(|line| line.starts_with("serve --")),
            "{calls}"
        );
    }
}
