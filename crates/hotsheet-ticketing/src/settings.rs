//! Project settings — **core-owned**, split into three on-disk scopes (`docs/04` §4.7,
//! HS2-34):
//!
//! - **Global** (`${HOTSHEET_HOME}/settings.json`): machine-wide, **not** tied to a
//!   store — a person's cross-project defaults (default AI tool, editor…) they set once.
//! - **Shared** (`<project>/.hotsheet2/settings.json`): committed in the code project,
//!   independent of how many ticket sources that project uses.
//! - **Local** (`<project>/.hotsheet2/settings.local.json`): machine-local,
//!   **gitignored**. `set --scope local` keeps the managed Hot Sheet block in the
//!   project's `.gitignore` ([`crate::project_gitignore`], HS2-61ZMVA).
//!
//! Each scope is a flat `key -> JSON value` map. The **effective** value of a key is
//! resolved in precedence order **Global < Shared < Local** — the most specific wins.
//! Device/app-only settings (window geometry, theme) are the client's concern and never
//! live here.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::file_lock::FileLock;
use crate::store::write_file_atomically;

const SETTINGS_SCHEMA_KEY: &str = "$hotsheetSchema";
const SETTINGS_SCHEMA_VERSION: u64 = 1;
const SETTINGS_DIR: &str = ".hotsheet2";
const LEGACY_PROJECT_SETTINGS_DIR: &str = ".hotsheet";
const LEGACY_SHARED_FILE: &str = "hotsheet-settings.json";
const LEGACY_LOCAL_FILE: &str = "hotsheet-settings.local.json";

/// Shared project key controlling age-based permanent removal from Trash.
pub const TRASH_CLEANUP_DAYS_SETTING: &str = "trash_cleanup_days";
/// Retention used when a project does not override [`TRASH_CLEANUP_DAYS_SETTING`].
pub const DEFAULT_TRASH_CLEANUP_DAYS: u32 = 30;
/// Shared project key: ask the default AI tool to group each new ungrouped ticket (HS2-FN018Q).
pub const AUTO_GROUP_NEW_TICKETS_SETTING: &str = "auto_group_new_tickets";
/// New tickets are grouped automatically unless a project turns it off (HS2-FN018Q).
pub const DEFAULT_AUTO_GROUP_NEW_TICKETS: bool = true;
/// Terminals inherit the person's own shell history instead of private per-terminal recall.
/// Personal, so Local by default and optionally for every project on the machine (HS2-BDW1BN).
pub const INHERIT_GLOBAL_SHELL_HISTORY_SETTING: &str = "terminal.inherit_global_shell_history";
/// Each terminal keeps private recall unless the person opts out.
pub const DEFAULT_INHERIT_GLOBAL_SHELL_HISTORY: bool = false;
/// Shared project delay before an unmatched ready ticket becomes starving (HS2-JXQJKR).
pub const STARVATION_DELAY_SETTING: &str = "coordination.starvation_delay_seconds";
pub const DEFAULT_STARVATION_DELAY_SECONDS: u32 = 30 * 60;
/// Shared restriction on new AI work. An empty selection retains the ordinary queue (HS2-P3JFZW).
pub const FOCUSED_MILESTONES_SETTING: &str = "coordination.focused_milestones";

/// Stable registry IDs, validated independently of a particular checkout's current registry.
fn parse_focused_milestones(value: Value) -> Result<Vec<String>, SettingsError> {
    let mut ids =
        serde_json::from_value::<Vec<String>>(value).map_err(|source| SettingsError::Invalid {
            key: FOCUSED_MILESTONES_SETTING.into(),
            source,
        })?;
    let mut seen = std::collections::HashSet::new();
    if ids
        .iter()
        .any(|id| !crate::milestones::is_milestone_id(id) || !seen.insert(id))
    {
        return Err(invalid_value(
            FOCUSED_MILESTONES_SETTING,
            "expected distinct milestone registry ids",
        ));
    }
    ids.sort();
    Ok(ids)
}

/// A checkout's milestone admission policy. It is separate from personal milestone display pins.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MilestoneFocus {
    ids: Vec<String>,
}

impl MilestoneFocus {
    pub fn ids(&self) -> &[String] {
        &self.ids
    }

    pub fn restricted(&self) -> bool {
        !self.ids.is_empty()
    }

    /// Unknown membership never qualifies while focus is restricted.
    pub fn admits(&self, milestone: Option<&str>) -> bool {
        !self.restricted()
            || milestone.is_some_and(|id| self.ids.iter().any(|selected| selected == id))
    }
}

fn parse_starvation_delay(value: Value) -> Result<u32, SettingsError> {
    value
        .as_u64()
        .and_then(|seconds| u32::try_from(seconds).ok())
        .filter(|seconds| *seconds > 0)
        .ok_or_else(|| {
            invalid_value(
                STARVATION_DELAY_SETTING,
                "must be a positive whole number of seconds",
            )
        })
}

fn parse_milestone_rollup_thresholds(
    value: Value,
) -> Result<crate::milestone_rollup::RollupThresholds, SettingsError> {
    use crate::milestone_rollup::{RollupThresholds, THRESHOLDS_SETTING};
    if !value.is_object() {
        return Err(invalid_value(THRESHOLDS_SETTING, "expected a JSON object"));
    }
    let thresholds: RollupThresholds =
        serde_json::from_value(value).map_err(|source| SettingsError::Invalid {
            key: THRESHOLDS_SETTING.into(),
            source,
        })?;
    if thresholds.confidence_floor > 100 || thresholds.due_soon_percent > 100 {
        return Err(invalid_value(
            THRESHOLDS_SETTING,
            "confidence_floor and due_soon_percent must be between 0 and 100",
        ));
    }
    Ok(thresholds)
}

/// Decode the threshold key from a shared settings snapshot, with defaults for an absent key.
pub fn milestone_rollup_thresholds_from_value(
    value: Option<Value>,
) -> Result<crate::milestone_rollup::RollupThresholds, SettingsError> {
    value
        .map(parse_milestone_rollup_thresholds)
        .transpose()
        .map(|value| value.unwrap_or_default())
}

fn invalid_value(key: &str, message: &str) -> SettingsError {
    SettingsError::Invalid {
        key: key.into(),
        source: <serde_json::Error as serde::de::Error>::custom(message),
    }
}

/// Validate and decode the Trash retention setting. Values are whole positive days;
/// zero remains reserved for explicit "empty now" commands and is never persisted.
pub fn parse_trash_cleanup_days(value: Value) -> Result<u32, SettingsError> {
    let days = serde_json::from_value::<u32>(value).map_err(|source| SettingsError::Invalid {
        key: TRASH_CLEANUP_DAYS_SETTING.into(),
        source,
    })?;
    if days == 0 {
        return Err(invalid_value(
            TRASH_CLEANUP_DAYS_SETTING,
            "must be a positive whole number of days",
        ));
    }
    Ok(days)
}

/// Validate and decode [`INHERIT_GLOBAL_SHELL_HISTORY_SETTING`]: a JSON boolean only.
pub fn parse_inherit_global_shell_history(value: Value) -> Result<bool, SettingsError> {
    serde_json::from_value::<bool>(value).map_err(|source| SettingsError::Invalid {
        key: INHERIT_GLOBAL_SHELL_HISTORY_SETTING.into(),
        source,
    })
}

/// Validate and decode [`AUTO_GROUP_NEW_TICKETS_SETTING`]: a JSON boolean only.
pub fn parse_auto_group_new_tickets(value: Value) -> Result<bool, SettingsError> {
    serde_json::from_value::<bool>(value).map_err(|source| SettingsError::Invalid {
        key: AUTO_GROUP_NEW_TICKETS_SETTING.into(),
        source,
    })
}

/// A settings I/O or parse failure.
#[derive(Debug, thiserror::Error)]
pub enum SettingsError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("parsing {path}: {source}")]
    Parse {
        path: String,
        source: serde_json::Error,
    },
    #[error("invalid setting {key}: {source}")]
    Invalid {
        key: String,
        source: serde_json::Error,
    },
    #[error(
        "This {scope} settings file was created by a newer version of Hot Sheet 2 and cannot be opened by this version. Update Hot Sheet 2 to open it (found schema {found}, supported through {supported})."
    )]
    UpgradeRequired {
        scope: &'static str,
        found: String,
        supported: u64,
    },
    /// A write refused with a stable machine-readable code, such as `time_zone` outside the
    /// shared scope (`time_zone_shared_only`) or an unknown zone (`invalid_time_zone`).
    #[error("{message}")]
    Refused { code: &'static str, message: String },
}

impl SettingsError {
    /// The stable refusal code an automated caller can branch on, when there is one.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            SettingsError::Refused { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// Which settings file a read/write targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Machine-wide, project-independent (`${HOTSHEET_HOME}/settings.json`).
    Global,
    /// Committed, travels with the project.
    Shared,
    /// Machine-local, gitignored.
    Local,
}

impl Scope {
    /// The file name for this scope. Global lives under `${HOTSHEET_HOME}`; shared and
    /// local live under the project root's `.hotsheet2` directory.
    pub fn file_name(self) -> &'static str {
        match self {
            Scope::Global => "settings.json",
            Scope::Shared => "settings.json",
            Scope::Local => "settings.local.json",
        }
    }

    fn legacy_file_name(self) -> Option<&'static str> {
        match self {
            Scope::Global => None,
            Scope::Shared => Some(LEGACY_SHARED_FILE),
            Scope::Local => Some(LEGACY_LOCAL_FILE),
        }
    }
}

/// The machine-wide Hot Sheet 2 home (`${HOTSHEET_HOME}`, else `~/.hotsheet2`). Kept in
/// sync with `hotsheet_plugins::hotsheet_home` but resolved here so `ticketing` stays free
/// of a dependency on the plugin crate (`docs/12` §12.2.1). NOT `~/.hotsheet` (HS1's).
/// Resolved by [`crate::machine_home`], where a blank value counts as unset (HS2-1D4DQF).
pub(crate) fn hotsheet_home() -> PathBuf {
    crate::machine_home::hotsheet_home()
}

/// Read/write settings owned by a code project.
///
/// Old HS2 releases wrote project settings beside a ticket store. Those files remain a
/// read-through compatibility source until the next write or explicit migration creates
/// the project-owned file. Call [`Settings::with_legacy_stores`] when a checkout uses
/// standalone stores so their old settings can be carried forward deterministically.
pub struct Settings {
    project_root: PathBuf,
    legacy_roots: Vec<PathBuf>,
    project_owned: bool,
    require_existing_project_root: bool,
    global_home: Option<PathBuf>,
}

impl Settings {
    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    /// Legacy store-owned settings compatibility. New project-aware code should use
    /// [`Settings::for_project`] or [`Settings::with_legacy_stores`]. Keeping this
    /// constructor on the original paths prevents store-only callers from silently
    /// inventing `<ticket-store>/.hotsheet` without a known code project.
    pub fn new(store_root: impl Into<PathBuf>) -> Self {
        Self {
            project_root: store_root.into(),
            legacy_roots: Vec::new(),
            project_owned: false,
            require_existing_project_root: false,
            global_home: None,
        }
    }

    /// Settings owned by a code-project root. The same root is checked for files written
    /// by older HS2 releases, covering projects whose ticket store lived in the project.
    pub fn for_project(project_root: impl Into<PathBuf>) -> Self {
        let project_root = project_root.into();
        Self {
            legacy_roots: vec![project_root.clone()],
            project_root,
            project_owned: true,
            require_existing_project_root: false,
            global_home: None,
        }
    }

    /// Settings for a project with one or more standalone legacy ticket stores. Legacy
    /// roots are consulted in caller-provided order and only fill keys not supplied by an
    /// earlier root. New writes always target the project, never a store.
    pub fn with_legacy_stores<P, I, S>(project_root: P, stores: I) -> Self
    where
        P: Into<PathBuf>,
        I: IntoIterator<Item = S>,
        S: Into<PathBuf>,
    {
        let project_root = project_root.into();
        let mut legacy_roots = vec![project_root.clone()];
        for store in stores {
            let store = store.into();
            if !legacy_roots.contains(&store) {
                legacy_roots.push(store);
            }
        }
        Self {
            project_root,
            legacy_roots,
            project_owned: true,
            require_existing_project_root: false,
            global_home: None,
        }
    }

    /// Settings with an explicitly injected machine-wide home. Intended for
    /// isolated hosts and tests that must not mutate process-global environment.
    pub fn with_global_home(
        project_root: impl Into<PathBuf>,
        global_home: impl Into<PathBuf>,
    ) -> Self {
        let mut settings = Self::new(project_root);
        settings.global_home = Some(global_home.into());
        settings
    }

    /// Scope writes to an already admitted project. A late write must not recreate a
    /// project folder removed after admission. Machine-wide settings are independent.
    pub fn requiring_existing_project_root(mut self) -> Self {
        self.require_existing_project_root = true;
        self
    }

    /// These settings with their machine-wide (Global) layer read from `global_home`, as a
    /// host that owns its machine home does (HS2-Y3D3SW).
    pub fn global_home_at(mut self, global_home: impl Into<PathBuf>) -> Self {
        self.global_home = Some(global_home.into());
        self
    }

    /// Project-owned settings with an explicitly injected machine-wide home.
    pub fn for_project_with_global_home(
        project_root: impl Into<PathBuf>,
        global_home: impl Into<PathBuf>,
    ) -> Self {
        let mut settings = Self::for_project(project_root);
        settings.global_home = Some(global_home.into());
        settings
    }

    fn path(&self, scope: Scope) -> PathBuf {
        match scope {
            // Global lives under the machine home, independent of any project.
            Scope::Global => self
                .global_home
                .clone()
                .unwrap_or_else(hotsheet_home)
                .join(Scope::Global.file_name()),
            _ if self.project_owned => self.project_root.join(SETTINGS_DIR).join(scope.file_name()),
            _ => self
                .project_root
                .join(scope.legacy_file_name().expect("non-global scope")),
        }
    }

    /// Keep the transaction lock in the machine home: a project-owned shared settings
    /// file may be committed, but its persistent lock file must never become project data.
    fn lock_scope(&self, scope: Scope) -> Result<FileLock, SettingsError> {
        let path = self.path(scope);
        // Resolve aliases without creating the target directory for a no-op unset or
        // migration. Those operations historically leave missing project scopes missing.
        let mut ancestor = path.parent().expect("settings path has a parent");
        let mut missing = Vec::new();
        while !ancestor.exists() {
            missing.push(ancestor.file_name().expect("path has an existing ancestor"));
            ancestor = ancestor.parent().expect("path has an existing ancestor");
        }
        let mut canonical = hotsheet_sync::paths::canonicalize(ancestor)?;
        for component in missing.into_iter().rev() {
            canonical.push(component);
        }
        canonical.push(path.file_name().expect("settings path has a file name"));
        let digest = Sha256::digest(canonical.to_string_lossy().as_bytes());
        let home = self.global_home.clone().unwrap_or_else(hotsheet_home);
        // Locks record the settings path they guard so stale ones can be pruned instead
        // of accumulating one file per project ever seen (HS2-MZ1TMH).
        Ok(crate::settings_locks::acquire(
            &home.join("settings-locks"),
            &format!("{digest:x}.lock"),
            &canonical,
        )?)
    }

    /// Run a multi-file operation while holding the same scope lock as [`Self::set`].
    /// Re-read the scope inside `action`; a snapshot made before acquiring the lock may
    /// already be stale. The action must not call another writer for this scope.
    pub fn with_scope_lock<T>(
        &self,
        scope: Scope,
        action: impl FnOnce() -> T,
    ) -> Result<T, SettingsError> {
        let _lock = self.lock_scope(scope)?;
        Ok(action())
    }

    fn read_map(
        &self,
        path: &Path,
        scope: Scope,
    ) -> Result<Option<Map<String, Value>>, SettingsError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let value: Value = serde_json::from_str(&text).map_err(|source| SettingsError::Parse {
            path: path.display().to_string(),
            source,
        })?;
        let mut map = value.as_object().cloned().unwrap_or_default();
        if let Some(version) = map.remove(SETTINGS_SCHEMA_KEY)
            && version
                .as_u64()
                .is_none_or(|version| version > SETTINGS_SCHEMA_VERSION)
        {
            return Err(SettingsError::UpgradeRequired {
                scope: scope.label(),
                found: version.to_string(),
                supported: SETTINGS_SCHEMA_VERSION,
            });
        }
        Ok(Some(map))
    }

    fn legacy_map(&self, scope: Scope) -> Result<Map<String, Value>, SettingsError> {
        let Some(file_name) = scope.legacy_file_name() else {
            return Ok(Map::new());
        };
        let mut merged = Map::new();
        // HS2 briefly shared HS1's `<project>/.hotsheet` directory. Only schema-marked
        // files can be treated as HS2 compatibility input; an unmarked file belongs to
        // HS1 and must not influence HS2 settings.
        if self.project_owned {
            let path = self
                .project_root
                .join(LEGACY_PROJECT_SETTINGS_DIR)
                .join(scope.file_name());
            if path.is_file()
                && schema_marker_at(&path)?
                && let Some(map) = self.read_map(&path, scope)?
            {
                merged.extend(map);
            }
        }
        for root in &self.legacy_roots {
            if let Some(map) = self.read_map(&root.join(file_name), scope)? {
                for (key, value) in map {
                    merged.entry(key).or_insert(value);
                }
            }
        }
        Ok(merged)
    }

    /// The raw map for one scope (empty if the file doesn't exist yet).
    pub fn map(&self, scope: Scope) -> Result<Map<String, Value>, SettingsError> {
        let path = self.path(scope);
        if let Some(map) = self.read_map(&path, scope)? {
            return Ok(map);
        }
        self.legacy_map(scope)
    }

    /// The effective map, in precedence order **Global < Shared < Local** (most specific
    /// wins): machine-wide defaults, overlaid by the project's committed settings, overlaid
    /// by this machine's local overrides.
    pub fn effective(&self) -> Result<Map<String, Value>, SettingsError> {
        let mut merged = self.map(Scope::Global)?;
        for (k, v) in self.map(Scope::Shared)? {
            merged.insert(k, v);
        }
        for (k, v) in self.map(Scope::Local)? {
            merged.insert(k, v);
        }
        Ok(merged)
    }

    /// One key from a specific scope.
    pub fn get(&self, key: &str, scope: Scope) -> Result<Option<Value>, SettingsError> {
        Ok(self.map(scope)?.get(key).cloned())
    }

    /// One key's effective value (precedence Global < Shared < Local).
    pub fn get_effective(&self, key: &str) -> Result<Option<Value>, SettingsError> {
        Ok(self.effective()?.get(key).cloned())
    }

    /// Set a key in a scope (read-modify-write). Writing a local key also ensures the
    /// local file is gitignored.
    pub fn set(&self, key: &str, mut value: Value, scope: Scope) -> Result<(), SettingsError> {
        self.validate_set_value(key, &value, scope)?;
        Self::normalize_written_value(key, &mut value, scope)?;
        let _lock = self.lock_scope(scope)?;
        self.stamp_written_value(key, &mut value)?;
        let mut map = self.map(scope)?;
        map.insert(key.to_string(), value);
        self.write(scope, &map)
    }

    /// Derive a shared value from the locked scope snapshot, then persist it.
    /// The callback must not re-enter a settings writer for the same scope.
    pub fn update_shared_value<T, E>(
        &self,
        key: &str,
        update: impl FnOnce(&Map<String, Value>) -> Result<(Value, T), E>,
    ) -> Result<T, E>
    where
        E: From<SettingsError>,
    {
        let scope = Scope::Shared;
        let _lock = self.lock_scope(scope)?;
        let mut map = self.map(scope)?;
        let (mut value, result) = update(&map)?;
        self.validate_set_value(key, &value, scope)?;
        Self::normalize_written_value(key, &mut value, scope)?;
        self.stamp_written_value(key, &mut value)?;
        map.insert(key.to_owned(), value);
        self.write(scope, &map)?;
        Ok(result)
    }

    /// Compare the effective key and write while holding all contributing scope locks.
    /// A CLI writer in any scope cannot change the effective value between the
    /// comparison and this write. Locks are acquired in precedence order.
    pub fn set_if(
        &self,
        key: &str,
        mut value: Value,
        scope: Scope,
        matches: impl FnOnce(Option<&Value>) -> bool,
    ) -> Result<bool, SettingsError> {
        self.validate_set_value(key, &value, scope)?;
        Self::normalize_written_value(key, &mut value, scope)?;
        let _global_lock = self.lock_scope(Scope::Global)?;
        let _shared_lock = self.lock_scope(Scope::Shared)?;
        let _local_lock = self.lock_scope(Scope::Local)?;
        let current = self.get_effective(key)?;
        if !matches(current.as_ref()) {
            return Ok(false);
        }
        if key == "commands" {
            crate::command_cleanup::stamp_cleanup_since(
                current.as_ref(),
                &mut value,
                &crate::command_cleanup::now_rfc3339(),
            );
        }
        let mut map = self.map(scope)?;
        map.insert(key.to_string(), value);
        self.write(scope, &map)?;
        Ok(true)
    }

    /// Writer-owned fields on a value about to be written: a command's `cleanup_since`
    /// records when its cleanup was turned on (HS2-27C161), so every save path, including
    /// `hotsheet-cli settings set commands`, stamps it the same way.
    fn stamp_written_value(&self, key: &str, value: &mut Value) -> Result<(), SettingsError> {
        if key == "commands" {
            let prior = self.get_effective(key)?;
            crate::command_cleanup::stamp_cleanup_since(
                prior.as_ref(),
                value,
                &crate::command_cleanup::now_rfc3339(),
            );
        }
        Ok(())
    }

    /// Store a value in its canonical form: a `time_zone` keeps the zone database's own
    /// spelling of the name (HS2-SZF152).
    fn normalize_written_value(
        key: &str,
        value: &mut Value,
        scope: Scope,
    ) -> Result<(), SettingsError> {
        if key == crate::project_time_zone::TIME_ZONE_SETTING {
            *value = crate::project_time_zone::validate_time_zone_write(value, scope)?;
        }
        if key == crate::digest_schedule::DIGEST_SCHEDULE_SETTING {
            // HS2-0JTWR2: every writer gets the same schedule refusal.
            crate::digest_schedule::parse(value).map_err(|reason| invalid_value(key, &reason))?;
        }
        if key == crate::automation::SETTING && !value.is_null() {
            // HS2-1G8WY3: every writer stores the normalized rule list, as
            // `PUT /automation-rules` does: a legacy `triage` rule is stored as `instructions`
            // with a background session, and defaults are written out.
            let rules = crate::automation::parse_rules(value.clone())
                .map_err(|reason| invalid_value(key, &reason))?;
            *value = serde_json::to_value(rules)
                .map_err(|error| invalid_value(key, &error.to_string()))?;
        }
        if key == crate::automation_built_ins::SETTING && !value.is_null() {
            // HS2-FK6PBA: every writer stores the enabled built-ins in run order.
            let ids = crate::automation_built_ins::parse_enabled(value.clone())
                .map_err(|reason| invalid_value(key, &reason))?;
            *value = serde_json::to_value(crate::automation_built_ins::normalized(&ids))
                .map_err(|error| invalid_value(key, &error.to_string()))?;
        }
        Ok(())
    }

    fn validate_set_value(
        &self,
        key: &str,
        value: &Value,
        scope: Scope,
    ) -> Result<(), SettingsError> {
        if key == crate::permission_automation::SETTING {
            if scope != Scope::Local {
                return Err(invalid_value(
                    key,
                    "automatic permission decisions must be project-local",
                ));
            }
            crate::permission_automation::parse(value.clone())?;
        }
        if key == TRASH_CLEANUP_DAYS_SETTING {
            parse_trash_cleanup_days(value.clone())?;
        }
        if key == crate::setup_refresh::SETTING {
            // HS2-K99RB5: this machine or all its projects, never committed for the team.
            crate::setup_refresh::validate(value, scope)?;
        }
        if key == STARVATION_DELAY_SETTING {
            let spec = crate::settings_registry::require(key)?;
            crate::settings_registry::require_scope(spec, scope)?;
            parse_starvation_delay(value.clone())?;
        }
        if key == FOCUSED_MILESTONES_SETTING {
            let spec = crate::settings_registry::require(key)?;
            crate::settings_registry::require_scope(spec, scope)?;
            self.validate_focused_milestones(&parse_focused_milestones(value.clone())?)?;
        }
        if key == crate::milestone_rollup::THRESHOLDS_SETTING {
            let spec = crate::settings_registry::require(key)?;
            crate::settings_registry::require_scope(spec, scope)?;
            parse_milestone_rollup_thresholds(value.clone())?;
        }
        if key == AUTO_GROUP_NEW_TICKETS_SETTING {
            parse_auto_group_new_tickets(value.clone())?;
        }
        if key == INHERIT_GLOBAL_SHELL_HISTORY_SETTING {
            parse_inherit_global_shell_history(value.clone())?;
        }
        if key == crate::auto_context::SETTING_KEY {
            // HS2-6HNKGA: the Ticket guidance editor writes whole arrays; refuse a bad one here.
            crate::auto_context::validate(value).map_err(|reason| invalid_value(key, &reason))?;
        }
        if key == crate::automation::SETTING {
            // HS2-RTPZFT: automation rules are project workflow every clone runs the same way.
            if scope != Scope::Shared {
                return Err(invalid_value(key, "automation rules must be shared"));
            }
            crate::automation::parse_rules(value.clone())
                .map_err(|reason| invalid_value(key, &reason))?;
        }
        if key == crate::automation_built_ins::SETTING {
            // HS2-FK6PBA: turning a built-in rule on is project workflow, like the project's rules.
            if scope != Scope::Shared {
                return Err(invalid_value(
                    key,
                    "built-in automation rules must be shared",
                ));
            }
            crate::automation_built_ins::parse_enabled(value.clone())
                .map_err(|reason| invalid_value(key, &reason))?;
        }
        if key == crate::sync_ai::ASK_AI_SETTING
            && crate::sync_ai::AskAiMode::parse(value).is_none()
        {
            return Err(invalid_value(
                key,
                "expected \"off\", \"session\", or \"start\"",
            ));
        }
        if key == "commands" {
            // HS2-17Y2EC: the headless `settings set commands` path rejects a definition the
            // server could not load, such as an unknown AI run action, before it is written.
            serde_json::from_value::<Vec<crate::commands::CommandDefinition>>(value.clone())
                .map_err(|source| SettingsError::Invalid {
                    key: key.into(),
                    source,
                })?;
        }
        if key == crate::commands::COMMAND_GROUPS_KEY {
            serde_json::from_value::<Vec<String>>(value.clone()).map_err(|source| {
                SettingsError::Invalid {
                    key: key.into(),
                    source,
                }
            })?;
        }
        if key == crate::command_schedules::SETTING {
            if scope != Scope::Local {
                return Err(invalid_value(
                    key,
                    "command schedules must be project-local",
                ));
            }
            let records: Vec<crate::command_schedules::ScheduleRecord> =
                serde_json::from_value(value.clone()).map_err(|source| SettingsError::Invalid {
                    key: key.into(),
                    source,
                })?;
            let mut ids = std::collections::HashSet::new();
            for record in records {
                record
                    .schedule
                    .validate()
                    .map_err(|reason| invalid_value(key, &reason))?;
                if !ids.insert(record.schedule.command_id) {
                    return Err(invalid_value(key, "duplicate schedule command_id"));
                }
            }
        }
        Ok(())
    }

    /// Milestone risk and health thresholds are shared by every clone.
    pub fn milestone_rollup_thresholds(
        &self,
    ) -> Result<crate::milestone_rollup::RollupThresholds, SettingsError> {
        milestone_rollup_thresholds_from_value(
            self.get(crate::milestone_rollup::THRESHOLDS_SETTING, Scope::Shared)?,
        )
    }

    /// One shared fairness delay for the project's assignment authority and readers (HS2-JXQJKR).
    pub fn starvation_delay_seconds(&self) -> Result<u32, SettingsError> {
        self.get(STARVATION_DELAY_SETTING, Scope::Shared)?
            .map(parse_starvation_delay)
            .transpose()
            .map(|value| value.unwrap_or(DEFAULT_STARVATION_DELAY_SECONDS))
    }

    /// Resolve the shared focus against this checkout's registry. Missing, closed or conflicted
    /// milestones cannot widen the queue (HS2-P3JFZW).
    pub fn milestone_focus(&self) -> Result<MilestoneFocus, SettingsError> {
        let ids = self
            .get(FOCUSED_MILESTONES_SETTING, Scope::Shared)?
            .map(parse_focused_milestones)
            .transpose()?
            .unwrap_or_default();
        self.validate_focused_milestones(&ids)?;
        Ok(MilestoneFocus { ids })
    }

    fn validate_focused_milestones(&self, ids: &[String]) -> Result<(), SettingsError> {
        if !ids.is_empty() {
            let milestones =
                crate::milestones::MilestoneRegistry::for_checkout(self.project_root())
                    .list()
                    .map_err(|error| {
                        invalid_value(FOCUSED_MILESTONES_SETTING, &error.to_string())
                    })?;
            for id in ids {
                if !milestones.iter().any(|milestone| {
                    milestone.id == *id
                        && milestone.state == crate::milestones::MilestoneState::Open
                }) {
                    return Err(invalid_value(
                        FOCUSED_MILESTONES_SETTING,
                        &format!(
                            "milestone {id} is not open in this checkout; update milestone focus"
                        ),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Effective Trash retention, defaulting to 30 days when the project has no value.
    pub fn trash_cleanup_days(&self) -> Result<u32, SettingsError> {
        self.get_effective(TRASH_CLEANUP_DAYS_SETTING)?
            .map(parse_trash_cleanup_days)
            .transpose()
            .map(|value| value.unwrap_or(DEFAULT_TRASH_CLEANUP_DAYS))
    }

    /// Whether new ungrouped tickets are grouped automatically (HS2-FN018Q); on by default.
    pub fn auto_group_new_tickets(&self) -> Result<bool, SettingsError> {
        self.get_effective(AUTO_GROUP_NEW_TICKETS_SETTING)?
            .map(parse_auto_group_new_tickets)
            .transpose()
            .map(|value| value.unwrap_or(DEFAULT_AUTO_GROUP_NEW_TICKETS))
    }

    /// Whether new terminals inherit the person's shell history, from the effective value
    /// (Global < Shared < Local), off by default (HS2-BDW1BN).
    pub fn inherit_global_shell_history(&self) -> Result<bool, SettingsError> {
        self.get_effective(INHERIT_GLOBAL_SHELL_HISTORY_SETTING)?
            .map(parse_inherit_global_shell_history)
            .transpose()
            .map(|value| value.unwrap_or(DEFAULT_INHERIT_GLOBAL_SHELL_HISTORY))
    }

    /// The project's automation rules (HS2-RTPZFT), from the shared scope only; none by default.
    pub fn automation_rules(
        &self,
    ) -> Result<Vec<crate::automation::AutomationRule>, SettingsError> {
        self.get(crate::automation::SETTING, Scope::Shared)?
            .map(|value| {
                crate::automation::parse_rules(value)
                    .map_err(|reason| invalid_value(crate::automation::SETTING, &reason))
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    /// The enabled built-in automation rules' ids (HS2-FK6PBA), from the shared scope only, in
    /// run order; none by default.
    pub fn automation_built_in_rules(&self) -> Result<Vec<String>, SettingsError> {
        let key = crate::automation_built_ins::SETTING;
        self.get(key, Scope::Shared)?
            .map(|value| {
                crate::automation_built_ins::parse_enabled(value)
                    .map(|ids| crate::automation_built_ins::normalized(&ids))
                    .map_err(|reason| invalid_value(key, &reason))
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }

    /// Every rule a new ticket is offered to, in run order (HS2-FK6PBA): the enabled built-in
    /// rules, then the project's own rules.
    pub fn effective_automation_rules(
        &self,
    ) -> Result<Vec<crate::automation::AutomationRule>, SettingsError> {
        let mut rules =
            crate::automation_built_ins::enabled_rules(&self.automation_built_in_rules()?);
        rules.extend(self.automation_rules()?);
        Ok(rules)
    }

    /// Remove a key from a scope; returns whether it was present.
    pub fn unset(&self, key: &str, scope: Scope) -> Result<bool, SettingsError> {
        let _lock = self.lock_scope(scope)?;
        let mut map = self.map(scope)?;
        let existed = map.remove(key).is_some();
        if existed {
            self.write(scope, &map)?;
        }
        Ok(existed)
    }

    /// Whether the active file for a scope carries an HS2 schema marker. Migration code
    /// uses this to distinguish an HS1 file that happens to occupy the new project path
    /// from settings already owned by HS2.
    pub fn is_schema_marked(&self, scope: Scope) -> Result<bool, SettingsError> {
        let current = self.path(scope);
        if current.is_file() {
            return schema_marker_at(&current);
        }
        if self.project_owned {
            let legacy_project = self
                .project_root
                .join(LEGACY_PROJECT_SETTINGS_DIR)
                .join(scope.file_name());
            if legacy_project.is_file() && schema_marker_at(&legacy_project)? {
                return Ok(true);
            }
        }
        if let Some(file_name) = scope.legacy_file_name() {
            for root in &self.legacy_roots {
                let path = root.join(file_name);
                if path.is_file() {
                    return schema_marker_at(&path);
                }
            }
        }
        Ok(false)
    }

    /// Replace one scope atomically at the Settings abstraction boundary. Intended for
    /// format migration when source-only keys must not become HS2 settings.
    pub fn replace_scope(
        &self,
        scope: Scope,
        map: &Map<String, Value>,
    ) -> Result<(), SettingsError> {
        let _lock = self.lock_scope(scope)?;
        self.write(scope, map)
    }

    /// Rewrite existing readable settings files in the current schema, preserving every
    /// user key. Missing scopes stay missing and already-current bytes are left untouched.
    pub fn migrate_existing(&self) -> Result<(), SettingsError> {
        for scope in [Scope::Global, Scope::Shared, Scope::Local] {
            let _lock = self.lock_scope(scope)?;
            let current_exists = self.path(scope).is_file();
            let map = self.map(scope)?;
            if current_exists || (!map.is_empty() && scope != Scope::Global) {
                self.write(scope, &map)?;
            }
        }
        Ok(())
    }

    fn write(&self, scope: Scope, map: &Map<String, Value>) -> Result<(), SettingsError> {
        let mut persisted = map.clone();
        persisted.insert(SETTINGS_SCHEMA_KEY.into(), SETTINGS_SCHEMA_VERSION.into());
        let text = serde_json::to_string_pretty(&Value::Object(persisted))
            .unwrap_or_else(|_| "{}".to_string());
        let path = self.path(scope);
        if let Some(parent) = path.parent() {
            if !self.require_existing_project_root || scope == Scope::Global {
                std::fs::create_dir_all(parent)?;
            } else if self.project_owned {
                // Create only the direct settings directory. If the project vanishes
                // before this syscall or the atomic write, neither can recreate it.
                match std::fs::create_dir(parent) {
                    Ok(()) => {}
                    Err(error)
                        if error.kind() == std::io::ErrorKind::AlreadyExists && parent.is_dir() => {
                    }
                    Err(error) => return Err(error.into()),
                }
            }
        }
        let text = text + "\n";
        if !std::fs::read(&path).is_ok_and(|existing| existing == text.as_bytes()) {
            write_file_atomically(&path, text.as_bytes())?;
        }
        if scope == Scope::Local {
            if self.project_owned {
                // HS2-61ZMVA: the one managed `.hotsheet2/` block covers the local file.
                let report = crate::project_gitignore::ensure_project_block(&self.project_root)?;
                crate::project_gitignore::warn_conflicts(&report);
            } else {
                crate::project_gitignore::ensure_entry(&self.project_root, LEGACY_LOCAL_FILE)?;
            }
        }
        Ok(())
    }
}

fn schema_marker_at(path: &Path) -> Result<bool, SettingsError> {
    let text = std::fs::read_to_string(path)?;
    let value: Value = serde_json::from_str(&text).map_err(|source| SettingsError::Parse {
        path: path.display().to_string(),
        source,
    })?;
    Ok(value
        .as_object()
        .and_then(|map| map.get(SETTINGS_SCHEMA_KEY))
        .and_then(Value::as_u64)
        .is_some())
}

impl Scope {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Shared => "shared",
            Self::Local => "local",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::{Arc, Barrier};

    fn root() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn hs2_p3jfzw_milestone_focus_validates_shared_registry_and_fails_closed() {
        use crate::milestones::{CloseReason, MilestoneRegistry};
        let root = root();
        let settings = Settings::for_project(root.path());
        let registry = MilestoneRegistry::for_checkout(root.path());
        let beta = registry.create("Beta", None, None).unwrap();
        let later = registry.create("Later", None, None).unwrap();
        let key = FOCUSED_MILESTONES_SETTING;
        assert!(settings.milestone_focus().unwrap().admits(None));
        for scope in [Scope::Global, Scope::Local] {
            assert!(settings.set(key, json!([beta.id]), scope).is_err());
        }
        for invalid in [
            json!("Beta"),
            json!(["Beta"]),
            json!([beta.id, beta.id]),
            json!(["0000000000"]),
        ] {
            assert!(settings.set(key, invalid, Scope::Shared).is_err());
        }
        settings.set(key, json!([beta.id]), Scope::Shared).unwrap();
        let focus = settings.milestone_focus().unwrap();
        assert!(focus.admits(Some(&beta.id)));
        assert!(!focus.admits(Some(&later.id)));
        assert!(!focus.admits(None));
        settings
            .set(key, json!([later.id, beta.id]), Scope::Shared)
            .unwrap();
        let focus = settings.milestone_focus().unwrap();
        assert!(focus.admits(Some(&beta.id)) && focus.admits(Some(&later.id)));
        registry.close(&beta.id, CloseReason::Completed).unwrap();
        assert!(settings.milestone_focus().is_err());
        assert!(settings.set(key, json!([beta.id]), Scope::Shared).is_err());
        settings.set(key, json!([]), Scope::Shared).unwrap();
        assert!(settings.milestone_focus().unwrap().admits(None));
    }

    #[test]
    fn hs2_p3jfzw_store_addressed_focus_requires_unambiguous_project() {
        use crate::checkouts::CheckoutRegistry;
        use crate::milestones::MilestoneRegistry;
        let root = root();
        let store = root.path().join("store.hs2");
        crate::FsStore::init_git(&store, &crate::StoreMetadata::new("HS")).unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        let registry = CheckoutRegistry::new(root.path().join("checkouts.json"));
        let beta = MilestoneRegistry::for_checkout(&first)
            .create("Beta", None, None)
            .unwrap();
        Settings::for_project(&first)
            .set(FOCUSED_MILESTONES_SETTING, json!([beta.id]), Scope::Shared)
            .unwrap();
        std::fs::write(
            first.join(".hotsheet2/store"),
            store.to_string_lossy().as_bytes(),
        )
        .unwrap();
        assert!(
            registry
                .milestone_focus_for_store(&store, Some(&first))
                .unwrap()
                .restricted()
        );
        assert!(
            !registry
                .milestone_focus_for_store(&store, None)
                .unwrap()
                .restricted()
        );
        registry
            .register(&first, None, None, vec![store.clone()])
            .unwrap();
        assert!(
            registry
                .milestone_focus_for_store(&store, None)
                .unwrap()
                .restricted()
        );
        registry
            .register(&second, None, None, vec![store.clone()])
            .unwrap();
        assert!(registry.milestone_focus_for_store(&store, None).is_err());
        assert!(
            registry
                .milestone_focus_for_store(&store, Some(&first))
                .unwrap()
                .restricted()
        );
        assert!(
            !registry
                .milestone_focus_for_store(&store, Some(&second))
                .unwrap()
                .restricted()
        );
    }

    #[test]
    fn conditional_write_serializes_with_a_second_process() {
        use std::process::Command;

        for scope in [Scope::Local, Scope::Shared] {
            let root = root();
            let settings = Settings::for_project(root.path());
            settings.set("race", json!("initial"), scope).unwrap();
            let mut child = None;
            let written = settings
                .set_if("race", json!("server"), Scope::Local, |current| {
                    assert_eq!(current, Some(&json!("initial")));
                    let mut process = Command::new(std::env::current_exe().unwrap())
                        .arg("--exact")
                        .arg("settings::tests::conditional_write_child_process")
                        .env("HS2_SETTINGS_RACE_ROOT", root.path())
                        .env("HS2_SETTINGS_RACE_SCOPE", scope.file_name())
                        .spawn()
                        .unwrap();
                    let marker = root.path().join("child-attempted");
                    for _ in 0..100 {
                        if marker.exists() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    assert!(marker.exists(), "child never reached the settings write");
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    assert!(process.try_wait().unwrap().is_none());
                    child = Some(process);
                    true
                })
                .unwrap();
            assert!(written);
            assert!(child.take().unwrap().wait().unwrap().success());
            assert_eq!(settings.get("race", scope).unwrap(), Some(json!("cli")));
            if scope == Scope::Local {
                assert!(
                    !settings
                        .set_if("race", json!("stale server"), Scope::Local, |current| {
                            current == Some(&json!("server"))
                        })
                        .unwrap()
                );
                assert_eq!(settings.get_effective("race").unwrap(), Some(json!("cli")));
            } else {
                assert_eq!(
                    settings.get_effective("race").unwrap(),
                    Some(json!("server"))
                );
            }
        }
    }

    #[test]
    fn conditional_write_child_process() {
        let Some(root) = std::env::var_os("HS2_SETTINGS_RACE_ROOT") else {
            return;
        };
        let scope = match std::env::var("HS2_SETTINGS_RACE_SCOPE").unwrap().as_str() {
            "settings.local.json" => Scope::Local,
            "settings.json" => Scope::Shared,
            other => panic!("unexpected child scope: {other}"),
        };
        std::fs::write(
            std::path::Path::new(&root).join("child-attempted"),
            b"ready",
        )
        .unwrap();
        Settings::for_project(root)
            .set("race", json!("cli"), scope)
            .unwrap();
    }

    /// HS2-MZ1TMH: temp projects that write settings and then disappear must not leave a
    /// permanent lock each; a prune keeps only locks whose settings file still exists.
    #[cfg(unix)]
    #[test]
    fn settings_locks_of_vanished_projects_are_pruned() {
        let home = root();
        let live = root();
        Settings::for_project_with_global_home(live.path(), home.path())
            .set("kept", json!(true), Scope::Shared)
            .unwrap();
        for index in 0..20 {
            let project = root();
            let settings = Settings::for_project_with_global_home(project.path(), home.path());
            settings.set("k", json!(index), Scope::Shared).unwrap();
            settings.set("k", json!(index), Scope::Local).unwrap();
        }
        let dir = home.path().join("settings-locks");
        let count = || {
            std::fs::read_dir(&dir)
                .unwrap()
                .filter(|entry| entry.as_ref().unwrap().path().extension().is_some())
                .count()
        };
        assert_eq!(count(), 41);
        crate::settings_locks::prune(&dir, &dir.join("none.lock")).unwrap();
        assert_eq!(count(), 1, "only the live project's lock remains");
        // The surviving lock still serializes writes for the live project.
        Settings::for_project_with_global_home(live.path(), home.path())
            .set("again", json!(1), Scope::Shared)
            .unwrap();
        assert_eq!(count(), 1);
    }

    #[test]
    fn independent_writers_keep_every_interleaved_set_and_unset() {
        let project = root();
        let home = root();
        let barrier = Arc::new(Barrier::new(25));
        std::thread::scope(|threads| {
            let project = &project;
            let home = &home;
            for index in 0..24 {
                let barrier = barrier.clone();
                threads.spawn(move || {
                    let settings =
                        Settings::for_project_with_global_home(project.path(), home.path());
                    barrier.wait();
                    settings
                        .set(&format!("key-{index}"), json!(index), Scope::Shared)
                        .unwrap();
                });
            }
            barrier.wait();
        });
        let settings = Settings::for_project_with_global_home(project.path(), home.path());
        let map = settings.map(Scope::Shared).unwrap();
        for index in 0..24 {
            assert_eq!(map.get(&format!("key-{index}")), Some(&json!(index)));
        }

        let barrier = Arc::new(Barrier::new(25));
        std::thread::scope(|threads| {
            let project = &project;
            let home = &home;
            for index in 0..24 {
                let barrier = barrier.clone();
                threads.spawn(move || {
                    let settings =
                        Settings::for_project_with_global_home(project.path(), home.path());
                    barrier.wait();
                    if index % 2 == 0 {
                        assert!(
                            settings
                                .unset(&format!("key-{index}"), Scope::Shared)
                                .unwrap()
                        );
                    } else {
                        settings
                            .set(&format!("new-{index}"), json!(index), Scope::Shared)
                            .unwrap();
                    }
                });
            }
            barrier.wait();
        });
        let map = settings.map(Scope::Shared).unwrap();
        for index in 0..24 {
            let expected = (index % 2 != 0).then(|| json!(index));
            assert_eq!(map.get(&format!("key-{index}")).cloned(), expected);
            assert_eq!(map.get(&format!("new-{index}")).cloned(), expected);
        }
        let project_files = std::fs::read_dir(project.path().join(SETTINGS_DIR))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect::<Vec<_>>();
        assert_eq!(project_files, [std::ffi::OsString::from("settings.json")]);
    }

    #[test]
    fn no_op_unset_does_not_create_project_settings_directory() {
        let project = root();
        let home = root();
        let settings = Settings::for_project_with_global_home(project.path(), home.path());
        assert!(!settings.unset("absent", Scope::Shared).unwrap());
        assert!(!project.path().join(SETTINGS_DIR).exists());
    }

    #[test]
    fn set_get_and_effective_override() {
        let d = root();
        let global_home = root();
        let s = Settings::for_project_with_global_home(d.path(), global_home.path());

        s.set("categories", json!(["bug", "task"]), Scope::Shared)
            .unwrap();
        s.set("theme_hint", json!("dark"), Scope::Shared).unwrap();
        // local overrides shared for the same key
        s.set("theme_hint", json!("light"), Scope::Local).unwrap();
        s.set("index_path", json!("/tmp/idx"), Scope::Local)
            .unwrap();

        assert_eq!(
            s.get("theme_hint", Scope::Shared).unwrap(),
            Some(json!("dark"))
        );
        assert_eq!(
            s.get("theme_hint", Scope::Local).unwrap(),
            Some(json!("light"))
        );
        assert_eq!(s.get_effective("theme_hint").unwrap(), Some(json!("light")));
        assert_eq!(
            s.get_effective("categories").unwrap(),
            Some(json!(["bug", "task"]))
        );
        assert_eq!(
            s.get_effective("index_path").unwrap(),
            Some(json!("/tmp/idx"))
        );
        assert_eq!(s.get_effective("nope").unwrap(), None);

        let eff = s.effective().unwrap();
        assert_eq!(eff.len(), 3); // categories, theme_hint (local), index_path
    }

    #[test]
    fn concurrent_reader_sees_only_complete_settings_snapshots() {
        use std::sync::{
            Arc, Barrier,
            atomic::{AtomicBool, Ordering},
        };

        let root = root();
        let path = root.path().join(".hotsheet2/settings.json");
        let settings = Settings::for_project(root.path());
        settings
            .set("payload", json!("a".repeat(1_000_000)), Scope::Shared)
            .unwrap();

        let done = Arc::new(AtomicBool::new(false));
        let barrier = Arc::new(Barrier::new(2));
        let writer_root = root.path().to_path_buf();
        let writer_done = Arc::clone(&done);
        let writer_barrier = Arc::clone(&barrier);
        let writer = std::thread::spawn(move || {
            let settings = Settings::for_project(writer_root);
            writer_barrier.wait();
            for index in 0..60 {
                let mut map = Map::new();
                map.insert(
                    "payload".into(),
                    json!(if index % 2 == 0 { "a" } else { "b" }.repeat(1_000_000)),
                );
                settings.replace_scope(Scope::Shared, &map).unwrap();
                std::thread::yield_now();
            }
            writer_done.store(true, Ordering::Release);
        });

        barrier.wait();
        let mut reads = 0;
        while !done.load(Ordering::Acquire) {
            let bytes = std::fs::read(&path).unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            let payload = value["payload"].as_str().unwrap();
            assert_eq!(payload.len(), 1_000_000);
            assert!(payload.bytes().all(|byte| byte == b'a' || byte == b'b'));
            reads += 1;
        }
        writer.join().unwrap();
        assert!(reads > 0);
    }

    #[test]
    fn shared_is_a_committed_file_local_is_gitignored() {
        let d = root();
        let s = Settings::for_project(d.path());
        s.set("categories", json!(["bug"]), Scope::Shared).unwrap();
        s.set("index_path", json!("/tmp/idx"), Scope::Local)
            .unwrap();

        // shared file exists and is NOT in .gitignore
        assert!(d.path().join(".hotsheet2/settings.json").is_file());
        // local file exists AND is gitignored
        assert!(d.path().join(".hotsheet2/settings.local.json").is_file());
        let gi = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        assert!(gi.lines().any(|line| line == "/.hotsheet2/*"));
        assert!(gi.lines().any(|line| line == "!/.hotsheet2/settings.json"));
    }

    #[test]
    fn gitignore_is_not_duplicated() {
        let d = root();
        std::fs::write(
            d.path().join(".gitignore"),
            "target/\n.hotsheet2/settings.local.json\n",
        )
        .unwrap();
        let s = Settings::for_project(d.path());
        s.set("a", json!(1), Scope::Local).unwrap();
        s.set("b", json!(2), Scope::Local).unwrap();
        let gi = std::fs::read_to_string(d.path().join(".gitignore")).unwrap();
        // HS2-61ZMVA: the legacy single-file line folds into the one managed block.
        assert!(!gi.contains(".hotsheet2/settings.local.json"));
        assert_eq!(gi.matches(crate::project_gitignore::BLOCK_BEGIN).count(), 1);
        assert!(gi.contains("target/"), "existing entries preserved");
    }

    #[test]
    fn unset_removes_a_key() {
        let d = root();
        let s = Settings::for_project(d.path());
        s.set("a", json!(1), Scope::Shared).unwrap();
        assert!(s.unset("a", Scope::Shared).unwrap());
        assert_eq!(s.get("a", Scope::Shared).unwrap(), None);
        assert!(
            !s.unset("a", Scope::Shared).unwrap(),
            "second unset is a no-op"
        );
    }

    #[test]
    fn missing_files_read_as_empty() {
        let d = root();
        let global_home = root();
        let s = Settings::for_project_with_global_home(d.path(), global_home.path());
        assert!(s.map(Scope::Shared).unwrap().is_empty());
        assert!(s.effective().unwrap().is_empty());
        assert_eq!(s.get_effective("x").unwrap(), None);
    }

    #[test]
    fn hs2_fn018q_auto_group_new_tickets_defaults_on_and_accepts_only_booleans() {
        let d = root();
        let settings = Settings::for_project(d.path());
        assert!(settings.auto_group_new_tickets().unwrap());
        settings
            .set(AUTO_GROUP_NEW_TICKETS_SETTING, json!(false), Scope::Shared)
            .unwrap();
        assert!(!settings.auto_group_new_tickets().unwrap());
        for invalid in [json!("false"), json!(0), json!(null), json!({})] {
            assert!(
                settings
                    .set(
                        AUTO_GROUP_NEW_TICKETS_SETTING,
                        invalid.clone(),
                        Scope::Shared
                    )
                    .is_err(),
                "{invalid}"
            );
        }
        assert!(!settings.auto_group_new_tickets().unwrap());
        settings
            .set(AUTO_GROUP_NEW_TICKETS_SETTING, json!(true), Scope::Shared)
            .unwrap();
        assert!(settings.auto_group_new_tickets().unwrap());
    }

    #[test]
    fn trash_cleanup_days_defaults_to_thirty_and_validates_shared_values() {
        let d = root();
        let settings = Settings::for_project(d.path());
        assert_eq!(settings.trash_cleanup_days().unwrap(), 30);

        settings
            .set(TRASH_CLEANUP_DAYS_SETTING, json!(14), Scope::Shared)
            .unwrap();
        assert_eq!(settings.trash_cleanup_days().unwrap(), 14);
        assert_eq!(
            settings
                .get(TRASH_CLEANUP_DAYS_SETTING, Scope::Shared)
                .unwrap(),
            Some(json!(14))
        );

        for invalid in [json!(0), json!(-1), json!(2.5), json!("7")] {
            let error = settings
                .set(TRASH_CLEANUP_DAYS_SETTING, invalid, Scope::Shared)
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("invalid setting trash_cleanup_days"),
                "{error}"
            );
        }
        assert_eq!(settings.trash_cleanup_days().unwrap(), 14);
    }

    #[test]
    fn project_only_assertions_ignore_an_unrelated_machine_global_file() {
        let project = root();
        let unrelated_home = root();
        let isolated_home = root();
        std::fs::write(
            unrelated_home.path().join("settings.json"),
            r#"{"real_machine_setting":true}"#,
        )
        .unwrap();

        let settings = Settings::for_project_with_global_home(project.path(), isolated_home.path());

        assert!(settings.effective().unwrap().is_empty());
        assert_eq!(
            settings.get_effective("real_machine_setting").unwrap(),
            None
        );
    }

    #[test]
    fn legacy_project_settings_require_an_hs2_marker_and_future_versions_require_upgrade() {
        let d = root();
        std::fs::create_dir(d.path().join(".hotsheet")).unwrap();
        std::fs::write(
            d.path().join(".hotsheet/settings.json"),
            r#"{"theme":"dark"}"#,
        )
        .unwrap();
        let s = Settings::for_project(d.path());
        assert_eq!(s.get("theme", Scope::Shared).unwrap(), None);

        std::fs::write(
            d.path().join(".hotsheet/settings.json"),
            r#"{"$hotsheetSchema":1,"theme":"dark"}"#,
        )
        .unwrap();
        assert_eq!(s.get("theme", Scope::Shared).unwrap(), Some(json!("dark")));

        std::fs::write(
            d.path().join(".hotsheet/settings.json"),
            r#"{"$hotsheetSchema":99,"theme":"dark"}"#,
        )
        .unwrap();
        let error = s.map(Scope::Shared).unwrap_err().to_string();
        assert!(error.contains("newer version of Hot Sheet 2"));
        assert!(error.contains("Update Hot Sheet 2"));
    }

    #[test]
    fn migrate_existing_moves_schema_marked_project_settings_out_of_the_hs1_directory() {
        let d = root();
        std::fs::create_dir(d.path().join(LEGACY_PROJECT_SETTINGS_DIR)).unwrap();
        let legacy_shared = d
            .path()
            .join(LEGACY_PROJECT_SETTINGS_DIR)
            .join("settings.json");
        let legacy_local = d
            .path()
            .join(LEGACY_PROJECT_SETTINGS_DIR)
            .join("settings.local.json");
        std::fs::write(&legacy_shared, r#"{"$hotsheetSchema":1,"theme":"dark"}"#).unwrap();
        std::fs::write(&legacy_local, r#"{"$hotsheetSchema":1,"editor":"code"}"#).unwrap();

        let settings = Settings::for_project(d.path());
        settings.migrate_existing().unwrap();

        assert_eq!(
            settings.get("theme", Scope::Shared).unwrap(),
            Some(json!("dark"))
        );
        assert_eq!(
            settings.get("editor", Scope::Local).unwrap(),
            Some(json!("code"))
        );
        assert!(d.path().join(".hotsheet2/settings.json").is_file());
        assert!(d.path().join(".hotsheet2/settings.local.json").is_file());
        assert!(
            legacy_shared.is_file(),
            "compatibility migration is non-destructive"
        );
        assert!(
            legacy_local.is_file(),
            "compatibility migration is non-destructive"
        );
    }

    #[test]
    fn hs2_7eqswx_open_settings_write_and_migrate_without_recreating_the_project() {
        let fixture = tempfile::tempdir().unwrap();
        let project = fixture.path().join("project");
        let legacy_store = fixture.path().join("legacy-store");
        std::fs::create_dir(&project).unwrap();
        std::fs::create_dir(&legacy_store).unwrap();
        let settings = Settings::with_legacy_stores(&project, [&legacy_store])
            .global_home_at(fixture.path().join("machine"))
            .requiring_existing_project_root();
        std::fs::write(
            legacy_store.join(LEGACY_SHARED_FILE),
            r#"{"legacy_setting":"preserved"}"#,
        )
        .unwrap();
        settings.migrate_existing().unwrap();
        let shared = project.join(SETTINGS_DIR).join(Scope::Shared.file_name());
        assert!(shared.is_file());
        assert_eq!(
            settings.get("legacy_setting", Scope::Shared).unwrap(),
            Some(serde_json::json!("preserved"))
        );
        settings
            .set(
                "push_policy",
                serde_json::json!("push-per-ticket"),
                Scope::Shared,
            )
            .unwrap();
        assert_eq!(
            settings.get("push_policy", Scope::Shared).unwrap(),
            Some(serde_json::json!("push-per-ticket"))
        );

        let removed = fixture.path().join("removed");
        std::fs::rename(&project, &removed).unwrap();
        assert!(
            settings
                .set(
                    "push_policy",
                    serde_json::json!("push-per-ticket"),
                    Scope::Shared
                )
                .is_err()
        );
        assert!(!project.exists());
        assert!(settings.migrate_existing().is_err());
        assert!(!project.exists());
        assert!(
            removed
                .join(SETTINGS_DIR)
                .join(Scope::Shared.file_name())
                .is_file()
        );
    }

    #[test]
    fn migrate_existing_versions_legacy_settings_and_is_byte_idempotent() {
        let d = root();
        let legacy_path = d.path().join("hotsheet-settings.json");
        std::fs::write(&legacy_path, r#"{"theme":"dark","user_key":7}"#).unwrap();
        let settings = Settings::for_project(d.path());
        settings.migrate_existing().unwrap();
        let path = d.path().join(".hotsheet2/settings.json");
        let migrated = std::fs::read(&path).unwrap();
        let value: Value = serde_json::from_slice(&migrated).unwrap();
        assert_eq!(value[SETTINGS_SCHEMA_KEY], SETTINGS_SCHEMA_VERSION);
        assert_eq!(value["user_key"], 7);
        settings.migrate_existing().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), migrated);
        assert_eq!(
            std::fs::read_to_string(legacy_path).unwrap(),
            r#"{"theme":"dark","user_key":7}"#
        );
        assert!(!d.path().join(".hotsheet2/settings.local.json").exists());
    }

    #[test]
    fn standalone_legacy_stores_merge_deterministically_then_stop_driving_reads() {
        let project = root();
        let preferred = root();
        let secondary = root();
        std::fs::write(
            preferred.path().join(LEGACY_SHARED_FILE),
            r#"{"preferred":true,"overlap":"first"}"#,
        )
        .unwrap();
        std::fs::write(
            secondary.path().join(LEGACY_SHARED_FILE),
            r#"{"secondary":true,"overlap":"second"}"#,
        )
        .unwrap();
        let settings =
            Settings::with_legacy_stores(project.path(), [preferred.path(), secondary.path()]);

        assert_eq!(
            settings.get("overlap", Scope::Shared).unwrap(),
            Some(json!("first"))
        );
        assert_eq!(
            settings.get("secondary", Scope::Shared).unwrap(),
            Some(json!(true))
        );
        settings.migrate_existing().unwrap();
        std::fs::write(
            preferred.path().join(LEGACY_SHARED_FILE),
            r#"{"preferred":false,"overlap":"changed"}"#,
        )
        .unwrap();
        assert_eq!(
            settings.get("overlap", Scope::Shared).unwrap(),
            Some(json!("first"))
        );
        assert_eq!(
            settings.get("preferred", Scope::Shared).unwrap(),
            Some(json!(true))
        );
        assert_eq!(
            settings.get("secondary", Scope::Shared).unwrap(),
            Some(json!(true))
        );
    }

    #[test]
    fn project_settings_work_without_any_ticket_store() {
        let project = root();
        let settings = Settings::with_legacy_stores(project.path(), std::iter::empty::<&Path>());
        settings
            .set("views", json!(["mine"]), Scope::Shared)
            .unwrap();
        settings.set("commands", json!([]), Scope::Local).unwrap();

        assert!(project.path().join(".hotsheet2/settings.json").is_file());
        assert!(
            project
                .path()
                .join(".hotsheet2/settings.local.json")
                .is_file()
        );
        assert_eq!(
            settings.get_effective("views").unwrap(),
            Some(json!(["mine"]))
        );
    }

    #[test]
    fn global_layer_is_machine_wide_and_lowest_precedence() {
        let home = root();
        let d = root();
        let s = Settings::for_project_with_global_home(d.path(), home.path());

        // A global default + a project override of the same key.
        s.set("default_tool", json!("claude"), Scope::Global)
            .unwrap();
        s.set("editor", json!("vim"), Scope::Global).unwrap();
        s.set("default_tool", json!("codex"), Scope::Shared)
            .unwrap();

        // Global lives under ${HOTSHEET_HOME}, not the project settings directory.
        assert!(home.path().join("settings.json").is_file());
        assert!(!d.path().join("settings.json").exists());
        assert!(d.path().join(".hotsheet2/settings.json").is_file());

        // Precedence Global < Shared < Local: shared wins the shared key, global fills
        // the one only it sets.
        assert_eq!(
            s.get_effective("default_tool").unwrap(),
            Some(json!("codex"))
        );
        assert_eq!(s.get_effective("editor").unwrap(), Some(json!("vim")));

        // Local still beats both.
        s.set("default_tool", json!("gemini"), Scope::Local)
            .unwrap();
        assert_eq!(
            s.get_effective("default_tool").unwrap(),
            Some(json!("gemini"))
        );
    }
}
