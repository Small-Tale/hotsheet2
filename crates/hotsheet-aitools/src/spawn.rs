//! The **spawn-per-run** drive shape (`docs/13` §13.1, the Codex `exec` /
//! Antigravity `--print` column): each turn spawns a one-shot process; done = the
//! process exits. The simplest shape, and the one that proves the interface isn't
//! Claude-shaped.

use std::path::Path;

use crate::drive::{
    DoneReason, Drive, DriveCtx, DriveError, DriveInfo, Target, Transport, TurnHandle,
};
use crate::model_catalog::{CommandModelCatalog, RuntimeModelCatalogSource};
use crate::ports::{SpawnSpec, SpawnedProcess};

/// How a spawn-shape tool turns a prompt into a command. Data-driven — later sourced
/// from a plugin manifest's launch command.
#[derive(Debug, Clone)]
pub struct SpawnConfig {
    pub program: String,
    /// Fixed args before the content (e.g. `["exec"]` for `codex exec`). Under
    /// [`ContentMode::Flag`] the last one is the flag that takes the prompt (agy `--print`).
    pub args: Vec<String>,
    /// How the prompt content reaches the tool.
    pub content: ContentMode,
    /// Whether the tool can be interrupted mid-turn.
    pub interrupt: bool,
    /// If set, and the `Target` carries a session id, inject `<flag> <id>` to **resume
    /// the same conversation** rather than start a fresh one (agy `--conversation`). The
    /// best a spawn tool can do for continuity without a daemon (`docs/13` §13.0).
    pub resume_flag: Option<String>,
    pub model_flag: Option<String>,
    pub effort_flag: Option<String>,
    pub model_catalog: Option<CommandModelCatalog>,
    /// The prefix of the tool's structured failure line on stderr (agy `AGY_ERROR: `,
    /// HS2-86MK1Y). When set, a failed turn reads that line's typed members
    /// ([`crate::structured_failure`]) into its [`DoneReason`].
    pub error_line: Option<String>,
}

/// Where the prompt goes in the spawned command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContentMode {
    /// Appended as the final positional argument.
    Arg,
    /// Piped to the child's stdin.
    Stdin,
    /// The value of the last fixed argument, written last as one `<flag>=<prompt>` word
    /// (HS2-EX0RKJ). agy 1.5.10's `--print` takes the next word as its prompt, so
    /// `agy --print --model m <prompt>` read `--model` as the prompt and exited 2. Attached,
    /// the prompt can never swallow a resume, model or effort flag, and a prompt that
    /// begins with `-` stays a value.
    Flag,
}

/// A spawn-per-run drive.
pub struct SpawnDrive {
    cfg: SpawnConfig,
}

impl SpawnDrive {
    pub fn new(cfg: SpawnConfig) -> Self {
        Self { cfg }
    }

    /// A `codex exec <prompt>` drive (the spawn *fallback*; Codex's real drive is the
    /// app-server — see `AppServerDrive`).
    pub fn codex() -> Self {
        Self::new(SpawnConfig {
            program: "codex".into(),
            args: vec!["exec".into()],
            content: ContentMode::Arg,
            interrupt: true,
            resume_flag: None,
            model_flag: None,
            effort_flag: None,
            model_catalog: None,
            error_line: None,
        })
    }

    /// An `agy … --print=<prompt>` drive with `--conversation <id>` resume — the best a
    /// no-daemon tool can do (`docs/13` §13.0). Mirrors `plugins/antigravity/manifest.toml`.
    pub fn agy() -> Self {
        Self::new(SpawnConfig {
            program: "agy".into(),
            args: vec!["--print".into()],
            content: ContentMode::Flag,
            interrupt: true,
            resume_flag: Some("--conversation".into()),
            model_flag: Some("--model".into()),
            effort_flag: Some("--effort".into()),
            model_catalog: Some(
                CommandModelCatalog::new(
                    "agy".into(),
                    vec!["models".into()],
                    vec!["low".into(), "medium".into(), "high".into()],
                    Some("medium".into()),
                )
                .with_identity_policy(Some("native-default-install".into())),
            ),
            error_line: Some("AGY_ERROR: ".into()),
        })
    }

    /// The exact command this drive would run for `content`, resuming `resume` if the
    /// config declares a resume flag (§13.7 asserts this).
    pub fn spec(&self, content: &str, cwd: &Path, resume: Option<&str>) -> SpawnSpec {
        self.spec_with_options(content, cwd, resume, None, None)
    }

    fn spec_with_options(
        &self,
        content: &str,
        cwd: &Path,
        resume: Option<&str>,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> SpawnSpec {
        let mut args = self.cfg.args.clone();
        // HS2-EX0RKJ: the flag that takes the prompt goes last, after every per-turn flag.
        let content_flag = match self.cfg.content {
            ContentMode::Flag => args.pop(),
            ContentMode::Arg | ContentMode::Stdin => None,
        };
        // Resume an existing conversation when both a flag and a session id are present.
        if let (Some(flag), Some(id)) = (&self.cfg.resume_flag, resume) {
            args.push(flag.clone());
            args.push(id.to_string());
        }
        for (flag, value) in [
            (self.cfg.model_flag.as_deref(), model),
            (self.cfg.effort_flag.as_deref(), effort),
        ] {
            if let (Some(flag), Some(value)) = (flag, value) {
                args.push(flag.to_string());
                args.push(value.to_string());
            }
        }
        let stdin = match self.cfg.content {
            ContentMode::Arg => {
                args.push(content.to_string());
                None
            }
            ContentMode::Stdin => Some(content.to_string()),
            ContentMode::Flag => {
                // A declaration with no fixed args has no flag: the prompt stays positional.
                args.push(match content_flag {
                    Some(flag) => format!("{flag}={content}"),
                    None => content.to_string(),
                });
                None
            }
        };
        SpawnSpec {
            program: self.cfg.program.clone(),
            args,
            cwd: cwd.to_path_buf(),
            stdin,
            env: Vec::new(),
            stderr_tail: self.cfg.error_line.is_some(),
        }
    }
}

impl Drive for SpawnDrive {
    fn info(&self) -> DriveInfo {
        DriveInfo {
            transport: Transport::Spawn,
        }
    }

    fn supports_interrupt(&self) -> bool {
        self.cfg.interrupt
    }

    fn model_catalog(&self) -> Option<&dyn RuntimeModelCatalogSource> {
        self.cfg
            .model_catalog
            .as_ref()
            .map(|catalog| catalog as &dyn RuntimeModelCatalogSource)
    }

    fn run(
        &self,
        target: &Target,
        content: &str,
        ctx: &DriveCtx,
    ) -> Result<Box<dyn TurnHandle>, DriveError> {
        let mut spec = self.spec_with_options(
            content,
            &ctx.cwd,
            target.0.as_deref(),
            ctx.model.as_deref(),
            ctx.effort.as_deref(),
        );
        // Thread the host's env (HS2-103 safety PATH shim + any --env pairs) into the
        // spawned process — the stream transports get theirs at spawn time (HS2-0TWTZ4).
        spec.env = ctx.env.clone();
        let proc = ctx
            .spawner
            .spawn(&spec)
            .map_err(|source| DriveError::Spawn {
                program: spec.program.clone(),
                source,
            })?;
        Ok(Box::new(SpawnTurnHandle {
            proc,
            can_interrupt: self.cfg.interrupt,
            error_line: self.cfg.error_line.clone(),
            done: None,
        }))
    }
}

/// Observes one spawned turn: busy = the process is alive; done = its exit code.
struct SpawnTurnHandle {
    proc: Box<dyn SpawnedProcess>,
    can_interrupt: bool,
    error_line: Option<String>,
    done: Option<DoneReason>,
}

impl SpawnTurnHandle {
    /// A failed turn, typed by the tool's structured failure line when it declares one
    /// and wrote one (HS2-86MK1Y). Without a line it is the bare exit status, as before.
    fn failed(&mut self, exit_code: i32) -> DoneReason {
        let failure = self
            .error_line
            .as_deref()
            .and_then(|prefix| crate::structured_failure::parse(&self.proc.stderr_tail()?, prefix));
        DoneReason::Failed {
            exit_code,
            message: failure.as_ref().and_then(|failure| failure.message.clone()),
            error_type: failure.and_then(|failure| failure.error_type.map(str::to_owned)),
            provider_limit: None,
        }
    }
}

impl TurnHandle for SpawnTurnHandle {
    fn is_busy(&mut self) -> bool {
        self.done.is_none() && self.proc.is_running()
    }

    fn wait(&mut self) -> DoneReason {
        if let Some(d) = &self.done {
            return d.clone();
        }
        let reason = match self.proc.wait() {
            0 => DoneReason::Completed,
            code => self.failed(code),
        };
        self.done = Some(reason.clone());
        reason
    }

    fn interrupt(&mut self) -> bool {
        if self.can_interrupt && self.done.is_none() {
            self.proc.kill();
            self.done = Some(DoneReason::Interrupted);
            true
        } else {
            false
        }
    }
}
