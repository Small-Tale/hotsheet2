//! Repository Status setup for a checkout that is not yet a Git repository (HS2-BHF2K5).
//!
//! The server's `POST /checkouts/{reference}/repository/init` and `/repository/remote`
//! routes and `hotsheet-cli checkout repository-init` share these functions, so the
//! graphical and headless paths apply the same checkout-root, idempotence and
//! existing-origin rules (docs/06 §6.10).

use std::path::Path;

use thiserror::Error;

use crate::repository_status::{self, RepositoryStatusError};

#[derive(Debug, Error)]
pub enum RepositorySetupError {
    #[error("the checkout is not a Git repository")]
    NotRepository,
    #[error("enter a valid Git remote URL")]
    InvalidRemote,
    #[error("origin is already configured as {0}; refusing to replace existing user configuration")]
    OriginAlreadyConfigured(String),
    #[error("could not run Git: {0}")]
    Io(#[from] std::io::Error),
    #[error("git {operation} failed: {detail}")]
    Git {
        operation: &'static str,
        detail: String,
    },
    #[error(transparent)]
    Status(#[from] RepositoryStatusError),
}

/// Whether `root` is inside a Git work tree. A folder that has never been initialized is
/// `false`; a damaged or unreadable repository is an error, not a fresh folder.
pub fn is_repository(root: &Path) -> Result<bool, RepositorySetupError> {
    match repository_status::snapshot(root) {
        Ok(_) => Ok(true),
        Err(RepositoryStatusError::NotRepository) => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Run `git init` at exactly `root` when it is not already inside a work tree. Returns
/// whether a repository was created. Existing files stay untracked: nothing is staged,
/// committed, or pushed, and a repeat is a no-op.
pub fn initialize(root: &Path) -> Result<bool, RepositorySetupError> {
    if is_repository(root)? {
        return Ok(false);
    }
    checked_git(root, &["init", "--quiet"], "init")?;
    if !is_repository(root)? {
        return Err(RepositorySetupError::NotRepository);
    }
    Ok(true)
}

/// The outcome of [`configure_origin`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OriginOutcome {
    /// `origin` was added with the requested URL.
    Added,
    /// `origin` already had exactly the requested URL; nothing changed.
    Unchanged,
}

/// The trimmed remote URL, or [`RepositorySetupError::InvalidRemote`] for a value that is
/// empty, could be read as a Git option, or spans lines.
pub fn validate_remote(remote: &str) -> Result<&str, RepositorySetupError> {
    let remote = remote.trim();
    if remote.is_empty() || remote.starts_with('-') || remote.contains(['\r', '\n']) {
        return Err(RepositorySetupError::InvalidRemote);
    }
    Ok(remote)
}

/// The configured `origin` URL, if any.
pub fn origin_url(root: &Path) -> Result<Option<String>, RepositorySetupError> {
    let remotes = checked_git(root, &["remote"], "remote list")?;
    if !remotes.lines().any(|name| name.trim() == "origin") {
        return Ok(None);
    }
    let current = checked_git(root, &["remote", "get-url", "origin"], "remote lookup")?;
    Ok(Some(current.trim().to_owned()))
}

/// Add a provider-neutral `origin` without replacing user configuration or publishing
/// project contents. The same URL again is a no-op; a different existing `origin` is
/// refused. Publishing needs an explicit user-owned commit and stays outside this step.
pub fn configure_origin(root: &Path, remote: &str) -> Result<OriginOutcome, RepositorySetupError> {
    let remote = validate_remote(remote)?;
    if !is_repository(root)? {
        return Err(RepositorySetupError::NotRepository);
    }
    match origin_url(root)? {
        Some(current) if current == remote => Ok(OriginOutcome::Unchanged),
        Some(current) => Err(RepositorySetupError::OriginAlreadyConfigured(current)),
        None => {
            checked_git(
                root,
                &["remote", "add", "origin", remote],
                "remote add origin",
            )?;
            Ok(OriginOutcome::Added)
        }
    }
}

fn checked_git(
    root: &Path,
    args: &[&str],
    operation: &'static str,
) -> Result<String, RepositorySetupError> {
    // HS2-BZD7Q4: run through the shared error-preserving helper; a spawn failure keeps its
    // io error, and a non-zero exit keeps the whole output for the message below.
    let output = match crate::git::run_at(root, args) {
        Ok(output) => output,
        Err(crate::git::GitError::Spawn { source, .. }) => return Err(source.into()),
        Err(crate::git::GitError::Exit { output, .. }) => output,
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        return Err(RepositorySetupError::Git {
            operation,
            detail: if stderr.is_empty() {
                if stdout.is_empty() {
                    format!("Git exited with {}", output.status)
                } else {
                    stdout
                }
            } else {
                stderr
            },
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) -> String {
        crate::git::stdout_at(root, args)
            .unwrap_or_default()
            .trim()
            .to_owned()
    }

    #[test]
    fn hs2_bhf2k5_initializes_idempotently_without_committing_files() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("project.txt"), "project\n").unwrap();

        assert!(!is_repository(root.path()).unwrap());
        assert!(initialize(root.path()).unwrap());
        assert!(!initialize(root.path()).unwrap(), "a repeat is a no-op");
        assert!(root.path().join(".git").is_dir());
        let status = repository_status::snapshot(root.path()).unwrap();
        assert_eq!(status.untracked, 1);
        assert!(git(root.path(), &["rev-parse", "--verify", "-q", "HEAD"]).is_empty());
    }

    #[test]
    fn hs2_bhf2k5_configures_origin_idempotently_and_refuses_a_replacement() {
        let root = tempfile::tempdir().unwrap();
        let first = "git@example.com:team/project.git";
        assert!(matches!(
            configure_origin(root.path(), first),
            Err(RepositorySetupError::NotRepository)
        ));
        initialize(root.path()).unwrap();

        assert_eq!(origin_url(root.path()).unwrap(), None);
        assert_eq!(
            configure_origin(root.path(), first).unwrap(),
            OriginOutcome::Added
        );
        assert_eq!(
            configure_origin(root.path(), &format!("  {first} ")).unwrap(),
            OriginOutcome::Unchanged
        );
        assert!(matches!(
            configure_origin(root.path(), "git@example.com:other/project.git"),
            Err(RepositorySetupError::OriginAlreadyConfigured(current)) if current == first
        ));
        assert_eq!(origin_url(root.path()).unwrap().as_deref(), Some(first));
    }

    #[test]
    fn hs2_bhf2k5_rejects_unsafe_remotes_before_changing_configuration() {
        let root = tempfile::tempdir().unwrap();
        initialize(root.path()).unwrap();
        for remote in ["", "  ", "--upload-pack=bad", "good\nbad", "good\rbad"] {
            assert!(matches!(
                configure_origin(root.path(), remote),
                Err(RepositorySetupError::InvalidRemote)
            ));
        }
        assert!(git(root.path(), &["remote"]).is_empty());
    }
}
