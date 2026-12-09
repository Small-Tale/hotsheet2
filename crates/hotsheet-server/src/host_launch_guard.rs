//! HS2-69PZNK: a test-run server refuses every host launcher.
//!
//! The HS2-Z5S49Z dev-bridge guard refuses native UI routes under Playwright, but a spec
//! can call a fixture server's own port directly. The host launchers (open, reveal in the
//! file manager, the configured Git diff tool; the HS2-S8R3PD inventory) would then act on
//! the developer machine. Both low-level spawners those launchers share consult
//! [`ensure_host_launch_allowed`] before starting a program, so a future launcher cannot
//! skip the check.
//!
//! The switch is process state. Only the server binary's startup sets it, from its own
//! environment ([`test_run_marked`]); no request header, body or query can reach it. A
//! production server never sets it, so its launchers are unchanged.

use std::ffi::OsStr;
use std::sync::atomic::{AtomicBool, Ordering};

/// The explicit switch a test fixture sets on every platform. Windows fixtures have no
/// owner PID (`HOTSHEET_TEST_SERVER_OWNER_PID` is Unix-only), so they rely on this one.
pub const REFUSE_HOST_LAUNCHERS_ENV: &str = "HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS";

/// The fixture owner PID (HS2-BNGHKM). Only test fixtures set it, so its presence alone
/// marks a test run.
pub const TEST_SERVER_OWNER_PID_ENV: &str = "HOTSHEET_TEST_SERVER_OWNER_PID";

/// Stable error code of the refusal. It matches the dev bridge's HS2-Z5S49Z code, so a
/// spec sees one code whichever layer refused.
pub const HOST_LAUNCH_REFUSED_CODE: &str = "native_ui_refused_under_test";

static REFUSING: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// Unit tests refuse on their own thread only, so a parallel `cargo test` thread that
    /// exercises a real (fake-tool) launch is unaffected.
    static TEST_REFUSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A host launch a test-run server refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostLaunchRefused;

impl std::fmt::Display for HostLaunchRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "this test-run server refuses to open, reveal or diff files on the host; \
             mock the route in the spec (HS2-69PZNK)",
        )
    }
}

impl std::error::Error for HostLaunchRefused {}

/// Whether a server started with this environment is a test run: an owner PID is present,
/// or the explicit switch is `1`. Pure, so the decision is testable without touching the
/// real process environment.
pub fn test_run_marked(owner_pid: Option<&OsStr>, refuse_switch: Option<&OsStr>) -> bool {
    owner_pid.is_some() || refuse_switch.is_some_and(|value| value == "1")
}

/// Read the marker from this process's own environment.
pub fn test_run_marked_from_env() -> bool {
    test_run_marked(
        std::env::var_os(TEST_SERVER_OWNER_PID_ENV).as_deref(),
        std::env::var_os(REFUSE_HOST_LAUNCHERS_ENV).as_deref(),
    )
}

/// Refuse every host launch for the rest of this process. Called once by the server
/// binary's startup; there is no way to clear it.
pub fn refuse_host_launchers() {
    REFUSING.store(true, Ordering::SeqCst);
}

fn refusing() -> bool {
    #[cfg(test)]
    if TEST_REFUSING.with(std::cell::Cell::get) {
        return true;
    }
    REFUSING.load(Ordering::SeqCst)
}

/// The one check every host-launching spawner makes before starting a program.
pub(crate) fn ensure_host_launch_allowed() -> Result<(), HostLaunchRefused> {
    if refusing() {
        Err(HostLaunchRefused)
    } else {
        Ok(())
    }
}

/// Refuse host launches on the calling thread until the returned guard drops.
#[cfg(test)]
pub(crate) fn refuse_on_this_thread() -> impl Drop {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_REFUSING.with(|cell| cell.set(false));
        }
    }
    TEST_REFUSING.with(|cell| cell.set(true));
    Reset
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_69pznk_marker_comes_from_owner_pid_or_explicit_switch() {
        assert!(!test_run_marked(None, None));
        assert!(!test_run_marked(None, Some(OsStr::new("0"))));
        assert!(!test_run_marked(None, Some(OsStr::new(""))));
        assert!(!test_run_marked(None, Some(OsStr::new("true"))));
        assert!(test_run_marked(None, Some(OsStr::new("1"))));
        assert!(test_run_marked(Some(OsStr::new("4242")), None));
        // The bridge's "host" sentinel is still a fixture marker.
        assert!(test_run_marked(
            Some(OsStr::new("host")),
            Some(OsStr::new("0"))
        ));
    }

    #[test]
    fn hs2_69pznk_unmarked_process_allows_launches() {
        assert_eq!(ensure_host_launch_allowed(), Ok(()));
    }

    #[test]
    fn hs2_69pznk_marked_thread_refuses_until_reset() {
        {
            let _refuse = refuse_on_this_thread();
            assert_eq!(ensure_host_launch_allowed(), Err(HostLaunchRefused));
        }
        assert_eq!(ensure_host_launch_allowed(), Ok(()));
    }

    /// HS2-69PZNK policy: the marker cannot come from request content. Only the server
    /// binary's startup (`src/main.rs`) may set the switch, and this module never reads a
    /// request, header or body.
    #[test]
    fn hs2_69pznk_only_server_startup_sets_the_switch() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut pending = vec![root.clone()];
        let mut setters = Vec::new();
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    pending.push(path);
                    continue;
                }
                if path.extension().is_none_or(|ext| ext != "rs") {
                    continue;
                }
                let source = std::fs::read_to_string(&path).unwrap();
                let production = source.split("#[cfg(test)]").next().unwrap_or_default();
                let calls = production
                    .matches("refuse_host_launchers()")
                    .count()
                    .saturating_sub(usize::from(
                        production.contains("pub fn refuse_host_launchers()"),
                    ));
                if calls > 0 {
                    setters.push(
                        path.strip_prefix(&root)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        assert_eq!(setters, ["main.rs"]);
        let own = std::fs::read_to_string(root.join("host_launch_guard.rs")).unwrap();
        let production = own.split("#[cfg(test)]").next().unwrap_or_default();
        for forbidden in ["axum", "Request", "HeaderMap", "serde", "Json"] {
            assert!(
                !production.contains(forbidden),
                "host_launch_guard must not read request content (found `{forbidden}`)"
            );
        }
    }
}
