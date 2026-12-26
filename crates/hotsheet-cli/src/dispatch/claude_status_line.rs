//! Opt-in Claude Code status-line command chaining (HS2-B93V1H).

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::net::IpAddr;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Result;
use hotsheet_ai_drive::UsageReaders;
use hotsheet_ai_drive::claude_status_line::ClaudeStatusLineReport;
use hotsheet_aitools::ai_drive_plugin::AiDriveRoute;
use hotsheet_cli::launched_env;
use hotsheet_terminals::native_profile::{
    PROFILE_DIRECTORY_ENV, PROFILE_TOKEN_ENV, PROFILE_TOKEN_HEADER,
};
use ureq::http::Uri;

use crate::urlencoding_component;

const MAX_OBSERVATION_INPUT_BYTES: u64 = 256 * 1024;
const REPORT_TIMEOUT: Duration = Duration::from_millis(250);

pub(crate) fn run(command: &[OsString]) -> Result<()> {
    let observed_at =
        u64::try_from(time::OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000_000)
            .unwrap_or(0);
    let mut source = io::stdin().lock();
    let mut prefix = Vec::new();
    source
        .by_ref()
        .take(MAX_OBSERVATION_INPUT_BYTES + 1)
        .read_to_end(&mut prefix)?;
    let bounded = prefix.len() as u64 <= MAX_OBSERVATION_INPUT_BYTES;
    let status = if let Some((program, arguments)) = command.split_first() {
        let mut child = hotsheet_ticketing::git::launch(program)
            .args(arguments)
            .stdin(Stdio::piped())
            .spawn()?;
        // Keep stdout/stderr and the user's command semantics. An early reader exit may
        // close stdin before we finish writing and still have a valid status-line result.
        if let Some(mut input) = child.stdin.take()
            && input.write_all(&prefix).is_ok()
        {
            // The child's exit status remains authoritative after a partial copy.
            let _ = io::copy(&mut source, &mut input);
        }
        Some(child.wait()?)
    } else {
        None
    };
    // HS2-K6GW4E: the input is reduced only when a Hot Sheet terminal can take the
    // report, after the chained command, so the displayed line never waits on it. The
    // approved `ai-drive` package reads it when there is one; otherwise it is read here.
    if bounded
        && let Some(endpoint) = report_endpoint()
        && let Some(reading) = status_line_readers().parse_claude_status_line(&prefix, observed_at)
    {
        report(endpoint, &reading);
    }
    if let Some(status) = status
        && !status.success()
    {
        std::process::exit(hotsheet_cli::exit_code_of(status));
    }
    Ok(())
}

/// The packaged `ai-drive` beside this executable on a supervisor of this command's own,
/// when it is approved; in process otherwise (HS2-K6GW4E).
fn status_line_readers() -> UsageReaders {
    UsageReaders::admitted(
        AiDriveRoute::beside_executable(
            &hotsheet_plugins::hotsheet_home(),
            "hotsheet-cli",
            env!("CARGO_PKG_VERSION"),
        )
        .as_ref(),
    )
}

/// The terminal's loopback report URL and the server secret, when this status line runs
/// in a Hot Sheet terminal.
fn report_endpoint() -> Option<(String, String)> {
    launched_env::value("HOTSHEET_SERVER")
        .zip(launched_env::value("HOTSHEET_SECRET"))
        .zip(launched_env::value("HOTSHEET_TERMINAL_ID"))
        .and_then(|((server, secret), terminal)| {
            local_endpoint(&server, &terminal).map(|url| (url, secret))
        })
}

fn report((url, secret): (String, String), reading: &ClaudeStatusLineReport) {
    let client = hotsheet_http::build(
        hotsheet_http::config()
            .max_redirects(0)
            .timeout_global(Some(REPORT_TIMEOUT)),
    );
    // Delivery is best effort. Keep the credential in this request header and the
    // report out of output so telemetry never changes the displayed status line.
    if let Ok(body) = serde_json::to_vec(reading) {
        // A delivery failure affects this sample only. Each invocation reports independently.
        let mut request = client
            .post(url)
            .header("X-Hotsheet-Secret", &secret)
            .header("Content-Type", "application/json");
        if let Some(token) = profile_token_for_report() {
            request = request.header(PROFILE_TOKEN_HEADER, &token);
        }
        let _ = request.send(body.as_slice()); // Best-effort delivery must never change the user status line.
    }
}

/// A named launch's proof is usable only while the status-line process still inherits
/// the selected native directory. An unverified marker keeps a report session-local
/// even if the host has restarted or the original PTY owner is too old to retain proof.
fn profile_token_for_report() -> Option<String> {
    let token = launched_env::value(PROFILE_TOKEN_ENV)?;
    let expected = launched_env::value(PROFILE_DIRECTORY_ENV);
    let actual = launched_env::value("CLAUDE_CONFIG_DIR");
    Some(
        if profile_directory_matches(expected.as_deref(), actual.as_deref()) {
            token
        } else {
            "unverified".into()
        },
    )
}

fn profile_directory_matches(expected: Option<&str>, actual: Option<&str>) -> bool {
    let canonical = |directory: &str| {
        let path = std::path::Path::new(directory);
        path.is_absolute()
            .then(|| hotsheet_sync::paths::canonicalize(path).ok())
            .flatten()
    };
    expected
        .and_then(canonical)
        .zip(actual.and_then(canonical))
        .is_some_and(|(expected, actual)| expected == actual && actual.is_dir())
}

fn local_endpoint(origin: &str, terminal: &str) -> Option<String> {
    let uri: Uri = origin.parse().ok()?;
    let host = uri
        .host()?
        .trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .ok()?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || !host.is_loopback()
        || uri.port_u16().is_none()
        || uri.authority()?.as_str().contains('@')
        || uri.path() != "/"
        || uri.query().is_some()
    {
        return None;
    }
    Some(format!(
        "{}/terminals/{}/provider-usage",
        origin.trim_end_matches('/'),
        urlencoding_component(terminal)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_62m866_status_line_proof_requires_the_selected_canonical_profile() {
        let fixture = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let expected = fixture.path().to_str().unwrap();
        assert!(profile_directory_matches(Some(expected), Some(expected)));
        assert!(!profile_directory_matches(
            Some(expected),
            Some(other.path().to_str().unwrap())
        ));
        assert!(!profile_directory_matches(Some(expected), None));
        assert!(!profile_directory_matches(None, Some(expected)));
        assert!(!profile_directory_matches(
            Some("relative"),
            Some("relative")
        ));
    }

    #[test]
    fn hs2_b93v1h_status_line_credential_routes_only_to_a_literal_loopback_origin() {
        assert_eq!(
            local_endpoint("http://127.0.0.1:4175", "a/b"),
            Some("http://127.0.0.1:4175/terminals/a%2Fb/provider-usage".into())
        );
        assert!(local_endpoint("http://[::1]:4175/", "terminal").is_some());
        for origin in [
            "http://localhost:4175",
            "http://127.0.0.1",
            "http://127.0.0.1:4175?target=untrusted",
            "http://127.0.0.1:4175/nested",
            "http://127.0.0.1@192.0.2.1:4175",
            "https://192.0.2.1:4175",
        ] {
            assert!(local_endpoint(origin, "terminal").is_none(), "{origin}");
        }
    }
}
