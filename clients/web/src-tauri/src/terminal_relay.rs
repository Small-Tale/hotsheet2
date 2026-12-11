//! HS2-HYF56Y: keep the macOS terminal launch relay installed while the desktop app runs in a
//! healthy desktop session. The app runs the same headless workflow a terminal user runs,
//! `hotsheet-cli terminal-relay install`, naming its bundled server, so both clients share one
//! idempotent install. A failure never blocks startup: servers then spawn terminal brokers
//! directly, as before, and say so in their log.

use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// Install's own relay readiness wait is five seconds; leave room for launchctl itself.
const INSTALL_DEADLINE: Duration = Duration::from_secs(10);

/// Run the bundled CLI's relay install and wait a bounded time for it.
pub fn ensure_installed(cli: &Path, server: &Path) {
    ensure_installed_with_timeout(cli, server, INSTALL_DEADLINE);
}

fn ensure_installed_with_timeout(cli: &Path, server: &Path, timeout: Duration) {
    let child = Command::new(cli)
        .args(["terminal-relay", "install", "--server"])
        .arg(server)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => {
            eprintln!("Hot Sheet could not run the terminal launch relay install: {error}");
            return;
        }
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    eprintln!(
                        "Hot Sheet terminal launch relay install exited with {status}; \
                         terminal brokers are spawned directly"
                    );
                }
                return;
            }
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                stop_timed_out_installer(&mut child);
                break;
            }
            Err(_) => {
                let _ = child.kill();
                break;
            }
        }
    }
    let _ = child.wait();
    eprintln!(
        "Hot Sheet terminal launch relay install did not finish; terminal brokers \
         are spawned directly"
    );
}

fn stop_timed_out_installer(child: &mut Child) {
    if let Ok(group) = libc::pid_t::try_from(child.id())
        && group > 1
    {
        // SAFETY: we spawned the installer as the leader of its own group. The
        // group ID cannot be reused before we reap that leader.
        if unsafe { libc::kill(-group, libc::SIGKILL) } == 0 {
            return;
        }
    }
    let _ = child.kill();
}

#[cfg(test)]
mod tests {
    use super::ensure_installed_with_timeout;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn hs2_wn437z_deadline_stops_the_installer_descendant() {
        let home = tempfile::tempdir().expect("create isolated installer directory");
        let installer = home.path().join("installer");
        let server = home.path().join("unused-server");
        write_installer(
            &installer,
            r#"#!/bin/sh
if [ "$1" = descendant ]; then
    printf '%s\n' "$$" > "$0.pid"
    exec /bin/sleep 12
fi
"$0" descendant &
wait "$!"
"#,
        );

        ensure_installed_with_timeout(&installer, &server, Duration::from_secs(3));

        let pid: libc::pid_t = fs::read_to_string(installer.with_extension("pid"))
            .expect("owned descendant started before the deadline")
            .trim()
            .parse()
            .expect("owned descendant wrote its PID");
        assert!(pid > 1);
        let reaped = Instant::now() + Duration::from_secs(2);
        loop {
            // SAFETY: signal zero only asks whether the fixture PID still exists.
            if unsafe { libc::kill(pid, 0) } == -1
                && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
            {
                break;
            }
            assert!(
                Instant::now() < reaped,
                "owned descendant survived deadline"
            );
            thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn hs2_wn437z_installer_returns_on_normal_exit_or_spawn_failure() {
        let home = tempfile::tempdir().expect("create isolated installer directory");
        let installer = home.path().join("installer");
        let server = home.path().join("unused-server");
        let timeout = Duration::from_secs(4);
        let started = Instant::now();
        ensure_installed_with_timeout(&installer, &server, timeout);
        assert!(
            started.elapsed() < timeout,
            "spawn failure reached deadline"
        );
        for status in [0, 2] {
            write_installer(
                &installer,
                &format!(
                    r#"#!/bin/sh
printf '%s\n' "$@" > "$0.args"
exit {status}
"#,
                ),
            );
            let started = Instant::now();
            ensure_installed_with_timeout(&installer, &server, timeout);
            assert!(started.elapsed() < timeout, "normal exit reached deadline");
            assert_eq!(
                fs::read_to_string(installer.with_extension("args")).expect("installer arguments"),
                format!("terminal-relay\ninstall\n--server\n{}\n", server.display())
            );
        }
    }

    fn write_installer(path: &Path, script: &str) {
        fs::write(path, script).expect("write fake installer");
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .expect("make fake installer executable");
    }
}
