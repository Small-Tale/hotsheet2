//! The **app-server** (persistent daemon) drive shape (`docs/13` §13.1, the Codex
//! "app-server" column). A play is a `turn/start` on a **new or resumed thread** against
//! the already-running `codex app-server daemon` — **not** a fresh process per turn
//! (this is what HS1 used, docs/121, and what agy/spawn deliberately isn't).
//!
//! The drive is transport logic over an injected [`AppServerClient`] (in the
//! [`DriveCtx`]), so it's testable against a fake daemon. The real client is
//! [`crate::codex::CodexAppServer`] — it speaks the `initialize` → `thread/*` → `turn/*`
//! JSON-RPC over stdio ([`crate::codex::StdioTransport`]) and over the daemon's control
//! socket ([`crate::codex::UdsWsTransport`], via `live::connect_shared_daemon`). Driving
//! the daemon through the `codex app-server proxy` byte-relay specifically is still open
//! (HS2-115).

use std::path::Path;
use std::time::{Duration, Instant};

use crate::catalog_diagnostics::{
    CatalogProbeOutcome, CatalogProbeReport, CatalogProbeStage, CatalogSource,
};
use crate::codex::{CodexAppServer, CodexDaemonService, StdioTransport};
use crate::drive::{
    BackingService, DoneReason, Drive, DriveCtx, DriveError, DriveInfo, Target, Transport,
    TurnHandle,
};
use crate::model_catalog::{RuntimeModelCatalog, RuntimeModelCatalogSource};
use crate::ports::{AppServerError, AppServerOutcome, AppServerTurn};
use crate::probe::{self, ProbeFailure};

const MODEL_CATALOG_REQUEST_TIMEOUT: Duration = Duration::from_secs(3);

/// Drives Codex via its persistent app-server daemon. Optionally carries the
/// [`CodexDaemonService`] so a generic caller can prestart the daemon through
/// [`Drive::service`] without importing [`crate::codex`] (`docs/13` §13.5).
#[derive(Default)]
pub struct AppServerDrive {
    service: Option<CodexDaemonService>,
    model_catalog: Option<AppServerModelCatalog>,
}

impl AppServerDrive {
    /// A drive with no backing-service handle — [`Drive::service`] returns `None`, so the
    /// daemon must already be warm (the historical unit-struct behavior).
    pub fn new() -> Self {
        Self::default()
    }

    /// A drive that exposes `program`'s app-server daemon through [`Drive::service`].
    pub fn with_daemon(program: impl Into<String>) -> Self {
        let program = program.into();
        Self {
            service: Some(CodexDaemonService::new(program.clone())),
            model_catalog: Some(AppServerModelCatalog::new(program, Vec::new())),
        }
    }

    /// A drive whose backing daemon targets a specific isolated `CODEX_HOME` (HS2-B7C66H).
    pub fn with_daemon_home(
        program: impl Into<String>,
        codex_home: impl Into<std::path::PathBuf>,
    ) -> Self {
        let program = program.into();
        let codex_home = codex_home.into();
        Self {
            service: Some(CodexDaemonService::with_home(
                program.clone(),
                codex_home.clone(),
            )),
            model_catalog: Some(AppServerModelCatalog::new(
                program,
                vec![("CODEX_HOME".into(), codex_home.display().to_string())],
            )),
        }
    }
}

impl Drive for AppServerDrive {
    fn info(&self) -> DriveInfo {
        DriveInfo {
            transport: Transport::AppServer,
        }
    }

    fn supports_interrupt(&self) -> bool {
        true // `turn/interrupt`
    }

    fn service(&self) -> Option<&dyn BackingService> {
        self.service.as_ref().map(|s| s as &dyn BackingService)
    }

    fn model_catalog(&self) -> Option<&dyn RuntimeModelCatalogSource> {
        self.model_catalog
            .as_ref()
            .map(|catalog| catalog as &dyn RuntimeModelCatalogSource)
    }

    fn run(
        &self,
        target: &Target,
        content: &str,
        ctx: &DriveCtx,
    ) -> Result<Box<dyn TurnHandle>, DriveError> {
        let client = ctx
            .app_server
            .ok_or_else(|| DriveError::NotConnected("codex app-server not connected".into()))?;
        // `Target` selects which thread to resume; None starts a fresh thread.
        let thread = client
            .open_thread(target.0.as_deref(), &ctx.cwd)
            .map_err(as_drive_err)?;
        let turn = client
            .start_turn(
                &thread,
                content,
                ctx.model.as_deref(),
                ctx.effort.as_deref(),
            )
            .map_err(as_drive_err)?;
        Ok(Box::new(AppServerTurnHandle { turn, done: None }))
    }
}

#[derive(Debug)]
struct AppServerModelCatalog {
    program: String,
    env: Vec<(String, String)>,
}

impl AppServerModelCatalog {
    fn new(program: String, env: Vec<(String, String)>) -> Self {
        Self { program, env }
    }
    fn read_version(
        &self,
        cwd: &Path,
        deadline: Duration,
    ) -> Result<String, (CatalogProbeOutcome, String)> {
        // HS2-E5B0K0: resolved for the child's own PATH (posix_spawn, no fork).
        let search = hotsheet_ticketing::git::child_path(self.env.iter().map(|(k, v)| (k, v)));
        let mut command =
            hotsheet_ticketing::git::launch_resolved(&self.program, search.as_deref(), Some(cwd));
        // HS2-BNDRYP: in the scan's private probe workspace, never a ticket store.
        command.arg("--version").current_dir(cwd);
        for (key, value) in &self.env {
            command.env(key, value);
        }
        // Bounded: a hung tool is killed and the manifest catalog stands in (HS2-BH3M53).
        let output = probe::run_probe_typed(&mut command, deadline).map_err(|error| {
            let outcome = match error.failure {
                ProbeFailure::Stopping => CatalogProbeOutcome::Stopping,
                ProbeFailure::Launch(kind) => launch_outcome(kind),
                ProbeFailure::Wait => CatalogProbeOutcome::WaitFailed,
                ProbeFailure::TimedOut => CatalogProbeOutcome::TimedOut,
            };
            (outcome, error.message)
        })?;
        if !output.status.success() {
            return Err((
                CatalogProbeOutcome::UnsuccessfulExit,
                format!("'{} --version' exited with {}", self.program, output.status),
            ));
        }
        let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if version.is_empty() {
            Err((
                CatalogProbeOutcome::EmptyVersion,
                format!("'{} --version' returned no version", self.program),
            ))
        } else {
            Ok(version)
        }
    }

    fn discover_catalog(
        &self,
        cwd: &Path,
        request_timeout: Duration,
        mut report: Option<&mut CatalogProbeReport>,
    ) -> Result<RuntimeModelCatalog, String> {
        let mut record = |stage, outcome, start| {
            if let Some(report) = report.as_deref_mut() {
                report.record(stage, outcome, start);
            }
        };
        // A probe child, not a session (HS2-BJ7A59): its own process group, killed at the
        // probe deadline, when the probe is stopped, and when this listing returns.
        let start = Instant::now();
        let launch =
            StdioTransport::spawn_probe(&self.program, cwd, &self.env, probe::probe_timeout());
        let (transport, guard) = launch.map_err(|error| {
            record(
                CatalogProbeStage::Launch,
                launch_outcome(error.kind()),
                start,
            );
            format!("starting '{} app-server': {error}", self.program)
        })?;
        record(
            CatalogProbeStage::Launch,
            CatalogProbeOutcome::Succeeded,
            start,
        );
        let start = Instant::now();
        let catalog = match CodexAppServer::connect_probe(transport, request_timeout) {
            Ok(client) => {
                record(
                    CatalogProbeStage::Initialize,
                    CatalogProbeOutcome::Succeeded,
                    start,
                );
                let start = Instant::now();
                let result = client.list_models();
                let outcome = match &result {
                    Ok(catalog) if catalog.models.is_empty() => CatalogProbeOutcome::EmptyCatalog,
                    Ok(_) => CatalogProbeOutcome::Succeeded,
                    Err(error) => rpc_outcome(error),
                };
                record(CatalogProbeStage::ModelList, outcome, start);
                result
            }
            Err(error) => {
                record(CatalogProbeStage::Initialize, rpc_outcome(&error), start);
                Err(error)
            }
        };
        let start = Instant::now();
        let cleanup = if guard.cleanup() {
            CatalogProbeOutcome::Succeeded
        } else {
            CatalogProbeOutcome::CleanupUnconfirmed
        };
        record(CatalogProbeStage::Cleanup, cleanup, start);
        catalog.map_err(|error| error.to_string())
    }

    fn diagnostics_with_deadlines(
        &self,
        tool: &str,
        cwd: &Path,
        version_deadline: Duration,
        request_timeout: Duration,
    ) -> CatalogProbeReport {
        let mut report = CatalogProbeReport::new(tool);
        let start = Instant::now();
        let version = self.read_version(cwd, version_deadline);
        let outcome = match &version {
            Ok(_) => CatalogProbeOutcome::Succeeded,
            Err((outcome, _)) => *outcome,
        };
        report.record(CatalogProbeStage::ExecutableVersion, outcome, start);
        if version.is_ok()
            && self
                .discover_catalog(cwd, request_timeout, Some(&mut report))
                .is_ok_and(|value| !value.models.is_empty())
        {
            report.source = CatalogSource::Runtime;
        }
        report
    }
}

impl RuntimeModelCatalogSource for AppServerModelCatalog {
    fn version(&self, cwd: &Path) -> Result<String, String> {
        self.read_version(cwd, probe::probe_timeout())
            .map_err(|(_, message)| message)
    }

    fn discover(&self, cwd: &Path) -> Result<RuntimeModelCatalog, String> {
        self.discover_catalog(cwd, MODEL_CATALOG_REQUEST_TIMEOUT, None)
    }

    fn diagnostics(&self, tool: &str, cwd: &Path) -> Option<CatalogProbeReport> {
        Some(self.diagnostics_with_deadlines(
            tool,
            cwd,
            probe::probe_timeout(),
            MODEL_CATALOG_REQUEST_TIMEOUT,
        ))
    }
}

fn launch_outcome(kind: std::io::ErrorKind) -> CatalogProbeOutcome {
    match kind {
        std::io::ErrorKind::NotFound => CatalogProbeOutcome::ExecutableNotFound,
        std::io::ErrorKind::PermissionDenied => CatalogProbeOutcome::PermissionDenied,
        _ => CatalogProbeOutcome::LaunchFailed,
    }
}

fn rpc_outcome(error: &AppServerError) -> CatalogProbeOutcome {
    match error {
        AppServerError::Unavailable(_) => CatalogProbeOutcome::ConnectionUnavailable,
        AppServerError::Protocol(_) => CatalogProbeOutcome::ProtocolError,
        AppServerError::Timeout(_) => CatalogProbeOutcome::TimedOut,
    }
}

#[cfg(all(test, unix))]
mod catalog_diagnostic_tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;
    use CatalogProbeOutcome::{
        ConnectionUnavailable, EmptyCatalog, EmptyVersion, ExecutableNotFound, NotRun,
        PermissionDenied, ProtocolError, Succeeded, TimedOut, UnsuccessfulExit,
    };

    const VERSION: &str = r#"
        if [ "$1" = --version ]; then
            printf '%s\n' 'codex-cli 0.172.0 private-version-marker'
            exit 0
        fi
    "#;
    const INITIALIZE: &str = r#"
        read -r request
        printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'
        read -r initialized
        read -r request
    "#;
    const KEEP_PIPES_OPEN: &str = "while read -r request; do :; done";

    /// HS2-YYDTGS: a version stage meant to succeed gets a generous deadline. Under the
    /// instrumented coverage build, spawning `/bin/sh` for a successful `--version` exceeded
    /// 500 ms, so only the case that must time out uses the short one.
    const VERSION_DEADLINE: Duration = Duration::from_secs(10);
    const TIMEOUT_DEADLINE: Duration = Duration::from_millis(500);

    fn fixture(script: Option<&str>) -> CatalogProbeReport {
        fixture_with(script, VERSION_DEADLINE)
    }

    fn fixture_with(script: Option<&str>, version_deadline: Duration) -> CatalogProbeReport {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("private-program-path");
        if let Some(script) = script {
            std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let fixture = AppServerModelCatalog::new(path.to_string_lossy().into_owned(), Vec::new());
        fixture.diagnostics_with_deadlines(
            "test-tool",
            workspace.path(),
            version_deadline,
            TIMEOUT_DEADLINE,
        )
    }

    fn assert_outcomes(report: &CatalogProbeReport, expected: [CatalogProbeOutcome; 5]) {
        assert_eq!(
            report.stages.each_ref().map(|stage| stage.outcome),
            expected
        );
        for stage in &report.stages {
            assert_eq!(stage.elapsed_ms.is_none(), stage.outcome == NotRun);
        }
        let encoded = serde_json::to_string(report).unwrap();
        for forbidden in [
            "private-program-path",
            "private-version-marker",
            "private-model-marker",
            "private-rpc-marker",
        ] {
            assert!(!encoded.contains(forbidden));
        }
    }

    #[test]
    fn hs2_yydtgs_version_and_launch_failures_stop_later_stages() {
        for (script, outcome) in [
            (None, ExecutableNotFound),
            (Some("exit 9"), UnsuccessfulExit),
            (Some("exit 0"), EmptyVersion),
            (Some("exec /bin/sleep 20"), TimedOut),
        ] {
            let deadline = if outcome == TimedOut {
                TIMEOUT_DEADLINE
            } else {
                VERSION_DEADLINE
            };
            let report = fixture_with(script, deadline);
            assert_eq!(report.source, CatalogSource::Manifest);
            assert_outcomes(&report, [outcome, NotRun, NotRun, NotRun, NotRun]);
        }
        let report = fixture(Some(
            "if [ \"$1\" = --version ]; then /bin/chmod 400 \"$0\"; echo 1.0.0; fi",
        ));
        assert_eq!(report.source, CatalogSource::Manifest);
        assert_outcomes(
            &report,
            [Succeeded, PermissionDenied, NotRun, NotRun, NotRun],
        );
    }

    #[test]
    fn hs2_yydtgs_rpc_failures_and_empty_results_keep_cleanup_evidence() {
        for (body, expected) in [
            (
                "exit 17",
                [
                    Succeeded,
                    Succeeded,
                    ConnectionUnavailable,
                    NotRun,
                    Succeeded,
                ],
            ),
            (
                KEEP_PIPES_OPEN,
                [Succeeded, Succeeded, TimedOut, NotRun, Succeeded],
            ),
            (
                &format!("{INITIALIZE}\n{KEEP_PIPES_OPEN}"),
                [Succeeded, Succeeded, Succeeded, TimedOut, Succeeded],
            ),
            (
                &format!(
                    "{INITIALIZE}\nprintf '%s\\n' '{{\"id\":2,\"result\":{{\"other\":\"private-rpc-marker\"}}}}'\n{KEEP_PIPES_OPEN}"
                ),
                [Succeeded, Succeeded, Succeeded, ProtocolError, Succeeded],
            ),
            (
                &format!(
                    "{INITIALIZE}\nprintf '%s\\n' '{{\"id\":2,\"result\":{{\"data\":[]}}}}'\n{KEEP_PIPES_OPEN}"
                ),
                [Succeeded, Succeeded, Succeeded, EmptyCatalog, Succeeded],
            ),
        ] {
            let report = fixture(Some(&format!("{VERSION}\n{body}")));
            assert_eq!(report.source, CatalogSource::Manifest);
            assert_outcomes(&report, expected);
        }
    }

    #[test]
    fn hs2_yydtgs_success_records_all_stages_without_model_or_version_text() {
        let report = fixture(Some(&format!(
            "{VERSION}\n{INITIALIZE}\nprintf '%s\\n' '{{\"id\":2,\"result\":{{\"data\":[{{\"model\":\"private-model-marker\"}}]}}}}'\n{KEEP_PIPES_OPEN}"
        )));
        assert_eq!(report.source, CatalogSource::Runtime);
        assert_outcomes(&report, [Succeeded; 5]);
    }
}

fn as_drive_err(e: AppServerError) -> DriveError {
    DriveError::AppServer(e.to_string())
}

/// Observes one app-server turn: busy = the turn is in flight; done = its outcome.
struct AppServerTurnHandle {
    turn: Box<dyn AppServerTurn>,
    done: Option<DoneReason>,
}

impl TurnHandle for AppServerTurnHandle {
    fn is_busy(&mut self) -> bool {
        self.done.is_none() && self.turn.is_running()
    }

    fn wait(&mut self) -> DoneReason {
        if let Some(d) = &self.done {
            return d.clone();
        }
        let reason = match self.turn.wait() {
            AppServerOutcome::Completed => DoneReason::Completed,
            AppServerOutcome::Interrupted => DoneReason::Interrupted,
            AppServerOutcome::Failed(message) => DoneReason::failed(1, message),
        };
        self.done = Some(reason.clone());
        reason
    }

    fn interrupt(&mut self) -> bool {
        if self.done.is_none() {
            self.turn.interrupt();
            self.done = Some(DoneReason::Interrupted);
            true
        } else {
            false
        }
    }

    fn next_event(&mut self) -> Option<crate::drive::TurnEvent> {
        if self.done.is_some() {
            return None;
        }
        let event = self.turn.next_event()?;
        if let crate::drive::TurnEvent::Done(reason) = &event {
            self.done = Some(reason.clone());
        }
        Some(event)
    }

    fn usage(&mut self) -> Option<crate::drive::Usage> {
        self.turn.usage()
    }
}

#[cfg(all(test, unix))]
#[path = "../../test-support/first_launch.rs"]
mod first_launch;

#[cfg(all(test, unix))]
mod catalog_probe_tests {
    //! HS2-BJ7A59: the codex app-server started for a model listing is a probe child. A fake
    //! `codex` that answers `--version` but wedges as `app-server` (never replying, ignoring
    //! stdin EOF) must not outlive the listing, its deadline, or a stopped probe set.

    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use super::*;

    /// A fake `codex` whose `app-server` records its pid and then hangs forever.
    fn wedged_codex(dir: &Path) -> (String, PathBuf) {
        wedged_codex_with_start_delay(dir, 0)
    }

    fn wedged_codex_with_start_delay(dir: &Path, start_delay_secs: u8) -> (String, PathBuf) {
        let program = dir.join("codex");
        let pid_file = dir.join("app-server.pid");
        let delay = if start_delay_secs == 0 {
            String::new()
        } else {
            format!("sleep {start_delay_secs}\n")
        };
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --version ]; then echo codex-test 1.0; exit 0; fi\n\
                 {delay}echo $$ > '{}'\nexec sleep 30\n",
                pid_file.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(
            &program,
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        // HS2-QDJPR4: the fresh script's first exec can wait seconds in macOS's host-wide
        // first-launch assessment, past the 5 s probe deadline; take that wait untimed.
        super::first_launch::launched(&program, &["--version"]);
        (program.display().to_string(), pid_file)
    }

    fn app_server_pid(pid_file: &Path) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(pid) = std::fs::read_to_string(pid_file)
                .ok()
                .and_then(|text| text.trim().parse().ok())
            {
                return pid;
            }
            assert!(
                Instant::now() < deadline,
                "the fake app-server never started"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_gone(pid: i32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        // SAFETY: signal 0 only checks whether the pid still exists.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                Instant::now() < deadline,
                "app-server {pid} outlived its probe"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_wedged_catalog_app_server_is_killed_when_its_listing_times_out() {
        let dir = tempfile::tempdir().unwrap();
        let (program, pid_file) = wedged_codex(dir.path());
        let catalog = AppServerModelCatalog::new(program, Vec::new());
        assert_eq!(catalog.version(dir.path()).unwrap(), "codex-test 1.0");
        let started = Instant::now();
        let error = catalog.discover(dir.path()).unwrap_err();
        assert!(error.contains("initialize"), "{error}");
        assert!(started.elapsed() < MODEL_CATALOG_REQUEST_TIMEOUT + Duration::from_secs(2));
        // HS2-FN1W2F: under gate load the probe deadline can kill the child before
        // the shell is scheduled to write its PID. The guard has already reaped
        // that child when discover returns, so there is no PID to check then.
        // The stop-probes test below waits for a confirmed PID before killing it.
        if let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|text| text.trim().parse().ok())
        {
            assert_gone(pid);
        }
        assert_eq!(crate::probe::in_flight_probes(), 0);
    }

    #[test]
    fn a_catalog_probe_can_time_out_before_the_fake_records_its_pid() {
        let dir = tempfile::tempdir().unwrap();
        let (program, pid_file) = wedged_codex_with_start_delay(dir.path(), 10);
        let catalog = AppServerModelCatalog::new(program, Vec::new());
        let error = catalog.discover(dir.path()).unwrap_err();
        assert!(error.contains("initialize"), "{error}");
        assert!(!pid_file.exists());
        assert_eq!(crate::probe::in_flight_probes(), 0);
    }

    #[test]
    fn stopping_probes_kills_a_catalog_app_server_mid_listing_and_refuses_new_ones() {
        if crate::probe::isolated_probe_test(
            "appserver::catalog_probe_tests::stopping_probes_kills_a_catalog_app_server_mid_listing_and_refuses_new_ones",
        ) {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let (program, pid_file) = wedged_codex(dir.path());
        let listing = {
            let catalog = AppServerModelCatalog::new(program.clone(), Vec::new());
            let cwd = dir.path().to_path_buf();
            std::thread::spawn(move || catalog.discover(&cwd))
        };
        let pid = app_server_pid(&pid_file);
        // HS2-RR9Q42: the child can write its PID before the parent registers its probe.
        let registration_deadline = Instant::now() + Duration::from_secs(5);
        while crate::probe::in_flight_probes() == 0 {
            assert!(
                Instant::now() < registration_deadline,
                "the fake app-server was never registered as a probe"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(crate::probe::stop_probes() >= 1);
        assert_gone(pid);
        assert!(listing.join().unwrap().is_err());
        // A listing that starts after the stop never spawns an app-server.
        std::fs::remove_file(&pid_file).unwrap();
        let catalog = AppServerModelCatalog::new(program, Vec::new());
        let error = catalog.discover(dir.path()).unwrap_err();
        assert!(error.contains("stopping"), "{error}");
        assert!(!pid_file.exists());
    }

    #[test]
    fn the_probe_deadline_kills_a_wedged_app_server_child() {
        // Each JSON-RPC request is bounded, but the probe deadline bounds the child itself.
        let dir = tempfile::tempdir().unwrap();
        let (program, pid_file) = wedged_codex(dir.path());
        let (_transport, guard) =
            StdioTransport::spawn_probe(&program, dir.path(), &[], Duration::from_millis(1_500))
                .unwrap();
        assert_gone(app_server_pid(&pid_file));
        drop(guard);
    }

    #[test]
    fn hs2_7t7cs4_a_killed_probe_fails_its_pending_request_without_waiting_for_the_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let (program, pid_file) = wedged_codex(dir.path());
        let (transport, guard) =
            StdioTransport::spawn_probe(&program, dir.path(), &[], Duration::from_secs(60))
                .unwrap();
        // A request timeout far longer than the test, so only the close can end the wait.
        let request_timeout = Duration::from_secs(60);
        let connecting = std::thread::spawn(move || {
            CodexAppServer::connect_probe(transport, request_timeout).map(|_| ())
        });
        let pid = app_server_pid(&pid_file);
        let killed = Instant::now();
        drop(guard);
        assert_gone(pid);
        let error = connecting.join().unwrap().unwrap_err();
        // HS2-ZF7KW6: the killed peer surfaces as EOF ("connection closed") when the read sees it
        // first, or EPIPE when the pending write does; either proves the request failed early.
        let message = error.to_string();
        assert!(
            message.contains("connection closed") || message.contains("Broken pipe"),
            "{error}"
        );
        assert!(
            killed.elapsed() < Duration::from_secs(10),
            "the pending initialize waited {:?} after its probe was killed",
            killed.elapsed()
        );
    }
}
