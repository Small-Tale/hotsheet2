//! The notifier plugin contract and the process runner shared by `speak` and external
//! notifiers.

use std::io::{Read, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::capability::NotifierDescriptor;
use crate::render::Rendered;
use crate::settings::Resolved;

/// A failed delivery. `retryable` errors (network, 5xx, rate limit, timeout) are retried
/// with backoff; permanent ones (bad settings, rejected credentials) are not.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct DeliveryError {
    pub message: String,
    pub retryable: bool,
}

impl DeliveryError {
    pub fn retryable(message: impl Into<String>) -> DeliveryError {
        DeliveryError {
            message: message.into(),
            retryable: true,
        }
    }

    pub fn permanent(message: impl Into<String>) -> DeliveryError {
        DeliveryError {
            message: message.into(),
            retryable: false,
        }
    }
}

/// A notifier plugin: a descriptor plus a delivery function.
pub trait Notifier: Send + Sync {
    fn descriptor(&self) -> &NotifierDescriptor;
    /// Deliver one rendered message for `channel` (the configured channel id). Returns an
    /// optional provider-side message id.
    fn deliver(
        &self,
        channel: &str,
        rendered: &Rendered,
        settings: &Resolved,
    ) -> Result<Option<String>, DeliveryError>;

    /// A digest of the code this notifier runs, for notifiers whose code can change
    /// after a channel approved it (external plugins, HS2-208RB1). `None` for built-ins.
    fn content_digest(&self) -> Option<Result<String, String>> {
        None
    }
}

/// The result of a finished child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOutput {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs a program without a shell. Injectable so tests never speak aloud or spawn plugins.
pub trait CommandRunner: Send + Sync {
    fn run(
        &self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<ProcessOutput, DeliveryError>;
}

/// Environment variables a notifier process inherits; everything else is cleared, so a
/// credential in the server's or CLI's environment (a `HOTSHEET_API_KEY_*` override, a
/// provider token) never reaches a plugin (HS2-VK4W6F, docs/32 §32.6: credentials travel
/// only on stdin). The list matches the code plugin host's (`hotsheet_plugin_host::host::
/// ALLOWED_ENV`, docs/38 §38.6), plus what speech and desktop notifiers need to reach the
/// user's session and what Windows needs to resolve and run a program.
pub const ALLOWED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "USERNAME",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "SystemRoot",
    "SYSTEMROOT",
    "windir",
    "COMSPEC",
    "PATHEXT",
    "LANG",
    "TZ",
    "TMPDIR",
    "TEMP",
    "TMP",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "all_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "WAYLAND_DISPLAY",
];

/// Whether a variable named `name` passes to a notifier process: the allowlist and the
/// locale family (`LC_*`). Nothing named `HOTSHEET_*` passes.
pub fn passes_to_notifier(name: &str) -> bool {
    !name.starts_with("HOTSHEET_") && (ALLOWED_ENV.contains(&name) || name.starts_with("LC_"))
}

/// The environment a notifier process starts with, from the parent's `vars`.
pub fn notifier_env(
    vars: impl IntoIterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    vars.into_iter()
        .filter(|(name, _)| name.to_str().is_some_and(passes_to_notifier))
        .collect()
}

/// Spawns real processes, killing one that outlives `timeout`.
#[derive(Debug, Default, Clone, Copy)]
pub struct LiveRunner;

impl CommandRunner for LiveRunner {
    fn run(
        &self,
        program: &str,
        args: &[String],
        stdin: Option<&[u8]>,
        timeout: Duration,
    ) -> Result<ProcessOutput, DeliveryError> {
        let inherited = notifier_env(std::env::vars_os());
        // HS2-E5B0K0: resolve the program against the PATH the child will have, so the
        // cleared environment never makes the standard library fork this process.
        let search = inherited
            .iter()
            .find(|(name, _)| name == "PATH")
            .map(|(_, value)| value.clone());
        let mut child = hotsheet_ticketing::git::launch_resolved(program, search.as_deref(), None)
            .args(args)
            .env_clear()
            .envs(inherited)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| DeliveryError::permanent(format!("could not start '{program}': {e}")))?;
        if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
            // A plugin that exits without reading stdin closes the pipe; its exit status
            // and output then explain the failure, so a write error is not reported here.
            let _ = pipe.write_all(input);
        }
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let out_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = stdout.as_mut() {
                let _ = pipe.read_to_end(&mut buf); // Keep any stdout already read for result parsing.
            }
            buf
        });
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.read_to_end(&mut buf); // Keep any stderr already read for failure diagnostics.
            }
            buf
        });
        let started = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() >= timeout => {
                    let _ = child.kill(); // best-effort: it may already have exited
                    let _ = child.wait(); // best-effort reap after the kill
                    return Err(DeliveryError::retryable(format!(
                        "'{program}' did not finish within {}s",
                        timeout.as_secs()
                    )));
                }
                // Local child-process wait; no network request is issued here.
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    return Err(DeliveryError::retryable(format!(
                        "waiting for '{program}': {e}"
                    )));
                }
            }
        };
        Ok(ProcessOutput {
            success: status.success(),
            code: status.code(),
            stdout: out_reader.join().unwrap_or_default(),
            stderr: err_reader.join().unwrap_or_default(),
        })
    }
}

/// The last `max` bytes of a process stream as lossy text, for error messages.
pub(crate) fn tail(bytes: &[u8], max: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    if text.len() <= max {
        return text.to_string();
    }
    let mut start = text.len() - max;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &text[start..])
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn live_runner_passes_stdin_and_collects_output() {
        let out = LiveRunner
            .run(
                "sh",
                &["-c".into(), "cat; echo err >&2; exit 3".into()],
                Some(b"hello"),
                Duration::from_secs(10),
            )
            .unwrap();
        assert!(!out.success);
        assert_eq!(out.code, Some(3));
        assert_eq!(out.stdout, b"hello");
        assert_eq!(tail(&out.stderr, 100), "err");
    }

    #[test]
    fn live_runner_kills_a_process_past_its_timeout() {
        let err = LiveRunner
            .run(
                "sh",
                &["-c".into(), "sleep 5".into()],
                None,
                Duration::from_millis(100),
            )
            .unwrap_err();
        assert!(
            err.retryable && err.message.contains("did not finish"),
            "{err}"
        );
    }

    #[test]
    fn missing_program_is_permanent() {
        let err = LiveRunner
            .run(
                "hotsheet-no-such-program",
                &[],
                None,
                Duration::from_secs(1),
            )
            .unwrap_err();
        assert!(!err.retryable);
    }

    /// HS2-VK4W6F: credentials and other variables of the parent never reach a notifier.
    #[test]
    fn hs2_vk4w6f_notifier_env_keeps_only_the_allowlist() {
        let vars = [
            ("PATH", "/usr/bin:/bin"),
            ("HOME", "/Users/synthetic"),
            ("LC_ALL", "en_US.UTF-8"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
            (
                "HOTSHEET_API_KEY_NOTIFY_TEAM_WEBHOOK_URL",
                "https://hooks.example.invalid/secret",
            ),
            ("HOTSHEET_HOME", "/Users/synthetic/.hotsheet"),
            ("GITHUB_TOKEN", "ghp_synthetic"),
            ("AWS_SECRET_ACCESS_KEY", "synthetic"),
            ("OPENAI_API_KEY", "sk-synthetic"),
        ]
        .map(|(name, value)| (name.into(), value.into()));
        let kept: Vec<String> = notifier_env(vars)
            .into_iter()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        assert_eq!(kept, ["PATH", "HOME", "LC_ALL", "XDG_RUNTIME_DIR"]);
        assert!(
            ALLOWED_ENV
                .iter()
                .all(|name| !name.starts_with("HOTSHEET_"))
        );
    }

    /// HS2-VK4W6F: a real child sees only allowed variables, and still runs from `PATH`.
    #[test]
    fn hs2_vk4w6f_live_runner_starts_children_with_a_cleared_environment() {
        let out = LiveRunner
            .run(
                "sh",
                &["-c".into(), "env".into()],
                None,
                Duration::from_secs(10),
            )
            .unwrap();
        assert!(out.success);
        let names: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
            .collect();
        // A shell may set a few of its own (PWD, SHLVL, _); everything else is allowed.
        let unexpected: Vec<&String> = names
            .iter()
            .filter(|name| {
                !passes_to_notifier(name)
                    && !["PWD", "OLDPWD", "SHLVL", "_"].contains(&name.as_str())
            })
            .collect();
        assert!(unexpected.is_empty(), "{unexpected:?}");
        // The test process has variables a notifier must not see (the test runner's own).
        let shell_own = ["PWD", "OLDPWD", "SHLVL", "_", "__CF_USER_TEXT_ENCODING"];
        let parent_only: Vec<String> = std::env::vars()
            .map(|(name, _)| name)
            .filter(|name| !passes_to_notifier(name) && !shell_own.contains(&name.as_str()))
            .collect();
        assert!(
            !parent_only.is_empty(),
            "the parent has variables to withhold"
        );
        let leaked: Vec<&String> = parent_only
            .iter()
            .filter(|name| names.contains(name))
            .collect();
        assert!(leaked.is_empty(), "{leaked:?}");
    }

    #[test]
    fn tail_keeps_the_end_on_a_char_boundary() {
        assert_eq!(tail("abcdé".as_bytes(), 2), "…é");
    }
}
