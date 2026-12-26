//! The core `plugins` module: the AI-tool plugin loader + registry
//! (`docs/05-ai-tool-plugins.md` §5.11). Both binaries (server + CLI) drive it, so
//! setup can run headless (`docs/05` §5.1a).
//!
//! Plugins are **external + loadable** (HS2-92). A plugin is a directory with a
//! `manifest.toml` + template files; the same `Plugin` loads from a **bundled**
//! first-party directory (embedded via `include_dir`) or a **real on-disk** directory
//! in the search path — one code path, so a third-party plugin is not special. The
//! behavioral subprocess/WASM boundary + the trust gate are HS2-93.
//!
//! Search path (later entries add to earlier, first-party ids win a collision):
//!   1. bundled first-party tools from [`builtin_plugins`].
//!   2. `${HOTSHEET_HOME:-~/.hotsheet2}/plugins/<id>/` — machine.
//!
//! (Project-scoped dirs land with the multi-store project model.)

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use include_dir::{Dir, include_dir};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub mod guidance_interview;
pub mod guidance_merge;
pub mod guidance_recommendations;
pub mod guidance_sources;
pub mod guidance_updates;
pub mod hook_cli_publisher;
mod jsonc;
pub mod launch_order;
pub mod mcp_local_layer;
pub mod native_auth_profile;
pub mod rulesync_consolidation;
pub mod rulesync_updates;
pub mod setup;
pub mod shared_host;
mod toml_config;
pub use setup::{
    ArtifactFinding, ArtifactKind, ArtifactStatus, PlannedAction, PlannedChange, RefreshReport,
    RemovalReport, SetupError, SetupPlan, SetupReport, ToolSetupFindings, apply_setup_plan,
    command_on_path, enabled_plugins_from_setting, mcp_command, plan_refresh_setup_holding,
    plan_refresh_setup_in, refresh_setup_holding, refresh_setup_in, run_setup, run_setup_in,
};

/// The bundled first-party plugins, embedded from the repo's `plugins/` tree at build
/// time. Adding a first-party tool = adding a directory here.
static CLAUDE: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../plugins/claude");
static CODEX: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../plugins/codex");
static ANTIGRAVITY: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../plugins/antigravity");
static OPENCODE: Dir = include_dir!("$CARGO_MANIFEST_DIR/../../plugins/opencode");

/// A failure loading a plugin.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error("plugin '{0}' has no manifest.toml")]
    MissingManifest(String),
    #[error("plugin manifest is not valid UTF-8")]
    NotUtf8,
    #[error("parsing plugin manifest: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("plugin '{id}' references missing file '{file}'")]
    MissingFile { id: String, file: String },
    /// HS2-AHG7HW: a `[capacity]` declaration that contradicts itself.
    #[error("plugin '{id}' has an invalid capacity declaration: {reason}")]
    InvalidCapacity { id: String, reason: &'static str },
    #[error("provider usage declaration for '{id}' is invalid: {reason}")]
    InvalidProviderUsage { id: String, reason: &'static str },
    /// HS2-80JHZD: an id that is not a safe single path segment (see
    /// [`is_valid_plugin_id`]). The id names the install directory, so it must never
    /// carry `/`, `..`, or other characters that could escape the plugin root.
    #[error(
        "invalid plugin id {0:?}: use 1-64 lowercase ASCII letters, digits, or hyphens, starting with a letter or digit"
    )]
    InvalidId(String),
    /// HS2-80JHZD: declared write targets that would escape the project.
    #[error("plugin '{id}' declares write targets that escape the project: {targets}")]
    UnsafeTargets { id: String, targets: String },
    #[error("reading plugin dir {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
}

/// Where a plugin was loaded from — its provenance (a trust input for HS2-93).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginSource {
    /// A bundled first-party plugin.
    BuiltIn,
    /// An on-disk plugin directory.
    Disk(PathBuf),
}

/// A plugin's declarative manifest (`manifest.toml`). The behavioral capabilities
/// (drive/terminals/…) are out of scope for this minimal loader.
#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub id: String,
    pub display_name: String,
    pub product_name: String,
    pub tier: String,
    #[serde(default)]
    pub detection: Detection,
    pub instructions: Instructions,
    /// Optional: some tools (e.g. Antigravity) have no "skills" concept. Absence = the tool
    /// gets no skill artifact (docs/05 §5.3, "absence is the signal").
    #[serde(default)]
    pub skills: Option<Skills>,
    pub mcp: Mcp,
    /// Optional: how the host **drives** the tool (docs/13). Absent = not drivable
    /// (editor tools, or a transport not built yet). Declarative/client-safe — the
    /// behavioral host (`hotsheet-aitools`) maps it to a `Drive`.
    #[serde(default)]
    pub drive: Option<DriveSpec>,
    /// Optional interactive terminal launch. This is deliberately distinct from `drive`:
    /// headless protocol arguments such as `app-server` or stream-json are not a user's REPL.
    #[serde(default)]
    pub launch: Option<LaunchSpec>,
    /// Optional: the tool emits usage/cost **telemetry** the host maps to `UsageEvent`s
    /// (`docs/14`, HS2-8PSAFE). Absent = no metrics captured for this tool (absence is the
    /// signal). Names the tool's native telemetry `source` so the host picks the right mapper.
    #[serde(default)]
    pub metrics: Option<MetricsSpec>,
    /// Optional: a **permission hook** the tool runs when its native permission engine is
    /// about to prompt (`docs/05` §5.7). `setup` registers it in the tool's own lifecycle
    /// config so an interactive launch can route that prompt to the bridge. Absent = no
    /// native interactive permission adapter; headless drives may still have another path.
    #[serde(default)]
    pub hooks: Option<HooksSpec>,
    /// Optional: the tool exposes narratable **activity** signals (`docs/15`, HS2-KP31ZE) —
    /// absence means it doesn't (it can still show coarse busy/idle from the drive). Names
    /// the native `source` so the host picks the right activity mapper.
    #[serde(default)]
    pub activity: Option<ActivitySpec>,
    /// Optional: how the host **pushes a message into a running interactive session** the
    /// tool's `[launch]` started (HS2-PEJ962, `docs/13` §13.12). Absent = the tool's live
    /// sessions cannot be messaged, and the host reports that capability as unsupported.
    #[serde(default)]
    pub session_push: Option<SessionPushSpec>,
    /// Optional: which **limit signals** the host can observe from this tool (HS2-AHG7HW,
    /// `docs/05` §5.3). Absent = every signal is unknown; unknown is never read as "no
    /// limit".
    #[serde(default)]
    pub capacity: Option<CapacitySpec>,
    /// Read-only provider measurements (HS2-81BSTR), independent of capacity signals.
    #[serde(default)]
    pub provider_usage: Option<ProviderUsageSpec>,
    /// Optional machine-local native profile capability of a bundled tool (HS2-6HQ3TJ).
    #[serde(default)]
    pub native_auth_profile: Option<hotsheet_ticketing::provider_auth_profiles::NativeAuthProvider>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderUsageSpec {
    pub subscription: SubscriptionAllowanceSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubscriptionAllowanceSource {
    CodexAppServer,
    AntigravityUsage,
    /// HS2-6Q98HJ: allowance windows arrive only from a bound session's status-line reports
    /// (HS2-B93V1H). The host reads nothing itself and presents them as session-scoped.
    SessionStatusLine,
}

impl ProviderUsageSpec {
    fn problem(self, drive: Option<&DriveSpec>) -> Option<&'static str> {
        match self.subscription {
            SubscriptionAllowanceSource::CodexAppServer
                if !drive.is_some_and(|drive| drive.transport == "app-server") =>
            {
                Some("codex_app_server needs an app-server drive")
            }
            SubscriptionAllowanceSource::AntigravityUsage
                if !drive.is_some_and(|drive| !drive.usage_query_args.is_empty()) =>
            {
                Some("antigravity_usage needs a declared usage query")
            }
            _ => None,
        }
    }
}

/// Whether the host can observe one kind of signal from a tool (HS2-AHG7HW). There is no
/// "never happens" value: a signal the host cannot observe is unknown, not absent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalReport {
    Reported,
    #[default]
    Unknown,
}

impl SignalReport {
    pub fn is_reported(self) -> bool {
        self == Self::Reported
    }
}

/// A tool's capacity-signal declaration (`docs/05` §5.3, `docs/26` §26.11). Data only:
/// it states what the host's existing detection observes, and selects no parser.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct CapacitySpec {
    /// A turn that failed on a request-rate limit is reported as such.
    #[serde(default)]
    pub rate_limit_errors: SignalReport,
    /// A turn that failed on a plan or quota usage limit is reported as such.
    #[serde(default)]
    pub usage_limit_errors: SignalReport,
    /// A limit error can state when the limit resets.
    #[serde(default)]
    pub reset_times: SignalReport,
    /// Completed turns are reported as usage events.
    #[serde(default)]
    pub usage_events: SignalReport,
    /// Usage events can carry a cost.
    #[serde(default)]
    pub cost: SignalReport,
}

impl CapacitySpec {
    /// Whether any limit error is observable; without one, "no limit seen" proves nothing.
    pub fn reports_limits(self) -> bool {
        self.rate_limit_errors.is_reported() || self.usage_limit_errors.is_reported()
    }

    fn problem(self) -> Option<&'static str> {
        if self.reset_times.is_reported() && !self.reports_limits() {
            return Some("reset_times needs a reported limit error");
        }
        if self.cost.is_reported() && !self.usage_events.is_reported() {
            return Some("cost needs reported usage_events");
        }
        None
    }
}

/// A tool's session-push declaration (`docs/13` §13.12). Declarative — the behavioral host
/// (`hotsheet-aitools::session_push`) maps `mechanism` to its adapter and applies the launch
/// wiring below to the interactive `[launch]` so the adapter can reach the session.
#[derive(Debug, Clone, Deserialize)]
pub struct SessionPushSpec {
    /// The adapter that delivers messages: `opencode-http` | ….
    pub mechanism: String,
    /// Arguments appended to the interactive launch; `{port}` is replaced with a free
    /// loopback port the host allocated for this session.
    #[serde(default)]
    pub port_args: Vec<String>,
    /// Environment variable that carries a per-session random password the host generates,
    /// so only the host (and the tool itself) can call the session's local API.
    #[serde(default)]
    pub password_env: Option<String>,
}

/// How to start the tool for a human-facing interactive terminal.
#[derive(Debug, Clone, Deserialize)]
pub struct LaunchSpec {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub model_args: Vec<String>,
    #[serde(default)]
    pub effort_args: Vec<String>,
    /// HS2-2DPGDY: how the interactive launch takes a first prompt, with `{prompt}`
    /// substituted (for example `["{prompt}"]`). Empty when it takes none; an
    /// orchestrator-started session then receives its role prompt by session push.
    #[serde(default)]
    pub prompt_args: Vec<String>,
}

/// A tool's activity-capability declaration (`docs/15` §15.3). Declarative — the behavioral
/// host maps `source` to the concrete signal parser (codex transcript / claude hooks / …).
#[derive(Debug, Clone, Deserialize)]
pub struct ActivitySpec {
    /// Which native signal stream the tool exposes: `codex-transcript` | `claude-hooks` |
    /// `acp` | ….
    pub source: String,
}

/// Provider-declared user review required when hook configuration changes.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HookChangeNotice {
    CodexHooksChanged,
}

/// A tool's permission-hook declaration (`docs/05` §5.7). Declarative — `setup` merges it
/// into the tool's config; the hook `command` (its first token resolved to the sibling
/// binary) routes the prompt to the Hot Sheet server.
#[derive(Debug, Clone, Deserialize)]
pub struct HooksSpec {
    /// The tool config file the hook is written into (e.g. `.claude/settings.local.json`).
    pub target: String,
    /// Hook configuration syntax. Both current providers use the documented lifecycle JSON
    /// shape; this discriminator keeps generation selected by capability, never tool id.
    #[serde(default = "default_hook_format")]
    pub format: String,
    /// Provider-native matcher syntax for the declared event (`*` for Claude glob matching,
    /// `.*` for Codex regular expressions).
    #[serde(default = "default_hook_matcher")]
    pub matcher: String,
    /// The whole target is machine-local and should be excluded from checkout status.
    #[serde(default)]
    pub machine_local: bool,
    /// The hook event to register on (e.g. `PreToolUse`).
    pub event: String,
    /// Additional events routed through the same adapter. This supports tools whose
    /// interactive and headless permission lifecycles expose different hook events.
    #[serde(default)]
    pub additional_events: Vec<String>,
    /// Optional provider-native matcher overrides keyed by event name. Events without an
    /// override continue to use `matcher` for backward-compatible permission behavior.
    #[serde(default)]
    pub event_matchers: BTreeMap<String, String>,
    /// The command line to run (e.g. `hotsheet-cli permission-hook`); its first token is
    /// resolved to the absolute sibling binary at setup (no PATH reliance, HS2-103).
    pub command: String,
    /// Provider hook-process timeout in seconds. Set longer than the bridge's safe-deny
    /// timeout so the adapter can emit that terminal denial instead of being killed first.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
    /// Optional handler timeout overrides by hook event. The shared timeout remains the
    /// fallback, so lifecycle events can honor provider-specific limits without shortening
    /// a permission request's safe-deny window.
    #[serde(default)]
    pub event_timeout_seconds: BTreeMap<String, u64>,
    /// Provider review required after a changed hook configuration (HS2-4AR09Z).
    #[serde(default)]
    pub change_notice: Option<HookChangeNotice>,
}

fn default_hook_format() -> String {
    "lifecycle-json".to_string()
}

fn default_hook_matcher() -> String {
    "*".to_string()
}

/// A tool's metrics-capability declaration (`docs/14` §14.2). Declarative — the behavioral
/// host maps `source` to the concrete telemetry parser (codex usage / claude OTLP / …).
#[derive(Debug, Clone, Deserialize)]
pub struct MetricsSpec {
    /// Which native telemetry the tool exposes: `codex-usage` | `claude-otlp` | `acp` | ….
    pub source: String,
}

/// A tool's drive declaration (`docs/13`). Transport + content are strings here (this
/// crate is the declarative, I/O-free loader); the host maps them to its enums.
#[derive(Debug, Clone, Deserialize)]
pub struct DriveSpec {
    /// `spawn` | `claude-channel` | `app-server` | `acp`.
    pub transport: String,
    /// The tool's own launch program (e.g. `codex`) — NOT `hotsheet-mcp`.
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// `arg` (append the prompt) | `stdin` (pipe it) | `flag` (spawn only, HS2-EX0RKJ: the
    /// last of `args` is a flag that takes the prompt as its value, written last as
    /// `<flag>=<prompt>` after the resume, model and effort flags; agy `--print`).
    #[serde(default = "default_content_mode")]
    pub content: String,
    #[serde(default)]
    pub interrupt: bool,
    /// Spawn transport only: a flag (e.g. `--conversation`) to resume an existing
    /// session when a session id is supplied, instead of starting a fresh one.
    #[serde(default)]
    pub resume_flag: Option<String>,
    /// Spawn transport only (HS2-86MK1Y): the prefix of the one typed JSON line the tool
    /// writes on stderr when a turn fails (agy `AGY_ERROR: `). The host reads its typed
    /// members to tell a rate or usage limit from another failure; never its text.
    #[serde(default)]
    pub error_line: Option<String>,
    /// Spawn transport only (HS2-93YCV5): the structured protocol the tool writes on
    /// stdout, which the host reads for the reply text and the session id that
    /// `resume_flag` resumes. `step-stream-json` is agy's `--output-format stream-json`.
    /// Absent: the child inherits the host's stdout and the turn streams nothing.
    #[serde(default)]
    pub output: Option<String>,
    /// Spawn transport only (HS2-JM0GVB): arguments that make `program` print its usage
    /// report as JSON without an agent turn or quota spend (agy `-p /usage
    /// --output-format json`). The host runs it once when a driven turn fails on a typed
    /// usage limit, under `model_catalog_identity`, and reads only each quota bucket's
    /// typed `remaining_fraction` and `reset_time`. Empty: no query.
    #[serde(default)]
    pub usage_query_args: Vec<String>,
    /// HS2-S1FEYY: arguments that make `program` say whether it is signed in through its
    /// exit status alone (`claude auth status`, `codex login status`): 0 is signed in, any
    /// other exit is signed out. The host runs it as one bounded capability probe and never
    /// reads its output, so no account name or credential leaves the tool. Empty: the
    /// tool's sign-in state is unreported.
    #[serde(default)]
    pub auth_status_args: Vec<String>,
    /// HS2-17NWC1: arguments for one bounded, structured-JSON call of `program` with no tools,
    /// MCP servers, hooks, or saved session, on the tool's own small model (the announcer's
    /// importance score and wording, HS2-G3HJZH). An argument that is exactly `{prompt}`,
    /// `{schema}`, or `{system_prompt}` is replaced by that value; nothing else is
    /// substituted. The reply is one JSON object on stdout: the object itself, or an
    /// envelope carrying it as `structured_output` or as `result` text. Empty: the tool
    /// serves no such call.
    #[serde(default)]
    pub structured_call_args: Vec<String>,
    /// Plugin-owned model catalog. Clients consume this declaration rather than
    /// hard-coding provider/model names.
    #[serde(default)]
    pub models: Vec<ModelSpec>,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    /// Optional live-session selections supported by this transport: `model`, `effort`.
    #[serde(default)]
    pub session_options: Vec<String>,
    /// Optional runtime command arguments that print one model per line. A tab separates
    /// the stable id from its display label; an id-only line uses the id as its label.
    #[serde(default)]
    pub model_catalog_args: Vec<String>,
    /// Optional read-only executable identity policy before runtime model probes.
    #[serde(default)]
    pub model_catalog_identity: Option<String>,
    /// Spawn transport flags used to apply the selected model/effort to the next turn.
    #[serde(default)]
    pub model_flag: Option<String>,
    #[serde(default)]
    pub effort_flag: Option<String>,
    /// Effort values shared by models discovered from `model_catalog_args`.
    #[serde(default)]
    pub runtime_effort_levels: Vec<String>,
    #[serde(default)]
    pub runtime_default_effort: Option<String>,
    /// Plugin-owned permission modes a driven session can run under (HS2-NHRDMW): Claude's
    /// `--permission-mode` values, Codex's `approvalPolicy` values. Empty = the tool has no
    /// selectable mode and a requested one is rejected.
    #[serde(default)]
    pub permission_modes: Vec<PermissionModeSpec>,
    /// The mode used when neither the project nor the conversation picked one.
    #[serde(default)]
    pub default_permission_mode: Option<String>,
}

/// One selectable permission mode (HS2-NHRDMW). `id` is the provider-native value passed
/// through unchanged (`--permission-mode <id>` for Claude, `approvalPolicy: <id>` for Codex).
#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct PermissionModeSpec {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Set for a mode that removes a safety net (e.g. `bypassPermissions`): clients show it
    /// as a warning before and while the mode is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize, PartialEq, Eq)]
pub struct ModelSpec {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effort_levels: Vec<String>,
}

#[derive(Debug, Clone, Default, serde::Serialize, PartialEq, Eq)]
pub struct AiToolDescriptor {
    pub id: String,
    pub display_name: String,
    pub models: Vec<ModelSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permission_modes: Vec<PermissionModeSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_permission_mode: Option<String>,
}

/// A project's AI defaults: the default provider (`tool`) with its model and effort, plus the
/// default model and effort chosen for every other provider (HS2-EK24KF), keyed by tool id.
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize, PartialEq, Eq)]
pub struct AiToolDefaults {
    pub tool: String,
    /// Ordered backups for automatic work. Persisted with `tool` as one array (HS2-RWA8V6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// The default provider's permission mode (HS2-NHRDMW); mirrors its `providers` entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
    /// Per-provider default model and effort, used whenever that provider is picked (Drive,
    /// AI shells, commands) without an explicit model. The default provider's entry mirrors the
    /// top-level `model`/`effort`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub providers: BTreeMap<String, AiProviderDefaults>,
}

impl AiToolDefaults {
    /// The configured priority, including the primary tool.
    pub fn ordered_tools(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.tool.as_str()).chain(self.fallback_tools.iter().map(String::as_str))
    }
}

/// Read the historical scalar or the canonical array from `ai.defaults` storage.
pub fn ai_defaults_from_storage(mut value: serde_json::Value) -> Option<AiToolDefaults> {
    let object = value.as_object_mut()?;
    if let Some(serde_json::Value::Array(order)) = object.get("tool") {
        let order = order
            .iter()
            .map(|entry| entry.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        let (first, rest) = order.split_first()?;
        object.insert("tool".into(), serde_json::Value::String(first.clone()));
        object.insert("fallback_tools".into(), serde_json::to_value(rest).ok()?);
    }
    serde_json::from_value(value).ok()
}

/// Every settings write uses an ordered array, including edits to only a model or mode.
pub fn ai_defaults_for_storage(defaults: &AiToolDefaults) -> serde_json::Value {
    let mut value = serde_json::to_value(defaults).expect("AI defaults serialize");
    let object = value.as_object_mut().expect("AI defaults are an object");
    object.insert(
        "tool".into(),
        serde_json::Value::Array(
            defaults
                .ordered_tools()
                .map(|id| serde_json::Value::String(id.to_owned()))
                .collect(),
        ),
    );
    object.remove("fallback_tools");
    value
}

/// One provider's default model, effort, and permission mode.
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize, PartialEq, Eq)]
pub struct AiProviderDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<String>,
}

fn default_content_mode() -> String {
    "arg".to_string()
}

/// How the host decides the tool is installed on this machine.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Detection {
    #[serde(default)]
    pub binaries: Vec<String>,
}

/// The managed instruction file + the plugin file holding the section to merge in.
#[derive(Debug, Clone, Deserialize)]
pub struct Instructions {
    /// Where in the project it's written (e.g. `CLAUDE.md`).
    pub target: String,
    /// The plugin-relative file whose contents are the Hot Sheet section.
    pub section: String,
    /// Install Hot Sheet's independently versioned, shared project guidance.
    #[serde(default)]
    pub shared_guidance: bool,
    /// Optional shared source plus the tool-native import written to `target`.
    #[serde(default)]
    pub canonical: Option<CanonicalInstructions>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CanonicalInstructions {
    pub target: String,
    pub import: String,
}

/// The worklist skill: where it's written, and its source in the plugin.
#[derive(Debug, Clone, Deserialize)]
pub struct Skills {
    pub target: String,
    pub source: String,
    #[serde(default)]
    pub additional: Vec<SkillArtifact>,
}

/// Another skill installed through the same tool setup and refresh workflow.
#[derive(Debug, Clone, Deserialize)]
pub struct SkillArtifact {
    pub target: String,
    pub source: String,
}

/// How the `hotsheet-mcp` server is registered in the tool's MCP config. `{project}` or `{store}` in
/// `args` is substituted with the project's store path at setup time. `format` selects
/// the host's config writer (`claude-json` | `codex-toml`) — keyed on the format, not
/// the tool id (docs/05 §5.3).
#[derive(Debug, Clone, Deserialize)]
pub struct Mcp {
    pub target: String,
    pub format: String,
    pub server_name: String,
    pub command: String,
    pub args: Vec<String>,
    /// The client's per-checkout MCP layer that overrides `target` for this checkout without
    /// being committed (HS2-PN848F). When `target` is shared with other servers it keeps the
    /// portable `command --project .` entry, and setup also writes an absolute entry here so
    /// a GUI-launched client finds the binary and checkout. `None` means the client has no
    /// such layer; setup then reports the limitation instead.
    #[serde(default)]
    pub local_layer: Option<McpLocalLayer>,
    /// Processes of this tool that host MCP servers for many sessions at once (HS2-MRR6Z0),
    /// such as a shared daemon. A server they start inherits the environment of whichever
    /// session started the host, so `hotsheet-mcp` ignores Hot Sheet terminal identity there.
    #[serde(default)]
    pub shared_hosts: Vec<SharedMcpHost>,
}

/// One shared MCP host: the tool's `program` basename running `subcommand` (HS2-MRR6Z0).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct SharedMcpHost {
    pub program: String,
    pub subcommand: String,
}

/// Every shared MCP host the built-in and machine plugins declare (HS2-MRR6Z0).
pub fn shared_mcp_hosts() -> Vec<SharedMcpHost> {
    all_plugins(&default_dirs())
        .into_iter()
        .flat_map(|plugin| plugin.manifest.mcp.shared_hosts)
        .collect()
}

/// A client-owned MCP layer layered over a project's shared MCP config (HS2-PN848F).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum McpLocalLayer {
    /// Claude Code's `local` MCP scope: `projects["<checkout realpath>"].mcpServers` in
    /// `$CLAUDE_CONFIG_DIR/.claude.json` (default `~/.claude.json`), which takes
    /// precedence over the project's `.mcp.json`.
    #[serde(rename = "claude-local-scope")]
    ClaudeLocalScope,
}

/// A loaded plugin: its manifest, the (flat) set of files bundled with it, and where
/// it came from.
#[derive(Debug, Clone)]
pub struct Plugin {
    pub manifest: Manifest,
    pub source: PluginSource,
    files: BTreeMap<String, String>,
}

impl Plugin {
    /// Build from a manifest string + the plugin's files, validating referenced paths.
    fn assemble(
        manifest_raw: &str,
        files: BTreeMap<String, String>,
        source: PluginSource,
    ) -> Result<Self, PluginError> {
        let manifest: Manifest = toml::from_str(manifest_raw)?;
        // HS2-80JHZD: the id becomes an install-directory name and every write target is
        // joined under the project, so no loaded plugin may carry an unsafe one.
        if !is_valid_plugin_id(&manifest.id) {
            return Err(PluginError::InvalidId(manifest.id));
        }
        let plugin = Plugin {
            manifest,
            source,
            files,
        };
        let unsafe_targets = plugin.unsafe_targets();
        if !unsafe_targets.is_empty() {
            return Err(PluginError::UnsafeTargets {
                id: plugin.manifest.id.clone(),
                targets: unsafe_targets.join(", "),
            });
        }
        plugin.require(&plugin.manifest.instructions.section)?;
        if let Some(reason) = plugin.manifest.capacity.and_then(CapacitySpec::problem) {
            return Err(PluginError::InvalidCapacity {
                id: plugin.manifest.id.clone(),
                reason,
            });
        }
        if let Some(reason) = plugin
            .manifest
            .provider_usage
            .and_then(|usage| usage.problem(plugin.manifest.drive.as_ref()))
        {
            return Err(PluginError::InvalidProviderUsage {
                id: plugin.manifest.id.clone(),
                reason,
            });
        }
        if let Some(skills) = &plugin.manifest.skills {
            plugin.require(&skills.source)?;
            for additional in &skills.additional {
                plugin.require(&additional.source)?;
            }
        }
        Ok(plugin)
    }

    /// Load a bundled plugin from an embedded directory.
    fn from_dir(dir: &Dir) -> Result<Self, PluginError> {
        let raw = dir
            .get_file("manifest.toml")
            .ok_or_else(|| PluginError::MissingManifest(dir.path().display().to_string()))?
            .contents_utf8()
            .ok_or(PluginError::NotUtf8)?;
        let mut files = BTreeMap::new();
        for f in dir.files() {
            if let (Some(name), Some(text)) = (
                f.path().file_name().and_then(|n| n.to_str()),
                f.contents_utf8(),
            ) {
                files.insert(name.to_string(), text.to_string());
            }
        }
        Self::assemble(raw, files, PluginSource::BuiltIn)
    }

    /// Load a plugin from a real on-disk directory (a third-party plugin).
    pub fn from_fs_dir(dir: &Path) -> Result<Self, PluginError> {
        let io = |source| PluginError::Io {
            path: dir.display().to_string(),
            source,
        };
        let manifest_path = dir.join("manifest.toml");
        if !manifest_path.is_file() {
            return Err(PluginError::MissingManifest(dir.display().to_string()));
        }
        let mut files = BTreeMap::new();
        for entry in fs::read_dir(dir).map_err(io)? {
            let entry = entry.map_err(io)?;
            let path = entry.path();
            if !path.is_file() {
                continue; // top-level files only, like the embedded loader
            }
            if let (Some(name), Ok(text)) = (
                path.file_name().and_then(|n| n.to_str()),
                fs::read_to_string(&path),
            ) {
                files.insert(name.to_string(), text);
            }
        }
        let raw = files
            .get("manifest.toml")
            .cloned()
            .ok_or(PluginError::NotUtf8)?;
        Self::assemble(&raw, files, PluginSource::Disk(dir.to_path_buf()))
    }

    fn require(&self, file: &str) -> Result<(), PluginError> {
        if self.files.contains_key(file) {
            Ok(())
        } else {
            Err(PluginError::MissingFile {
                id: self.manifest.id.clone(),
                file: file.to_string(),
            })
        }
    }

    /// The plugin's id (e.g. `"claude"`).
    pub fn id(&self) -> &str {
        &self.manifest.id
    }

    /// Whether this plugin is a bundled first-party one.
    pub fn is_builtin(&self) -> bool {
        self.source == PluginSource::BuiltIn
    }

    /// The limit signals the host can observe from this tool (HS2-AHG7HW). A plugin
    /// without a `[capacity]` section reports nothing.
    pub fn capacity(&self) -> CapacitySpec {
        self.manifest.capacity.unwrap_or_default()
    }

    /// A bundled file's contents by name.
    pub fn file(&self, name: &str) -> Option<&str> {
        self.files.get(name).map(String::as_str)
    }

    /// The Hot Sheet section to merge into the tool's instruction file.
    pub fn instructions_body(&self) -> &str {
        self.file(&self.manifest.instructions.section).unwrap_or("")
    }

    /// The worklist skill (target + body), or `None` if this tool has no skills.
    pub fn skill(&self) -> Option<(&str, &str)> {
        let skills = self.manifest.skills.as_ref()?;
        Some((&skills.target, self.file(&skills.source).unwrap_or("")))
    }

    /// Additional, manifest-declared skills installed beside the worklist skill.
    pub fn additional_skills(&self) -> Vec<(&str, &str)> {
        self.manifest
            .skills
            .as_ref()
            .map(|skills| {
                skills
                    .additional
                    .iter()
                    .map(|entry| {
                        (
                            entry.target.as_str(),
                            self.file(&entry.source).unwrap_or(""),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Instantiate project-owned policy wording in bundled workflow templates.
    /// Third-party plugin files are passed through unchanged.
    pub(crate) fn with_push_policy(
        mut self,
        skill_wording: &str,
        instruction_wording: &str,
    ) -> Self {
        if self.is_builtin() {
            if let Some(contents) = self.files.get_mut("SKILL.md") {
                *contents = contents.replace("{{HOTSHEET_PUSH_POLICY}}", skill_wording);
            }
            if let Some(contents) = self.files.get_mut("instructions.md") {
                if contents.contains("<!-- hotsheet:push-policy:begin -->") {
                    return self;
                }
                // The pinned ai-playbook source stays byte-for-byte intact. Only the
                // per-project rendered copy receives this managed policy span.
                const OLD: &str = "**Pushing is up to this repository.** Follow whatever push/PR/review conventions this project\nalready uses; this default guidance does not require or forbid pushing on its own.";
                let first = contents.lines().next().expect("bundled workflow version");
                let version: u64 = first
                    .strip_prefix("<!-- hotsheet-instructions-version: ")
                    .and_then(|value| value.strip_suffix(" -->"))
                    .and_then(|value| value.parse().ok())
                    .expect("bundled workflow version marker");
                let next = format!("<!-- hotsheet-instructions-version: {} -->", version + 1);
                assert!(
                    contents.contains(OLD),
                    "bundled workflow push policy source changed"
                );
                *contents = contents.replacen(first, &next, 1).replacen(
                    OLD,
                    &format!("<!-- hotsheet:push-policy:begin -->\n{instruction_wording}\n<!-- hotsheet:push-policy:end -->"),
                    1,
                );
            }
        }
        self
    }

    /// Interactive launch arguments with optional selections expanded by the plugin.
    pub fn launch_args(&self, model: Option<&str>, effort: Option<&str>) -> Option<Vec<String>> {
        let launch = self.manifest.launch.as_ref()?;
        let mut args = launch.args.clone();
        if let Some(model) = model {
            args.extend(
                launch
                    .model_args
                    .iter()
                    .map(|arg| arg.replace("{model}", model)),
            );
        }
        if let Some(effort) = effort {
            args.extend(
                launch
                    .effort_args
                    .iter()
                    .map(|arg| arg.replace("{effort}", effort)),
            );
        }
        Some(args)
    }

    /// HS2-2DPGDY: the arguments that hand the tool `prompt` as its first prompt, or
    /// `None` when its launch takes no prompt.
    pub fn prompt_args(&self, prompt: &str) -> Option<Vec<String>> {
        let launch = self.manifest.launch.as_ref()?;
        (!launch.prompt_args.is_empty()).then(|| {
            launch
                .prompt_args
                .iter()
                .map(|arg| arg.replace("{prompt}", prompt))
                .collect()
        })
    }

    /// The MCP `args` with the manifest's path placeholder substituted.
    pub fn mcp_args(&self, path: &str) -> Vec<String> {
        self.manifest
            .mcp
            .args
            .iter()
            .map(|a| a.replace("{store}", path).replace("{project}", path))
            .collect()
    }

    /// Every project-relative path this plugin would write during setup.
    pub fn target_paths(&self) -> Vec<&str> {
        let mut v = vec![
            self.manifest.instructions.target.as_str(),
            self.manifest.mcp.target.as_str(),
        ];
        if let Some(canonical) = &self.manifest.instructions.canonical {
            v.push(canonical.target.as_str());
        }
        if let Some(s) = &self.manifest.skills {
            v.push(s.target.as_str());
            v.extend(s.additional.iter().map(|entry| entry.target.as_str()));
        }
        if let Some(hooks) = &self.manifest.hooks {
            v.push(hooks.target.as_str());
        }
        v
    }

    /// Declared write targets that would **escape the project** (absolute or `..`).
    /// A plugin with any of these is unsafe to set up — the setup writer refuses it.
    pub fn unsafe_targets(&self) -> Vec<String> {
        self.target_paths()
            .into_iter()
            .filter(|t| !is_safe_rel_path(t))
            .map(String::from)
            .collect()
    }
}

/// The MCP config formats the setup writer understands.
pub const KNOWN_MCP_FORMATS: &[&str] = &["claude-json", "codex-toml", "opencode-json"];
/// Permission-hook config formats the setup writer understands.
pub const KNOWN_HOOK_FORMATS: &[&str] = &["lifecycle-json"];

/// Whether `p` is a project-relative path that stays inside the project — no absolute
/// path, no `..`, no drive prefix. This is the guardrail against a plugin declaring a
/// write target like `/etc/x` or `../../.ssh/authorized_keys`.
pub fn is_safe_rel_path(p: &str) -> bool {
    use std::path::Component;
    !p.is_empty()
        && Path::new(p)
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Whether `id` is a valid plugin id (HS2-80JHZD): 1-64 characters of lowercase ASCII
/// letters, digits, and hyphens, starting with a letter or digit. A valid id is always a
/// single normal path segment, so joining it under the plugin root cannot escape it.
pub fn is_valid_plugin_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    (1..=64).contains(&bytes.len())
        && bytes[0] != b'-'
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

// ---- registry --------------------------------------------------------------------

/// Every bundled first-party plugin, loaded through the same path a third-party
/// plugin uses. Panics only on a build-time-embedded malformed plugin (a bug).
pub fn builtin_plugins() -> Vec<Plugin> {
    [&CLAUDE, &CODEX, &ANTIGRAVITY, &OPENCODE]
        .into_iter()
        .map(|d| Plugin::from_dir(d).expect("bundled first-party plugin must load"))
        .collect()
}

/// Stable digest of every file embedded in the first-party setup plugins. Development
/// hosts compare this with their live `plugins/` tree before allowing a compiled CLI to
/// write project guidance, preventing an older binary from restoring stale templates.
pub fn builtin_setup_assets_fingerprint() -> String {
    setup_assets_fingerprint(&builtin_plugins())
}

fn setup_assets_fingerprint(plugins: &[Plugin]) -> String {
    let mut plugins = plugins.to_vec();
    plugins.sort_by(|a, b| a.id().cmp(b.id()));
    let mut hash = Sha256::new();
    for plugin in plugins {
        hash.update(plugin.id().as_bytes());
        hash.update([0]);
        for (name, contents) in &plugin.files {
            hash.update(name.as_bytes());
            hash.update([0]);
            hash.update(contents.as_bytes());
            hash.update([0]);
        }
    }
    // Keep this final pseudo-plugin in the same byte order as the development client's
    // sorted `plugins/` directory walk. These files are setup assets, even though they
    // are shared across plugin manifests rather than loaded as a plugin of their own.
    hash.update(b"shared");
    hash.update([0]);
    for (name, contents) in [
        (
            "legacy-requirements-documentation-v2.md",
            include_str!("../../../plugins/shared/legacy-requirements-documentation-v2.md"),
        ),
        (
            "legacy-requirements-documentation-v3.md",
            include_str!("../../../plugins/shared/legacy-requirements-documentation-v3.md"),
        ),
        (
            "legacy-requirements-documentation.md",
            include_str!("../../../plugins/shared/legacy-requirements-documentation.md"),
        ),
        (
            "legacy-sandbox-recovery-v1.md",
            include_str!("../../../plugins/shared/legacy-sandbox-recovery-v1.md"),
        ),
        (
            "legacy-testing-philosophy-v3.md",
            include_str!("../../../plugins/shared/legacy-testing-philosophy-v3.md"),
        ),
        (
            "legacy-testing-philosophy-v4.md",
            include_str!("../../../plugins/shared/legacy-testing-philosophy-v4.md"),
        ),
        (
            "legacy-testing-philosophy-v5.md",
            include_str!("../../../plugins/shared/legacy-testing-philosophy-v5.md"),
        ),
        (
            "legacy-testing-philosophy-v6.md",
            include_str!("../../../plugins/shared/legacy-testing-philosophy-v6.md"),
        ),
        (
            "legacy-testing-philosophy-v7.md",
            include_str!("../../../plugins/shared/legacy-testing-philosophy-v7.md"),
        ),
        (
            "legacy-testing-philosophy.md",
            include_str!("../../../plugins/shared/legacy-testing-philosophy.md"),
        ),
        (
            "legacy-ticket-driven-work-v4.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work-v4.md"),
        ),
        (
            "legacy-ticket-driven-work-v5.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work-v5.md"),
        ),
        (
            "legacy-ticket-driven-work-v6.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work-v6.md"),
        ),
        (
            "legacy-ticket-driven-work-v7.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work-v7.md"),
        ),
        (
            "legacy-ticket-driven-work-v8.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work-v8.md"),
        ),
        (
            "legacy-ticket-driven-work-v9.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work-v9.md"),
        ),
        (
            "legacy-ticket-driven-work.md",
            include_str!("../../../plugins/shared/legacy-ticket-driven-work.md"),
        ),
        (
            "legacy-visual-qa-v1.md",
            include_str!("../../../plugins/shared/legacy-visual-qa-v1.md"),
        ),
        (
            "legacy-workflow-v64.md",
            include_str!("../../../plugins/shared/legacy-workflow-v64.md"),
        ),
        (
            "legacy-workflow-v65.md",
            include_str!("../../../plugins/shared/legacy-workflow-v65.md"),
        ),
        (
            "legacy-workflow-v67.md",
            include_str!("../../../plugins/shared/legacy-workflow-v67.md"),
        ),
        (
            "legacy-workflow-v68.md",
            include_str!("../../../plugins/shared/legacy-workflow-v68.md"),
        ),
        (
            "legacy-workflow-v69.md",
            include_str!("../../../plugins/shared/legacy-workflow-v69.md"),
        ),
        (
            "requirements-documentation.md",
            include_str!("../../../plugins/shared/requirements-documentation.md"),
        ),
        (
            "sandbox-recovery.md",
            include_str!("../../../plugins/shared/sandbox-recovery.md"),
        ),
        (
            "testing-philosophy.md",
            include_str!("../../../plugins/shared/testing-philosophy.md"),
        ),
        (
            "ticket-driven-work.md",
            include_str!("../../../plugins/shared/ticket-driven-work.md"),
        ),
        (
            "visual-qa.md",
            include_str!("../../../plugins/shared/visual-qa.md"),
        ),
    ] {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(contents.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

#[cfg(test)]
#[test]
fn embedded_setup_assets_match_the_source_plugin_tree() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
    let source = load_dir(&root);
    assert_eq!(
        builtin_setup_assets_fingerprint(),
        setup_assets_fingerprint(&source)
    );
    // Independently follow the development client's sorted directory/file walk.
    // This catches a newly added setup asset that was omitted from the compiled digest.
    let mut directories: Vec<_> = fs::read_dir(root)
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.file_type().unwrap().is_dir())
        .collect();
    directories.sort_by_key(|entry| entry.file_name());
    let mut hash = Sha256::new();
    for directory in directories {
        hash.update(directory.file_name().to_string_lossy().as_bytes());
        hash.update([0]);
        let mut files: Vec<_> = fs::read_dir(directory.path())
            .unwrap()
            .map(Result::unwrap)
            .filter(|entry| entry.file_type().unwrap().is_file())
            .collect();
        files.sort_by_key(|entry| entry.file_name());
        for file in files {
            hash.update(file.file_name().to_string_lossy().as_bytes());
            hash.update([0]);
            hash.update(fs::read(file.path()).unwrap());
            hash.update([0]);
        }
    }
    assert_eq!(
        builtin_setup_assets_fingerprint(),
        format!("{:x}", hash.finalize())
    );
}

/// The full registry: built-ins first, then every plugin dir found under each search
/// dir. A first-party id wins a collision (a third party can't silently shadow it);
/// an unreadable/malformed on-disk plugin is skipped, not fatal.
pub fn all_plugins(search_dirs: &[PathBuf]) -> Vec<Plugin> {
    discover(search_dirs).plugins
}

/// [`all_plugins`], also reporting every plugin directory under `search_dirs` that was
/// left out: each load failure (HS2-YJCPD5) and each plugin whose id an earlier plugin
/// already claimed (HS2-TVRJPB). The winner order is unchanged: built-ins first, then
/// search dirs in order, then plugin directory path within one dir. Skipped entries are
/// in search-dir order, sorted by path within each dir.
pub fn discover(search_dirs: &[PathBuf]) -> PluginDiscovery {
    let mut plugins = builtin_plugins();
    let mut winners: std::collections::HashMap<String, String> = plugins
        .iter()
        .map(|p| (p.id().to_string(), "the built-in plugin".to_string()))
        .collect();
    let mut skipped = Vec::new();
    let mut visited = std::collections::HashSet::new();
    for dir in search_dirs {
        // A repeated search dir holds the same plugins, not duplicates of them.
        if !visited.insert(dir) {
            continue;
        }
        let found = load_dir_reporting(dir);
        let mut dir_skipped = found.skipped;
        for p in found.plugins {
            let path = plugin_dir_path(&p);
            match winners.entry(p.id().to_string()) {
                std::collections::hash_map::Entry::Vacant(slot) => {
                    slot.insert(format!("the plugin at {}", path.display()));
                    plugins.push(p);
                }
                std::collections::hash_map::Entry::Occupied(winner) => {
                    dir_skipped.push(SkippedPlugin {
                        reason: format!(
                            "duplicate plugin id \"{}\": {} wins",
                            winner.key(),
                            winner.get()
                        ),
                        path,
                    });
                }
            }
        }
        dir_skipped.sort_by(|a, b| a.path.cmp(&b.path));
        skipped.extend(dir_skipped);
    }
    PluginDiscovery { plugins, skipped }
}

/// The directory a plugin was loaded from (empty for a built-in).
fn plugin_dir_path(plugin: &Plugin) -> PathBuf {
    match &plugin.source {
        PluginSource::Disk(path) => path.clone(),
        PluginSource::BuiltIn => PathBuf::new(),
    }
}

/// A plugin directory that discovery skipped because it failed to load (HS2-YJCPD5):
/// an id or write target refused by HS2-80JHZD's validation, a malformed manifest, a
/// missing template file, or an unreadable directory. Surfaced by `hotsheet plugin list`
/// (stderr) and `GET /plugins/status` so a third-party plugin never vanishes silently.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkippedPlugin {
    /// The plugin directory that holds the refused `manifest.toml` (lossy UTF-8 on the
    /// wire, so a non-UTF-8 directory name never fails the response).
    #[serde(serialize_with = "serialize_path_lossy")]
    pub path: PathBuf,
    /// The load error, as a human-readable sentence.
    pub reason: String,
}

fn serialize_path_lossy<S: serde::Serializer>(path: &Path, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&path.to_string_lossy())
}

/// One search directory's discovery result: the plugins that loaded, plus every plugin
/// directory that was skipped and why (HS2-YJCPD5).
#[derive(Debug, Default)]
pub struct PluginDiscovery {
    pub plugins: Vec<Plugin>,
    pub skipped: Vec<SkippedPlugin>,
}

/// Load every plugin (a subdir containing `manifest.toml`) directly under `dir`.
/// Missing dir → empty; a bad plugin dir is skipped (see [`load_dir_reporting`] for
/// the skipped entries).
pub fn load_dir(dir: &Path) -> Vec<Plugin> {
    load_dir_reporting(dir).plugins
}

/// [`load_dir`], also reporting each plugin directory that failed to load (HS2-YJCPD5).
/// Both lists are sorted (plugins by id then directory path, skipped entries by path) for
/// stable output, so a same-id pair in one dir always resolves the same way (HS2-TVRJPB).
pub fn load_dir_reporting(dir: &Path) -> PluginDiscovery {
    let Ok(entries) = fs::read_dir(dir) else {
        return PluginDiscovery::default();
    };
    let mut out = PluginDiscovery::default();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.join("manifest.toml").is_file() {
            // HS2-XY0VTN: a code-bearing plugin (docs/38) shares this directory; the
            // out-of-process plugin host loads it, so it is neither an AI-tool plugin nor
            // a failed one.
            if is_code_bearing_dir(&path) {
                continue;
            }
            match Plugin::from_fs_dir(&path) {
                Ok(p) => out.plugins.push(p),
                Err(error) => out.skipped.push(SkippedPlugin {
                    path,
                    reason: error.to_string(),
                }),
            }
        }
    }
    out.plugins.sort_by(|a, b| {
        a.id()
            .cmp(b.id())
            .then_with(|| plugin_dir_path(a).cmp(&plugin_dir_path(b)))
    });
    out.skipped.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Whether `dir/manifest.toml` declares an `[executable]` table, which makes it a
/// code-bearing plugin for `hotsheet-plugin-host` (docs/38 §38.3, HS2-XY0VTN) rather than
/// an AI-tool data plugin.
pub fn is_code_bearing_dir(dir: &Path) -> bool {
    fs::read_to_string(dir.join("manifest.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|table| table.contains_key("executable"))
}

/// Every plugin directory under `search_dirs` that discovery skipped, in search-dir
/// order: load failures (HS2-YJCPD5) and duplicate ids that lost to a built-in or an
/// earlier plugin (HS2-TVRJPB). Built-ins never fail to load or lose, so they never
/// appear here.
pub fn skipped_plugins(search_dirs: &[PathBuf]) -> Vec<SkippedPlugin> {
    discover(search_dirs).skipped
}

/// Find a plugin by id across built-ins + the given search dirs.
pub fn find_in(id: &str, search_dirs: &[PathBuf]) -> Option<Plugin> {
    all_plugins(search_dirs).into_iter().find(|p| p.id() == id)
}

/// Find a plugin by id across built-ins + the default machine search path.
pub fn find(id: &str) -> Option<Plugin> {
    find_in(id, &default_dirs())
}

/// The capacity-signal declaration of tool `id`, all unknown when no such plugin is
/// loaded (HS2-AHG7HW).
pub fn capacity_signals(id: &str, search_dirs: &[PathBuf]) -> CapacitySpec {
    find_in(id, search_dirs)
        .map(|plugin| plugin.capacity())
        .unwrap_or_default()
}

/// Detected plugins that declare a drive, in stable plugin-registry order.
pub fn detected_drivable_plugins(search_dirs: &[PathBuf]) -> Vec<Plugin> {
    all_plugins(search_dirs)
        .into_iter()
        .filter(|plugin| plugin.manifest.drive.is_some() && setup::is_detected(plugin))
        .collect()
}

/// HS2-17NWC1: the program and argument template of the first detected plugin, in registry
/// order, that declares `drive.structured_call_args`; `None` when no installed tool does.
pub fn detected_structured_call(search_dirs: &[PathBuf]) -> Option<(String, Vec<String>)> {
    detected_drivable_plugins(search_dirs)
        .into_iter()
        .filter_map(|plugin| plugin.manifest.drive)
        .find(|drive| !drive.structured_call_args.is_empty())
        .map(|drive| (drive.program, drive.structured_call_args))
}

/// HS2-17NWC1: `template` with each argument that is exactly `{prompt}`, `{schema}`, or
/// `{system_prompt}` replaced by its value. Other arguments pass through unchanged, so a
/// value containing a placeholder is never expanded twice.
pub fn structured_call_args(
    template: &[String],
    prompt: &str,
    schema: &str,
    system_prompt: &str,
) -> Vec<String> {
    template
        .iter()
        .map(|arg| match arg.as_str() {
            "{prompt}" => prompt.to_owned(),
            "{schema}" => schema.to_owned(),
            "{system_prompt}" => system_prompt.to_owned(),
            _ => arg.clone(),
        })
        .collect()
}

/// Project one detected plugin's declarative AI-tool descriptor. Runtime hosts may
/// enrich this descriptor through optional transport capabilities, while this remains
/// the authoritative offline/unsupported fallback.
pub fn ai_tool_descriptor(plugin: &Plugin) -> Option<AiToolDescriptor> {
    let drive = plugin.manifest.drive.as_ref()?;
    Some(AiToolDescriptor {
        id: plugin.id().to_string(),
        display_name: plugin.manifest.display_name.clone(),
        models: drive.models.clone(),
        default_model: drive.default_model.clone(),
        default_effort: drive.default_effort.clone(),
        actions: drive
            .session_options
            .iter()
            .map(|option| format!("change_{option}"))
            .collect(),
        permission_modes: drive.permission_modes.clone(),
        default_permission_mode: drive.default_permission_mode.clone(),
    })
}

pub fn ai_tool_descriptors(search_dirs: &[PathBuf]) -> Vec<AiToolDescriptor> {
    detected_drivable_plugins(search_dirs)
        .into_iter()
        .filter_map(|plugin| ai_tool_descriptor(&plugin))
        .collect()
}

pub fn validate_ai_defaults(
    tools: &[AiToolDescriptor],
    defaults: &AiToolDefaults,
) -> Result<(), String> {
    let mut seen = std::collections::BTreeSet::new();
    for id in defaults.ordered_tools() {
        if id.trim().is_empty() {
            return Err("AI tool order must not contain a blank id".into());
        }
        if !seen.insert(id) {
            return Err(format!("AI tool '{id}' occurs more than once"));
        }
        if !tools.iter().any(|candidate| candidate.id == id) {
            return Err(format!("AI tool '{id}' is not installed or drivable"));
        }
    }
    let tool = tools
        .iter()
        .find(|candidate| candidate.id == defaults.tool)
        .ok_or_else(|| format!("AI tool '{}' is not installed or drivable", defaults.tool))?;
    let model_id = defaults.model.as_deref();
    if model_id.is_some_and(|id| id.trim().is_empty()) {
        return Err("model must not be blank".into());
    }
    if let Some(mode) = defaults.permission_mode.as_deref() {
        validate_permission_mode(tool, mode)?;
    }
    let model = model_id.and_then(|id| tool.models.iter().find(|candidate| candidate.id == id));
    if let Some(effort) = defaults.effort.as_deref() {
        let Some(model_id) = model_id else {
            return Err("effort requires an explicit model".into());
        };
        let supported = model
            .map(|known| known.effort_levels.iter().any(|level| level == effort))
            .unwrap_or_else(|| {
                tool.models
                    .iter()
                    .any(|known| known.effort_levels.iter().any(|level| level == effort))
            });
        if !supported {
            return Err(format!(
                "effort '{effort}' is not supported by model '{}'",
                model_id
            ));
        }
    }
    Ok(())
}

/// Reject a permission mode the tool does not declare (HS2-NHRDMW), so an unsupported
/// value fails explicitly instead of reaching the provider's command line.
pub fn validate_permission_mode(tool: &AiToolDescriptor, mode: &str) -> Result<(), String> {
    if tool.permission_modes.is_empty() {
        return Err(format!(
            "AI tool '{}' does not support a permission mode",
            tool.id
        ));
    }
    if tool.permission_modes.iter().any(|known| known.id == mode) {
        return Ok(());
    }
    Err(format!(
        "permission mode '{mode}' is not supported by '{}' (expected one of: {})",
        tool.id,
        tool.permission_modes
            .iter()
            .map(|known| known.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// The permission mode a drive launches with: the requested (validated) mode, else the
/// tool's declared default. `None` for a tool without modes (HS2-NHRDMW).
pub fn effective_permission_mode(
    tool: &AiToolDescriptor,
    requested: Option<&str>,
) -> Option<String> {
    requested
        .filter(|mode| tool.permission_modes.iter().any(|known| known.id == *mode))
        .map(str::to_string)
        .or_else(|| tool.default_permission_mode.clone())
}

pub fn default_ai_settings(tools: &[AiToolDescriptor]) -> Option<AiToolDefaults> {
    let tool = tools.first()?;
    Some(AiToolDefaults {
        tool: tool.id.clone(),
        model: tool.default_model.clone(),
        effort: tool.default_effort.clone(),
        ..AiToolDefaults::default()
    })
}

/// Validate one provider's default model and effort exactly like a default selection.
fn validate_provider_defaults(
    tools: &[AiToolDescriptor],
    tool: &str,
    defaults: &AiProviderDefaults,
) -> Result<(), String> {
    validate_ai_defaults(
        tools,
        &AiToolDefaults {
            tool: tool.to_string(),
            model: defaults.model.clone(),
            effort: defaults.effort.clone(),
            permission_mode: defaults.permission_mode.clone(),
            ..AiToolDefaults::default()
        },
    )
}

/// Prepare AI defaults for storage (HS2-EK24KF): the default selection and every entry for an
/// installed provider must validate; entries for providers that are not installed right now are
/// carried over from `previous` (and from the submitted value) untouched, so uninstalling a tool
/// temporarily never loses its choices. The default provider's entry mirrors the top-level
/// model and effort.
pub fn prepare_ai_defaults_for_save(
    tools: &[AiToolDescriptor],
    submitted: &AiToolDefaults,
    previous: Option<&AiToolDefaults>,
) -> Result<AiToolDefaults, String> {
    validate_ai_defaults(tools, submitted)?;
    let installed = |id: &str| tools.iter().any(|tool| tool.id == id);
    let mut providers = BTreeMap::new();
    if let Some(previous) = previous {
        for (id, entry) in &previous.providers {
            if !installed(id) {
                providers.insert(id.clone(), entry.clone());
            }
        }
    }
    for (id, entry) in &submitted.providers {
        if installed(id) {
            validate_provider_defaults(tools, id, entry)
                .map_err(|error| format!("provider '{id}': {error}"))?;
        }
        providers.insert(id.clone(), entry.clone());
    }
    providers.insert(
        submitted.tool.clone(),
        AiProviderDefaults {
            model: submitted.model.clone(),
            effort: submitted.effort.clone(),
            permission_mode: submitted.permission_mode.clone(),
        },
    );
    let mut fallback_tools = submitted.fallback_tools.clone();
    if let Some(previous) = previous {
        for id in previous.ordered_tools() {
            if !installed(id)
                && id != submitted.tool
                && !fallback_tools.iter().any(|candidate| candidate == id)
            {
                fallback_tools.push(id.to_owned());
            }
        }
    }
    Ok(AiToolDefaults {
        fallback_tools,
        providers,
        ..submitted.clone()
    })
}

/// Keep only the per-provider entries that still validate against the installed tools; the
/// default selection itself is checked by the caller.
pub fn sanitize_ai_defaults(
    tools: &[AiToolDescriptor],
    defaults: AiToolDefaults,
) -> AiToolDefaults {
    let mut available = defaults
        .ordered_tools()
        .filter(|id| tools.iter().any(|tool| tool.id == *id));
    let primary = available
        .next()
        .unwrap_or(defaults.tool.as_str())
        .to_owned();
    let fallback_tools = available.map(str::to_owned).collect();
    let providers = defaults
        .providers
        .iter()
        .filter(|(id, entry)| validate_provider_defaults(tools, id, entry).is_ok())
        .map(|(id, entry)| (id.clone(), entry.clone()))
        .collect::<BTreeMap<_, _>>();
    let (model, effort, permission_mode) = if primary == defaults.tool {
        (
            defaults.model.clone(),
            defaults.effort.clone(),
            defaults.permission_mode.clone(),
        )
    } else {
        let saved = providers.get(&primary);
        let descriptor = tools.iter().find(|tool| tool.id == primary);
        (
            saved
                .and_then(|entry| entry.model.clone())
                .or_else(|| descriptor.and_then(|tool| tool.default_model.clone())),
            saved
                .and_then(|entry| entry.effort.clone())
                .or_else(|| descriptor.and_then(|tool| tool.default_effort.clone())),
            saved.and_then(|entry| entry.permission_mode.clone()),
        )
    };
    AiToolDefaults {
        tool: primary,
        fallback_tools,
        model,
        effort,
        permission_mode,
        providers,
    }
}

/// The machine-local plugin search dirs (currently just `<home>/plugins`). Deliberately
/// under a **HS2-specific** home, not `~/.hotsheet` (which a separately installed Hot
/// Sheet 1 owns — see the `hotsheet_home` note).
pub fn default_dirs() -> Vec<PathBuf> {
    vec![machine_plugins_dir()]
}

/// `<hotsheet_home>/plugins`.
pub fn machine_plugins_dir() -> PathBuf {
    hotsheet_home().join("plugins")
}

/// HS2's machine-local state home: `$HOTSHEET_HOME`, else `~/.hotsheet2`. Kept off
/// `~/.hotsheet` on purpose so HS2 never writes into HS1's data dir.
/// An unset, empty, or whitespace-only `HOTSHEET_HOME` falls back to the default
/// (HS2-1D4DQF); see [`hotsheet_ticketing::machine_home`].
pub fn hotsheet_home() -> PathBuf {
    hotsheet_ticketing::machine_home::hotsheet_home()
}

#[cfg(test)]
mod tests;
