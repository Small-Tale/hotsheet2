//! Review and commit only the project's portable agent guidance (HS2-Z752E8).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use hotsheet_ticketing::git;

use super::guidance_commit_safety::{credential, machine_path};

const SUBJECT: &str = "Commit reviewed agent guidance";
const MAX_GUIDANCE_BYTES: u64 = 1024 * 1024;

// Mutable tool settings and plugin implementations are outside the managed guidance set.
const GUIDANCE_PATHS: &[&str] = &[
    "AGENTS.md",
    "CLAUDE.md",
    ".agents/skills",
    ".claude/skills",
    ".claude/settings.local.json",
    ".hotsheet2/guidance-owner.json",
    ".hotsheet2/guidance-sources.json",
    ".mcp.json",
    ".mcp.local.json",
    ".rulesync",
    "guidance/ai-playbook.lock.json",
    "guidance/rulesync/project-selection.json",
    "plugins/claude/SKILL.md",
    "plugins/claude/instructions.md",
    "plugins/codex/SKILL.md",
    "plugins/codex/instructions.md",
    "plugins/shared/role-skills",
    "plugins/shared/requirements-documentation.md",
    "plugins/shared/testing-philosophy.md",
    "plugins/shared/ticket-driven-work.md",
    "plugins/shared/visual-qa.md",
];

struct Repository {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    index: PathBuf,
}

#[derive(PartialEq, Eq)]
enum Content {
    Staged { mode: String, object: String },
    Working { mode: String, bytes: Vec<u8> },
    Deleted,
}

#[derive(PartialEq, Eq)]
struct Change {
    path: String,
    content: std::result::Result<Content, &'static str>,
}

/// Git and hook diagnostics can echo a credential or a path. The feature only emits
/// its own bounded errors, never Git stdout/stderr from failures.
fn read_git(command: &mut Command, step: &'static str) -> Result<Vec<u8>> {
    git::run(command)
        .map(|output| output.stdout)
        .map_err(|_| anyhow!("could not {step}"))
}

fn write_git(command: &mut Command, input: &[u8], step: &'static str) -> Result<Vec<u8>> {
    git::run_with_stdin(command, input)
        .map(|output| output.stdout)
        .map_err(|_| anyhow!("could not {step}"))
}

fn decode(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(|_| anyhow!("guidance review requires UTF-8 Git paths"))
}

fn object_id(bytes: Vec<u8>) -> Result<String> {
    let text = decode(bytes)?;
    let value = text.trim_end_matches(['\r', '\n']);
    if !matches!(value.len(), 40 | 64) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        bail!("Git returned an invalid object id");
    }
    Ok(value.to_owned())
}

fn ordinary_mode(mode: &str) -> bool {
    matches!(mode, "100644" | "100755")
}

fn guidance_safe(bytes: &[u8]) -> std::result::Result<(), &'static str> {
    if bytes.len() as u64 > MAX_GUIDANCE_BYTES {
        return Err("guidance is larger than 1 MiB");
    }
    let text = std::str::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or("guidance is not UTF-8 text")?;
    if credential(text) {
        return Err("possible credential");
    }
    if machine_path(text) {
        return Err("machine-local path");
    }
    Ok(())
}

impl Repository {
    fn open(project: &Path) -> Result<Self> {
        let output = read_git(
            git::command_in(project).args([
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
                "--git-path",
                "index",
            ]),
            "locate the project Git worktree",
        )?;
        let paths = decode(output)?;
        let paths: Vec<_> = paths.lines().map(PathBuf::from).collect();
        let [root, git_dir, common_dir, index] = paths.as_slice() else {
            bail!("could not identify the Git worktree, common directory and index");
        };
        if !paths.iter().all(|path| path.is_absolute()) {
            bail!("Git did not return absolute worktree paths");
        }
        let root =
            hotsheet_sync::paths::canonicalize(root).context("could not open the worktree")?;
        if hotsheet_sync::paths::canonicalize(project)
            .context("could not open the requested project")?
            != root
        {
            bail!("select the repository root to review its managed guidance");
        }
        Ok(Self {
            root,
            git_dir: git_dir.clone(),
            common_dir: common_dir.clone(),
            index: index.clone(),
        })
    }

    fn git(&self) -> Command {
        let mut command = git::command_in(&self.root);
        command
            .arg("--literal-pathspecs")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
        command
    }

    fn staged(&self, path: &str) -> Result<Option<(String, String)>> {
        let output = read_git(
            self.git().args(["ls-files", "--stage", "-z", "--", path]),
            "inspect a managed index entry",
        )?;
        let text = decode(output)?;
        let mut records = text.split_terminator('\0');
        let Some(record) = records.next() else {
            return Ok(None);
        };
        let Some((header, name)) = record.split_once('\t') else {
            bail!("Git returned an invalid managed index entry");
        };
        let fields: Vec<_> = header.split(' ').collect();
        let [mode, object, "0"] = fields.as_slice() else {
            bail!("a managed index entry is unmerged or malformed");
        };
        if name != path || records.next().is_some() {
            bail!("Git returned an ambiguous managed index entry");
        }
        let object = object_id(object.as_bytes().to_vec())?;
        Ok(Some((mode.to_string(), object)))
    }

    fn working(&self, path: &str, file_mode: bool) -> std::result::Result<Content, &'static str> {
        let relative = Path::new(path);
        let target = self.root.join(relative);
        let resolved = hotsheet_sync::paths::canonicalize(&target)
            .map_err(|_| "cannot resolve the working file")?;
        let same_path = resolved == target;
        #[cfg(windows)]
        let same_path = same_path
            // A long child can retain a verbatim prefix while its checkout root is simplified.
            // Compare the exact relative suffix and canonical ancestor in that case.
            || (resolved.ends_with(relative)
                && resolved.ancestors().nth(relative.components().count()).is_some_and(|ancestor| {
                    hotsheet_sync::paths::canonicalize(ancestor)
                        .is_ok_and(|ancestor| ancestor == self.root)
                }));
        if !same_path {
            return Err("managed path is redirected or contains a symbolic link");
        }
        if !resolved
            .symlink_metadata()
            .map_err(|_| "cannot inspect the working file")?
            .is_file()
        {
            return Err("managed path is not a regular file");
        }
        let file = File::open(&resolved).map_err(|_| "cannot open the working file")?;
        let metadata = file
            .metadata()
            .map_err(|_| "cannot inspect the working file")?;
        if !metadata.is_file() {
            return Err("managed path is not a regular file");
        }
        let attributes = read_git(
            self.git().args([
                "check-attr",
                "-z",
                "filter",
                "working-tree-encoding",
                "--",
                path,
            ]),
            "inspect managed file attributes",
        )
        .map_err(|_| "cannot inspect the file's Git attributes")?;
        let fields: Vec<_> = attributes
            .strip_suffix(b"\0")
            .unwrap_or(&attributes)
            .split(|byte| *byte == 0)
            .collect();
        if fields.len() != 6
            || [fields[2], fields[5]]
                .iter()
                .any(|value| !matches!(*value, b"unspecified" | b"unset"))
        {
            return Err("managed file uses a Git filter or external encoding");
        }
        let mode = if file_mode {
            executable_mode(&metadata).to_string()
        } else {
            self.staged(path)
                .map_err(|_| "cannot inspect the managed index entry")?
                .map_or_else(|| "100644".to_string(), |(mode, _)| mode)
        };
        if !ordinary_mode(&mode) {
            return Err("managed path is not a regular Git file");
        }
        let mut bytes = Vec::new();
        file.take(MAX_GUIDANCE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read the working file")?;
        guidance_safe(&bytes)?;
        Ok(Content::Working { mode, bytes })
    }

    fn classify(
        &self,
        path: &str,
        status: &[u8],
        file_mode: bool,
    ) -> std::result::Result<Content, &'static str> {
        if local_only(path) {
            return Err("local-only configuration");
        }
        if credential(path) || machine_path(path) {
            return Err("unsafe content in path name");
        }
        match status {
            b" D" | b"D " => Ok(Content::Deleted),
            b"??" | b" A" | b" M" | b" T" => self.working(path, file_mode),
            b"A " | b"M " | b"T " => {
                let (mode, object) = self
                    .staged(path)
                    .map_err(|_| "cannot inspect the managed index entry")?
                    .ok_or("managed file disappeared from the index")?;
                if !ordinary_mode(&mode) {
                    return Err("managed path is not a regular Git file");
                }
                guidance_safe(&read_blob(|| self.git(), &object)?)?;
                Ok(Content::Staged { mode, object })
            }
            _ => Err("managed file has conflicting or partly staged changes"),
        }
    }

    fn review(&self) -> Result<Vec<Change>> {
        let statuses = read_git(
            self.git()
                .args([
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--no-renames",
                    "--untracked-files=all",
                    "--",
                ])
                .args(GUIDANCE_PATHS),
            "list managed guidance changes",
        )?;
        let statuses = decode(statuses)?;
        let mode = git::run(
            self.git()
                .args(["config", "--bool", "--get", "core.filemode"]),
        );
        let file_mode = mode.map_or(cfg!(unix), |output| output.stdout == b"true\n");
        let mut changes = Vec::new();
        for record in statuses.split_terminator('\0') {
            let Some(path) = record.get(3..) else {
                bail!("Git returned a malformed guidance status");
            };
            if path.is_empty() || record.as_bytes()[2] != b' ' {
                bail!("Git returned a malformed guidance status");
            }
            if !Path::new(path)
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
            {
                bail!("Git returned a managed path outside the worktree");
            }
            changes.push(Change {
                path: path.to_string(),
                content: self.classify(path, &record.as_bytes()[..2], file_mode),
            });
        }
        changes.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(changes)
    }

    fn head(&self) -> Result<(String, String)> {
        let branch = decode(read_git(
            self.git().args(["symbolic-ref", "--quiet", "HEAD"]),
            "identify the live branch for the guidance commit",
        )?)?;
        let branch = branch.trim_end_matches(['\r', '\n']);
        if !branch.starts_with("refs/heads/") {
            bail!("the guidance commit requires a named branch");
        }
        let tip = object_id(read_git(
            self.git().args(["rev-parse", "--verify", "HEAD"]),
            "read the branch tip; create the repository's first commit before applying guidance",
        )?)?;
        Ok((branch.to_owned(), tip))
    }

    fn check_operation(&self) -> Result<()> {
        for marker in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
        ] {
            if self
                .git_dir
                .join(marker)
                .try_exists()
                .context("could not inspect Git's operation state")?
            {
                bail!("finish the current Git operation before committing guidance");
            }
        }
        Ok(())
    }

    fn apply(&self, changes: &[Change]) -> Result<String> {
        self.check_operation()?;
        let (branch, tip) = self.head()?;
        let mut lock_path = self.index.clone().into_os_string();
        lock_path.push(".lock");
        let lock = IndexLock::acquire(PathBuf::from(lock_path))?;
        if (branch.clone(), tip.clone()) != self.head()? || self.review()? != changes {
            bail!("managed guidance or the Git branch changed during review");
        }
        self.check_operation()?;

        // Resolve hooks before detaching from the selected branch and worktree config.
        let hooks = decode(read_git(
            self.git()
                .args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"]),
            "resolve the live worktree's Git hooks",
        )?)?;
        let mut lines = hooks.lines();
        let hooks = lines
            .next()
            .filter(|path| Path::new(path).is_absolute() && lines.next().is_none())
            .ok_or_else(|| anyhow!("Git did not return one absolute hooks path"))?;
        let hooks = format!("core.hooksPath={hooks}");

        let scratch = tempfile::Builder::new()
            .prefix("hotsheet-guidance-")
            .tempdir_in(&self.git_dir)
            .context("could not create private guidance commit state")?;
        fs::write(
            scratch.path().join("commondir"),
            self.common_dir.to_string_lossy().as_bytes(),
        )
        .context("could not share the repository's Git objects and configuration")?;
        fs::write(scratch.path().join("HEAD"), format!("{tip}\n"))
            .context("could not pin the private commit's parent")?;

        let changes = self.index_changes(changes, &tip, scratch.path())?;
        let private_git = || {
            let mut command = self.git();
            command
                .args(["-c", &hooks])
                .env("GIT_DIR", scratch.path())
                .env("GIT_WORK_TREE", &self.root);
            command
        };
        read_git(
            private_git().args(["read-tree", &tip]),
            "seed the private Git index",
        )?;
        write_git(
            private_git().args(["update-index", "-z", "--index-info"]),
            &changes,
            "stage reviewed guidance",
        )?;
        let tree = object_id(read_git(
            private_git().arg("write-tree"),
            "pin the reviewed guidance tree",
        )?)?;
        read_git(
            private_git().args(["commit", "-m", SUBJECT]),
            "create the private guidance commit (or a Git hook refused it)",
        )?;

        let commit = object_id(read_git(
            private_git().args(["rev-parse", "HEAD"]),
            "read the private guidance commit",
        )?)?;
        let committed_tree = object_id(read_git(
            private_git().args(["rev-parse", "HEAD^{tree}"]),
            "verify the committed tree",
        )?)?;
        let parents = decode(read_git(
            private_git().args(["rev-list", "--parents", "-n", "1", "HEAD"]),
            "verify the commit parent",
        )?)?;
        if committed_tree != tree
            || parents.split_whitespace().collect::<Vec<_>>() != [commit.as_str(), tip.as_str()]
        {
            bail!("the private commit changed the reviewed guidance tree or parent");
        }
        let message = read_git(
            private_git().args(["log", "-1", "--format=%B", "HEAD"]),
            "verify the guidance commit message",
        )?;
        if message.split(|byte| *byte == b'\n').next() != Some(SUBJECT.as_bytes()) {
            bail!("a Git hook changed the dedicated guidance commit subject");
        }
        guidance_safe(&message).map_err(|reason| anyhow!("commit message: {reason}"))?;

        // Prepare the live index from its own original bytes so all other staged
        // entries survive. The lock blocks normal worktree switching and Git staging.
        let prepared = scratch.path().join("updated-live-index");
        fs::copy(&self.index, &prepared).context("could not preserve the live Git index")?;
        write_git(
            self.git().env("GIT_INDEX_FILE", &prepared).args([
                "update-index",
                "-z",
                "--index-info",
            ]),
            &changes,
            "reconcile only the approved entries in the live index",
        )?;
        let lock = lock.prepare(&prepared)?;
        self.check_operation()?;
        if (branch.clone(), tip.clone()) != self.head()? {
            bail!("the Git branch changed before the guidance commit could be installed");
        }
        read_git(
            self.git()
                .args(["update-ref", "-m", SUBJECT, &branch, &commit, &tip]),
            "advance the reviewed Git branch",
        )?;
        lock.install(&self.index)?;
        Ok(commit)
    }

    fn index_changes(&self, changes: &[Change], tip: &str, scratch: &Path) -> Result<Vec<u8>> {
        // Run Git's normal clean conversion on snapshots in a private object store.
        // Only the resulting checked bytes enter the project's object database.
        let objects = scratch.join("objects");
        fs::create_dir_all(objects.join("info")).context("could not create private Git objects")?;
        fs::write(
            objects.join("info/alternates"),
            format!("{}\n", self.common_dir.join("objects").display()),
        )
        .context("could not link private Git objects to the repository")?;
        let normalization_git = || {
            let mut command = self.git();
            command.env("GIT_OBJECT_DIRECTORY", &objects);
            command
        };
        let mut entries = Vec::new();
        for change in changes {
            let (mode, object) = match change
                .content
                .as_ref()
                .map_err(|reason| anyhow!("{reason}"))?
            {
                Content::Deleted => ("0".into(), "0".repeat(tip.len())),
                Content::Staged { mode, object } => (mode.clone(), object.clone()),
                Content::Working { mode, bytes } => {
                    let object = object_id(write_git(
                        normalization_git().args([
                            "hash-object",
                            "-w",
                            "--path",
                            &change.path,
                            "--stdin",
                        ]),
                        bytes,
                        "store a reviewed guidance snapshot",
                    )?)?;
                    let blob = read_blob(normalization_git, &object)
                        .map_err(|reason| anyhow!("{reason}"))?;
                    guidance_safe(&blob)
                        .map_err(|reason| anyhow!("normalized guidance: {reason}"))?;
                    let stored = object_id(write_git(
                        self.git().args(["hash-object", "-w", "--stdin"]),
                        &blob,
                        "store only the approved Git blob",
                    )?)?;
                    if stored != object {
                        bail!("the approved guidance blob changed identity");
                    }
                    (mode.clone(), object)
                }
            };
            entries.extend_from_slice(format!("{mode} {object}\t{}\0", change.path).as_bytes());
        }
        Ok(entries)
    }
}

fn read_blob(
    command: impl Fn() -> Command,
    object: &str,
) -> std::result::Result<Vec<u8>, &'static str> {
    let size = read_git(
        command().args(["cat-file", "-s", object]),
        "measure a guidance blob",
    )
    .ok()
    .and_then(|size| decode(size).ok())
    .and_then(|size| size.trim().parse::<u64>().ok())
    .ok_or("cannot measure the Git blob")?;
    if size > MAX_GUIDANCE_BYTES {
        return Err("guidance is larger than 1 MiB");
    }
    read_git(
        command().args(["cat-file", "blob", object]),
        "read a guidance blob",
    )
    .map_err(|_| "cannot read the Git blob")
}

#[cfg(unix)]
fn executable_mode(metadata: &fs::Metadata) -> &'static str {
    use std::os::unix::fs::PermissionsExt as _;
    if metadata.permissions().mode() & 0o100 == 0 {
        "100644"
    } else {
        "100755"
    }
}

#[cfg(not(unix))]
fn executable_mode(_: &fs::Metadata) -> &'static str {
    "100644"
}

fn local_only(path: &str) -> bool {
    path.rsplit('/').next().is_some_and(|name| {
        name.ends_with(".local.json") || name == ".env" || name.starts_with(".env.")
    })
}

struct IndexLock {
    path: PathBuf,
    file: Option<File>,
    retain: bool,
}

impl IndexLock {
    fn acquire(path: PathBuf) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .context("cannot acquire the live Git index lock")?;
        Ok(Self {
            path,
            file: Some(file),
            retain: false,
        })
    }

    fn prepare(mut self, prepared: &Path) -> Result<Self> {
        let mut source = File::open(prepared).context("could not open the prepared index")?;
        let mut lock = self.file.take().expect("new index lock");
        io::copy(&mut source, &mut lock).context("could not write the prepared index")?;
        lock.sync_all()
            .context("could not flush the prepared index")?;
        Ok(self)
    }

    fn install(mut self, index: &Path) -> Result<()> {
        // If replacement fails after the branch has advanced, retain the prepared
        // lock instead of discarding the only completed reconciliation.
        self.retain = true;
        hotsheet_sync::files::replace(&self.path, index)
            .context("guidance commit exists; the prepared Git index remains in index.lock")?;
        Ok(())
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        self.file.take();
        if !self.retain {
            // Best-effort cleanup in Drop; a failed removal leaves a lock for recovery.
            let _ = fs::remove_file(&self.path);
        }
    }
}

pub(super) fn run(project: &Path, apply: bool) -> Result<()> {
    let repository = Repository::open(project)?;
    let changes = repository.review()?;
    if changes.is_empty() {
        println!("No managed guidance changes");
        return Ok(());
    }
    let mut refused = false;
    for change in &changes {
        let path = if credential(&change.path) || machine_path(&change.path) {
            "<redacted managed path>".to_string()
        } else {
            format!("{:?}", change.path)
        };
        match change.content {
            Ok(_) => println!("Ready {path}"),
            Err(reason) => {
                refused = true;
                println!("Refused {path} ({reason})");
            }
        }
    }
    if refused {
        bail!("resolve refused guidance changes before committing");
    }
    if apply {
        let commit = repository.apply(&changes)?;
        println!("Committed {} guidance path(s) in {commit}", changes.len());
    }
    Ok(())
}

pub(super) fn project_supported(project: &Path) -> bool {
    Repository::open(project).is_ok()
}
