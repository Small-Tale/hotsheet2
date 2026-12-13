//! Real disposable code repositories for the headless guidance commit.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use hotsheet_ticketing::git;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

struct Repository {
    temp: tempfile::TempDir,
    config: PathBuf,
}

impl Repository {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("synthetic-empty-gitconfig");
        fs::write(&config, b"").unwrap();
        let repo = Self { temp, config };
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        repo.git(&["config", "--local", "user.name", "Synthetic Guidance Test"]);
        repo.git(&[
            "config",
            "--local",
            "user.email",
            "guidance-fixture@example.invalid",
        ]);
        repo.write("README.md", b"synthetic base\n");
        repo.git(&["add", "README.md"]);
        repo.git(&["commit", "--quiet", "-m", "Synthetic initial data"]);
        repo
    }

    fn root(&self) -> &Path {
        self.temp.path()
    }

    fn isolated(&self, command: &mut Command) {
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.config)
            .env_remove("HOTSHEET_SERVER")
            .env_remove("HOTSHEET_SECRET")
            .env_remove("HOTSHEET_STORE")
            .env("HOTSHEET_HOME", self.root().join("fixture-home"))
            .env("HOTSHEET_NATIVE_SECRETS", "deny");
    }

    fn git(&self, args: &[&str]) -> String {
        self.git_at(self.root(), args)
    }

    fn git_at(&self, directory: &Path, args: &[&str]) -> String {
        let mut command = git::command_in(directory);
        self.isolated(&mut command);
        let result = git::run(command.args(args)).unwrap();
        String::from_utf8(result.stdout).unwrap()
    }

    fn guidance(&self, args: &[&str]) -> Output {
        self.guidance_at(self.root(), args)
    }

    fn guidance_at(&self, project: &Path, args: &[&str]) -> Output {
        let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
        self.isolated(&mut command);
        // A caller started under another repository's hook must not inherit that index.
        command
            .env("GIT_INDEX_FILE", self.root().join("another-index"))
            .args(["guidance", "--project"])
            .arg(project)
            .arg("commit")
            .args(args)
            .output()
            .unwrap()
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        let file = self.root().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, bytes).unwrap();
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    fn index(&self) -> Vec<u8> {
        fs::read(self.root().join(".git/index")).unwrap()
    }
}

#[test]
fn hs2_z752e8_never_uses_an_enclosing_repository_or_the_primary_worktree_index() {
    let repo = Repository::new();
    let linked_root = tempfile::tempdir().unwrap();
    let linked = linked_root.path().join("linked");
    repo.git(&[
        "worktree",
        "add",
        "--quiet",
        "-b",
        "guidance-test",
        linked.to_str().unwrap(),
    ]);
    let scope = linked.join("nested");
    fs::create_dir(&scope).unwrap();
    fs::write(
        linked.join("AGENTS.md"),
        b"Reviews belong to the linked project.\n",
    )
    .unwrap();
    let before = repo.head();
    let index = repo.index();

    let nested = repo.guidance_at(&scope, &["--apply"]);
    assert!(!nested.status.success());
    assert!(report(&nested).contains("select the repository root"));
    assert_eq!(repo.git_at(&linked, &["rev-parse", "HEAD"]), before);

    let applied = repo.guidance_at(&linked, &["--apply"]);
    assert!(applied.status.success(), "{}", report(&applied));
    assert_eq!(
        repo.git_at(&linked, &["show", "HEAD:AGENTS.md"]),
        "Reviews belong to the linked project.\n"
    );
    assert_eq!(repo.head(), before);
    assert_eq!(repo.index(), index);
}

#[cfg(unix)]
#[test]
fn hs2_z752e8_refuses_a_managed_file_redirected_outside_its_worktree() {
    let repo = Repository::new();
    let outside = tempfile::tempdir().unwrap();
    let external = outside.path().join("outside-guidance.md");
    fs::write(&external, b"Synthetic unrelated guidance.\n").unwrap();
    std::os::unix::fs::symlink(&external, repo.root().join("AGENTS.md")).unwrap();
    let old_head = repo.head();
    let old_index = repo.index();

    let result = repo.guidance(&["--apply"]);
    assert!(!result.status.success());
    assert!(report(&result).contains("managed path is redirected or contains a symbolic link"));
    assert_eq!(repo.head(), old_head);
    assert_eq!(repo.index(), old_index);
    assert_eq!(
        fs::read(&external).unwrap(),
        b"Synthetic unrelated guidance.\n"
    );
}

fn report(output: &Output) -> String {
    String::from_utf8([output.stdout.as_slice(), output.stderr.as_slice()].concat()).unwrap()
}

#[test]
fn hs2_z752e8_commits_only_reviewed_files_and_preserves_the_unrelated_index_entry() {
    let repo = Repository::new();
    let initial = repo.head();
    repo.write("README.md", b"synthetic staged README change\n");
    repo.git(&["add", "README.md"]);
    repo.write("README.md", b"later unstaged README change\n");
    let readme_entry = repo.git(&["ls-files", "--stage", "--", "README.md"]);
    let readme_blob = repo.git(&["show", ":README.md"]);
    repo.write("AGENTS.md", b"Follow the reviewed project guidance.\n");
    repo.write(
        ".claude/skills/with spaces/SKILL.md",
        b"# Synthetic reusable skill\n",
    );
    repo.git(&["add", ".claude/skills/with spaces/SKILL.md"]);
    repo.write(".mcp.json", br#"{"env":{"TOKEN":"${WORKSPACE_TOKEN}"}}"#);
    let index_before_review = repo.index();

    let review = repo.guidance(&[]);
    assert!(review.status.success(), "{}", report(&review));
    assert!(report(&review).contains("Ready \"AGENTS.md\""));
    assert!(report(&review).contains("Ready \".claude/skills/with spaces/SKILL.md\""));
    assert!(report(&review).contains("Ready \".mcp.json\""));
    assert!(!report(&review).contains("README.md"));
    assert_eq!(repo.head(), initial);
    assert_eq!(repo.index(), index_before_review);

    let applied = repo.guidance(&["--apply"]);
    assert!(applied.status.success(), "{}", report(&applied));
    assert!(report(&applied).contains("Committed 3 guidance path(s)"));
    let after = repo.head();
    assert_ne!(after, initial);
    assert_eq!(repo.git(&["rev-parse", "HEAD^"]), initial);
    assert_eq!(
        repo.git(&["diff-tree", "--no-commit-id", "-r", "--name-only", "HEAD"]),
        ".claude/skills/with spaces/SKILL.md\n.mcp.json\nAGENTS.md\n",
    );
    assert_eq!(
        repo.git(&["ls-files", "--stage", "--", "README.md"]),
        readme_entry
    );
    assert_eq!(repo.git(&["show", ":README.md"]), readme_blob);
    assert_eq!(
        fs::read(repo.root().join("README.md")).unwrap(),
        b"later unstaged README change\n",
    );
    let second = repo.guidance(&["--apply"]);
    assert!(second.status.success(), "{}", report(&second));
    assert!(report(&second).contains("No managed guidance changes"));
    assert_eq!(repo.head(), after);
}

#[test]
fn hs2_z752e8_uses_normal_git_clean_conversion_and_commits_deletions() {
    let repo = Repository::new();
    repo.git(&["config", "--local", "core.autocrlf", "true"]);
    repo.write("CLAUDE.md", b"@AGENTS.md\r\n");
    let result = repo.guidance(&["--apply"]);
    assert!(result.status.success(), "{}", report(&result));
    assert_eq!(repo.git(&["show", "HEAD:CLAUDE.md"]), "@AGENTS.md\n");
    assert!(report(&repo.guidance(&[])).contains("No managed guidance changes"));

    fs::remove_file(repo.root().join("CLAUDE.md")).unwrap();
    repo.git(&["add", "-u", "--", "CLAUDE.md"]);
    let result = repo.guidance(&["--apply"]);
    assert!(result.status.success(), "{}", report(&result));
    assert_eq!(
        repo.git(&["diff-tree", "--no-commit-id", "-r", "--name-status", "HEAD"]),
        "D\tCLAUDE.md\n",
    );
    assert!(report(&repo.guidance(&[])).contains("No managed guidance changes"));
}

#[test]
fn hs2_z752e8_refuses_credentials_and_machine_paths_without_echoing_them() {
    let repo = Repository::new();
    let initial = repo.head();
    let index = repo.index();
    let credential = ["synthetic", "Only", "Value", "974"].concat();
    let account = ["Fixture", "DoNotEcho"].concat();
    let machine_path = format!("/Users/{account}/test");
    repo.write("CLAUDE.md", b"@AGENTS.md\n");
    repo.write(
        "AGENTS.md",
        format!("Read notes in {machine_path}.\n").as_bytes(),
    );
    repo.write(
        ".mcp.json",
        format!(r#"{{"env":{{"SERVICE_API_KEY":"{credential}"}}}}"#).as_bytes(),
    );
    for args in [&["--check"][..], &["--apply"][..]] {
        let result = repo.guidance(args);
        assert!(!result.status.success());
        let output = report(&result);
        assert!(output.contains("Refused \".mcp.json\" (possible credential)"));
        assert!(output.contains("Refused \"AGENTS.md\" (machine-local path)"));
        assert!(output.contains("Ready \"CLAUDE.md\""));
        assert!(!output.contains(&credential));
        assert!(!output.contains(&machine_path));
        assert_eq!(repo.head(), initial);
        assert_eq!(repo.index(), index);
    }
}

#[test]
fn hs2_z752e8_refuses_partly_staged_guidance_local_configuration_and_held_index_lock() {
    let repo = Repository::new();
    repo.write("AGENTS.md", b"Staged guidance.\n");
    repo.git(&["add", "AGENTS.md"]);
    repo.write("AGENTS.md", b"A later working draft.\n");
    repo.write(".claude/settings.local.json", b"{}\n");
    repo.git(&["add", "-f", "--", ".claude/settings.local.json"]);
    let original = repo.head();
    let index = repo.index();

    let result = repo.guidance(&["--apply"]);
    assert!(!result.status.success());
    let output = report(&result);
    assert!(
        output.contains(
            "Refused \"AGENTS.md\" (managed file has conflicting or partly staged changes)"
        )
    );
    assert!(output.contains("Refused \".claude/settings.local.json\" (local-only configuration)"));
    assert_eq!(repo.head(), original);
    assert_eq!(repo.index(), index);

    fs::remove_file(repo.root().join(".claude/settings.local.json")).unwrap();
    repo.git(&["reset", "--", ".claude/settings.local.json"]);
    repo.write("AGENTS.md", b"Staged guidance.\n");
    let index = repo.index();
    let other_writer = repo.root().join(".git/index.lock");
    fs::write(&other_writer, b"synthetic other Git writer").unwrap();
    let result = repo.guidance(&["--apply"]);
    assert!(!result.status.success());
    assert!(report(&result).contains("cannot acquire the live Git index lock"));
    assert_eq!(
        fs::read(&other_writer).unwrap(),
        b"synthetic other Git writer"
    );
    assert_eq!(repo.head(), original);
    assert_eq!(repo.index(), index);
}

#[cfg(unix)]
#[test]
fn hs2_z752e8_runs_ordinary_hooks_and_rejects_their_unreviewed_tree() {
    use std::os::unix::fs::PermissionsExt as _;

    let repo = Repository::new();
    repo.write("AGENTS.md", b"Portable agent guidance.\n");
    repo.write("unrelated.txt", b"Synthetic unrelated file.\n");
    repo.git(&["add", "unrelated.txt"]);
    let before = repo.head();
    let index = repo.index();
    let pre_commit = repo.root().join(".git/hooks/pre-commit");
    for (script, expected) in [
        ("exit 1\n", "create the private guidance commit"),
        (
            "git add -- README.md\n",
            "changed the reviewed guidance tree or parent",
        ),
    ] {
        let hook =
            format!("#!/bin/sh\nset -eu\ngit diff --cached --name-only > hook-observed\n{script}",);
        fs::write(&pre_commit, hook).unwrap();
        fs::set_permissions(&pre_commit, fs::Permissions::from_mode(0o755)).unwrap();
        repo.write("README.md", b"Working README changed by the caller.\n");
        let result = repo.guidance(&["--apply"]);
        assert!(!result.status.success());
        assert!(report(&result).contains(expected), "{}", report(&result));
        assert_eq!(
            fs::read(repo.root().join("hook-observed")).unwrap(),
            b"AGENTS.md\n"
        );
        assert_eq!(repo.head(), before);
        assert_eq!(repo.index(), index);
        assert!(!repo.root().join(".git/index.lock").exists());
    }
    fs::remove_file(pre_commit).unwrap();
    let message_hook = repo.root().join(".git/hooks/commit-msg");
    fs::write(
        &message_hook,
        "#!/bin/sh\nprintf 'Another subject\\n' > \"$1\"\n",
    )
    .unwrap();
    fs::set_permissions(&message_hook, fs::Permissions::from_mode(0o755)).unwrap();
    let result = repo.guidance(&["--apply"]);
    assert!(!result.status.success());
    assert!(report(&result).contains("changed the dedicated guidance commit subject"));
    assert_eq!(repo.head(), before);
    assert_eq!(repo.index(), index);
}

#[cfg(unix)]
#[test]
fn hs2_z752e8_honors_hooks_configured_only_for_the_selected_worktree() {
    use std::os::unix::fs::PermissionsExt as _;

    let repo = Repository::new();
    repo.git(&["config", "extensions.worktreeConfig", "true"]);
    let linked_root = tempfile::tempdir().unwrap();
    let linked = linked_root.path().join("linked");
    repo.git(&[
        "worktree",
        "add",
        "--quiet",
        "-b",
        "guidance-hook-test",
        linked.to_str().unwrap(),
    ]);
    repo.git_at(
        &linked,
        &["config", "--worktree", "core.hooksPath", "test hooks"],
    );
    let hooks = linked.join("test hooks");
    fs::create_dir(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    fs::write(
        &hook,
        b"#!/bin/sh\nprintf 'veto\n' > hook-observed\nexit 1\n",
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    fs::write(linked.join("AGENTS.md"), b"Portable linked guidance.\n").unwrap();
    let before = repo.git_at(&linked, &["rev-parse", "HEAD"]);

    let result = repo.guidance_at(&linked, &["--apply"]);
    assert!(!result.status.success());
    assert!(report(&result).contains("create the private guidance commit"));
    assert_eq!(fs::read(linked.join("hook-observed")).unwrap(), b"veto\n");
    assert_eq!(repo.git_at(&linked, &["rev-parse", "HEAD"]), before);

    fs::remove_file(hook).unwrap();
    let applied = repo.guidance_at(&linked, &["--apply"]);
    assert!(applied.status.success(), "{}", report(&applied));
    assert_eq!(
        repo.git_at(&linked, &["show", "HEAD:AGENTS.md"]),
        "Portable linked guidance.\n"
    );
    assert_eq!(repo.head(), before);
}

#[cfg(unix)]
#[test]
fn hs2_z752e8_does_not_replace_a_branch_that_advances_during_review() {
    use std::os::unix::fs::PermissionsExt as _;

    let repo = Repository::new();
    let before = repo.head();
    let tree = repo.git(&["rev-parse", "HEAD^{tree}"]);
    let concurrent = repo.git(&[
        "commit-tree",
        tree.trim(),
        "-p",
        before.trim(),
        "-m",
        "Another writer",
    ]);
    let index = repo.index();
    repo.write("AGENTS.md", b"Candidate guidance.\n");
    let hook = repo.root().join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        format!(
            "#!/bin/sh\ngit update-ref refs/heads/main {} {}\n",
            concurrent.trim(),
            before.trim()
        ),
    )
    .unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let result = repo.guidance(&["--apply"]);
    assert!(!result.status.success());
    assert!(report(&result).contains("the Git branch changed"));
    assert_eq!(repo.head(), concurrent);
    assert_eq!(repo.index(), index);
}
