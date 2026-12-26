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
//! This module never names a tool (HS2-WXBD02).

use std::collections::BTreeMap;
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
