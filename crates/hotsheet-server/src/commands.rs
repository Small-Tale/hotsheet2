//! Bounded in-memory command execution/history. Exact argv comes from typed settings;
//! output is cursor-pollable while the process runs and cancellation kills the child.
//! Shell and AI commands run in a client terminal or AI session instead, so the client records
//! each launch here and the same history lists it (HS2-PWNPM2).

use hotsheet_model::Timestamp;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::command_schedules::CommandDeliveryFailure;
use hotsheet_ticketing::commands::{CommandDefinition, CommandKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;

const HISTORY_CAP: usize = 50;
const OUTPUT_CAP: usize = 10_000;
/// HS2-WDNJ0X: how long a finished run waits for its stdout/stderr readers to reach EOF
/// before publishing completion. A descendant that inherits and holds a pipe open
/// cannot keep the run from completing past this bound.
const OUTPUT_DRAIN_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// How a finished run's output drain ended (HS2-Y0KGC1). Tests assert this cause directly
/// instead of inferring it from wall-clock time, which load can stretch past the bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainOutcome {
    /// Every reader reached EOF within the grace bound.
    Eof,
    /// At least one reader still held its pipe when the grace bound elapsed.
    GraceElapsed,
}

/// Wait until every reader thread has drained its pipe, or until `grace` elapses.
fn await_readers(
    readers: Vec<std::thread::JoinHandle<()>>,
    grace: std::time::Duration,
) -> DrainOutcome {
    let deadline = std::time::Instant::now() + grace;
    let mut outcome = DrainOutcome::Eof;
    for reader in readers {
        while !reader.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if reader.is_finished() {
            let _ = reader.join(); // a panicked worker has nothing left to undo
        } else {
            outcome = DrainOutcome::GraceElapsed;
        }
    }
    outcome
}
type ChangeCallback = Arc<dyn Fn(CommandRun) + Send + Sync>;

#[derive(Debug, Clone, Serialize)]
pub struct OutputLine {
    pub seq: u64,
    pub stream: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LaunchKind {
    Shell,
    Ai,
}

/// Where a shell or AI command launch went: the terminal it opened, or the ticket it queued and
/// the AI tool signaled to work it (HS2-PWNPM2).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CommandLaunch {
    pub kind: LaunchKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket_slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_label: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommandRun {
    pub id: String,
    pub command_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project: String,
    pub state: String,
    pub exit_code: Option<i32>,
    pub output: Vec<OutputLine>,
    pub started_at: Timestamp,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch: Option<CommandLaunch>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_failure: Option<CommandDeliveryFailure>,
}

/// One exact definition snapshot and its resolved execution directory. Both the
/// program Job and the retained direct shell/AI runner consume this preparation.
pub(crate) struct PreparedCommand {
    pub(crate) definition: CommandDefinition,
    pub(crate) root: PathBuf,
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
}

struct LiveRun {
    view: CommandRun,
    child: Option<Arc<Mutex<hotsheet_process_journal::TrackedChild>>>,
    next_seq: u64,
    /// How the exit waiter's output drain ended; `None` until it settles (HS2-Y0KGC1).
    drain: Option<DrainOutcome>,
}

type CommandWriteSequences = HashMap<(String, String), (u64, Option<String>)>;

#[derive(Clone)]
pub struct CommandManager {
    definitions: Arc<Mutex<HashMap<String, Vec<CommandDefinition>>>>,
    write_sequences: Arc<Mutex<CommandWriteSequences>>,
    roots: Arc<Mutex<HashMap<String, PathBuf>>>,
    /// The hosting store's project id for journal records (HS2-PZRQC9). The command map
    /// is keyed by checkout id, which the journal's `project_id` never carries.
    journal_project: String,
    runs: Arc<Mutex<HashMap<String, LiveRun>>>,
    order: Arc<Mutex<VecDeque<String>>>,
    on_change: Option<ChangeCallback>,
}

impl CommandManager {
    pub fn new(root: PathBuf, definitions: Vec<CommandDefinition>) -> Self {
        let definitions = HashMap::from([(String::new(), definitions)]);
        let journal_project = hotsheet_tls::project_id(&root);
        let roots = HashMap::from([(String::new(), root)]);
        Self {
            definitions: Arc::new(Mutex::new(definitions)),
            write_sequences: Default::default(),
            roots: Arc::new(Mutex::new(roots)),
            journal_project,
            runs: Default::default(),
            order: Default::default(),
            on_change: None,
        }
    }
    pub(crate) fn with_on_change(mut self, callback: ChangeCallback) -> Self {
        self.on_change = Some(callback);
        self
    }
    pub fn definitions(&self) -> Vec<CommandDefinition> {
        self.definitions_for("")
    }
    pub fn definitions_for(&self, project: &str) -> Vec<CommandDefinition> {
        self.definitions
            .lock_or_recover()
            .get(project)
            .cloned()
            .unwrap_or_default()
    }
    pub fn replace_definitions(&self, definitions: Vec<CommandDefinition>) {
        self.definitions
            .lock_or_recover()
            .insert(String::new(), definitions);
    }
    pub fn with_settings_lock<T>(&self, read: impl FnOnce() -> T) -> T {
        let _guard = self.write_sequences.lock_or_recover();
        read()
    }
    /// Serialize an editor session's writes through persistence and live-state replacement.
    /// A delayed older request must not commit after a newer sequence for the same project.
    pub fn write_if_newer<T, E>(
        &self,
        project: &str,
        order: Option<(&str, u64)>,
        write: impl FnOnce() -> Result<T, E>,
    ) -> Result<Option<T>, E> {
        let mut sequences = self.write_sequences.lock_or_recover();
        if let Some((session, sequence)) = order {
            let key = (project.to_owned(), session.to_owned());
            if sequences
                .get(&key)
                .is_some_and(|current| current.0 >= sequence)
            {
                return Ok(None);
            }
            let result = write()?;
            sequences.insert(key, (sequence, None));
            Ok(Some(result))
        } else {
            write().map(Some)
        }
    }

    /// Compare a persisted content revision under the same project write lock as persistence.
    /// A newer write from the same editor may follow its own earlier in-flight save, provided
    /// no independent writer changed the resource in between.
    pub fn write_if_current<T, E>(
        &self,
        project: &str,
        order: Option<(&str, u64)>,
        expected: &str,
        new_revision: &str,
        current_revision: impl Fn() -> Result<String, E>,
        write: impl FnOnce(&str) -> Result<T, E>,
    ) -> Result<Option<(T, String)>, E> {
        let mut sequences = self.write_sequences.lock_or_recover();
        let key = order.map(|(session, _)| (project.to_owned(), session.to_owned()));
        let prior = key.as_ref().and_then(|key| sequences.get(key));
        if order.is_some_and(|(_, sequence)| prior.is_some_and(|(current, _)| *current >= sequence))
        {
            return Ok(None);
        }
        let current = current_revision()?;
        let follows_own_write =
            prior.is_some_and(|(_, revision)| revision.as_deref() == Some(&current));
        if expected != "*" && expected != current && !follows_own_write {
            return Ok(None);
        }
        let result = write(&current)?;
        if let (Some(key), Some((_, sequence))) = (key, order) {
            sequences.insert(key, (sequence, Some(new_revision.to_owned())));
        }
        Ok(Some((result, new_revision.to_owned())))
    }
    pub fn replace_project(
        &self,
        project: impl Into<String>,
        root: PathBuf,
        definitions: Vec<CommandDefinition>,
    ) {
        let project = project.into();
        self.roots.lock_or_recover().insert(project.clone(), root);
        self.definitions
            .lock_or_recover()
            .insert(project, definitions);
    }
    pub fn list(&self) -> Vec<CommandRun> {
        self.list_for("")
    }
    pub fn list_all(&self) -> Vec<CommandRun> {
        let runs = self.runs.lock_or_recover();
        self.order
            .lock_or_recover()
            .iter()
            .filter_map(|id| runs.get(id).map(|run| run.view.clone()))
            .collect()
    }
    pub fn list_for(&self, project: &str) -> Vec<CommandRun> {
        let runs = self.runs.lock_or_recover();
        self.order
            .lock_or_recover()
            .iter()
            .filter_map(|id| {
                runs.get(id)
                    .filter(|run| run.view.project == project)
                    .map(|run| run.view.clone())
            })
            .collect()
    }
    /// How the run's exit waiter ended its output drain, once it has settled (HS2-Y0KGC1).
    #[cfg(all(test, unix))]
    fn drain_outcome(&self, id: &str) -> Option<DrainOutcome> {
        self.runs.lock_or_recover().get(id).and_then(|r| r.drain)
    }
    pub fn get(&self, id: &str, after: u64) -> Option<CommandRun> {
        self.get_for("", id, after)
    }
    pub fn get_for(&self, project: &str, id: &str, after: u64) -> Option<CommandRun> {
        self.runs.lock_or_recover().get(id).and_then(|r| {
            if r.view.project != project {
                return None;
            }
            let mut v = r.view.clone();
            v.output.retain(|o| o.seq > after);
            Some(v)
        })
    }
    #[cfg(all(test, unix))]
    fn start(&self, command_id: &str) -> Result<CommandRun, String> {
        self.start_for("", command_id)
    }
    /// Provenance for a configured command child: the hosting store's project id for every
    /// checkout, the same key as the server's instance registration (HS2-PZRQC9).
    pub(crate) fn journal_context(
        &self,
        journal: hotsheet_process_journal::ProcessJournal,
    ) -> hotsheet_process_journal::LaunchContext {
        hotsheet_process_journal::LaunchContext {
            journal,
            supervisor: "hotsheet-server",
            purpose: hotsheet_process_journal::Purpose::ServerCommand,
            project_id: Some(self.journal_project.clone()),
            session_id: None,
            binary_revision: option_env!("HOT_SHEET_BUILD_REVISION").map(str::to_owned),
        }
    }
    /// The route takes this snapshot once so a concurrent settings edit cannot change
    /// which command kind or argv is started between admission and execution.
    pub(crate) fn prepare_for(
        &self,
        project: &str,
        command_id: &str,
    ) -> Result<PreparedCommand, String> {
        let def = self
            .definitions
            .lock_or_recover()
            .get(project)
            .and_then(|definitions| {
                definitions
                    .iter()
                    .find(|definition| definition.id == command_id)
            })
            .cloned()
            .ok_or_else(|| "unknown configured command".to_string())?;
        let root = def
            .cwd
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| self.roots.lock_or_recover().get(project).cloned())
            .ok_or_else(|| "unknown command project".to_string())?;
        let (program, args) = execution(&def, &root)?;
        Ok(PreparedCommand {
            definition: def,
            root,
            program,
            args,
        })
    }

    // Low-level legacy process adapter tests still use a controlled literal argv;
    // normal REST admission routes program definitions to Jobs before reaching this.
    #[cfg(all(test, unix))]
    fn start_for(&self, project: &str, command_id: &str) -> Result<CommandRun, String> {
        let journal = self.journal_context(hotsheet_process_journal::ProcessJournal::at(
            hotsheet_plugins::hotsheet_home(),
        ));
        self.start_legacy(project, self.prepare_for(project, command_id)?, journal)
    }

    pub(crate) fn start_legacy(
        &self,
        project: &str,
        prepared: PreparedCommand,
        journal: hotsheet_process_journal::LaunchContext,
    ) -> Result<CommandRun, String> {
        let PreparedCommand {
            definition,
            root,
            program,
            args,
        } = prepared;
        let command_id = &definition.id;
        // HS2-E5B0K0: a configured relative program (`./scripts/x`) under a working
        // directory is resolved here, so it starts with posix_spawn, never a fork.
        let mut command = hotsheet_ticketing::git::launch_resolved(
            &program,
            std::env::var_os("PATH").as_deref(),
            Some(&root),
        );
        command
            .args(args)
            .current_dir(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = journal.spawn(&mut command).map_err(|e| e.to_string())?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let id = ulid::Ulid::new().to_string();
        let handle = Arc::new(Mutex::new(child));
        let view = CommandRun {
            id: id.clone(),
            command_id: command_id.clone(),
            project: project.to_owned(),
            state: "running".into(),
            exit_code: None,
            output: vec![],
            started_at: Timestamp::from_datetime(OffsetDateTime::now_utc()),
            launch: None,
            delivery_failure: None,
        };
        self.remember(LiveRun {
            view: view.clone(),
            child: Some(handle.clone()),
            next_seq: 0,
            drain: None,
        });
        let mut readers = Vec::new();
        if let Some(out) = stdout {
            readers.push(self.read_lines(id.clone(), "stdout", out));
        }
        if let Some(err) = stderr {
            readers.push(self.read_lines(id.clone(), "stderr", err));
        }
        let runs = self.runs.clone();
        let on_change = self.on_change.clone();
        let run_id = id.clone();
        std::thread::spawn(move || {
            loop {
                let result = {
                    let mut c = handle.lock_or_recover();
                    c.try_wait()
                };
                match result {
                    Ok(Some(status)) => {
                        // HS2-WDNJ0X: the process is gone, but its pipes may still hold
                        // output the readers have not appended. Publish completion only
                        // after they drain, so a finished run carries its full output.
                        if let Some(r) = runs.lock_or_recover().get_mut(&run_id) {
                            r.child = None;
                        }
                        let drain = await_readers(std::mem::take(&mut readers), OUTPUT_DRAIN_GRACE);
                        let changed = if let Some(r) = runs.lock_or_recover().get_mut(&run_id) {
                            if r.view.state == "running" {
                                r.view.state = "completed".into();
                            }
                            r.view.exit_code = status.code();
                            r.child = None;
                            r.drain = Some(drain);
                            Some(r.view.clone())
                        } else {
                            None
                        };
                        if let (Some(callback), Some(run)) = (&on_change, changed) {
                            callback(run);
                        }
                        break;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(20)),
                    Err(_) => {
                        let drain = await_readers(std::mem::take(&mut readers), OUTPUT_DRAIN_GRACE);
                        let changed = if let Some(r) = runs.lock_or_recover().get_mut(&run_id) {
                            // HS2-PAG7HG: one terminal state; a cancel that won keeps it.
                            if r.view.state == "running" {
                                r.view.state = "failed".into();
                            }
                            r.child = None;
                            r.drain = Some(drain);
                            Some(r.view.clone())
                        } else {
                            None
                        };
                        if let (Some(callback), Some(run)) = (&on_change, changed) {
                            callback(run);
                        }
                        break;
                    }
                }
            }
        });
        Ok(view)
    }
    /// Record that the client launched a shell command in a terminal or queued an AI command's
    /// ticket. The launch is complete once recorded and joins the bounded history (HS2-PWNPM2).
    pub fn record_launch_for(
        &self,
        project: &str,
        command_id: &str,
        launch: CommandLaunch,
    ) -> Result<CommandRun, String> {
        self.record_launch_with_failure_for(project, command_id, launch, None)
    }

    pub(crate) fn record_launch_with_failure_for(
        &self,
        project: &str,
        command_id: &str,
        launch: CommandLaunch,
        delivery_failure: Option<CommandDeliveryFailure>,
    ) -> Result<CommandRun, String> {
        let kind = self
            .definitions
            .lock_or_recover()
            .get(project)
            .and_then(|definitions| {
                definitions
                    .iter()
                    .find(|definition| definition.id == command_id)
            })
            .map(|definition| definition.kind)
            .ok_or_else(|| "unknown configured command".to_string())?;
        let expected = match kind {
            CommandKind::Shell => LaunchKind::Shell,
            CommandKind::Ai => LaunchKind::Ai,
            CommandKind::Program => {
                return Err("program commands record their own runs".to_string());
            }
        };
        if launch.kind != expected {
            return Err("launch kind does not match the command".to_string());
        }
        let view = CommandRun {
            id: ulid::Ulid::new().to_string(),
            command_id: command_id.into(),
            project: project.to_owned(),
            state: "completed".into(),
            exit_code: None,
            output: vec![],
            started_at: Timestamp::from_datetime(OffsetDateTime::now_utc()),
            launch: Some(launch),
            delivery_failure,
        };
        self.remember(LiveRun {
            view: view.clone(),
            child: None,
            next_seq: 0,
            drain: None,
        });
        Ok(view)
    }
    pub(crate) fn set_delivery_tool(&self, run_id: &str, tool: &str) {
        let view = {
            let mut runs = self.runs.lock_or_recover();
            let Some(run) = runs.get_mut(run_id) else {
                return;
            };
            let Some(launch) = &mut run.view.launch else {
                return;
            };
            launch.tool = Some(tool.to_owned());
            run.view.clone()
        };
        if let Some(callback) = &self.on_change {
            callback(view);
        }
    }

    /// An AI launch can already be recorded while its asynchronous turn is still running.
    pub(crate) fn set_delivery_failure(&self, run_id: &str, failure: CommandDeliveryFailure) {
        let view = {
            let mut runs = self.runs.lock_or_recover();
            let Some(run) = runs.get_mut(run_id) else {
                return;
            };
            run.view.delivery_failure = Some(failure);
            run.view.clone()
        };
        if let Some(callback) = &self.on_change {
            callback(view);
        }
    }

    /// Add a run to the newest end of the bounded history and announce it.
    /// HS2-PAG7HG: the cap bounds finished history only. A running run is never evicted,
    /// so it stays listed and cancellable however many runs start after it.
    fn remember(&self, run: LiveRun) {
        let view = run.view.clone();
        {
            // Lock order matches the list readers: `runs` before `order`.
            let mut runs = self.runs.lock_or_recover();
            let mut order = self.order.lock_or_recover();
            runs.insert(view.id.clone(), run);
            order.push_front(view.id.clone());
            let finished = |runs: &HashMap<String, LiveRun>, id: &String| {
                runs.get(id).is_none_or(|run| run.view.state != "running")
            };
            let mut finished_count = order.iter().filter(|id| finished(&runs, id)).count();
            while finished_count > HISTORY_CAP {
                let Some(position) = order.iter().rposition(|id| finished(&runs, id)) else {
                    break;
                };
                if let Some(old) = order.remove(position) {
                    runs.remove(&old);
                }
                finished_count -= 1;
            }
        }
        if let Some(callback) = &self.on_change {
            callback(view);
        }
    }
    fn read_lines(
        &self,
        id: String,
        stream: &str,
        reader: impl std::io::Read + Send + 'static,
    ) -> std::thread::JoinHandle<()> {
        let runs = self.runs.clone();
        let stream = stream.to_owned();
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                if let Some(r) = runs.lock_or_recover().get_mut(&id) {
                    r.next_seq += 1;
                    let seq = r.next_seq;
                    r.view.output.push(OutputLine {
                        seq,
                        stream: stream.clone(),
                        text: line,
                    });
                    if r.view.output.len() > OUTPUT_CAP {
                        r.view.output.remove(0);
                    }
                }
            }
        })
    }
    pub fn cancel(&self, id: &str) -> Result<CommandRun, CancelError> {
        self.cancel_for("", id)
    }
    /// Cancel a running run (HS2-PAG7HG). Only `running` moves to `cancelled`, exactly once:
    /// a run that already settled (completed, failed or cancelled) returns that view without
    /// a change event, a process that exited on its own is left for its waiter to settle,
    /// and an unknown, evicted or other-project id is [`CancelError::NotFound`].
    pub fn cancel_for(&self, project: &str, id: &str) -> Result<CommandRun, CancelError> {
        self.cancel_for_after_signal(project, id, |_| {})
    }

    fn cancel_for_after_signal(
        &self,
        project: &str,
        id: &str,
        after_signal: impl FnOnce(Option<&hotsheet_process_journal::TrackedChild>),
    ) -> Result<CommandRun, CancelError> {
        let child = {
            let runs = self.runs.lock_or_recover();
            let run = runs
                .get(id)
                .filter(|run| run.view.project == project)
                .ok_or(CancelError::NotFound)?;
            match (&run.child, run.view.state == "running") {
                (Some(child), true) => child.clone(),
                // Settled, or exited and still draining output: nothing left to kill.
                _ => return Ok(run.view.clone()),
            }
        };
        // The waiter polls this same child. Keep the guard through the state update so
        // it cannot reap a successfully cancelled child while the run is still running.
        let mut process = child.lock_or_recover();
        match process.try_wait() {
            Ok(Some(_)) => return self.view_for(project, id),
            Ok(None) => {}
            Err(error) => return Err(CancelError::Kill(error.to_string())),
        }
        let view = {
            let mut runs = self.runs.lock_or_recover();
            let run = runs
                .get_mut(id)
                .filter(|run| run.view.project == project)
                .ok_or(CancelError::NotFound)?;
            if run.view.state != "running" {
                // A concurrent cancel already settled it.
                return Ok(run.view.clone());
            }
            process
                .kill()
                .map_err(|error| CancelError::Kill(error.to_string()))?;
            after_signal(Some(&process));
            run.view.state = "cancelled".into();
            run.view.clone()
        };
        drop(process);
        if let Some(callback) = &self.on_change {
            callback(view.clone());
        }
        Ok(view)
    }
    fn view_for(&self, project: &str, id: &str) -> Result<CommandRun, CancelError> {
        self.runs
            .lock_or_recover()
            .get(id)
            .filter(|run| run.view.project == project)
            .map(|run| run.view.clone())
            .ok_or(CancelError::NotFound)
    }
}

/// Why a cancel request could not act (HS2-PAG7HG).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CancelError {
    /// No run with this id in this project's history: unknown, evicted, or another project's.
    NotFound,
    /// The process could not be signalled.
    Kill(String),
}

impl std::fmt::Display for CancelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("unknown command run"),
            Self::Kill(error) => write!(f, "could not cancel the run: {error}"),
        }
    }
}

impl std::error::Error for CancelError {}

fn execution(
    definition: &CommandDefinition,
    project_root: &std::path::Path,
) -> Result<(String, Vec<String>), String> {
    match definition.kind {
        CommandKind::Program => Ok((definition.program.clone(), definition.args.clone())),
        CommandKind::Shell => shell_execution(
            definition
                .command
                .as_deref()
                .ok_or_else(|| "shell command is missing command text".to_string())?,
        ),
        CommandKind::Ai => {
            let prompt = definition
                .prompt
                .as_deref()
                .ok_or_else(|| "AI command is missing a prompt".to_string())?;
            Ok((
                "hotsheet-cli".to_string(),
                vec![
                    "trigger".to_string(),
                    definition
                        .tool
                        .clone()
                        .unwrap_or_else(|| "claude".to_string()),
                    "--prompt".to_string(),
                    prompt.to_string(),
                    "--project".to_string(),
                    project_root.display().to_string(),
                ],
            ))
        }
    }
}

#[cfg(not(windows))]
fn shell_execution(command: &str) -> Result<(String, Vec<String>), String> {
    Ok((
        std::env::var("SHELL").unwrap_or_else(|_| "sh".to_string()),
        vec!["-lc".to_string(), command.to_string()],
    ))
}

#[cfg(windows)]
fn shell_execution(command: &str) -> Result<(String, Vec<String>), String> {
    Ok((
        std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string()),
        vec![
            "/D".to_string(),
            "/S".to_string(),
            "/C".to_string(),
            command.to_string(),
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs() -> Vec<CommandDefinition> {
        serde_json::from_str(
            r#"[{"id":"build","title":"Build","kind":"shell","command":"make"},{"id":"ai","title":"AI","kind":"ai","prompt":"Go"},{"id":"echo","title":"Echo","program":"unlaunched-fixture","args":[]}]"#,
        )
        .unwrap()
    }

    fn shell_launch() -> CommandLaunch {
        CommandLaunch {
            kind: LaunchKind::Shell,
            ticket_id: None,
            ticket_slug: None,
            tool: None,
            terminal_id: Some("t".into()),
            terminal_label: Some("Build".into()),
        }
    }

    #[test]
    fn launches_are_scoped_validated_and_bounded_like_runs() {
        let manager = CommandManager::new(PathBuf::from("/tmp"), defs());
        manager.replace_project("other", PathBuf::from("/tmp"), defs());
        let run = manager
            .record_launch_for("", "build", shell_launch())
            .unwrap();
        assert_eq!(run.state, "completed");
        assert_eq!(run.launch, Some(shell_launch()));
        // Project-scoped: the other project's history does not see it, and its own launch stays there.
        manager
            .record_launch_for("other", "build", shell_launch())
            .unwrap();
        assert_eq!(manager.list_for("").len(), 1);
        assert_eq!(manager.list_for("other").len(), 1);
        assert!(manager.get_for("other", &run.id, 0).is_none());
        assert_eq!(
            manager
                .record_launch_for("", "echo", shell_launch())
                .unwrap_err(),
            "program commands record their own runs"
        );
        assert_eq!(
            manager
                .record_launch_for("", "ai", shell_launch())
                .unwrap_err(),
            "launch kind does not match the command"
        );
        assert_eq!(
            manager
                .record_launch_for("", "missing", shell_launch())
                .unwrap_err(),
            "unknown configured command"
        );
        // Newest first, capped at the shared history size.
        for _ in 0..HISTORY_CAP + 5 {
            manager
                .record_launch_for("", "build", shell_launch())
                .unwrap();
        }
        let listed = manager.list_all();
        assert_eq!(listed.len(), HISTORY_CAP);
        assert!(listed.iter().all(|item| item.id != run.id));
    }

    #[test]
    fn ordered_writes_reject_repeats_and_older_sequences_per_project_and_session() {
        let manager = CommandManager::new(PathBuf::from("/tmp"), Vec::new());
        let mut writes = Vec::new();
        assert_eq!(
            manager.write_if_newer("a", Some(("editor", 2)), || {
                writes.push(2);
                Ok::<_, ()>(())
            }),
            Ok(Some(()))
        );
        assert_eq!(
            manager.write_if_newer("a", Some(("editor", 1)), || {
                writes.push(1);
                Ok::<_, ()>(())
            }),
            Ok(None)
        );
        assert_eq!(
            manager.write_if_newer("a", Some(("editor", 2)), || {
                writes.push(2);
                Ok::<_, ()>(())
            }),
            Ok(None)
        );
        assert_eq!(
            manager.write_if_newer("b", Some(("editor", 1)), || {
                writes.push(3);
                Ok::<_, ()>(())
            }),
            Ok(Some(()))
        );
        assert_eq!(
            manager.write_if_newer("a", Some(("other", 1)), || {
                writes.push(4);
                Ok::<_, ()>(())
            }),
            Ok(Some(()))
        );
        assert_eq!(
            manager.write_if_newer("a", Some(("editor", 3)), || Err::<(), _>("failed")),
            Err("failed")
        );
        assert_eq!(
            manager.write_if_newer("a", Some(("editor", 3)), || {
                writes.push(5);
                Ok::<_, ()>(())
            }),
            Ok(Some(()))
        );
        assert_eq!(writes, [2, 3, 4, 5]);
    }

    #[test]
    fn native_shell_and_ai_definitions_resolve_machine_details_only_at_runtime() {
        let shell: CommandDefinition = serde_json::from_value(serde_json::json!({
            "id":"lint","title":"Lint","kind":"shell","command":"npm run lint"
        }))
        .unwrap();
        let (shell_program, shell_args) =
            execution(&shell, std::path::Path::new("/code/project")).unwrap();
        assert!(!shell_program.is_empty());
        assert_eq!(shell_args.last().map(String::as_str), Some("npm run lint"));

        let ai: CommandDefinition = serde_json::from_value(serde_json::json!({
            "id":"review","title":"Review","kind":"ai","prompt":"Review the diff","tool":"codex"
        }))
        .unwrap();
        let (ai_program, ai_args) = execution(&ai, std::path::Path::new("/code/project")).unwrap();
        assert_eq!(ai_program, "hotsheet-cli");
        assert_eq!(
            ai_args,
            [
                "trigger",
                "codex",
                "--prompt",
                "Review the diff",
                "--project",
                "/code/project"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_definition_can_override_the_store_root_working_directory() {
        let store = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let manager = CommandManager::new(
            store.path().to_path_buf(),
            vec![CommandDefinition {
                id: "pwd".into(),
                title: "Working directory".into(),
                kind: CommandKind::Program,
                program: "/bin/pwd".into(),
                args: Vec::new(),
                cwd: Some(project.path().display().to_string()),
                group: None,
                confirmation: None,
                command: None,
                prompt: None,
                tool: None,
                model: None,
                effort: None,
                action: None,
                icon: None,
                color: None,
                show_when_scheduled: false,
                cleanup: Default::default(),
                cleanup_since: None,
            }],
        );
        let run = manager.start("pwd").unwrap();
        // HS2-Y0KGC1: wait for the published completion (output already drained) instead of
        // a 1 s polling budget that full-suite load can exhaust.
        let view = first_finished_view(&manager, &run.id);
        assert_eq!(view.state, "completed");
        assert_eq!(
            view.output.first().map(|line| line.text.clone()),
            Some(
                hotsheet_sync::paths::canonicalize(project.path())
                    .unwrap()
                    .display()
                    .to_string()
            )
        );
    }

    #[cfg(unix)]
    fn shell_program(id: &str, script: &str) -> CommandDefinition {
        CommandDefinition {
            id: id.into(),
            title: id.into(),
            kind: CommandKind::Program,
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            cwd: None,
            group: None,
            confirmation: None,
            command: None,
            prompt: None,
            tool: None,
            model: None,
            effort: None,
            action: None,
            icon: None,
            color: None,
            show_when_scheduled: false,
            cleanup: Default::default(),
            cleanup_since: None,
        }
    }

    /// Poll until the run publishes an exit code; return that first finished view.
    #[cfg(unix)]
    fn first_finished_view(manager: &CommandManager, id: &str) -> CommandRun {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let view = manager.get(id, 0).unwrap();
            if view.exit_code.is_some() {
                return view;
            }
            assert!(std::time::Instant::now() < deadline, "run never finished");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// HS2-WDNJ0X: the shell exits at once while a background writer still holds its
    /// stdout and prints after the exit. The old wait thread published `exit_code`
    /// before the reader appended that line, so a client saw a finished, empty run.
    #[cfg(unix)]
    #[test]
    fn hs2_wdnj0x_a_finished_run_already_carries_output_written_after_exit() {
        let store = tempfile::tempdir().unwrap();
        let manager = CommandManager::new(
            store.path().to_path_buf(),
            vec![shell_program(
                "late",
                "(sleep 0.3; echo late-line) & exit 0",
            )],
        );
        let run = manager.start("late").unwrap();
        let view = first_finished_view(&manager, &run.id);
        assert_eq!(view.exit_code, Some(0));
        assert_eq!(view.state, "completed");
        assert!(
            view.output.iter().any(|line| line.text == "late-line"),
            "finished run lacks its output: {:?}",
            view.output
        );
        // HS2-Y0KGC1: observe the completion cause itself. Total wall-clock time includes
        // spawn and scheduling delays that full-suite load stretches past the grace bound.
        assert_eq!(
            manager.drain_outcome(&run.id),
            Some(DrainOutcome::Eof),
            "completed by EOF, not by the grace bound"
        );
    }

    /// HS2-WDNJ0X: a descendant that keeps the pipe open cannot keep the run running
    /// forever; it completes after the bounded drain with the output already read.
    #[cfg(unix)]
    #[test]
    fn hs2_wdnj0x_a_held_pipe_still_completes_after_the_drain_bound() {
        let store = tempfile::tempdir().unwrap();
        let manager = CommandManager::new(
            store.path().to_path_buf(),
            // The held writer outlives any plausible scheduling delay, so the drain can only
            // end by the grace bound, never by EOF (HS2-Y0KGC1).
            vec![shell_program("held", "sleep 30 & echo early-line")],
        );
        let started = std::time::Instant::now();
        let run = manager.start("held").unwrap();
        let view = first_finished_view(&manager, &run.id);
        assert_eq!(view.exit_code, Some(0));
        assert!(view.output.iter().any(|line| line.text == "early-line"));
        // HS2-Y0KGC1: the run settled because the bound elapsed while the pipe was still
        // held, observed directly rather than as an upper wall-clock bound load can break.
        assert_eq!(
            manager.drain_outcome(&run.id),
            Some(DrainOutcome::GraceElapsed)
        );
        assert!(started.elapsed() >= OUTPUT_DRAIN_GRACE);
        // HS2-PAG7HG: cancelling a drained run reports its settled state unchanged.
        let settled = manager.cancel(&run.id).unwrap();
        assert_eq!(settled.state, "completed");
        assert_eq!(settled.exit_code, Some(0));
    }

    #[cfg(unix)]
    #[test]
    fn project_definitions_history_and_cancellation_are_isolated() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let manager = CommandManager::new(first.path().to_path_buf(), Vec::new());
        let command = CommandDefinition {
            id: "wait".into(),
            title: "Wait".into(),
            kind: CommandKind::Program,
            program: "/bin/sh".into(),
            args: vec!["-c".into(), "sleep 2".into()],
            cwd: None,
            group: None,
            confirmation: None,
            command: None,
            prompt: None,
            tool: None,
            model: None,
            effort: None,
            action: None,
            icon: None,
            color: None,
            show_when_scheduled: false,
            cleanup: Default::default(),
            cleanup_since: None,
        };
        manager.replace_project("first", first.path().to_path_buf(), vec![command]);
        manager.replace_project("second", second.path().to_path_buf(), Vec::new());

        let run = manager.start_for("first", "wait").unwrap();
        assert_eq!(manager.list_for("first").len(), 1);
        assert!(manager.list_for("second").is_empty());
        assert!(manager.get_for("second", &run.id, 0).is_none());
        assert_eq!(
            manager.cancel_for("second", &run.id).unwrap_err(),
            CancelError::NotFound
        );
        assert_eq!(
            manager.cancel_for("first", &run.id).unwrap().state,
            "cancelled"
        );
    }

    /// Each published change, and whether the run's exit waiter published it. The waiter
    /// is the only unnamed thread that publishes; tests and their helpers run on named ones.
    #[cfg(unix)]
    type Events = Arc<Mutex<Vec<(CommandRun, bool)>>>;

    /// A manager over `/bin/sh` programs that records every change event it publishes.
    #[cfg(unix)]
    fn recording_manager(
        root: &std::path::Path,
        programs: &[(&str, &str)],
    ) -> (CommandManager, Events) {
        let mut definitions = defs();
        definitions.extend(
            programs
                .iter()
                .map(|(id, script)| shell_program(id, script)),
        );
        let events: Events = Default::default();
        let sink = events.clone();
        let manager = CommandManager::new(root.to_path_buf(), definitions).with_on_change(
            Arc::new(move |run| {
                let from_waiter = std::thread::current().name().is_none();
                sink.lock_or_recover().push((run, from_waiter));
            }),
        );
        (manager, events)
    }

    #[cfg(unix)]
    fn named(name: &str) -> std::thread::Builder {
        std::thread::Builder::new().name(name.into())
    }

    /// Wait for the exit waiter's final publication for `id` and return that view. A
    /// killed process has no exit code, so this, not `exit_code`, marks a settled run.
    #[cfg(unix)]
    fn await_waiter(events: &Events, id: &str) -> CommandRun {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let published = events
                .lock_or_recover()
                .iter()
                .find(|(run, from_waiter)| *from_waiter && run.id == id)
                .map(|(run, _)| run.clone());
            if let Some(run) = published {
                return run;
            }
            assert!(std::time::Instant::now() < deadline, "run never settled");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// Change events a cancel request published for `id` (one per `running -> cancelled`).
    #[cfg(unix)]
    fn cancel_transitions(events: &Events, id: &str) -> usize {
        events
            .lock_or_recover()
            .iter()
            .filter(|(run, from_waiter)| !from_waiter && run.id == id && run.state == "cancelled")
            .count()
    }

    #[cfg(unix)]
    #[test]
    fn hs2_h4cxhv_successful_cancel_wins_before_the_waiter_reaps() {
        use std::os::unix::process::ExitStatusExt;

        let store = tempfile::tempdir().unwrap();
        let (manager, events) = recording_manager(store.path(), &[("wait", "exec sleep 30")]);
        let run = manager.start("wait").unwrap();
        let child = manager.runs.lock_or_recover()[&run.id]
            .child
            .as_ref()
            .unwrap()
            .clone();
        let pid = child.lock_or_recover().id();
        let mut signalled = false;
        let reply = manager
            .cancel_for_after_signal("", &run.id, |guarded_child| {
                signalled = true;
                if let Some(guarded_child) = guarded_child {
                    assert_eq!(guarded_child.id(), pid);
                } else {
                    // In the stock path the child guard has dropped. Force the real
                    // waiter to finish before the cancellation path can update the map.
                    await_waiter(&events, &run.id);
                }
            })
            .unwrap();
        let settled = await_waiter(&events, &run.id);
        let status = child.lock_or_recover().try_wait().unwrap().unwrap();
        assert!(
            signalled,
            "the cancellation must successfully signal the live child"
        );
        assert_eq!(
            status.signal(),
            Some(libc::SIGKILL),
            "the waiter must reap a killed child"
        );
        assert_eq!(
            reply.state, "cancelled",
            "successful kill with waiter state {}",
            settled.state
        );
        assert_eq!(settled.state, "cancelled");
        assert_eq!(cancel_transitions(&events, &run.id), 1);
        assert_eq!(manager.cancel(&run.id).unwrap().state, settled.state);
    }

    /// HS2-PAG7HG: a long-running run stays in history and cancellable however many runs
    /// finish after it; the cap still bounds finished history, and an evicted or unknown id
    /// is `NotFound` rather than a panic.
    #[cfg(unix)]
    #[test]
    fn hs2_pag7hg_running_runs_are_never_evicted_and_stay_cancellable() {
        let store = tempfile::tempdir().unwrap();
        let (manager, events) = recording_manager(store.path(), &[("wait", "sleep 30")]);
        let live = manager.start("wait").unwrap();
        let first_launch = manager
            .record_launch_for("", "build", shell_launch())
            .unwrap();
        for _ in 0..HISTORY_CAP + 5 {
            manager
                .record_launch_for("", "build", shell_launch())
                .unwrap();
        }
        let listed = manager.list_all();
        assert_eq!(listed.len(), HISTORY_CAP + 1, "cap + the running run");
        assert_eq!(listed.last().unwrap().id, live.id, "oldest, still listed");
        assert!(listed.iter().all(|run| run.id != first_launch.id));
        assert_eq!(
            manager.cancel(&first_launch.id).unwrap_err(),
            CancelError::NotFound
        );
        assert_eq!(
            manager.cancel("no-such-run").unwrap_err(),
            CancelError::NotFound
        );

        assert_eq!(manager.cancel(&live.id).unwrap().state, "cancelled");
        assert_eq!(await_waiter(&events, &live.id).state, "cancelled");
        // Settled now, it is the oldest finished run and the next run evicts it.
        manager
            .record_launch_for("", "build", shell_launch())
            .unwrap();
        assert_eq!(manager.list_all().len(), HISTORY_CAP);
        assert!(manager.get(&live.id, 0).is_none());
        assert_eq!(manager.cancel(&live.id).unwrap_err(), CancelError::NotFound);
    }

    /// HS2-PAG7HG: a cancel racing a burst of evicting launches neither panics nor loses
    /// the run before it settles.
    #[cfg(unix)]
    #[test]
    fn hs2_pag7hg_cancel_racing_eviction_settles_the_run() {
        let store = tempfile::tempdir().unwrap();
        let (manager, events) = recording_manager(store.path(), &[("wait", "sleep 30")]);
        let live = manager.start("wait").unwrap();
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let launcher = {
            let manager = manager.clone();
            let barrier = barrier.clone();
            named("launcher")
                .spawn(move || {
                    barrier.wait();
                    for _ in 0..HISTORY_CAP * 4 {
                        manager
                            .record_launch_for("", "build", shell_launch())
                            .unwrap();
                    }
                })
                .unwrap()
        };
        barrier.wait();
        assert_eq!(manager.cancel(&live.id).unwrap().state, "cancelled");
        launcher.join().unwrap();
        assert_eq!(cancel_transitions(&events, &live.id), 1);
        // Once cancelled it is finished history, so the burst may evict it; either way a
        // later cancel answers without panicking.
        match manager.cancel(&live.id) {
            Ok(view) => assert_eq!(view.state, "cancelled"),
            Err(error) => assert_eq!(error, CancelError::NotFound),
        }
    }

    /// HS2-PAG7HG: cancel is idempotent. The second and later cancels report the settled
    /// `cancelled` view, the transition fires one change event, and the waiter's exit never
    /// rewrites the terminal state.
    #[cfg(unix)]
    #[test]
    fn hs2_pag7hg_cancel_twice_transitions_once() {
        let store = tempfile::tempdir().unwrap();
        let (manager, events) = recording_manager(store.path(), &[("wait", "sleep 30")]);
        let run = manager.start("wait").unwrap();
        assert_eq!(manager.cancel(&run.id).unwrap().state, "cancelled");
        assert_eq!(manager.cancel(&run.id).unwrap().state, "cancelled");
        let settled = await_waiter(&events, &run.id);
        assert_eq!(settled.state, "cancelled");
        let after_exit = manager.cancel(&run.id).unwrap();
        assert_eq!(after_exit.state, "cancelled");
        assert_eq!(after_exit.exit_code, settled.exit_code);
        assert_eq!(cancel_transitions(&events, &run.id), 1);
    }

    /// HS2-PAG7HG: a cancel after natural exit returns the finished state; it neither
    /// relabels it `cancelled` nor publishes a change.
    #[cfg(unix)]
    #[test]
    fn hs2_pag7hg_cancel_after_exit_returns_the_finished_state() {
        let store = tempfile::tempdir().unwrap();
        let (manager, events) = recording_manager(store.path(), &[("fail", "exit 3")]);
        let run = manager.start("fail").unwrap();
        let finished = await_waiter(&events, &run.id);
        assert_eq!(
            (finished.state.as_str(), finished.exit_code),
            ("completed", Some(3))
        );
        let published = events.lock_or_recover().len();
        let cancelled = manager.cancel(&run.id).unwrap();
        assert_eq!(
            (cancelled.state.as_str(), cancelled.exit_code),
            ("completed", Some(3))
        );
        assert_eq!(events.lock_or_recover().len(), published);
    }

    /// HS2-PAG7HG: concurrent cancels racing a process that exits at once settle to exactly
    /// one terminal state. A cancel reports `cancelled` only when that is the terminal
    /// state, and the transition is published at most once.
    #[cfg(unix)]
    #[test]
    fn hs2_pag7hg_cancels_racing_exit_settle_to_one_terminal_state() {
        let store = tempfile::tempdir().unwrap();
        let (manager, events) = recording_manager(store.path(), &[("quick", "exit 0")]);
        for _ in 0..20 {
            let run = manager.start("quick").unwrap();
            let barrier = Arc::new(std::sync::Barrier::new(3));
            let cancels: Vec<_> = (0..3)
                .map(|_| {
                    let manager = manager.clone();
                    let barrier = barrier.clone();
                    let id = run.id.clone();
                    named("cancel")
                        .spawn(move || {
                            barrier.wait();
                            manager.cancel(&id).unwrap()
                        })
                        .unwrap()
                })
                .collect();
            let replies: Vec<CommandRun> = cancels.into_iter().map(|t| t.join().unwrap()).collect();
            let settled = await_waiter(&events, &run.id);
            assert!(
                ["completed", "cancelled"].contains(&settled.state.as_str()),
                "unexpected terminal state {}",
                settled.state
            );
            for reply in &replies {
                assert!(
                    ["running", settled.state.as_str()].contains(&reply.state.as_str()),
                    "a cancel reported {} for a run that settled {}",
                    reply.state,
                    settled.state
                );
            }
            assert_eq!(
                cancel_transitions(&events, &run.id),
                usize::from(settled.state == "cancelled")
            );
            // Settled for good: a later cancel and a later read agree with it.
            assert_eq!(manager.cancel(&run.id).unwrap().state, settled.state);
            assert_eq!(manager.get(&run.id, 0).unwrap().state, settled.state);
        }
    }

    /// HS2-PZRQC9: a configured command's journal record carries the hosting store's
    /// 16-hex project id for every checkout key, never the checkout id itself.
    #[cfg(unix)]
    #[test]
    fn hs2_pzrqc9_command_records_carry_the_store_project_id() {
        let store = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let manager = CommandManager::new(store.path().to_path_buf(), Vec::new());
        manager.replace_project("hotsheet2-1a2b3c4d", PathBuf::from("/tmp"), Vec::new());
        let expected = hotsheet_tls::project_id(store.path());
        assert_eq!(expected.len(), 16);
        let journal = hotsheet_process_journal::ProcessJournal::at(home.path());
        let context = manager.journal_context(journal.clone());
        assert_eq!(context.project_id.as_deref(), Some(expected.as_str()));
        context
            .status(std::process::Command::new("/bin/sh").args(["-c", "exit 0"]))
            .unwrap();
        let records = journal.list().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].project_id.as_deref(), Some(expected.as_str()));
        assert_eq!(
            records[0].purpose,
            hotsheet_process_journal::Purpose::ServerCommand
        );
    }
}
