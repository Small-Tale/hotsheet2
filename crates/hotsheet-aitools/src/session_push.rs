//! **Session push** (HS2-PEJ962, `docs/13` §13.12): the host's tool-neutral contract for
//! delivering a message into a running *interactive* AI session that a Hot Sheet terminal
//! launched.
//!
//! The host keeps one small [`SessionPush`] trait and selects the adapter by the plugin
//! manifest's `[session_push] mechanism` (never by tool id, `docs/05` §5.1). Each mechanism
//! is a [`PushMechanism`] that a first-party plugin crate registers here (HS2-1EWG1G): the
//! Claude inbox, the Codex queue and the OpenCode HTTP adapters live in `hotsheet-ai-drive`,
//! whose `install()` registers them, so a host binary that links it keeps HS2-FDNC72's
//! native in-process fallback. A mechanism that nothing registered is unsupported, exactly
//! like a tool without a `[session_push]` section.
//!
//! A **launch-wired** mechanism gets its address at launch ([`launch_wiring`],
//! [`adapter_for`]) and can be rebuilt from state kept beside a detached terminal
//! ([`restore`]). A **reported** mechanism ([`is_reported`]) learns its address after
//! launch from the tool's `SessionStart` hook; the host builds its adapter with
//! [`adapter_for_reported`] from a [`ReportedSession`].
//!
//! HS2-THVXSE adds three mechanism capabilities the host reaches the same way:
//! - a **supervised launch** ([`supervised_launch`], [`run_supervisor`]): a mechanism may run
//!   the tool through a supervisor in the host's own executable (a private server beside the
//!   TUI) instead of running the program directly;
//! - a **startup adapter** ([`startup_adapter`], [`StartupPush`]): a reported mechanism may
//!   hold and paste the first prompt into a fresh TUI before its hook reports;
//! - a **session report** ([`report_fields`], [`SessionReporter`]): the address fields a
//!   tool's `SessionStart` hook adds from its environment.
//!
//! This module never names a tool (HS2-WXBD02).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use hotsheet_plugins::SessionPushSpec;
use hotsheet_sync::RwLockExt;
use hotsheet_sync::secret::SecretString;

/// The [`ReportedSession::fields`] key for the session's messaging socket.
pub const SOCKET_FIELD: &str = "messaging_socket";
/// The [`ReportedSession::fields`] key for the reporting tool's version.
pub const TOOL_VERSION_FIELD: &str = "tool_version";
/// The [`ReportedSession::fields`] key for the tool home a local queue command runs under.
/// The value is the hook payload's historical key, kept so reports stay byte-identical.
pub const TOOL_HOME_FIELD: &str = "codex_home";

/// What to deliver into a live session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushMessage {
    /// Prose the session's agent receives as a new prompt. `banner` additionally shows a
    /// short visible notice in the tool's UI when the mechanism has one.
    Prompt {
        text: String,
        banner: Option<String>,
    },
    /// A command the tool's own UI runs (for example an OpenCode TUI command such as
    /// `agent_cycle`). Only mechanisms that can run UI commands accept it.
    Command { command: String },
}

/// The outcome of a delivered message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushReceipt {
    /// The mechanism that delivered it (`opencode-http`, …).
    pub mechanism: &'static str,
    /// The tool-native session the message went to, when the mechanism addresses one.
    pub session_id: Option<String>,
    /// `false` when the tool accepted the request but cannot confirm it acted on it (the
    /// OpenCode TUI answers `true` to every command, including unknown ones).
    pub confirmed: bool,
}

/// Why a message could not be delivered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PushError {
    /// The mechanism cannot deliver this kind of message.
    #[error("{0}")]
    Unsupported(String),
    /// The message itself is malformed (for example empty text).
    #[error("{0}")]
    Invalid(String),
    /// The local adapter could not start a child to deliver the message.
    #[error("session unreachable: {0}")]
    NotStarted(String),
    /// The session could not be reached (not listening, exited, network error).
    #[error("session unreachable: {0}")]
    Unreachable(String),
    /// The session answered with an error status.
    #[error("session rejected the message (HTTP {status}): {body}")]
    Rejected { status: u16, body: String },
    /// HS2-4R5MNJ: the adapter keeps the message and delivers it itself once the tool can
    /// take it (a TUI still behind its first-run dialogs). Not delivered yet.
    #[error("held until the session is ready: {0}")]
    Held(String),
}

/// One live session's push adapter. An instance is bound to exactly one launched session;
/// the host keeps it alongside that session's terminal connection and drops it when the
/// terminal exits.
pub trait SessionPush: Send + Sync {
    /// The manifest mechanism this adapter implements.
    fn mechanism(&self) -> &'static str;
    /// The tool-native session id, once known.
    fn session_id(&self) -> Option<String>;
    /// The tool home a local queue command delivers under, when this adapter runs one.
    fn queue_home(&self) -> Option<PathBuf> {
        None
    }
    /// Deliver one message. Blocking: callers on an async runtime use `spawn_blocking`.
    fn message(&self, message: &PushMessage) -> Result<PushReceipt, PushError>;
    /// HS2-4R5MNJ: the prompt this adapter already delivered on its own (a held prompt it
    /// pasted once the tool was ready), so the adapter that replaces it answers that same
    /// prompt as delivered instead of sending it twice.
    fn delivered_prompt(&self) -> Option<String> {
        None
    }
    /// HS2-D0QTGB: the tool's structured reply to the question `item_id` the session asked,
    /// one `(question, answer)` pair per question in the order asked, or `None` when the
    /// tool takes the answer as prose.
    fn question_reply(&self, _item_id: &str, _answers: &[(&str, &str)]) -> Option<String> {
        None
    }
}

/// Everything an adapter needs to know about the session the host is launching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushLaunch {
    /// Loopback port allocated for the session (substituted for `{port}`).
    pub port: u16,
    /// Per-session random secret (exported through `password_env`).
    pub password: SecretString,
    /// The session's working directory (the terminal's cwd).
    pub directory: String,
    /// The model the launch selected (`provider/model` for OpenCode), if any.
    pub model: Option<String>,
    /// When the launch happened (Unix ms); a session created before it is not this one.
    pub launched_at_ms: u64,
}

/// Arguments and environment to add to an interactive launch for a push-capable session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LaunchWiring {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// A session address a tool's `SessionStart` hook reported (HS2-FKM97G): the tool-native
/// session id plus mechanism-specific fields ([`TOOL_HOME_FIELD`], [`SOCKET_FIELD`], …).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportedSession {
    pub session_id: Option<String>,
    /// Plain address fields only: a credential never goes in this map (HS2-7AJ57B).
    pub fields: BTreeMap<String, String>,
    /// The session's messaging credential. A typed field, so `Debug` prints `<redacted>`
    /// and the policy scan can see it (HS2-7AJ57B).
    pub token: Option<SecretString>,
}

/// One session-push mechanism a plugin crate serves.
pub trait PushMechanism: Send + Sync {
    /// The `[session_push] mechanism` name this serves.
    fn name(&self) -> &'static str;

    /// Whether a plugin manifest may declare it. An internal mechanism the host selects
    /// itself is registered only so its adapters can be [`restore`]d.
    fn declarable(&self) -> bool {
        true
    }

    /// Whether the address comes from the tool's `SessionStart` hook after launch, rather
    /// than being wired into the launch.
    fn reported(&self) -> bool {
        false
    }

    /// Whether delivering runs the tool's own binary, so the host must resolve it.
    fn needs_program(&self) -> bool {
        false
    }

    /// Whether a launch-wired adapter learns its tool-native session id on first delivery,
    /// so the host records it beside the detached terminal.
    fn learns_session_id(&self) -> bool {
        false
    }

    /// The adapter for a session launched with this mechanism's wiring.
    fn launch_adapter(&self, _launch: PushLaunch) -> Option<Arc<dyn SessionPush>> {
        None
    }

    /// The adapter rebuilt from the launch state kept beside a detached terminal.
    fn restored_adapter(
        &self,
        _launch: PushLaunch,
        _session_id: Option<String>,
    ) -> Option<Arc<dyn SessionPush>> {
        None
    }

    /// The adapter for a hook-reported session. `program` is the tool's resolved binary.
    fn reported_adapter(
        &self,
        _reported: &ReportedSession,
        _program: &Path,
    ) -> Option<Arc<dyn SessionPush>> {
        None
    }

    /// HS2-THVXSE: the supervisor mechanism a launch of `program` runs through instead of
    /// running `program` directly, or `None` to run it directly. A mechanism may probe the
    /// program (its version) to decide; an `Err` is the message the launch is refused with.
    fn supervised_by(&self, _program: &Path) -> Result<Option<&'static str>, String> {
        Ok(None)
    }

    /// HS2-THVXSE: for a supervisor mechanism, the flag that makes the host executable run
    /// [`PushMechanism::supervise`] as the terminal's foreground process.
    fn supervisor_flag(&self) -> Option<&'static str> {
        None
    }

    /// HS2-THVXSE: the tool-native session id a supervised launch assigns before the tool
    /// starts, so the supervisor, the live adapter and the detached terminal share one
    /// address.
    fn assign_session_id(&self) -> Option<String> {
        None
    }

    /// HS2-THVXSE: run the supervisor. `args` are the ones after its flag, in the order
    /// [`supervised_args`] builds them.
    fn supervise(&self, _args: Vec<OsString>) -> anyhow::Result<()> {
        anyhow::bail!("{} is not a launch supervisor", self.name())
    }

    /// HS2-THVXSE (HS2-4R5MNJ): the mechanism name of the one-shot [`StartupPush`] adapter
    /// a freshly launched session of this reported mechanism gets before its hook reports.
    fn startup_mechanism(&self) -> Option<&'static str> {
        None
    }

    /// HS2-THVXSE (HS2-4R5MNJ): the startup adapter for a freshly launched session, typing
    /// into its terminal through `terminal`.
    fn startup_adapter(&self, _terminal: StartupTerminal) -> Option<Arc<dyn StartupPush>> {
        None
    }
}

/// HS2-THVXSE: a launch the host runs through a supervisor in its own executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupervisedLaunch {
    /// The supervisor's mechanism: the adapter that reaches the supervised session, kept
    /// beside the detached terminal.
    pub mechanism: &'static str,
    /// The flag that makes the host executable run the supervisor.
    pub flag: &'static str,
    /// The tool-native session id the supervisor creates.
    pub session_id: String,
}

/// HS2-THVXSE (HS2-4R5MNJ): what a startup adapter types with and reads time from.
pub struct StartupTerminal {
    /// Writes bytes to the session's terminal input.
    pub write: Box<dyn Fn(Vec<u8>) -> Result<(), PushError> + Send + Sync>,
    /// The current time in Unix ms.
    pub now_ms: Box<dyn Fn() -> u64 + Send + Sync>,
    /// How long a prompt the session cannot take yet is held before it reads as failed.
    pub hold: std::time::Duration,
}

/// HS2-THVXSE (HS2-4R5MNJ): a one-shot adapter for a freshly launched session that reads
/// the terminal's output to tell when the session can take a prompt. The adapter the
/// session's hook reports replaces it.
pub trait StartupPush: SessionPush {
    /// Feed the terminal's output. Returns `true` when this output let a held prompt be
    /// delivered, so the host records the delivery.
    fn observe(&self, output: &[u8]) -> bool;
}

static MECHANISMS: RwLock<Vec<&'static dyn PushMechanism>> = RwLock::new(Vec::new());

/// Make `mechanism` available in this process. Registering a name again keeps the first.
pub fn register(mechanism: &'static dyn PushMechanism) {
    let mut mechanisms = MECHANISMS.write_or_recover();
    if !mechanisms
        .iter()
        .any(|known| known.name() == mechanism.name())
    {
        mechanisms.push(mechanism);
    }
}

/// The registered mechanism called `name`.
pub fn find(name: &str) -> Option<&'static dyn PushMechanism> {
    MECHANISMS
        .read_or_recover()
        .iter()
        .copied()
        .find(|mechanism| mechanism.name() == name)
}

/// The names of the registered mechanisms, in registration order.
pub fn registered() -> Vec<&'static str> {
    MECHANISMS
        .read_or_recover()
        .iter()
        .map(|mechanism| mechanism.name())
        .collect()
}

fn declared(spec: &SessionPushSpec) -> Option<&'static dyn PushMechanism> {
    find(&spec.mechanism).filter(|mechanism| mechanism.declarable())
}

/// Whether this host has an adapter for the manifest's mechanism.
pub fn is_supported(spec: &SessionPushSpec) -> bool {
    declared(spec).is_some()
}

/// Whether the mechanism's address is reported by the tool's `SessionStart` hook after
/// launch, rather than wired into the launch (no port, no password, no launch adapter).
pub fn is_reported(spec: &SessionPushSpec) -> bool {
    declared(spec).is_some_and(|mechanism| mechanism.reported())
}

/// [`is_reported`] by mechanism name, for an already-built adapter.
pub fn is_reported_mechanism(mechanism: &str) -> bool {
    find(mechanism).is_some_and(|mechanism| mechanism.reported())
}

/// Whether a reported mechanism runs the tool's own binary to deliver, so the host must
/// resolve it. A socket-based mechanism needs no program.
pub fn reported_needs_program(mechanism: &str) -> bool {
    find(mechanism).is_some_and(|mechanism| mechanism.reported() && mechanism.needs_program())
}

/// Whether an adapter of `mechanism` learns its session id on first delivery.
pub fn learns_session_id(mechanism: &str) -> bool {
    find(mechanism).is_some_and(|mechanism| mechanism.learns_session_id())
}

/// The manifest's `{port}` arguments and password environment for `launch`, whatever the
/// mechanism.
pub fn declared_wiring(spec: &SessionPushSpec, launch: &PushLaunch) -> LaunchWiring {
    let port = launch.port.to_string();
    let args = spec
        .port_args
        .iter()
        .map(|arg| arg.replace("{port}", &port))
        .collect();
    let env = spec
        .password_env
        .iter()
        .map(|name| (name.clone(), launch.password.expose().to_owned()))
        .collect();
    LaunchWiring { args, env }
}

/// The launch arguments/environment that make the session reachable, or `None` when the
/// mechanism is unknown to this host or reported after launch.
pub fn launch_wiring(spec: &SessionPushSpec, launch: &PushLaunch) -> Option<LaunchWiring> {
    let mechanism = declared(spec)?;
    (!mechanism.reported()).then(|| declared_wiring(spec, launch))
}

/// Build the adapter for a launched session, or `None` when the mechanism is unknown.
pub fn adapter_for(spec: &SessionPushSpec, launch: PushLaunch) -> Option<Arc<dyn SessionPush>> {
    declared(spec)?.launch_adapter(launch)
}

/// Rebuild a launch-wired adapter of `mechanism` from the state kept beside its detached
/// terminal, or `None` when no registered mechanism restores it.
pub fn restore(
    mechanism: &str,
    launch: PushLaunch,
    session_id: Option<String>,
) -> Option<Arc<dyn SessionPush>> {
    find(mechanism)?.restored_adapter(launch, session_id)
}

/// Build the adapter for a hook-reported session, or `None` when the mechanism is not a
/// reported one or the report lacks a usable address. `program` is the tool's resolved
/// binary (the plugin's `[launch] program`).
pub fn adapter_for_reported(
    spec: &SessionPushSpec,
    reported: &ReportedSession,
    program: &Path,
) -> Option<Arc<dyn SessionPush>> {
    declared(spec)
        .filter(|mechanism| mechanism.reported())?
        .reported_adapter(reported, program)
}

/// HS2-THVXSE: the supervised launch of `program` for the manifest's mechanism, or `None`
/// when the program runs directly. An `Err` is the message the launch is refused with.
pub fn supervised_launch(
    spec: &SessionPushSpec,
    program: &Path,
) -> Result<Option<SupervisedLaunch>, String> {
    let Some(mechanism) = declared(spec) else {
        return Ok(None);
    };
    let Some(name) = mechanism.supervised_by(program)? else {
        return Ok(None);
    };
    let supervisor = find(name);
    match (
        supervisor.and_then(|supervisor| supervisor.supervisor_flag()),
        supervisor.and_then(|supervisor| supervisor.assign_session_id()),
    ) {
        (Some(flag), Some(session_id)) => Ok(Some(SupervisedLaunch {
            mechanism: name,
            flag,
            session_id,
        })),
        _ => Err(format!("the {name} launch supervisor is not available")),
    }
}

/// HS2-THVXSE: the host-executable arguments that run `launch`'s supervisor: its flag, the
/// tool program, the session port, the session id, the model (empty for the tool's
/// default) and, when there is one, the first prompt.
pub fn supervised_args(
    launch: &SupervisedLaunch,
    program: &Path,
    port: u16,
    model: Option<&str>,
    initial_prompt: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        launch.flag.to_string(),
        program.to_string_lossy().into_owned(),
        port.to_string(),
        launch.session_id.clone(),
        model.unwrap_or_default().to_string(),
    ];
    args.extend(initial_prompt.map(str::to_string));
    args
}

/// HS2-THVXSE: when `args` (the process arguments after the executable) start with a
/// registered supervisor's flag, run that supervisor with the rest; otherwise `None`.
pub fn run_supervisor(mut args: impl Iterator<Item = OsString>) -> Option<anyhow::Result<()>> {
    let flag = args.next()?;
    let supervisor = MECHANISMS
        .read_or_recover()
        .iter()
        .copied()
        .find(|mechanism| {
            mechanism
                .supervisor_flag()
                .is_some_and(|known| flag.as_os_str() == known)
        })?;
    Some(supervisor.supervise(args.collect()))
}

/// HS2-THVXSE: whether a freshly launched session of the manifest's mechanism gets a
/// startup adapter.
pub fn has_startup_adapter(spec: &SessionPushSpec) -> bool {
    declared(spec).is_some_and(|mechanism| mechanism.startup_mechanism().is_some())
}

/// HS2-THVXSE: the startup adapter for a freshly launched session of the manifest's
/// mechanism, or `None` when it has none.
pub fn startup_adapter(
    spec: &SessionPushSpec,
    terminal: StartupTerminal,
) -> Option<Arc<dyn StartupPush>> {
    declared(spec)?.startup_adapter(terminal)
}

/// HS2-THVXSE: whether `mechanism` names a registered startup adapter, which the reported
/// adapter replaces.
pub fn is_startup_mechanism(mechanism: &str) -> bool {
    MECHANISMS
        .read_or_recover()
        .iter()
        .any(|known| known.startup_mechanism() == Some(mechanism))
}

/// HS2-THVXSE: the address fields one tool's `SessionStart` hook adds to its report, read
/// from the environment the tool gives the hook. Keyed by the agent name the tool's own
/// hook command reports.
pub trait SessionReporter: Send + Sync {
    /// The hook's agent name this reporter serves.
    fn agent(&self) -> &'static str;
    /// The report fields, in order, from `env` (the hook's environment). A field may carry
    /// the session's messaging credential; the host keeps it in memory only (HS2-7AJ57B).
    fn fields(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, String)>;
}

static REPORTERS: RwLock<Vec<&'static dyn SessionReporter>> = RwLock::new(Vec::new());

/// Make `reporter` available in this process. Registering an agent again keeps the first.
pub fn register_reporter(reporter: &'static dyn SessionReporter) {
    let mut reporters = REPORTERS.write_or_recover();
    if !reporters
        .iter()
        .any(|known| known.agent() == reporter.agent())
    {
        reporters.push(reporter);
    }
}

/// HS2-THVXSE: the extra `SessionStart` report fields for `agent`'s hook environment, or
/// none when no reporter is registered for it.
pub fn report_fields(
    agent: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    let Some(agent) = agent else {
        return Vec::new();
    };
    let reporter = REPORTERS
        .read_or_recover()
        .iter()
        .copied()
        .find(|reporter| reporter.agent() == agent);
    reporter
        .map(|reporter| reporter.fields(env))
        .unwrap_or_default()
}

/// A free loopback TCP port for a session's local API. The listener is released before the
/// tool binds it, so a racing process could take it; the tool then fails to bind and the
/// push reports the session unreachable instead of reaching the wrong process (every
/// request carries the per-session password).
pub fn allocate_loopback_port() -> std::io::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Recorded {
        name: &'static str,
        reported: bool,
        needs_program: bool,
        declarable: bool,
    }

    struct Fixed(&'static str);

    impl SessionPush for Fixed {
        fn mechanism(&self) -> &'static str {
            self.0
        }
        fn session_id(&self) -> Option<String> {
            None
        }
        fn message(&self, _message: &PushMessage) -> Result<PushReceipt, PushError> {
            Err(PushError::Unsupported("test".into()))
        }
    }

    impl PushMechanism for Recorded {
        fn name(&self) -> &'static str {
            self.name
        }
        fn declarable(&self) -> bool {
            self.declarable
        }
        fn reported(&self) -> bool {
            self.reported
        }
        fn needs_program(&self) -> bool {
            self.needs_program
        }
        fn launch_adapter(&self, _launch: PushLaunch) -> Option<Arc<dyn SessionPush>> {
            (!self.reported).then(|| Arc::new(Fixed(self.name)) as Arc<dyn SessionPush>)
        }
        fn restored_adapter(
            &self,
            _launch: PushLaunch,
            _session_id: Option<String>,
        ) -> Option<Arc<dyn SessionPush>> {
            (!self.reported).then(|| Arc::new(Fixed(self.name)) as Arc<dyn SessionPush>)
        }
        fn reported_adapter(
            &self,
            _reported: &ReportedSession,
            _program: &Path,
        ) -> Option<Arc<dyn SessionPush>> {
            self.reported
                .then(|| Arc::new(Fixed(self.name)) as Arc<dyn SessionPush>)
        }
    }

    static WIRED: Recorded = Recorded {
        name: "test-hs2-1ewg1g-wired",
        reported: false,
        needs_program: false,
        declarable: true,
    };
    static QUEUED: Recorded = Recorded {
        name: "test-hs2-1ewg1g-queued",
        reported: true,
        needs_program: true,
        declarable: true,
    };
    static INTERNAL: Recorded = Recorded {
        name: "test-hs2-1ewg1g-internal",
        reported: false,
        needs_program: false,
        declarable: false,
    };

    fn spec(mechanism: &str) -> SessionPushSpec {
        SessionPushSpec {
            mechanism: mechanism.into(),
            port_args: vec!["--port".into(), "{port}".into()],
            password_env: Some("TEST_PASSWORD".into()),
        }
    }

    fn launch() -> PushLaunch {
        PushLaunch {
            port: 4100,
            password: "pw".to_string().into(),
            directory: "/work".into(),
            model: None,
            launched_at_ms: 0,
        }
    }

    #[test]
    fn hs2_1ewg1g_the_registry_selects_adapters_by_mechanism() {
        register(&WIRED);
        register(&QUEUED);
        register(&INTERNAL);
        // Registering a name again keeps the first registration.
        register(&WIRED);
        assert_eq!(
            registered()
                .iter()
                .filter(|name| **name == WIRED.name)
                .count(),
            1
        );

        let wired = spec(WIRED.name);
        assert!(is_supported(&wired) && !is_reported(&wired));
        assert_eq!(
            launch_wiring(&wired, &launch()),
            Some(LaunchWiring {
                args: vec!["--port".into(), "4100".into()],
                env: vec![("TEST_PASSWORD".into(), "pw".into())],
            })
        );
        assert_eq!(
            adapter_for(&wired, launch()).map(|a| a.mechanism()),
            Some(WIRED.name)
        );
        let reported = ReportedSession::default();
        assert!(adapter_for_reported(&wired, &reported, Path::new("tool")).is_none());

        let queued = spec(QUEUED.name);
        assert!(is_supported(&queued) && is_reported(&queued));
        assert!(is_reported_mechanism(QUEUED.name) && reported_needs_program(QUEUED.name));
        assert_eq!(launch_wiring(&queued, &launch()), None);
        assert!(adapter_for(&queued, launch()).is_none());
        assert_eq!(
            adapter_for_reported(&queued, &reported, Path::new("tool")).map(|a| a.mechanism()),
            Some(QUEUED.name)
        );

        // An internal mechanism is never declarable, but its adapters restore.
        let internal = spec(INTERNAL.name);
        assert!(!is_supported(&internal) && launch_wiring(&internal, &launch()).is_none());
        assert!(adapter_for(&internal, launch()).is_none());
        assert_eq!(
            restore(INTERNAL.name, launch(), Some("s".into())).map(|a| a.mechanism()),
            Some(INTERNAL.name)
        );

        // A mechanism nobody registered is unsupported everywhere.
        let unknown = spec("test-hs2-1ewg1g-unknown");
        assert!(!is_supported(&unknown) && !is_reported(&unknown));
        assert!(!is_reported_mechanism("test-hs2-1ewg1g-unknown"));
        assert!(!reported_needs_program("test-hs2-1ewg1g-unknown"));
        assert!(!learns_session_id("test-hs2-1ewg1g-unknown"));
        assert!(launch_wiring(&unknown, &launch()).is_none());
        assert!(adapter_for(&unknown, launch()).is_none());
        assert!(restore("test-hs2-1ewg1g-unknown", launch(), None).is_none());
        assert!(adapter_for_reported(&unknown, &reported, Path::new("tool")).is_none());
    }

    /// A launch-wired mechanism that runs version-2 programs through a supervisor, the
    /// supervisor itself, and a reported mechanism with a startup adapter.
    struct Supervised;
    struct Supervisor;
    struct WithStartup;

    struct Startup;

    impl SessionPush for Startup {
        fn mechanism(&self) -> &'static str {
            "test-hs2-thvxse-startup"
        }
        fn session_id(&self) -> Option<String> {
            None
        }
        fn message(&self, _message: &PushMessage) -> Result<PushReceipt, PushError> {
            Err(PushError::Held("test".into()))
        }
    }

    impl StartupPush for Startup {
        fn observe(&self, output: &[u8]) -> bool {
            output == b"ready"
        }
    }

    impl PushMechanism for Supervised {
        fn name(&self) -> &'static str {
            "test-hs2-thvxse-supervised"
        }
        fn supervised_by(&self, program: &Path) -> Result<Option<&'static str>, String> {
            match program.to_str() {
                Some("tool-v2") => Ok(Some("test-hs2-thvxse-supervisor")),
                Some("tool-v9") => Err("unsupported tool version".into()),
                Some("tool-orphan") => Ok(Some("test-hs2-thvxse-unregistered")),
                _ => Ok(None),
            }
        }
    }

    impl PushMechanism for Supervisor {
        fn name(&self) -> &'static str {
            "test-hs2-thvxse-supervisor"
        }
        fn declarable(&self) -> bool {
            false
        }
        fn supervisor_flag(&self) -> Option<&'static str> {
            Some("--test-hs2-thvxse-supervise")
        }
        fn assign_session_id(&self) -> Option<String> {
            Some("ses_test".into())
        }
        fn supervise(&self, args: Vec<OsString>) -> anyhow::Result<()> {
            anyhow::ensure!(args == ["tool-v2", "4100"], "args: {args:?}");
            Ok(())
        }
    }

    impl PushMechanism for WithStartup {
        fn name(&self) -> &'static str {
            "test-hs2-thvxse-reported"
        }
        fn reported(&self) -> bool {
            true
        }
        fn startup_mechanism(&self) -> Option<&'static str> {
            Some("test-hs2-thvxse-startup")
        }
        fn startup_adapter(&self, _terminal: StartupTerminal) -> Option<Arc<dyn StartupPush>> {
            Some(Arc::new(Startup))
        }
    }

    static SUPERVISED: Supervised = Supervised;
    static SUPERVISOR: Supervisor = Supervisor;
    static WITH_STARTUP: WithStartup = WithStartup;

    fn terminal() -> StartupTerminal {
        StartupTerminal {
            write: Box::new(|_| Ok(())),
            now_ms: Box::new(|| 0),
            hold: std::time::Duration::from_secs(1),
        }
    }

    #[test]
    fn hs2_thvxse_a_launch_runs_through_the_registered_supervisor() {
        register(&SUPERVISED);
        register(&SUPERVISOR);
        let supervised = spec("test-hs2-thvxse-supervised");
        assert_eq!(
            supervised_launch(&supervised, Path::new("tool-v1")),
            Ok(None)
        );
        let launch = supervised_launch(&supervised, Path::new("tool-v2"))
            .unwrap()
            .unwrap();
        assert_eq!(
            launch,
            SupervisedLaunch {
                mechanism: "test-hs2-thvxse-supervisor",
                flag: "--test-hs2-thvxse-supervise",
                session_id: "ses_test".into(),
            }
        );
        assert_eq!(
            supervised_launch(&supervised, Path::new("tool-v9")),
            Err("unsupported tool version".into())
        );
        assert!(supervised_launch(&supervised, Path::new("tool-orphan")).is_err());
        // A supervisor is internal: never declarable, so it never supervises itself.
        let internal = spec("test-hs2-thvxse-supervisor");
        assert_eq!(supervised_launch(&internal, Path::new("tool-v2")), Ok(None));
        assert_eq!(
            supervised_launch(&spec("test-hs2-thvxse-unknown"), Path::new("tool-v2")),
            Ok(None)
        );

        assert_eq!(
            supervised_args(&launch, Path::new("tool-v2"), 4100, None, None),
            [
                "--test-hs2-thvxse-supervise",
                "tool-v2",
                "4100",
                "ses_test",
                ""
            ]
        );
        assert_eq!(
            supervised_args(&launch, Path::new("tool-v2"), 4100, Some("p/m"), Some("go")),
            [
                "--test-hs2-thvxse-supervise",
                "tool-v2",
                "4100",
                "ses_test",
                "p/m",
                "go"
            ]
        );

        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(
            run_supervisor(args(&["--test-hs2-thvxse-supervise", "tool-v2", "4100"]).into_iter())
                .unwrap()
                .is_ok()
        );
        assert!(
            run_supervisor(args(&["--test-hs2-thvxse-supervise", "bad"]).into_iter())
                .unwrap()
                .is_err()
        );
        assert!(run_supervisor(args(&["--port", "4100"]).into_iter()).is_none());
        assert!(run_supervisor(std::iter::empty()).is_none());
        assert!(SUPERVISED.supervise(Vec::new()).is_err());
    }

    #[test]
    fn hs2_thvxse_a_reported_mechanism_offers_its_startup_adapter() {
        register(&WITH_STARTUP);
        register(&WIRED);
        let reported = spec("test-hs2-thvxse-reported");
        assert!(has_startup_adapter(&reported));
        let adapter = startup_adapter(&reported, terminal()).unwrap();
        assert!(adapter.observe(b"ready") && !adapter.observe(b"busy"));
        assert!(is_startup_mechanism("test-hs2-thvxse-startup"));
        assert!(!is_startup_mechanism("test-hs2-thvxse-reported"));

        let wired = spec(WIRED.name);
        assert!(!has_startup_adapter(&wired));
        assert!(startup_adapter(&wired, terminal()).is_none());
        let unknown = spec("test-hs2-thvxse-unknown");
        assert!(!has_startup_adapter(&unknown) && startup_adapter(&unknown, terminal()).is_none());
    }

    struct Reporter;

    impl SessionReporter for Reporter {
        fn agent(&self) -> &'static str {
            "test-hs2-thvxse-agent"
        }
        fn fields(&self, env: &dyn Fn(&str) -> Option<String>) -> Vec<(&'static str, String)> {
            env("TEST_SOCKET")
                .map(|socket| ("messaging_socket", socket))
                .into_iter()
                .collect()
        }
    }

    static REPORTER: Reporter = Reporter;

    #[test]
    fn hs2_thvxse_report_fields_come_from_the_agents_reporter() {
        register_reporter(&REPORTER);
        register_reporter(&REPORTER);
        let env = |key: &str| (key == "TEST_SOCKET").then(|| "/s.sock".to_string());
        assert_eq!(
            report_fields(Some("test-hs2-thvxse-agent"), &env),
            [("messaging_socket", "/s.sock".to_string())]
        );
        assert!(report_fields(Some("test-hs2-thvxse-agent"), &|_| None).is_empty());
        assert!(report_fields(Some("test-hs2-thvxse-other"), &env).is_empty());
        assert!(report_fields(None, &env).is_empty());
    }

    #[test]
    fn hs2_thvxse_mechanism_capabilities_default_to_none() {
        assert_eq!(WIRED.supervised_by(Path::new("tool")), Ok(None));
        assert_eq!(WIRED.supervisor_flag(), None);
        assert_eq!(WIRED.assign_session_id(), None);
        assert!(WIRED.supervise(Vec::new()).is_err());
        assert_eq!(WIRED.startup_mechanism(), None);
        assert!(WIRED.startup_adapter(terminal()).is_none());
    }

    #[test]
    fn hs2_1ewg1g_adapter_hooks_default_to_none() {
        let adapter = Fixed("test");
        assert_eq!(adapter.queue_home(), None);
        assert_eq!(adapter.delivered_prompt(), None);
        assert_eq!(adapter.question_reply("item", &[("q", "a")]), None);
    }

    #[test]
    fn reported_session_debug_redacts_the_token() {
        let reported = ReportedSession {
            session_id: Some("s".into()),
            fields: BTreeMap::new(),
            token: Some("secret-hs2-1ewg1g".to_string().into()),
        };
        assert!(!format!("{reported:?}").contains("secret-hs2-1ewg1g"));
    }
}
