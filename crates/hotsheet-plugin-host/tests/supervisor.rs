//! HS2-XY0VTN: the supervisor drives a real plugin process (`hs-plugin-diagnostics`) over
//! both transports through its whole lifecycle — trust, handshake failures, concurrency,
//! streams, deadlines, crashes, backoff, the circuit, idle exit and orderly stop. Waits
//! are on supervisor events, never fixed sleeps.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::{ALLOWED_ENV, CallStream, HostConfig, PluginHost, PluginStatus};
use hotsheet_plugin_protocol::diagnostics::method;
use hotsheet_plugin_protocol::{PluginError, Transport, code, v1};

const ID: &str = "diag";
const WAIT: Duration = Duration::from_secs(20);

struct Fixture {
    _root: tempfile::TempDir,
    home: PathBuf,
    plugins: PathBuf,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().expect("temp dir");
    let home = root.path().join("home");
    let plugins = root.path().join("plugins");
    std::fs::create_dir_all(&home).expect("home");
    Fixture {
        home,
        plugins,
        _root: root,
    }
}

/// Writes a plugin directory whose executable is the diagnostics test plugin.
fn write_plugin(plugins: &Path, id: &str, args: &[&str], capabilities: &[&str]) -> PathBuf {
    let dir = plugins.join(id);
    std::fs::create_dir_all(dir.join("bin")).expect("plugin dir");
    // HS2-4TCTEW: the stable snapshot, never the uplifted target path.
    let exe = workspace_bin::path("hs-plugin-diagnostics");
    let exe = exe.as_path();
    let target = dir.join("bin").join(exe.file_name().expect("exe name"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(exe, &target).expect("link plugin binary");
    #[cfg(not(unix))]
    std::fs::copy(exe, &target).expect("copy plugin binary");
    let quote = |items: &[&str]| {
        items
            .iter()
            .map(|item| format!("{item:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let manifest = format!(
        "id = \"{id}\"\ndisplay_name = \"Diagnostics\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [{}]\n\n[executable]\nprogram = \"bin/{}\"\nargs = [{}]\n",
        quote(capabilities),
        target.file_name().expect("name").to_string_lossy(),
        quote(args),
    );
    std::fs::write(dir.join("manifest.toml"), manifest).expect("manifest");
    dir
}

fn config(f: &Fixture) -> HostConfig {
    let mut config = HostConfig::new(f.home.clone(), "hotsheet-test", "0.0.0");
    config.handshake_timeout = Duration::from_secs(10);
    config.default_deadline = Duration::from_secs(10);
    config.shutdown_grace = Duration::from_secs(2);
    config.backoff_initial = Duration::from_millis(100);
    config.backoff_max = Duration::from_millis(400);
    config.circuit_crashes = 3;
    config.circuit_window = Duration::from_secs(120);
    config
}

/// A host with one approved diagnostics plugin.
fn host_with(f: &Fixture, config: HostConfig, args: &[&str]) -> Arc<PluginHost> {
    let dir = write_plugin(&f.plugins, ID, args, &["diagnostics"]);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register");
    host.trust_store().approve(ID, &dir).expect("approve");
    host
}

fn echo(host: &Arc<PluginHost>, text: &str) -> Result<String, PluginError> {
    host.call::<_, v1::EchoResponse>(
        ID,
        method::ECHO,
        &v1::EchoRequest {
            text: text.into(),
            data: vec![7; 3],
        },
        None,
    )
    .map(|r| r.text)
}

fn exit(host: &Arc<PluginHost>) -> PluginError {
    host.call::<_, v1::Empty>(ID, method::EXIT, &v1::ExitRequest { status: 9 }, None)
        .expect_err("the plugin exits without answering")
}

fn running_pid(host: &PluginHost) -> u32 {
    match host.status(ID) {
        Some(PluginStatus::Running { pid, .. }) => pid,
        other => panic!("expected Running, got {other:?}"),
    }
}

fn wait_stopped(host: &PluginHost) {
    assert!(
        host.wait_for_status(ID, WAIT, |s| *s == PluginStatus::Stopped),
        "status stayed {:?}",
        host.status(ID)
    );
}

#[test]
fn hs2_kcytg1_relative_approved_package_launches_from_its_own_data_directory() {
    let root = tempfile::tempdir_in(".").expect("test directory inside the current directory");
    let package = write_plugin(&root.path().join("plugins"), ID, &[], &["diagnostics"]);
    let relative_root = Path::new(root.path().file_name().expect("test directory name"));
    let relative_package = relative_root.join("plugins").join(ID);
    let host = PluginHost::new(HostConfig::new(
        root.path().join("home"),
        "hotsheet-test",
        "1",
    ));
    host.register(&relative_package)
        .expect("register relative package");
    assert!(echo(&host, "unapproved").is_err());
    host.trust_store()
        .approve(ID, &package)
        .expect("approve package");
    assert_eq!(
        echo(&host, "approved").expect("handshake and echo"),
        "approved"
    );
    host.shutdown_all();
}

#[test]
fn hs2_xy0vtn_calls_work_on_both_transports_and_the_host_preference_wins() {
    for (offered, expected) in [
        (
            vec![Transport::Protobuf, Transport::Json],
            Transport::Protobuf,
        ),
        (vec![Transport::Json, Transport::Protobuf], Transport::Json),
    ] {
        let f = fixture();
        let mut config = config(&f);
        config.transports = offered;
        let host = host_with(&f, config, &[]);
        assert_eq!(host.status(ID), Some(PluginStatus::Stopped), "lazy start");
        assert_eq!(echo(&host, "hello").expect("echo"), "hello");
        match host.status(ID) {
            Some(PluginStatus::Running {
                transport,
                plugin_version,
                ..
            }) => {
                assert_eq!(transport, expected);
                assert!(!plugin_version.is_empty());
            }
            other => panic!("expected Running, got {other:?}"),
        }
    }
    // A plugin that only speaks JSON gets JSON even when the host prefers protobuf.
    let f = fixture();
    let host = host_with(&f, config(&f), &["--transports", "json"]);
    echo(&host, "x").expect("echo");
    assert!(matches!(
        host.status(ID),
        Some(PluginStatus::Running {
            transport: Transport::Json,
            ..
        })
    ));
}

#[test]
fn hs2_xy0vtn_streams_deliver_every_item_and_an_early_drop_cancels() {
    let f = fixture();
    let host = host_with(&f, config(&f), &[]);
    let stream: CallStream<v1::CountItem, v1::CountResponse> = host
        .stream(ID, method::COUNT, &v1::CountRequest { count: 2_000 }, None)
        .expect("stream");
    let mut seen = Vec::new();
    let mut stream = stream;
    for item in stream.by_ref() {
        seen.push(item.expect("item").seq);
    }
    assert_eq!(seen, (0..2_000).collect::<Vec<_>>());
    assert_eq!(stream.finish().expect("response").sent, 2_000);

    let mut endless: CallStream<v1::CountItem, v1::CountResponse> = host
        .stream(
            ID,
            method::COUNT,
            &v1::CountRequest { count: u64::MAX },
            None,
        )
        .expect("stream");
    for _ in 0..5 {
        endless.next().expect("item").expect("ok");
    }
    let pid = running_pid(&host);
    drop(endless);
    // The connection is still healthy after the cancel.
    assert_eq!(echo(&host, "after").expect("echo"), "after");
    assert_eq!(running_pid(&host), pid);
}

#[test]
fn hs2_xy0vtn_concurrent_calls_multiplex_and_deadlines_cancel() {
    let f = fixture();
    let host = host_with(&f, config(&f), &[]);
    echo(&host, "warm").expect("start");
    let slow = {
        let host = host.clone();
        std::thread::spawn(move || {
            host.call::<_, v1::Empty>(
                ID,
                method::SLEEP,
                &v1::SleepRequest { millis: 60_000 },
                Some(Duration::from_millis(300)),
            )
        })
    };
    let workers: Vec<_> = (0..8)
        .map(|n| {
            let host = host.clone();
            std::thread::spawn(move || echo(&host, &format!("w{n}")))
        })
        .collect();
    for (n, worker) in workers.into_iter().enumerate() {
        assert_eq!(
            worker.join().expect("thread").expect("echo"),
            format!("w{n}")
        );
    }
    let timed_out = slow.join().expect("thread").expect_err("deadline");
    assert_eq!(timed_out.code, code::DEADLINE_EXCEEDED);
    assert_eq!(echo(&host, "still up").expect("echo"), "still up");
}

#[test]
fn hs2_xy0vtn_plugin_errors_pass_through_unchanged() {
    let f = fixture();
    let host = host_with(&f, config(&f), &[]);
    let error = PluginError::rate_limited(Some(42));
    let got = host
        .call::<_, v1::Empty>(
            ID,
            method::FAIL,
            &v1::FailRequest {
                error: Some(error.clone()),
            },
            None,
        )
        .expect_err("fails");
    assert_eq!(got, error);
    let unsupported = host
        .call::<_, v1::Empty>(ID, "ticket_source.Get", &v1::Empty {}, None)
        .expect_err("unsupported");
    assert_eq!(unsupported.code, code::UNSUPPORTED);
    let unknown = host
        .call::<_, v1::Empty>("nope", method::ECHO, &v1::Empty {}, None)
        .expect_err("unknown");
    assert_eq!(unknown.code, code::NOT_FOUND);
}

#[test]
fn hs2_xy0vtn_the_plugin_sees_only_allowlisted_environment() {
    let f = fixture();
    // HS2-QNVN0V: Windows may add this name when starting a process. Require
    // evidence from this same executable with a cleared environment, rather
    // than enlarging the host's inheritance contract or trusting every name
    // a baseline happens to contain. Keep coverage output in its collector.
    let architecture = "PROCESSOR_ARCHITECTURE";
    assert!(!ALLOWED_ENV.contains(&architecture));
    let profile_destination = "LLVM_PROFILE_FILE";
    let expects_profile_destination =
        cfg!(coverage) && std::env::var_os(profile_destination).is_some();
    let mut baseline = std::process::Command::new(workspace_bin::path("hs-plugin-diagnostics"));
    baseline
        .arg("--environment-names")
        .current_dir(&f.home)
        .env_clear();
    if expects_profile_destination {
        baseline.env(
            profile_destination,
            std::env::var_os(profile_destination).expect("profile destination"),
        );
    }
    let baseline = baseline
        .output()
        .expect("launch cleared-environment plugin");
    assert!(
        baseline.status.success(),
        "environment-name diagnostic exits"
    );
    let baseline: Vec<String> =
        serde_json::from_slice(&baseline.stdout).expect("environment names only");
    assert!(!baseline.iter().any(|name| name == "HOTSHEET_HOME"));
    assert!(!baseline.iter().any(|name| name == "HOTSHEET_PLUGIN_ID"));
    assert_eq!(
        baseline.iter().any(|name| name == profile_destination),
        expects_profile_destination
    );
    let host = host_with(&f, config(&f), &[]);
    let env: v1::EnvironmentResponse = host
        .call(ID, method::ENVIRONMENT, &v1::Empty {}, None)
        .expect("environment");
    assert!(env.names.contains(&"HOTSHEET_PLUGIN_ID".to_string()));
    assert!(env.names.contains(&"HOTSHEET_PLUGIN_DATA_DIR".to_string()));
    assert!(
        env.names
            .contains(&"HOTSHEET_PROVIDER_RATE_LIMIT_HOME".to_string())
    );
    // HS2-FT4M8G: exercise the real child's environment in both host builds.
    assert_eq!(
        env.names.iter().any(|name| name == profile_destination),
        expects_profile_destination
    );
    for name in &env.names {
        assert!(
            ALLOWED_ENV.contains(&name.as_str())
                || name.starts_with("LC_")
                || name.starts_with("HOTSHEET_PLUGIN_")
                || name == "HOTSHEET_PROVIDER_RATE_LIMIT_HOME"
                || (expects_profile_destination && name == profile_destination)
                || (cfg!(windows) && name == architecture && baseline.contains(name))
                // HS2-2Y677N: a coverage-instrumented plugin's own profiler runtime sets
                // this at startup; the host never passes it.
                || name == "__LLVM_PROFILE_RT_INIT_ONCE",
            "{name} leaked into the plugin"
        );
    }
    // The test process has HOTSHEET_HOME set by .cargo/config.toml; it must not leak.
    assert!(std::env::var_os("HOTSHEET_HOME").is_some());
    assert!(!env.names.contains(&"HOTSHEET_HOME".to_string()));
    assert!(
        f.home.join("plugin-data").join(ID).is_dir(),
        "data dir created"
    );
    host.shutdown_all();
}

#[test]
fn hs2_xy0vtn_a_crash_fails_the_call_backs_off_and_restarts() {
    let f = fixture();
    let host = host_with(&f, config(&f), &["--stderr", "boom-marker"]);
    echo(&host, "up").expect("start");
    let first = running_pid(&host);
    let crashed = exit(&host);
    assert_eq!(crashed.code, code::UNAVAILABLE);
    assert!(
        crashed.message.contains("boom-marker"),
        "stderr tail: {}",
        crashed.message
    );
    assert!(
        host.wait_for_status(ID, WAIT, |s| !matches!(s, PluginStatus::Running { .. })),
        "the crash is noticed"
    );
    // During the backoff, calls fail fast with a retry hint.
    if let Some(PluginStatus::BackingOff { .. }) = host.status(ID) {
        let refused = echo(&host, "too soon").expect_err("backing off");
        assert_eq!(refused.code, code::UNAVAILABLE);
        assert!(refused.retry_after_seconds.is_some());
    }
    wait_stopped(&host);
    assert_eq!(echo(&host, "again").expect("restarted"), "again");
    assert_ne!(running_pid(&host), first);
}

/// HS2-N2D8GH: the caller learns of a crash before the reader thread collects the
/// closed connection. In that window the status already reports the backoff (never
/// Stopped) and a call is refused with the backoff's retry hint, not "closing".
#[test]
fn hs2_n2d8gh_a_call_right_after_a_crash_sees_the_backoff() {
    let f = fixture();
    let mut config = config(&f);
    // Long enough that the backoff cannot lapse between the crash and the checks.
    config.backoff_initial = Duration::from_secs(30);
    config.backoff_max = Duration::from_secs(30);
    config.circuit_crashes = 10;
    let host = host_with(&f, config, &[]);
    for round in 0..200 {
        echo(&host, "up").expect("start");
        exit(&host);
        let status = host.status(ID);
        assert!(
            matches!(status, Some(PluginStatus::BackingOff { .. })),
            "round {round}: status right after the crash was {status:?}"
        );
        let refused = echo(&host, "too soon").expect_err("backing off");
        assert_eq!(refused.code, code::UNAVAILABLE);
        assert!(
            refused.retry_after_seconds.is_some(),
            "round {round}: refused without a retry hint: {refused:?}"
        );
        assert!(host.reset(ID), "reset clears the backoff");
    }
}

/// HS2-3AVZQE: in the same window, a crash that reaches the circuit limit already
/// reports the open circuit, never the backoff it will not start.
#[test]
fn hs2_3avzqe_a_crash_that_opens_the_circuit_reports_it_at_once() {
    let f = fixture();
    let mut config = config(&f);
    config.circuit_crashes = 1;
    let host = host_with(&f, config, &[]);
    for round in 0..200 {
        echo(&host, "up").expect("start");
        exit(&host);
        let status = host.status(ID);
        assert!(
            matches!(status, Some(PluginStatus::CircuitOpen { .. })),
            "round {round}: status right after the crash was {status:?}"
        );
        let refused = echo(&host, "x").expect_err("disabled");
        assert!(refused.message.contains("disabled"), "{}", refused.message);
        assert!(host.reset(ID), "reset closes the circuit");
    }
}

#[test]
fn hs2_xy0vtn_repeated_crashes_open_the_circuit_until_reset() {
    let f = fixture();
    // HS2-2Y677N: a closed connection stops reporting Running a moment before the
    // supervisor records its crash, so wait for the recorded outcome itself. A backoff
    // long enough that a slow (coverage) waiter cannot miss it keeps that observable.
    let mut config = config(&f);
    config.backoff_initial = Duration::from_secs(1);
    config.backoff_max = Duration::from_secs(1);
    let host = host_with(&f, config, &[]);
    for _ in 0..3 {
        wait_stopped(&host);
        echo(&host, "up").expect("start");
        exit(&host);
        assert!(host.wait_for_status(ID, WAIT, |s| matches!(
            s,
            PluginStatus::BackingOff { .. } | PluginStatus::CircuitOpen { .. }
        )));
    }
    assert!(matches!(
        host.status(ID),
        Some(PluginStatus::CircuitOpen { .. })
    ));
    let refused = echo(&host, "x").expect_err("disabled");
    assert!(refused.message.contains("disabled"), "{}", refused.message);
    assert!(host.reset(ID));
    assert_eq!(echo(&host, "back").expect("reset works"), "back");
}

#[test]
fn hs2_xy0vtn_an_idle_plugin_exits_and_restarts_on_demand() {
    let f = fixture();
    let mut config = config(&f);
    config.idle_timeout = Duration::from_millis(300);
    let host = host_with(&f, config, &[]);
    echo(&host, "up").expect("start");
    let first = running_pid(&host);
    // An idle exit is not a crash: straight to Stopped, no backoff.
    wait_stopped(&host);
    assert_eq!(echo(&host, "again").expect("restart"), "again");
    assert_ne!(running_pid(&host), first);
}

#[test]
fn hs2_xy0vtn_a_long_call_keeps_an_idle_plugin_alive() {
    let f = fixture();
    let mut config = config(&f);
    config.idle_timeout = Duration::from_millis(200);
    let host = host_with(&f, config, &[]);
    host.call::<_, v1::Empty>(ID, method::SLEEP, &v1::SleepRequest { millis: 600 }, None)
        .expect("a call longer than the idle timeout completes");
}

#[test]
fn hs2_xy0vtn_stop_is_orderly_and_not_a_crash() {
    let f = fixture();
    let host = host_with(&f, config(&f), &[]);
    echo(&host, "up").expect("start");
    host.stop(ID);
    assert_eq!(host.status(ID), Some(PluginStatus::Stopped));
    assert_eq!(
        echo(&host, "next").expect("restart without backoff"),
        "next"
    );
}

#[test]
fn hs2_xy0vtn_untrusted_or_changed_plugins_do_not_start() {
    let f = fixture();
    let dir = write_plugin(&f.plugins, ID, &[], &["diagnostics"]);
    let host = PluginHost::new(config(&f));
    host.register(&dir).expect("register");
    let refused = echo(&host, "x").expect_err("not approved");
    assert!(
        refused.message.contains("not trusted"),
        "{}",
        refused.message
    );
    // A trust refusal is a user decision, not a crash: no backoff.
    assert_eq!(host.status(ID), Some(PluginStatus::Stopped));

    host.trust_store().approve(ID, &dir).expect("approve");
    echo(&host, "ok").expect("approved");
    host.stop(ID);
    std::fs::write(dir.join("extra.txt"), "tampered").expect("change a file");
    let refused = echo(&host, "x").expect_err("changed");
    assert!(
        refused.message.contains("changed since it was trusted"),
        "{}",
        refused.message
    );
    assert!(host.check_trust(ID).is_err());

    // Plugins under a trusted root (first-party) need no approval.
    let f2 = fixture();
    let dir2 = write_plugin(&f2.plugins, ID, &[], &["diagnostics"]);
    let mut config2 = config(&f2);
    config2.trusted_roots = vec![f2.plugins.clone()];
    let host2 = PluginHost::new(config2);
    host2.register(&dir2).expect("register");
    assert_eq!(
        echo(&host2, "first-party").expect("trusted root"),
        "first-party"
    );
}

#[test]
fn hs2_xy0vtn_handshake_failures_are_reported_and_count_as_crashes() {
    let cases: [(&[&str], &str, bool); 4] = [
        (
            &["--exit-after-hello"],
            "failed its handshake: the plugin closed its output before the handshake",
            false,
        ),
        (
            &["--exit-before-hello"],
            "failed its handshake: it closed its input (",
            true,
        ),
        (
            &["--capability", "notifier"],
            "failed its handshake: incompatible plugin: the plugin reported capabilities",
            false,
        ),
        (
            &["--hang-at-hello"],
            "failed its handshake: no answer within 500 ms",
            false,
        ),
    ];
    for (args, expected, enlarge_hello) in cases {
        let f = fixture();
        let mut config = config(&f);
        if args == ["--hang-at-hello"] {
            config.handshake_timeout = Duration::from_millis(500);
        }
        config.backoff_initial = Duration::from_secs(60);
        config.backoff_max = config.backoff_initial;
        if enlarge_hello {
            // HS2-YV7Q0E: the child never reads stdin. The valid hello exceeds the pipe
            // buffer, so the host cannot finish writing before the child closes its input.
            config.host_name = "x".repeat(2 << 20);
        }
        let host = host_with(&f, config, args);
        let error = echo(&host, "x").expect_err("handshake fails");
        assert_eq!(error.code, code::UNAVAILABLE);
        assert!(
            error.message.contains(expected),
            "{args:?}: {}",
            error.message
        );
        #[cfg(unix)]
        if enlarge_hello {
            let broken_pipe = std::io::Error::from_raw_os_error(libc::EPIPE).to_string();
            assert!(error.message.contains(&broken_pipe), "{}", error.message);
        }
        match host.status(ID) {
            Some(PluginStatus::BackingOff {
                retry_in,
                last_error,
            }) => {
                assert!(retry_in > Duration::ZERO, "{args:?}");
                assert_eq!(last_error, error.message, "{args:?}");
            }
            other => panic!("{args:?}: expected recorded handshake backoff, got {other:?}"),
        }
        let retry = echo(&host, "too soon").expect_err("failed handshake backs off");
        assert_eq!(retry.code, code::UNAVAILABLE, "{args:?}");
        assert!(retry.retry_after_seconds.is_some_and(|seconds| seconds > 0));
        assert!(retry.message.contains(&error.message), "{}", retry.message);
    }
}

#[test]
fn hs2_5p32mr_ticket_source_calls_stay_on_the_configured_process() {
    use hotsheet_plugin_protocol::ticket_source::method as source;

    for preferred in [Transport::Json, Transport::Protobuf] {
        let f = fixture();
        let mut config = config(&f);
        config.transports = vec![preferred];
        let dir = write_plugin(
            &f.plugins,
            ID,
            &["--ticket-source-probe"],
            &["ticket_source"],
        );
        let host = PluginHost::new(config);
        host.register(&dir).expect("register");
        host.trust_store().approve(ID, &dir).expect("approve");
        let configure = Arc::new(v1::TicketSourceConfigureRequest {
            connection_id: "synthetic-a".into(),
            locator: "synthetic-project".into(),
            ..Default::default()
        });
        let session = host
            .configure_ticket_source(ID, configure.clone())
            .expect("configured");
        let describe = v1::TicketSourceDescribeRequest {
            connection_id: session.connection_id().into(),
        };
        let first = session.call(&source::DESCRIBE, &describe, None).unwrap();
        assert_eq!(first.features.first().map(String::as_str), Some("1"));
        assert_eq!(first.connection_id, session.connection_id());

        let same = host
            .configure_ticket_source(ID, configure.clone())
            .expect("idempotent configuration");
        let description = same.call(&source::DESCRIBE, &describe, None).unwrap();
        assert_eq!(
            description.features.first().map(String::as_str),
            Some("1"),
            "configured only once per process"
        );

        let other = host
            .configure_ticket_source(
                ID,
                Arc::new(v1::TicketSourceConfigureRequest {
                    connection_id: "synthetic-b".into(),
                    ..(*configure).clone()
                }),
            )
            .expect("distinct connection");
        let other_request = v1::TicketSourceDescribeRequest {
            connection_id: other.connection_id().into(),
        };
        assert!(other.call(&source::DESCRIBE, &other_request, None).is_ok());
        let wrong_scope = session
            .call(&source::DESCRIBE, &other_request, None)
            .unwrap_err();
        assert_eq!(wrong_scope.code, code::INVALID_ARGUMENT);

        let changed = Arc::new(v1::TicketSourceConfigureRequest {
            locator: "changed-project".into(),
            ..(*configure).clone()
        });
        let Err(conflict) = host.configure_ticket_source(ID, changed.clone()) else {
            panic!("the live connection configuration was overwritten");
        };
        assert_eq!(conflict.code, code::CONFLICT);

        let mut stream = session
            .stream(
                &source::WATCH,
                &v1::TicketSourceWatchRequest {
                    connection_id: session.connection_id().into(),
                    cursor: Some("previous-cursor".into()),
                },
                Some(WAIT),
            )
            .unwrap();
        let change = stream.next().expect("change event").unwrap();
        assert_eq!(change.cursor, "previous-cursor");
        assert_eq!(change.ticket.unwrap().native_id, "007");
        stream.finish().expect("completed stream");

        host.stop(ID);
        let stale = session
            .call(&source::DESCRIBE, &describe, None)
            .unwrap_err();
        assert_eq!(stale.code, code::UNAVAILABLE);
        let replacement = host
            .configure_ticket_source(ID, changed)
            .expect("configure replacement after stop");
        let description = replacement
            .call(&source::DESCRIBE, &describe, None)
            .unwrap();
        assert_eq!(
            description.features.first().map(String::as_str),
            Some("1"),
            "replacement needs a new Configure"
        );

        let synthetic_private = "synthetic-credential-must-not-appear";
        let rejected = Arc::new(v1::TicketSourceConfigureRequest {
            connection_id: "synthetic-rejected".into(),
            credentials: [("rejected_test_value".into(), synthetic_private.into())].into(),
            ..Default::default()
        });
        let Err(refusal) = host.configure_ticket_source(ID, rejected) else {
            panic!("expected rejection");
        };
        assert_eq!(refusal.code, code::AUTHENTICATION);
        assert!(!format!("{refusal:?}").contains(synthetic_private));
    }
}

#[test]
fn hs2_5p32mr_runtime_adapter_preserves_provider_errors_and_chunked_bytes() {
    use hotsheet_model::{CloseReason, StartedPhase, Timestamp};
    use hotsheet_plugin_host::RuntimeTicketProvider;
    use hotsheet_ticketing::wire::ApiAttachment;
    use hotsheet_ticketing::{
        ProviderCapabilities, ProviderDescriptor, ProviderError, ProviderPatch, TicketProvider,
        TicketQuery,
    };

    for preferred in [Transport::Json, Transport::Protobuf] {
        let f = fixture();
        let mut config = config(&f);
        config.transports = vec![preferred];
        let dir = write_plugin(
            &f.plugins,
            ID,
            &["--ticket-source-probe"],
            &["ticket_source"],
        );
        let host = PluginHost::new(config);
        host.register(&dir).expect("register source");
        host.trust_store()
            .approve(ID, &dir)
            .expect("approve source");
        let connection_id = "synthetic-connection";
        let descriptor = ProviderDescriptor {
            connection_id: connection_id.into(),
            provider: "synthetic".into(),
            display_name: "Synthetic source".into(),
            locator: "synthetic-project".into(),
            default: false,
            color: None,
            unverified_recovery: false,
            identity_review_required: false,
            identity_mismatch: false,
            store_unavailable: false,
            ticket_prefix: None,
            capabilities: ProviderCapabilities::git(),
        };
        let provider = RuntimeTicketProvider::open(
            host.clone(),
            ID.to_string(),
            Arc::new(v1::TicketSourceConfigureRequest {
                connection_id: connection_id.into(),
                locator: "synthetic-project".into(),
                ..Default::default()
            }),
            descriptor,
        )
        .unwrap();
        assert!(provider.descriptor().capabilities.update);
        assert!(provider.descriptor().capabilities.attachments);
        assert!(!provider.descriptor().capabilities.close);

        let original = provider.get("007").unwrap();
        assert_eq!(original.qualified_id, "synthetic-connection:007");
        assert!(!provider.streams_query());
        assert!(!provider.pages_by_keyset());
        assert_eq!(provider.query(&TicketQuery::default()).unwrap().len(), 1);
        let streaming_connection = "synthetic-stream-limit";
        let mut descriptor = provider.descriptor();
        descriptor.connection_id = streaming_connection.into();
        let streaming = RuntimeTicketProvider::open(
            host.clone(),
            ID.to_string(),
            Arc::new(v1::TicketSourceConfigureRequest {
                connection_id: streaming_connection.into(),
                locator: "synthetic-project".into(),
                ..Default::default()
            }),
            descriptor,
        )
        .unwrap();
        assert!(streaming.streams_query());
        let overrun = streaming
            .query(&TicketQuery {
                limit: Some(1),
                ..Default::default()
            })
            .expect_err("a provider cannot exceed the requested stream size");
        assert!(overrun.to_string().contains("requested row limit"));
        let late_error = streaming
            .query(&TicketQuery {
                text: Some("synthetic-late-error".into()),
                limit: Some(2),
                ..Default::default()
            })
            .expect_err("a late terminal error must reject the entire collection");
        assert!(late_error.to_string().contains("failed after a row"));
        assert!(streaming.pages_by_keyset());
        let too_many = streaming
            .query_after(&TicketQuery::default(), None, None, 1)
            .expect_err("a provider cannot exceed the requested page size");
        assert!(
            too_many
                .to_string()
                .contains("exceeded its requested limit")
        );
        let keyset = streaming
            .query_after(&TicketQuery::default(), None, None, 2)
            .expect("exactly bounded keyset");
        assert!(keyset.exhausted);
        assert_eq!(keyset.items.len(), 2);
        assert_eq!(keyset.items[1].ticket.native_id, "008");
        assert_eq!(keyset.items[1].resume.as_deref(), Some("after-008"));
        let timestamp = Timestamp::new("2026-06-01T00:00:00Z");
        let edit = ProviderPatch {
            expected_token: original.concurrency_token.clone(),
            title: Some("Edited probe title".into()),
            ..Default::default()
        };
        let updated = provider
            .update("007", timestamp.clone(), edit.clone())
            .unwrap();
        assert_eq!(updated.title, "Edited probe title");
        assert_eq!(provider.get("007").unwrap().title, updated.title);
        // HS2-F8SSG1: the probe advertises neither feature, so these writes are refused
        // before any request instead of reaching a plugin that might ignore them.
        assert!(!provider.descriptor().capabilities.milestones);
        assert!(!provider.descriptor().capabilities.due_dates);
        for (patch, capability) in [
            (
                ProviderPatch {
                    milestone: Some(Some("7K3M9P2QXA".into())),
                    ..Default::default()
                },
                "milestones",
            ),
            (
                ProviderPatch {
                    due_on: Some(None),
                    ..Default::default()
                },
                "due_dates",
            ),
        ] {
            match provider.update("007", timestamp.clone(), patch) {
                Err(ProviderError::Unsupported {
                    capability: got, ..
                }) => {
                    assert_eq!(got, capability);
                }
                other => panic!("expected Unsupported({capability}), got {other:?}"),
            }
        }
        assert_eq!(provider.get("007").unwrap().title, updated.title);
        let stale = provider.update("007", timestamp.clone(), edit).unwrap_err();
        assert!(stale.is_changed_since_read());
        assert!(provider.get("wrong-scope").is_err());
        let field = provider
            .update(
                "007",
                timestamp.clone(),
                ProviderPatch {
                    started_phase: Some(Some(StartedPhase::Working)),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(matches!(
            field,
            ProviderError::Unsupported {
                capability: "started_phase",
                ..
            }
        ));

        let unsupported = provider
            .close("007", timestamp.clone(), CloseReason::Completed, None)
            .unwrap_err();
        assert!(matches!(
            unsupported,
            ProviderError::Unsupported {
                capability: "close",
                ..
            }
        ));
        assert_eq!(
            provider.attachment_bytes("007", "ordinary").unwrap(),
            [1, 2, 3, 255]
        );
        assert!(provider.attachment_bytes("007", "invalid-offset").is_err());

        let attachment_data: Vec<u8> = (0..1_048_579).map(|index| (index % 251) as u8).collect();
        let attachment = ApiAttachment {
            id: "upload-probe".into(),
            filename: "synthetic.bin".into(),
            created_at: timestamp.to_string(),
            batch_id: None,
            batch_label: None,
            actor: None,
            purpose: None,
            annotations: vec![],
            crop: None,
            revision: None,
        };
        let updated = provider
            .add_attachment("007", attachment, attachment_data.clone())
            .unwrap();
        assert_eq!(updated.attachments[0].id, "upload-probe");
        let downloaded = provider
            .attachment_original_bytes("007", "upload-probe")
            .unwrap();
        assert_eq!(downloaded, attachment_data);
    }
}

#[test]
fn hs2_2rzvff_status_notices_cover_backoff_expiry_and_shutdown() {
    let f = fixture();
    let dir = write_plugin(&f.plugins, ID, &[], &["diagnostics"]);
    let mut config = config(&f);
    config.backoff_initial = Duration::from_secs(2);
    config.backoff_max = Duration::from_secs(4);
    let (notify, changed) = std::sync::mpsc::channel();
    let host = PluginHost::with_status_changes(config, move || {
        let _ = notify.send(());
    });

    host.register(&dir).unwrap();
    changed.recv_timeout(WAIT).unwrap();
    host.trust_store().approve(ID, &dir).unwrap();
    echo(&host, "first generation").unwrap();
    changed.recv_timeout(WAIT).unwrap();
    let first = running_pid(&host);
    host.register(&dir).unwrap();
    assert_eq!(running_pid(&host), first);
    assert!(changed.try_recv().is_err());

    assert_eq!(exit(&host).code, code::UNAVAILABLE);
    changed.recv_timeout(WAIT).unwrap();
    assert!(matches!(
        host.status(ID),
        Some(PluginStatus::BackingOff { .. })
    ));
    changed.recv_timeout(WAIT).unwrap();
    assert_eq!(host.status(ID), Some(PluginStatus::Stopped));

    echo(&host, "next generation").unwrap();
    changed.recv_timeout(WAIT).unwrap();
    assert_ne!(running_pid(&host), first);
    host.shutdown_all();
    changed.recv_timeout(WAIT).unwrap();
    assert_eq!(host.status(ID), Some(PluginStatus::Stopped));
    assert_eq!(
        echo(&host, "after shutdown").unwrap_err().code,
        code::UNAVAILABLE
    );
}

#[test]
fn hs2_2rzvff_trust_only_records_the_reviewed_digest() {
    let f = fixture();
    let dir = write_plugin(&f.plugins, ID, &[], &["diagnostics"]);
    let store = hotsheet_plugin_host::TrustStore::new(&f.home);
    let before = hotsheet_plugin_host::TrustStore::digest(&dir).unwrap();
    std::fs::write(dir.join("changed"), b"synthetic new bytes").unwrap();
    assert!(matches!(
        store.approve_reviewed(ID, &dir, &before),
        Err(hotsheet_plugin_host::TrustError::Changed { .. })
    ));
    assert!(store.approval(ID).unwrap().is_none());
    let current = hotsheet_plugin_host::TrustStore::digest(&dir).unwrap();
    assert_eq!(store.approve_reviewed(ID, &dir, &current).unwrap(), current);
    store.check(ID, &dir).unwrap();
}

#[test]
fn hs2_2rzvff_stale_shared_session_cannot_replay_an_update_after_rotation() {
    use hotsheet_plugin_protocol::ticket_source::method as source;

    let f = fixture();
    let dir = write_plugin(
        &f.plugins,
        ID,
        &["--ticket-source-probe"],
        &["ticket_source"],
    );
    let host = PluginHost::new(config(&f));
    host.register(&dir).unwrap();
    host.trust_store().approve(ID, &dir).unwrap();
    let initial = Arc::new(v1::TicketSourceConfigureRequest {
        connection_id: "synthetic-connection".into(),
        locator: "synthetic-one".into(),
        ..Default::default()
    });
    let old = host
        .configure_shared_ticket_source(ID, initial.clone())
        .unwrap();
    let first = running_pid(&host);
    host.configure_shared_ticket_source(ID, initial.clone())
        .unwrap();
    assert_eq!(first, running_pid(&host));

    let replaced = host
        .configure_shared_ticket_source(
            ID,
            Arc::new(v1::TicketSourceConfigureRequest {
                locator: "synthetic-two".into(),
                ..(*initial).clone()
            }),
        )
        .unwrap();
    assert_ne!(first, running_pid(&host));
    let stale = old
        .call(
            &source::UPDATE,
            &v1::TicketSourceUpdateRequest {
                ticket: Some(v1::TicketSourceRef {
                    connection_id: initial.connection_id.clone(),
                    native_id: "007".into(),
                }),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
    assert_eq!(stale.code, code::UNAVAILABLE);
    let status = replaced
        .call(
            &source::DESCRIBE,
            &v1::TicketSourceDescribeRequest {
                connection_id: initial.connection_id.clone(),
            },
            None,
        )
        .unwrap();
    assert_eq!(status.features.first().map(String::as_str), Some("1"));
}

/// Collects formatted `tracing` output for one test process.
#[derive(Clone, Default)]
struct CapturedLog(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for CapturedLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The process-wide log capture, installed once as the global `tracing` subscriber.
fn captured_log() -> CapturedLog {
    static LOG: std::sync::OnceLock<CapturedLog> = std::sync::OnceLock::new();
    LOG.get_or_init(|| {
        let log = CapturedLog::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("the only subscriber");
        log
    })
    .clone()
}

impl CapturedLog {
    fn text(&self) -> String {
        String::from_utf8_lossy(
            &self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
        .into_owned()
    }
}

/// HS2-C5XDRN: a plugin that echoes the credential it was configured with, alone and as
/// a bearer token, then crashes. Neither the host's log nor the crash error carries it.
#[test]
fn hs2_c5xdrn_an_echoed_credential_is_redacted_in_logs_and_errors() {
    use hotsheet_plugin_protocol::ticket_source::method as source;

    let log = captured_log();

    let f = fixture();
    let dir = write_plugin(
        &f.plugins,
        ID,
        &["--ticket-source-probe"],
        &["ticket_source"],
    );
    let host = PluginHost::new(config(&f));
    host.register(&dir).expect("register");
    host.trust_store().approve(ID, &dir).expect("approve");
    let synthetic_private = "synthetic-echoed-credential-0001";
    let session = host
        .configure_ticket_source(
            ID,
            Arc::new(v1::TicketSourceConfigureRequest {
                connection_id: "synthetic-echo-crash".into(),
                credentials: [("echo_test_value".into(), synthetic_private.into())].into(),
                ..Default::default()
            }),
        )
        .expect("configured");
    // Both echoed lines reach the log before the crash; wait on the log, not a delay.
    let deadline = std::time::Instant::now() + WAIT;
    while !log.text().contains("Bearer [redacted]") {
        assert!(std::time::Instant::now() < deadline, "log: {}", log.text());
        std::thread::sleep(Duration::from_millis(10));
    }
    let crashed = session
        .call(
            &source::DESCRIBE,
            &v1::TicketSourceDescribeRequest {
                connection_id: session.connection_id().into(),
            },
            None,
        )
        .expect_err("the plugin crashes");
    assert_eq!(crashed.code, code::UNAVAILABLE);
    assert!(
        crashed.message.contains("configured with [redacted]")
            && crashed.message.contains("Authorization: Bearer [redacted]"),
        "crash error: {}",
        crashed.message
    );
    assert!(!crashed.message.contains(synthetic_private));
    assert!(!format!("{crashed:?}").contains(synthetic_private));
    let text = log.text();
    assert!(text.contains("configured with [redacted]"), "log: {text}");
    assert!(!text.contains(synthetic_private), "log: {text}");
}

/// HS2-MSZSQ8: a unary call that carries a resolved credential (a notifier delivery)
/// registers it for redaction before it is sent, so the plugin echoing it on stderr never
/// puts it in the host's log; a value the call did not declare is logged as written.
#[test]
fn hs2_mszsq8_call_with_secrets_redacts_the_declared_values() {
    let log = captured_log();
    let f = fixture();
    let dir = write_plugin(&f.plugins, ID, &["--echo-stderr"], &["diagnostics"]);
    let host = PluginHost::new(config(&f));
    host.register(&dir).expect("register");
    host.trust_store().approve(ID, &dir).expect("approve");
    let synthetic_private = "synthetic-delivery-credential-0002";
    let reply: v1::EchoResponse = host
        .call_with_secrets(
            ID,
            method::ECHO,
            &v1::EchoRequest {
                text: format!("url=https://hooks.invalid/{synthetic_private}"),
                data: Vec::new(),
            },
            &[synthetic_private],
            None,
        )
        .expect("echo");
    assert!(reply.text.contains(synthetic_private), "the reply is data");
    let undeclared = "synthetic-plain-marker-0003";
    host.call::<_, v1::EchoResponse>(
        ID,
        method::ECHO,
        &v1::EchoRequest {
            text: undeclared.into(),
            data: Vec::new(),
        },
        None,
    )
    .expect("echo");
    // Both lines reach the log in order; wait on the log, not a delay.
    let deadline = std::time::Instant::now() + WAIT;
    while !log.text().contains(undeclared) {
        assert!(std::time::Instant::now() < deadline, "log: {}", log.text());
        std::thread::sleep(Duration::from_millis(10));
    }
    let text = log.text();
    assert!(
        text.contains("echo: url=https://hooks.invalid/[redacted]"),
        "log: {text}"
    );
    assert!(!text.contains(synthetic_private), "log: {text}");
    host.shutdown_all();
}

/// HS2-GGZB37: a packaged registration and a separately installed, digest-pinned one of the
/// same manifest id are distinct registrations on one supervisor. Each runs its own process,
/// two digests of one id never replace each other, a pinned digest that no longer matches the
/// installed bytes is refused, and retiring an installed registration stops only it.
#[test]
fn hs2_ggzb37_packaged_and_pinned_installed_registrations_keep_their_own_slots() {
    let f = fixture();
    let host = PluginHost::new(config(&f));
    // The packaged authority: registered by manifest id.
    let packaged = write_plugin(
        &f.plugins,
        ID,
        &["--ticket-source-probe"],
        &["ticket_source"],
    );
    let approved = host.trust_store().approve(ID, &packaged).unwrap();
    assert_eq!(
        host.register_bound_ticket_source(&packaged, &approved)
            .unwrap(),
        ID
    );
    // The installed authority: the same manifest id, pinned to the approved digest.
    let installed_dir = f.plugins.join("installed");
    std::fs::create_dir_all(&installed_dir).unwrap();
    let installed = write_plugin(
        &installed_dir,
        ID,
        &["--ticket-source-probe"],
        &["ticket_source"],
    );
    let key = host
        .register_installed_ticket_source(&installed, &approved)
        .unwrap();
    assert_eq!(
        key,
        hotsheet_plugin_host::installed_ticket_source_key(ID, &approved)
    );
    assert_ne!(key, ID);
    assert_eq!(host.installed_ticket_source_keys(), vec![key.clone()]);
    // Registering again with the same revision is the same registration.
    assert_eq!(
        host.register_installed_ticket_source(&installed, &approved)
            .unwrap(),
        key
    );

    let call = |key: &str| host.start(key).map(|_| ());
    call(ID).expect("the packaged registration runs");
    call(&key).expect("the installed registration runs");
    let pid = |key: &str| match host.status(key) {
        Some(PluginStatus::Running { pid, .. }) => pid,
        other => panic!("{key}: {other:?}"),
    };
    let (packaged_pid, installed_pid) = (pid(ID), pid(&key));
    assert_ne!(packaged_pid, installed_pid, "one process per registration");

    // Another digest of the same id is a third registration; it never replaces the first,
    // and its launch is refused because those are not the approved bytes.
    let stale = host
        .register_installed_ticket_source(&installed, "synthetic-older-digest")
        .unwrap();
    assert_ne!(stale, key);
    assert!(host.check_trust(&stale).is_err(), "a stale pin is refused");
    assert!(call(&stale).is_err());
    assert_eq!(
        pid(&key),
        installed_pid,
        "the approved revision kept running"
    );
    assert_eq!(pid(ID), packaged_pid, "the packaged source kept running");

    // Retiring an installed registration stops and forgets it and nothing else.
    assert!(host.retire(&key));
    assert!(!host.retire(&key));
    assert!(host.status(&key).is_none());
    assert!(call(&key).is_err());
    assert_eq!(pid(ID), packaged_pid);
    assert_eq!(host.installed_ticket_source_keys(), vec![stale]);
    host.shutdown_all();
}

/// HS2-PGJQQY: an id's attached revisions are listable by digest, a crashed revision's circuit
/// opens on its own registration, and resetting that key clears it without touching the
/// packaged registration of the same id.
#[test]
fn hs2_pgjqqy_attached_revision_digests_and_circuit_reset_are_per_registration() {
    use hotsheet_plugin_protocol::ticket_source::method as source;

    let f = fixture();
    let mut config = config(&f);
    config.circuit_crashes = 1;
    let host = PluginHost::new(config);
    let packaged = write_plugin(
        &f.plugins,
        ID,
        &["--ticket-source-probe"],
        &["ticket_source"],
    );
    let approved = host.trust_store().approve(ID, &packaged).unwrap();
    host.register_bound_ticket_source(&packaged, &approved)
        .unwrap();
    assert!(host.installed_ticket_source_digests(ID).is_empty());
    let key = host
        .register_installed_ticket_source(&packaged, &approved)
        .unwrap();
    assert_eq!(
        host.installed_ticket_source_digests(ID),
        vec![approved.clone()]
    );
    assert!(host.installed_ticket_source_digests("other").is_empty());

    let configure = Arc::new(v1::TicketSourceConfigureRequest {
        connection_id: "synthetic-a".into(),
        locator: "synthetic-project".into(),
        ..Default::default()
    });
    let crash = |key: &str| {
        let session = host
            .configure_ticket_source(key, configure.clone())
            .expect("configured");
        session
            .call(
                &source::GET,
                &v1::TicketSourceRef {
                    connection_id: "synthetic-a".into(),
                    native_id: "crash".into(),
                },
                None,
            )
            .expect_err("the probe exits without answering")
    };
    host.start(ID).expect("the packaged registration runs");
    let packaged_pid = running_pid(&host);
    crash(&key);
    assert!(matches!(
        host.status(&key),
        Some(PluginStatus::CircuitOpen { .. })
    ));
    assert_eq!(
        running_pid(&host),
        packaged_pid,
        "only the revision crashed"
    );
    assert!(
        host.configure_ticket_source(&key, configure.clone())
            .is_err()
    );

    assert!(host.reset(&key));
    assert_eq!(host.status(&key), Some(PluginStatus::Stopped));
    host.configure_ticket_source(&key, configure.clone())
        .expect("the reset revision starts again");
    assert_eq!(running_pid(&host), packaged_pid);
    host.shutdown_all();
}
