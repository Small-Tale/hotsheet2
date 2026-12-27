//! The plugin supervisor (docs/38 §38.6). One long-lived process per registered plugin,
//! started lazily on first use after a trust check. A crash fails in-flight calls with
//! `unavailable`; the next call after an exponential backoff starts a fresh process; too
//! many crashes in a window open a circuit until [`PluginHost::reset`]. An idle plugin
//! exits after `idle_timeout`, measured from its last call, never by polling.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

use hotsheet_plugin_protocol::ticket_source::{self, StreamMethod, UnaryMethod};
use hotsheet_plugin_protocol::{PROTOCOL_VERSION, Payload, PluginError, Transport, v1};
use serde::{Serialize, de::DeserializeOwned};

use crate::connection::{Connection, Event, LaunchSpec, StartError, lock};
use crate::manifest::{CodePluginManifest, installed_ticket_source_root, is_valid_plugin_id};
use crate::project::{self, ProjectTrustStore};
use crate::ticket_source_session::{TicketSourceSession, start_pinned_call};
use crate::trust::{TrustError, TrustStore};

/// Environment variables a plugin inherits; everything else is cleared (docs/38 §38.6).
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
];

/// HS2-4JVJEV: what a `notifier` plugin also inherits, so speech and desktop notifiers
/// reach the user's session (X11, Wayland, D-Bus, the XDG runtime) and Windows resolves
/// and runs the programs they start, exactly as the in-process notifiers did
/// (`hotsheet_notify::notifier::ALLOWED_ENV`, docs/32 §32.6). Other plugins never get them.
pub const NOTIFIER_SESSION_ENV: &[&str] = &[
    "COMSPEC",
    "PATHEXT",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "WAYLAND_DISPLAY",
];

/// Whether a plugin declaring `capabilities` inherits the variable `name` (docs/38 §38.6):
/// the allowlist, the locale family (`LC_*`) and, for a `notifier` plugin, the session
/// variables of [`NOTIFIER_SESSION_ENV`].
pub fn plugin_inherits(name: &str, capabilities: &[String]) -> bool {
    ALLOWED_ENV.contains(&name)
        || name.starts_with("LC_")
        || (NOTIFIER_SESSION_ENV.contains(&name)
            && capabilities
                .iter()
                .any(|c| c == hotsheet_plugin_protocol::notifier::CAPABILITY))
}

/// HS2-EPAEFN: whether the plugin `id` declaring `capabilities` inherits the host's whole
/// environment instead of the docs/38 §38.6 allowlist. Only the packaged first-party
/// `claim-backends` bridge does: it runs v1 `claim-backends/<id>/` commands, which have
/// always seen the host's environment in process (docs/36 §36.16), so routing them through
/// the bridge changes nothing they read. A third-party `claim_backend` package keeps the
/// allowlist (HS2-SC7B2V).
pub fn inherits_host_environment(id: &str, capabilities: &[String]) -> bool {
    id == crate::manifest::PACKAGED_CLAIM_BACKEND_ID
        && capabilities == [hotsheet_plugin_protocol::claim_backend::CAPABILITY]
}

/// Plugin data directories, relative to the machine's Hot Sheet home.
pub const PLUGIN_DATA_DIR: &str = "plugin-data";

/// How long a call waits for the reader thread to collect a connection that closed on
/// its own (HS2-N2D8GH); it normally takes microseconds.
const CLOSE_COLLECT_WAIT: Duration = Duration::from_secs(5);

/// Supervisor settings. [`HostConfig::new`] gives the documented defaults.
#[derive(Clone, Debug)]
pub struct HostConfig {
    /// The machine's `HOTSHEET_HOME`: approvals and plugin data live under it.
    pub home: PathBuf,
    pub host_name: String,
    pub host_version: String,
    /// Transports offered, in preference order.
    pub transports: Vec<Transport>,
    pub handshake_timeout: Duration,
    /// Deadline for unary calls that set none.
    pub default_deadline: Duration,
    pub idle_timeout: Duration,
    /// Grace for each shutdown step.
    pub shutdown_grace: Duration,
    pub backoff_initial: Duration,
    pub backoff_max: Duration,
    /// This many crashes within `circuit_window` disable the plugin.
    pub circuit_crashes: usize,
    pub circuit_window: Duration,
    /// Plugins under these directories (the install's first-party plugins) need no
    /// approval.
    pub trusted_roots: Vec<PathBuf>,
}

impl HostConfig {
    /// The defaults from docs/38 §38.5–§38.6.
    pub fn new(home: PathBuf, host_name: &str, host_version: &str) -> Self {
        HostConfig {
            home,
            host_name: host_name.to_string(),
            host_version: host_version.to_string(),
            transports: vec![Transport::Protobuf, Transport::Json],
            handshake_timeout: Duration::from_secs(10),
            default_deadline: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(600),
            shutdown_grace: Duration::from_secs(2),
            backoff_initial: Duration::from_secs(1),
            backoff_max: Duration::from_secs(60),
            circuit_crashes: 5,
            circuit_window: Duration::from_secs(600),
            trusted_roots: Vec::new(),
        }
    }
}

/// A plugin's supervisor state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginStatus {
    /// No process; the next call starts one.
    Stopped,
    /// A process is running.
    Running {
        pid: u32,
        transport: Transport,
        plugin_version: String,
    },
    /// The last process crashed; calls fail until the backoff passes.
    BackingOff {
        retry_in: Duration,
        last_error: String,
    },
    /// Disabled after repeated crashes until [`PluginHost::reset`].
    CircuitOpen { reason: String },
}

struct Slot {
    /// The manifest id: the trust record, data directory and handshake identity.
    id: String,
    /// HS2-GGZB37: the registration key the slot map uses. A packaged or management
    /// registration keeps the manifest id; a separately installed source attached to a
    /// checkout uses [`installed_ticket_source_key`], so neither authority can replace the
    /// other's slot.
    key: String,
    dir: PathBuf,
    manifest: CodePluginManifest,
    expected_digest: Option<String>,
    /// HS2-4V38T2: the canonical project root of a project-scoped package. Its trust is
    /// the project approval of this root and id, never a machine approval.
    project: Option<PathBuf>,
    state: Mutex<SlotState>,
    changed: Condvar,
    configuration: Mutex<()>,
}

struct SlotState {
    conn: Option<Arc<Connection>>,
    starting: bool,
    generation: u64,
    retired: bool,
    crashes: VecDeque<Instant>,
    backoff_until: Option<Instant>,
    next_backoff: Duration,
    last_error: String,
    circuit: Option<String>,
}

const INSTALLED_KEY_PREFIX: &str = "installed:";
const PROJECT_KEY_PREFIX: &str = "project:";

/// HS2-4V38T2: the registration key of project `project`'s package `id`. It contains `:`
/// and `#`, which no plugin id may, so it never equals a machine or packaged registration,
/// and two projects' packages of one id never share a slot.
pub fn project_plugin_key(project: &Path, id: &str) -> String {
    format!("{PROJECT_KEY_PREFIX}{}#{id}", project.display())
}

/// HS2-GGZB37: the registration key of a separately installed package attached to a
/// checkout and pinned to `digest`. It contains `:` and `@`, which no plugin id may, so it
/// never equals a packaged or management registration (keyed by manifest id).
pub fn installed_ticket_source_key(id: &str, digest: &str) -> String {
    format!("{INSTALLED_KEY_PREFIX}{id}@{digest}")
}

fn installed_package_prefix(capability: &str) -> String {
    format!("installed-{capability}:")
}

/// HS2-V9TA0W: the registration key of a separately installed `capability` package other
/// than a ticket source, pinned to `digest`. Like [`installed_ticket_source_key`] it contains
/// `:` and `@`, which no plugin id may, and its prefix names the capability, so it equals
/// neither a manifest-id registration nor another capability's installed key.
pub fn installed_package_key(capability: &str, id: &str, digest: &str) -> String {
    if capability == ticket_source::CAPABILITY {
        return installed_ticket_source_key(id, digest);
    }
    format!("{}{id}@{digest}", installed_package_prefix(capability))
}

/// The supervisor shared by every caller in one host process.
pub struct PluginHost {
    config: HostConfig,
    trust: TrustStore,
    project_trust: ProjectTrustStore,
    slots: Mutex<HashMap<String, Arc<Slot>>>,
    stopping: AtomicBool,
    on_status_change: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl PluginHost {
    pub fn new(config: HostConfig) -> Arc<Self> {
        Self::build(config, None)
    }

    /// Report supervisor changes without including package data in the notification.
    pub fn with_status_changes(
        config: HostConfig,
        on_status_change: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::build(config, Some(Arc::new(on_status_change)))
    }

    fn build(
        config: HostConfig,
        on_status_change: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Arc<Self> {
        Arc::new(PluginHost {
            trust: TrustStore::new(&config.home),
            project_trust: ProjectTrustStore::new(&config.home),
            config,
            slots: Mutex::default(),
            stopping: AtomicBool::new(false),
            on_status_change,
        })
    }

    fn status_changed(&self) {
        if let Some(notify) = &self.on_status_change {
            notify();
        }
    }

    /// Admit a runnable first-party source beside the running executable only after its
    /// packaged directory matches an explicit machine approval.
    pub fn approved_installed_ticket_source(
        home: &Path,
        host_name: &str,
        host_version: &str,
        id: &str,
    ) -> Option<Arc<Self>> {
        if !is_valid_plugin_id(id) {
            return None;
        }
        TrustStore::new(home).approval(id).ok().flatten()?;
        let root = installed_ticket_source_root(&std::env::current_exe().ok()?)?;
        let dir = root.join(id);
        let manifest = CodePluginManifest::load(&dir).ok()?;
        if manifest.capabilities != [ticket_source::CAPABILITY]
            || hotsheet_sync::paths::canonicalize(&dir).ok().as_ref() != Some(&dir)
            || manifest.resolve_program(&dir).is_err()
        {
            return None;
        }
        let host = Self::new(HostConfig::new(home.to_path_buf(), host_name, host_version));
        host.register(&dir).ok()?;
        host.check_trust(id).ok()?;
        Some(host)
    }

    /// The configuration in use.
    pub fn config(&self) -> &HostConfig {
        &self.config
    }

    /// The machine's approvals.
    pub fn trust_store(&self) -> &TrustStore {
        &self.trust
    }

    /// Registers `dir/manifest.toml`. An unchanged registration keeps its process
    /// and circuit. A replacement stops the previous registration.
    pub fn register(&self, dir: &Path) -> Result<String, String> {
        self.register_package(dir, None, None)
    }

    /// Register a machine-installed package for a connection pinned to this digest.
    /// Every launch requires both the pinned bytes and their current approval.
    /// The registration is keyed by manifest id: a new digest replaces the previous one.
    pub fn register_bound_ticket_source(&self, dir: &Path, digest: &str) -> Result<String, String> {
        self.register_package(dir, Some(digest), None)
    }

    /// HS2-GGZB37: register a separately installed ticket source that a checkout connection
    /// pins to `digest`, and return its key, [`installed_ticket_source_key`], which every
    /// later call on the registration uses. Launch checks match
    /// [`Self::register_bound_ticket_source`], but the registration never replaces a
    /// packaged one of the same manifest id, nor another pinned digest of it, so one shared
    /// supervisor holds them all at once.
    pub fn register_installed_ticket_source(
        &self,
        dir: &Path,
        digest: &str,
    ) -> Result<String, String> {
        self.register_package(dir, Some(digest), Some(ticket_source::CAPABILITY))
    }

    /// HS2-V9TA0W: register a separately installed package declaring `capability` (for
    /// example `notifier` or `claim_backend`) pinned to `digest`, and return its key,
    /// [`installed_package_key`]. Launch checks match [`Self::register_bound_ticket_source`]:
    /// every start needs both the pinned bytes and their current approval. The key never
    /// equals a packaged or management registration of the same manifest id, another pinned
    /// digest, or another capability's installed registration, so none replaces another.
    pub fn register_installed_package(
        &self,
        dir: &Path,
        digest: &str,
        capability: &str,
    ) -> Result<String, String> {
        self.register_package(dir, Some(digest), Some(capability))
    }

    /// HS2-V9TA0W: the pinned digests of `id`'s installed `capability` registrations,
    /// sorted. Each one's key is [`installed_package_key`].
    pub fn installed_package_digests(&self, capability: &str, id: &str) -> Vec<String> {
        let prefix = installed_package_key(capability, id, "");
        let mut digests: Vec<String> = lock(&self.slots)
            .keys()
            .filter_map(|key| key.strip_prefix(&prefix).map(str::to_owned))
            .collect();
        digests.sort_unstable();
        digests
    }

    /// HS2-V9TA0W: the keys of the installed `capability` registrations made by
    /// [`Self::register_installed_package`], sorted.
    pub fn installed_package_keys(&self, capability: &str) -> Vec<String> {
        let prefix = installed_package_key(capability, "", "");
        let prefix = prefix.trim_end_matches('@');
        let mut keys: Vec<String> = lock(&self.slots)
            .keys()
            .filter(|key| key.starts_with(prefix))
            .cloned()
            .collect();
        keys.sort_unstable();
        keys
    }

    /// HS2-GGZB37: stop and forget the registration `key` (a detached installed source).
    /// Returns whether it was registered. A later registration starts afresh.
    pub fn retire(&self, key: &str) -> bool {
        let Some(slot) = lock(&self.slots).remove(key) else {
            return false;
        };
        self.stop_slot(&slot, true);
        self.status_changed();
        true
    }

    /// HS2-PGJQQY: the pinned digests of `id`'s checkout-attached revisions, sorted. Each
    /// one's registration key is [`installed_ticket_source_key`].
    pub fn installed_ticket_source_digests(&self, id: &str) -> Vec<String> {
        let prefix = installed_ticket_source_key(id, "");
        let mut digests: Vec<String> = lock(&self.slots)
            .keys()
            .filter_map(|key| key.strip_prefix(&prefix).map(str::to_owned))
            .collect();
        digests.sort_unstable();
        digests
    }

    /// HS2-GGZB37: the keys of the checkout-attached installed source registrations.
    pub fn installed_ticket_source_keys(&self) -> Vec<String> {
        lock(&self.slots)
            .keys()
            .filter(|key| key.starts_with(INSTALLED_KEY_PREFIX))
            .cloned()
            .collect()
    }

    /// HS2-4V38T2: register project `project`'s package `id` from
    /// `<project>/.hotsheet2/plugins/<id>` and return its key, [`project_plugin_key`].
    /// Discovery's refusals apply (a shadowed id, a link out of the project, a malformed
    /// manifest), and every launch needs this machine's project approval of the package's
    /// current digest. Registering grants nothing.
    pub fn register_project(&self, project: &Path, id: &str) -> Result<String, String> {
        let found = project::discover(project, &self.config.home);
        let root = found
            .project
            .clone()
            .ok_or_else(|| format!("project {} does not exist", project.display()))?;
        let Some(plugin) = found.find(id) else {
            return Err(match found.skipped_reason(id) {
                Some(reason) => format!("project plugin {id} is refused: {reason}"),
                None => match found.skipped.first() {
                    Some(skipped) if skipped.path.ends_with(project::PROJECT_PLUGINS_DIR) => {
                        format!("project plugins are refused: {}", skipped.reason)
                    }
                    _ => format!("project {} has no plugin {id}", root.display()),
                },
            });
        };
        let key = project_plugin_key(&root, id);
        self.insert_slot(
            key,
            plugin.dir.clone(),
            plugin.manifest.clone(),
            None,
            Some(root),
        )
    }

    /// The project approvals this host checks.
    pub fn project_trust_store(&self) -> &ProjectTrustStore {
        &self.project_trust
    }

    fn register_package(
        &self,
        dir: &Path,
        digest: Option<&str>,
        installed: Option<&str>,
    ) -> Result<String, String> {
        let manifest = CodePluginManifest::load(dir)?;
        // A pinned registration serves one capability: the installed package's, else a
        // ticket source's (the packaged and bound ticket-source registrations).
        let required = installed.unwrap_or(ticket_source::CAPABILITY);
        if digest.is_some() && !manifest.capabilities.iter().any(|kind| kind == required) {
            return Err(format!("installed plugin does not implement {required}"));
        }
        let id = manifest.id.clone();
        let key = match (digest, installed) {
            (Some(digest), Some(capability)) => installed_package_key(capability, &id, digest),
            _ => id.clone(),
        };
        self.insert_slot(
            key,
            dir.to_path_buf(),
            manifest,
            digest.map(str::to_owned),
            None,
        )
    }

    fn insert_slot(
        &self,
        key: String,
        dir: PathBuf,
        manifest: CodePluginManifest,
        expected_digest: Option<String>,
        project: Option<PathBuf>,
    ) -> Result<String, String> {
        let slot = Arc::new(Slot {
            id: manifest.id.clone(),
            key: key.clone(),
            dir,
            manifest,
            expected_digest,
            project,
            state: Mutex::new(SlotState {
                conn: None,
                starting: false,
                generation: 0,
                retired: false,
                crashes: VecDeque::new(),
                backoff_until: None,
                next_backoff: self.config.backoff_initial,
                last_error: String::new(),
                circuit: None,
            }),
            changed: Condvar::new(),
            configuration: Mutex::new(()),
        });
        let previous = {
            let mut slots = lock(&self.slots);
            if self.stopping.load(Ordering::Acquire) {
                return Err("plugin host is shutting down".to_owned());
            }
            if slots.get(&key).is_some_and(|existing| {
                existing.dir == slot.dir
                    && existing.manifest == slot.manifest
                    && existing.expected_digest == slot.expected_digest
                    && existing.project == slot.project
            }) {
                return Ok(key);
            }
            slots.insert(key.clone(), slot)
        };
        if let Some(previous) = previous {
            self.stop_slot(&previous, true);
        }
        self.status_changed();
        Ok(key)
    }

    /// The registered manifest of `id`.
    pub fn manifest(&self, id: &str) -> Option<CodePluginManifest> {
        lock(&self.slots).get(id).map(|slot| slot.manifest.clone())
    }

    /// Whether `id` may start: trusted root, or a current approval.
    pub fn check_trust(&self, id: &str) -> Result<(), TrustError> {
        let slot = lock(&self.slots)
            .get(id)
            .cloned()
            .ok_or_else(|| TrustError::Unreadable(format!("plugin {id} is not registered")))?;
        self.trusted(&slot)
    }

    fn trusted(&self, slot: &Slot) -> Result<(), TrustError> {
        // HS2-4V38T2: a project package is never first-party and never satisfied by a
        // machine approval; only this machine's approval of its current digest counts.
        if let Some(project) = slot.project.as_deref() {
            return self.project_trust.check(project, &slot.id, &slot.dir);
        }
        if let Some(expected) = slot.expected_digest.as_deref() {
            return self
                .trust
                .check_revision(&slot.id, &slot.dir, Some(expected));
        }
        let dir =
            hotsheet_sync::paths::canonicalize(&slot.dir).unwrap_or_else(|_| slot.dir.clone());
        let first_party = self.config.trusted_roots.iter().any(|root| {
            hotsheet_sync::paths::canonicalize(root)
                .map(|root| dir.starts_with(root))
                .unwrap_or(false)
        });
        if first_party {
            return Ok(());
        }
        self.trust.check(&slot.id, &slot.dir)
    }

    /// Starts a trusted plugin and completes the handshake without making a call.
    pub fn start(self: &Arc<Self>, id: &str) -> Result<Transport, PluginError> {
        let slot = self.slot(id)?;
        Ok(self.connection(&slot)?.transport)
    }

    /// The supervisor state of `id`.
    pub fn status(&self, id: &str) -> Option<PluginStatus> {
        let slot = lock(&self.slots).get(id).cloned()?;
        let state = lock(&slot.state);
        Some(status_of(&state, &self.config))
    }

    /// Waits up to `timeout` for `id`'s status to satisfy `done`, without polling.
    pub fn wait_for_status(
        &self,
        id: &str,
        timeout: Duration,
        done: impl Fn(&PluginStatus) -> bool,
    ) -> bool {
        let Some(slot) = lock(&self.slots).get(id).cloned() else {
            return false;
        };
        let deadline = Instant::now() + timeout;
        let mut state = lock(&slot.state);
        loop {
            if done(&status_of(&state, &self.config)) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            // A backoff ends by time, not by an event: wake when it would.
            let mut wait = deadline - now;
            if let Some(until) = state.backoff_until {
                wait = wait.min(until.saturating_duration_since(now) + Duration::from_millis(1));
            }
            state = slot
                .changed
                .wait_timeout(state, wait)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }

    /// Clears a crash circuit and backoff so the next call starts the plugin again.
    pub fn reset(&self, id: &str) -> bool {
        let Some(slot) = lock(&self.slots).get(id).cloned() else {
            return false;
        };
        let mut state = lock(&slot.state);
        state.circuit = None;
        state.backoff_until = None;
        state.crashes.clear();
        state.next_backoff = self.config.backoff_initial;
        slot.changed.notify_all();
        drop(state);
        self.status_changed();
        true
    }

    /// Stops `id`'s process, if running. The next call starts a new one.
    pub fn stop(&self, id: &str) {
        let slot = lock(&self.slots).get(id).cloned();
        if let Some(slot) = slot {
            self.stop_slot(&slot, false);
        }
    }

    /// Stops every plugin process and closes new admission.
    pub fn shutdown_all(&self) {
        self.stopping.store(true, Ordering::Release);
        let slots: Vec<Arc<Slot>> = lock(&self.slots).values().cloned().collect();
        for slot in slots {
            self.stop_slot(&slot, true);
        }
    }

    fn stop_slot(&self, slot: &Arc<Slot>, retire: bool) {
        let conn = {
            let mut state = lock(&slot.state);
            state.generation += 1;
            state.retired |= retire;
            if retire {
                state.backoff_until = None;
            }
            state.conn.take()
        };
        slot.changed.notify_all();
        if let Some(conn) = conn {
            conn.shutdown(self.config.shutdown_grace);
            self.status_changed();
        }
    }

    fn slot(&self, id: &str) -> Result<Arc<Slot>, PluginError> {
        lock(&self.slots).get(id).cloned().ok_or_else(|| {
            PluginError::new(
                hotsheet_plugin_protocol::code::NOT_FOUND,
                format!("no plugin {id} is registered"),
            )
        })
    }

    /// A unary call. `deadline` defaults to [`HostConfig::default_deadline`].
    pub fn call<Req, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<Resp, PluginError>
    where
        Req: prost::Message + Serialize,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        self.call_with_decoder(id, method, request, deadline, |payload| payload.decode())
    }

    /// A typed ticket-source call whose malformed reply errors omit input contents.
    pub fn call_ticket_source<Req, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &UnaryMethod<Req, Resp>,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<Resp, PluginError>
    where
        Req: prost::Message + Serialize,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        self.call_with_decoder(id, method.name(), request, deadline, |payload| {
            method.decode_reply(payload)
        })
    }

    /// A unary call whose request carries `secrets` (resolved credential values). The
    /// process that receives it redacts them from its log before the request is sent
    /// (§38.5, HS2-MSZSQ8). Values shorter than the redaction minimum are not remembered.
    pub fn call_with_secrets<Req, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        secrets: &[&str],
        deadline: Option<Duration>,
    ) -> Result<Resp, PluginError>
    where
        Req: prost::Message + Serialize,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        let deadline = deadline.unwrap_or(self.config.default_deadline);
        let (conn, call_id, rx) = self.send(id, method, request, secrets, deadline)?;
        wait_for_reply(&conn, call_id, rx, method, deadline, Payload::decode)
    }

    fn call_with_decoder<Req, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        deadline: Option<Duration>,
        decode: impl FnOnce(&Payload) -> Result<Resp, PluginError>,
    ) -> Result<Resp, PluginError>
    where
        Req: prost::Message + Serialize,
    {
        let deadline = deadline.unwrap_or(self.config.default_deadline);
        let (conn, call_id, rx) = self.send(id, method, request, &[], deadline)?;
        wait_for_reply(&conn, call_id, rx, method, deadline, decode)
    }

    /// Configures one connection in the running process and returns a handle pinned to it.
    ///
    /// An equal configuration gets the existing binding. If settings have changed, the
    /// owner of the provider registry must retire the old process before opening the
    /// replacement so in-flight calls cannot run against a different locator or credential.
    pub fn configure_ticket_source(
        self: &Arc<Self>,
        id: &str,
        configuration: Arc<v1::TicketSourceConfigureRequest>,
    ) -> Result<TicketSourceSession, PluginError> {
        self.configure_source(id, configuration, false)
    }

    /// Pin an admitted first-party request to one process. A changed binding
    /// retires the old generation before any operation can use the new one.
    pub fn configure_shared_ticket_source(
        self: &Arc<Self>,
        id: &str,
        configuration: Arc<v1::TicketSourceConfigureRequest>,
    ) -> Result<TicketSourceSession, PluginError> {
        self.configure_source(id, configuration, true)
    }

    fn configure_source(
        self: &Arc<Self>,
        id: &str,
        configuration: Arc<v1::TicketSourceConfigureRequest>,
        replace: bool,
    ) -> Result<TicketSourceSession, PluginError> {
        if configuration.connection_id.is_empty() {
            return Err(PluginError::invalid_argument(
                "ticket-source connection id is empty",
            ));
        }
        let slot = self.slot(id)?;
        if !slot
            .manifest
            .capabilities
            .iter()
            .any(|capability| capability == ticket_source::CAPABILITY)
        {
            return Err(PluginError::unsupported(ticket_source::CAPABILITY));
        }
        let _configuration = lock(&slot.configuration);
        let mut connection = self.connection(&slot)?;
        let changed = lock(&connection.ticket_source_configuration)
            .get(&configuration.connection_id)
            .is_some_and(|current| current.as_ref() != configuration.as_ref());
        if changed {
            if !replace {
                return Err(PluginError::new(
                    hotsheet_plugin_protocol::code::CONFLICT,
                    "restart the plugin before replacing its ticket-source connection configuration",
                ));
            }
            self.stop_slot(&slot, false);
            connection = self.connection(&slot)?;
        }
        let mut bindings = lock(&connection.ticket_source_configuration);
        match bindings.get(&configuration.connection_id) {
            Some(_) => {}
            None => {
                connection.remember_secrets(configuration.credentials.values().map(String::as_str));
                let method = ticket_source::method::CONFIGURE;
                let deadline = self.config.default_deadline;
                start_pinned_call(&connection, method.name(), &*configuration, deadline)
                    .and_then(|(call_id, rx)| {
                        wait_for_reply(
                            &connection,
                            call_id,
                            rx,
                            method.name(),
                            deadline,
                            |payload| method.decode_reply(payload),
                        )
                    })
                    .map_err(|error| {
                        PluginError::new(&error.code, "ticket-source configuration failed")
                    })?;
                bindings.insert(
                    configuration.connection_id.clone(),
                    Arc::clone(&configuration),
                );
            }
        }
        drop(bindings);
        Ok(TicketSourceSession::new(
            connection,
            configuration.connection_id.clone(),
            self.config.default_deadline,
        ))
    }

    /// A streaming call. With no `deadline`, it waits as long as the plugin streams.
    pub fn stream<Req, Item, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<CallStream<Item, Resp>, PluginError>
    where
        Req: prost::Message + Serialize,
        Item: prost::Message + Default + DeserializeOwned,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        self.stream_with_decoders(
            id,
            method,
            request,
            deadline,
            Payload::decode,
            Payload::decode,
        )
    }

    /// Streams typed ticket-source items with an empty successful final reply.
    pub fn stream_ticket_source<Req, Item>(
        self: &Arc<Self>,
        id: &str,
        method: &StreamMethod<Req, Item>,
        request: &Req,
        deadline: Option<Duration>,
    ) -> Result<CallStream<Item, v1::Empty>, PluginError>
    where
        Req: prost::Message + Serialize,
        Item: prost::Message + Default + DeserializeOwned,
    {
        self.stream_with_decoders(
            id,
            method.name(),
            request,
            deadline,
            StreamMethod::<Req, Item>::decode_item,
            StreamMethod::<Req, Item>::decode_reply,
        )
    }

    /// HS2-DRMG92: [`Self::stream`] whose request carries `secrets`, redacted from the
    /// receiving process's log before the request is sent, as [`Self::call_with_secrets`].
    pub fn stream_with_secrets<Req, Item, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        secrets: &[&str],
        deadline: Option<Duration>,
    ) -> Result<CallStream<Item, Resp>, PluginError>
    where
        Req: prost::Message + Serialize,
        Item: prost::Message + Default + DeserializeOwned,
        Resp: prost::Message + Default + DeserializeOwned,
    {
        let (conn, call_id, rx) =
            self.send(id, method, request, secrets, deadline.unwrap_or_default())?;
        Ok(new_stream(
            conn,
            call_id,
            rx,
            deadline,
            Payload::decode,
            Payload::decode,
        ))
    }

    fn stream_with_decoders<Req, Item, Resp>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        deadline: Option<Duration>,
        decode_item: Decoder<Item>,
        decode_reply: Decoder<Resp>,
    ) -> Result<CallStream<Item, Resp>, PluginError>
    where
        Req: prost::Message + Serialize,
    {
        let (conn, call_id, rx) =
            self.send(id, method, request, &[], deadline.unwrap_or_default())?;
        Ok(new_stream(
            conn,
            call_id,
            rx,
            deadline,
            decode_item,
            decode_reply,
        ))
    }

    fn send<Req: prost::Message + Serialize>(
        self: &Arc<Self>,
        id: &str,
        method: &str,
        request: &Req,
        secrets: &[&str],
        deadline: Duration,
    ) -> Result<(Arc<Connection>, u64, Receiver<Event>), PluginError> {
        let slot = self.slot(id)?;
        // A connection that began an idle or replacement shutdown just after it was
        // handed out refuses new calls; one retry gets a fresh process.
        for _ in 0..2 {
            let conn = self.connection(&slot)?;
            conn.remember_secrets(secrets.iter().copied());
            let payload = Payload::encode(conn.transport, request);
            match conn.start_call(method, payload, deadline.as_millis() as u64) {
                Ok((call_id, rx)) => return Ok((conn, call_id, rx)),
                Err(StartError::Closing) => {
                    let mut state = lock(&slot.state);
                    if state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn)) {
                        state.conn = None;
                    }
                }
                Err(StartError::Failed(error)) => return Err(error),
            }
        }
        Err(PluginError::unavailable(format!(
            "plugin {id} is restarting"
        )))
    }

    fn connection(self: &Arc<Self>, slot: &Arc<Slot>) -> Result<Arc<Connection>, PluginError> {
        let mut state = lock(&slot.state);
        let generation = loop {
            if state.retired || self.stopping.load(Ordering::Acquire) {
                return Err(PluginError::unavailable("plugin is no longer admitted"));
            }
            if let Some(reason) = &state.circuit {
                return Err(PluginError::unavailable(format!(
                    "plugin {} is disabled after repeated crashes ({reason}); reset it to try again",
                    slot.id
                )));
            }
            if let Some(conn) = state.conn.clone() {
                if conn.is_open() {
                    return Ok(conn);
                }
                // HS2-N2D8GH: every supervisor shutdown takes the connection out of the
                // slot first, so one still here closed on its own and its reader thread
                // is about to collect it (and record a crash). Wait for that instead of
                // refusing a caller that already saw the matching status.
                let (next, settled) = slot
                    .changed
                    .wait_timeout_while(state, CLOSE_COLLECT_WAIT, |state| {
                        state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn))
                    })
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                state = next;
                if settled.timed_out() {
                    return Err(PluginError::unavailable("plugin process is closing"));
                }
                continue;
            }
            if state.starting {
                state = slot
                    .changed
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                continue;
            }
            if let Some(until) = state.backoff_until {
                let now = Instant::now();
                if until > now {
                    let mut error = PluginError::unavailable(format!(
                        "plugin {} is restarting after a crash ({})",
                        slot.id, state.last_error
                    ));
                    error.retry_after_seconds = Some((until - now).as_secs().max(1));
                    return Err(error);
                }
                state.backoff_until = None;
            }
            state.starting = true;
            break state.generation;
        };
        drop(state);
        let launched = self.launch(slot);
        let mut state = lock(&slot.state);
        state.starting = false;
        if state.generation != generation || self.stopping.load(Ordering::Acquire) {
            drop(state);
            slot.changed.notify_all();
            if let Ok(conn) = launched {
                conn.shutdown(self.config.shutdown_grace);
            }
            return Err(PluginError::unavailable(
                "plugin admission changed during launch",
            ));
        }
        let result = match launched {
            Ok(conn) if !conn.is_open() => {
                let reason = conn
                    .close_reason()
                    .unwrap_or_else(|| "it stopped".to_owned());
                self.record_crash(slot, &mut state, reason, Duration::ZERO);
                Err(PluginError::unavailable(
                    "plugin stopped immediately after its handshake",
                ))
            }
            Ok(conn) => {
                state.conn = Some(conn.clone());
                self.watch_idle(slot, &conn);
                Ok(conn)
            }
            Err(Launch::Untrusted(error)) => Err(PluginError::unavailable(error.to_string())),
            Err(Launch::Failed(error)) => {
                self.record_crash(slot, &mut state, error.message.clone(), Duration::ZERO);
                Err(error)
            }
        };
        drop(state);
        slot.changed.notify_all();
        self.status_changed();
        result
    }

    fn launch(self: &Arc<Self>, slot: &Arc<Slot>) -> Result<Arc<Connection>, Launch> {
        self.trusted(slot).map_err(Launch::Untrusted)?;
        let program = slot
            .manifest
            .resolve_program(&slot.dir)
            .map_err(|e| Launch::Failed(PluginError::unavailable(e)))?;
        let data_dir = match slot.project.as_deref() {
            // HS2-4V38T2: each project's package keeps its own data, so one repository's
            // package never reads another's state under the same id.
            Some(project) => self
                .config
                .home
                .join(PLUGIN_DATA_DIR)
                .join("projects")
                .join(
                    hotsheet_ticketing::checkouts::checkout_id(project)
                        .map_err(|e| Launch::Failed(PluginError::unavailable(e.to_string())))?,
                )
                .join(&slot.id),
            None => self.config.home.join(PLUGIN_DATA_DIR).join(&slot.id),
        };
        let whole = inherits_host_environment(&slot.id, &slot.manifest.capabilities);
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| {
                whole
                    || name.to_str().is_some_and(|name| {
                        plugin_inherits(name, &slot.manifest.capabilities)
                        // HS2-FT4M8G: coverage children must write to the collection
                        // directory instead of leaving a profile in their data directory.
                        || (cfg!(coverage) && name == "LLVM_PROFILE_FILE")
                    })
            })
            .collect();
        env.push(("HOTSHEET_PLUGIN_ID".into(), slot.id.clone().into()));
        env.push(("HOTSHEET_PLUGIN_DATA_DIR".into(), data_dir.clone().into()));
        env.push((
            "HOTSHEET_PROVIDER_RATE_LIMIT_HOME".into(),
            self.config.home.clone().into_os_string(),
        ));
        let hello = v1::Hello {
            protocol_versions: vec![PROTOCOL_VERSION],
            transports: self
                .config
                .transports
                .iter()
                .map(|t| t.name().to_string())
                .collect(),
            host: Some(v1::HostInfo {
                name: self.config.host_name.clone(),
                version: self.config.host_version.clone(),
            }),
            plugin_id: slot.id.clone(),
            data_dir: data_dir.to_string_lossy().into_owned(),
        };
        let weak_slot: Weak<Slot> = Arc::downgrade(slot);
        let weak_host: Weak<PluginHost> = Arc::downgrade(self);
        Connection::start(
            LaunchSpec {
                plugin_id: slot.id.clone(),
                program,
                args: slot.manifest.executable.args.clone(),
                data_dir,
                env,
                hello,
                declared_capabilities: slot.manifest.capabilities.clone(),
                handshake_timeout: self.config.handshake_timeout,
            },
            Box::new(move |conn| {
                if let (Some(slot), Some(host)) = (weak_slot.upgrade(), weak_host.upgrade()) {
                    host.closed(&slot, conn);
                }
            }),
        )
        .map_err(Launch::Failed)
    }

    /// Called on the reader thread once `conn` has closed.
    fn closed(&self, slot: &Arc<Slot>, conn: &Arc<Connection>) {
        let mut state = lock(&slot.state);
        let current = state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, conn));
        if current {
            state.conn = None;
        }
        let crashed = current && !conn.shutdown_requested();
        if crashed {
            let reason = conn
                .close_reason()
                .unwrap_or_else(|| "it stopped".to_string());
            tracing::warn!(plugin = %slot.id, registration = %slot.key, "plugin stopped unexpectedly: {reason}");
            self.record_crash(slot, &mut state, reason, conn.started_at.elapsed());
        }
        drop(state);
        slot.changed.notify_all();
        if current {
            self.status_changed();
        }
    }

    fn record_crash(
        &self,
        slot: &Arc<Slot>,
        state: &mut SlotState,
        reason: String,
        lived: Duration,
    ) {
        // A process that ran longer than the longest backoff was healthy; start over.
        if lived >= self.config.backoff_max {
            state.next_backoff = self.config.backoff_initial;
        }
        let now = Instant::now();
        state.crashes.push_back(now);
        while state
            .crashes
            .front()
            .is_some_and(|t| now.duration_since(*t) > self.config.circuit_window)
        {
            state.crashes.pop_front();
        }
        state.last_error = reason.clone();
        if state.crashes.len() >= self.config.circuit_crashes {
            state.circuit = Some(reason);
            state.backoff_until = None;
        } else {
            let until = now + state.next_backoff;
            state.backoff_until = Some(until);
            state.next_backoff = (state.next_backoff * 2).min(self.config.backoff_max);
            self.watch_backoff(slot, until);
        }
    }

    fn watch_backoff(&self, slot: &Arc<Slot>, until: Instant) {
        let Some(notify) = self.on_status_change.clone() else {
            return;
        };
        let slot = Arc::downgrade(slot);
        // Without the watcher no change event marks the backoff's end; the next status read still reports it.
        let _ = std::thread::Builder::new()
            .name("plugin-backoff".to_owned())
            .spawn(move || {
                let Some(slot) = slot.upgrade() else { return };
                let wait = until.saturating_duration_since(Instant::now());
                let (state, result) = slot
                    .changed
                    .wait_timeout_while(lock(&slot.state), wait, |state| {
                        state.backoff_until == Some(until)
                    })
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if result.timed_out() && state.backoff_until == Some(until) {
                    drop(state);
                    notify();
                }
            });
    }

    /// Stops `conn` once it has had no call in flight for `idle_timeout`. The thread
    /// sleeps until the earliest moment that could be true, so an idle host makes no
    /// requests and wakes at most once per idle period.
    fn watch_idle(&self, slot: &Arc<Slot>, conn: &Arc<Connection>) {
        let idle = self.config.idle_timeout;
        let grace = self.config.shutdown_grace;
        let notify = self.on_status_change.clone();
        let slot = Arc::downgrade(slot);
        let conn = Arc::downgrade(conn);
        // Without the watcher the plugin simply stays up until the host exits.
        let _ = std::thread::Builder::new()
            .name("plugin-idle".to_string())
            .spawn(move || {
                loop {
                    let Some(current) = conn.upgrade() else {
                        return;
                    };
                    if !current.is_open() {
                        return;
                    }
                    let wait = match current.idle_for() {
                        Some(quiet) if quiet >= idle => {
                            let Some(slot) = slot.upgrade() else { return };
                            let removed = {
                                let mut state = lock(&slot.state);
                                if state.conn.as_ref().is_some_and(|c| Arc::ptr_eq(c, &current)) {
                                    state.conn = None;
                                    true
                                } else {
                                    false
                                }
                            };
                            if removed {
                                tracing::debug!(plugin = %current.plugin_id, "stopping idle plugin");
                                current.shutdown(grace);
                                slot.changed.notify_all();
                                if let Some(notify) = &notify {
                                    notify();
                                }
                            }
                            return;
                        }
                        Some(quiet) => idle - quiet,
                        None => idle,
                    };
                    // Returns early only if the process exits.
                    if current.wait_exited(wait) {
                        return;
                    }
                }
            });
    }
}

impl Drop for PluginHost {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

enum Launch {
    Untrusted(TrustError),
    Failed(PluginError),
}

fn status_of(state: &SlotState, config: &HostConfig) -> PluginStatus {
    if let Some(reason) = &state.circuit {
        return PluginStatus::CircuitOpen {
            reason: reason.clone(),
        };
    }
    if let Some(conn) = &state.conn {
        if conn.is_open() {
            return PluginStatus::Running {
                pid: conn.pid,
                transport: conn.transport,
                plugin_version: conn.plugin_version.clone(),
            };
        }
        // HS2-N2D8GH: closed on its own but not yet collected by its reader thread,
        // which is about to record the crash. Report what `record_crash` will record
        // (HS2-3AVZQE: the open circuit when this crash reaches the limit, else the
        // backoff) rather than Stopped, which would invite a call the slot cannot take yet.
        let reason = conn
            .close_reason()
            .unwrap_or_else(|| "it stopped".to_owned());
        let now = Instant::now();
        let recent = state
            .crashes
            .iter()
            .filter(|t| now.duration_since(**t) <= config.circuit_window)
            .count();
        if recent + 1 >= config.circuit_crashes {
            return PluginStatus::CircuitOpen { reason };
        }
        let retry_in = if conn.started_at.elapsed() >= config.backoff_max {
            config.backoff_initial
        } else {
            state.next_backoff
        };
        return PluginStatus::BackingOff {
            retry_in,
            last_error: reason,
        };
    }
    if let Some(until) = state.backoff_until {
        let now = Instant::now();
        if until > now {
            return PluginStatus::BackingOff {
                retry_in: until - now,
                last_error: state.last_error.clone(),
            };
        }
    }
    PluginStatus::Stopped
}

pub(crate) fn wait_for_reply<Resp>(
    conn: &Connection,
    call_id: u64,
    rx: Receiver<Event>,
    method: &str,
    deadline: Duration,
    decode: impl FnOnce(&Payload) -> Result<Resp, PluginError>,
) -> Result<Resp, PluginError> {
    match rx.recv_timeout(deadline) {
        Ok(Event::Done(outcome)) => outcome.and_then(|payload| decode(&payload)),
        Ok(Event::Item(_)) => {
            conn.cancel(call_id);
            Err(PluginError::internal(format!(
                "{method} streamed items on a unary call"
            )))
        }
        Err(RecvTimeoutError::Timeout) => {
            conn.cancel(call_id);
            Err(PluginError::deadline_exceeded(deadline.as_millis() as u64))
        }
        Err(RecvTimeoutError::Disconnected) => Err(PluginError::unavailable(format!(
            "plugin {} stopped",
            conn.plugin_id
        ))),
    }
}

pub(crate) fn new_stream<Item, Resp>(
    conn: Arc<Connection>,
    call_id: u64,
    rx: Receiver<Event>,
    deadline: Option<Duration>,
    decode_item: Decoder<Item>,
    decode_reply: Decoder<Resp>,
) -> CallStream<Item, Resp> {
    CallStream {
        conn,
        id: call_id,
        rx,
        deadline: deadline.map(|d| (Instant::now() + d, d)),
        outcome: None,
        decode_item,
        decode_reply,
    }
}

type Decoder<T> = fn(&Payload) -> Result<T, PluginError>;

/// Cancels one streaming call from any thread (HS2-DRMG92). Cancelling a call that already
/// ended does nothing.
#[derive(Clone)]
pub struct CallCanceller {
    conn: Arc<Connection>,
    id: u64,
}

impl CallCanceller {
    pub fn cancel(&self) {
        self.conn.cancel(self.id);
    }
}

impl std::fmt::Debug for CallCanceller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallCanceller")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// The items of a streaming call, then its final response through
/// [`CallStream::finish`]. Dropping it early cancels the call.
pub struct CallStream<Item, Resp> {
    conn: Arc<Connection>,
    id: u64,
    rx: Receiver<Event>,
    deadline: Option<(Instant, Duration)>,
    outcome: Option<Result<Resp, PluginError>>,
    decode_item: Decoder<Item>,
    decode_reply: Decoder<Resp>,
}

impl<Item, Resp> CallStream<Item, Resp>
where
    Item: prost::Message + Default + DeserializeOwned,
    Resp: prost::Message + Default + DeserializeOwned,
{
    /// HS2-DRMG92: a handle that cancels this call from another thread, as dropping the
    /// stream does: the plugin is sent `$/cancel` and a parked [`Iterator::next`] returns
    /// `unavailable` at once. A claim wait's `WaitCancel` uses it.
    pub fn canceller(&self) -> CallCanceller {
        CallCanceller {
            conn: Arc::clone(&self.conn),
            id: self.id,
        }
    }

    /// Drains any remaining items and returns the final response.
    pub fn finish(mut self) -> Result<Resp, PluginError> {
        while self.next().is_some() {}
        self.outcome
            .take()
            .unwrap_or_else(|| Err(PluginError::internal("the stream ended without a response")))
    }
}

impl<Item, Resp> Iterator for CallStream<Item, Resp>
where
    Item: prost::Message + Default + DeserializeOwned,
    Resp: prost::Message + Default + DeserializeOwned,
{
    type Item = Result<Item, PluginError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.outcome.is_some() {
            return None;
        }
        let event = match self.deadline {
            Some((at, budget)) => match self
                .rx
                .recv_timeout(at.saturating_duration_since(Instant::now()))
            {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => {
                    self.conn.cancel(self.id);
                    self.outcome = Some(Err(PluginError::deadline_exceeded(
                        budget.as_millis() as u64
                    )));
                    return None;
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.outcome = Some(Err(PluginError::unavailable("the plugin stopped")));
                    return None;
                }
            },
            None => match self.rx.recv() {
                Ok(event) => event,
                Err(_) => {
                    self.outcome = Some(Err(PluginError::unavailable("the plugin stopped")));
                    return None;
                }
            },
        };
        match event {
            Event::Item(payload) => Some((self.decode_item)(&payload)),
            Event::Done(outcome) => {
                self.outcome = Some(outcome.and_then(|payload| (self.decode_reply)(&payload)));
                None
            }
        }
    }
}

impl<Item, Resp> Drop for CallStream<Item, Resp> {
    fn drop(&mut self) {
        if self.outcome.is_none() {
            self.conn.cancel(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inherits_host_environment;

    /// HS2-EPAEFN: only the packaged `claim-backends` bridge, declaring `claim_backend`
    /// alone, inherits the host's whole environment for the v1 commands it runs.
    #[test]
    fn hs2_epaefn_only_the_packaged_bridge_inherits_the_host_environment() {
        let caps = |list: &[&str]| list.iter().map(|c| (*c).to_owned()).collect::<Vec<_>>();
        assert!(inherits_host_environment(
            "claim-backends",
            &caps(&["claim_backend"])
        ));
        for (id, declared) in [
            ("vault-claims", vec!["claim_backend"]),
            ("claim-backends", vec!["claim_backend", "diagnostics"]),
            ("claim-backends", vec!["notifier"]),
            ("notifiers", vec!["notifier"]),
        ] {
            assert!(
                !inherits_host_environment(id, &caps(&declared)),
                "{id} {declared:?}"
            );
        }
    }
}
