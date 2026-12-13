//! Keep Git's branch and symbolic HEAD locks through a checked working-tree move.

use super::{AttachmentRepairError, Result, object_id, unavailable};
use crate::git;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdout, Stdio};

pub(super) struct PreparedRefUpdate {
    child: Child,
    output: BufReader<ChildStdout>,
}

impl PreparedRefUpdate {
    pub(super) fn start(root: &Path, branch: &str, old: &str, new: &str) -> Result<Self> {
        if !object_id(old) || !object_id(new) {
            return unavailable(
                "The repair transaction did not have two exact Git object identities.",
            );
        }
        let mut child = git::spawn(
            git::command_in(root)
                .args([
                    "update-ref",
                    "-m",
                    "Adopt reviewed oversized attachment repair",
                    "--stdin",
                ])
                .env("LC_ALL", "C")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null()),
        )?;
        let Some(output) = child.stdout.take() else {
            let _ = child.kill(); // Stop the owned Git process when its output cannot be observed.
            let _ = child.wait(); // Reap the process without replacing the preparation failure.
            return unavailable("Could not observe the Git reference transaction.");
        };
        let mut transaction = Self {
            child,
            output: BufReader::new(output),
        };
        transaction.command(b"start\n", "start: ok\n")?;
        transaction.command(
            format!("update HEAD {new} {old}\nprepare\n").as_bytes(),
            "prepare: ok\n",
        )?;
        // Updating HEAD also locks its referent. Inspect the checked-out branch after
        // preparation, so even switching to another branch at the same tip is stale.
        if git::stdout_at(root, &["symbolic-ref", "-q", "HEAD"])
            .as_deref()
            .map(str::trim)
            != Some(branch)
        {
            return unavailable(
                "The checked-out branch changed after review. The branch was left in place.",
            );
        }
        Ok(transaction)
    }

    fn command(&mut self, input: &[u8], acknowledgement: &str) -> Result<()> {
        let stdin = self
            .child
            .stdin
            .as_mut()
            .ok_or(AttachmentRepairError::Unavailable(
                "The Git reference transaction closed before completion.",
            ))?;
        stdin.write_all(input)?;
        stdin.flush()?;
        let mut response = String::new();
        (&mut self.output).take(1000).read_line(&mut response)?;
        if response != acknowledgement {
            return unavailable(
                "Git refused the reviewed reference transaction. Recheck the branch and active Git locks.",
            );
        }
        Ok(())
    }

    pub(super) fn commit(mut self) -> Result<()> {
        self.command(b"commit\n", "commit: ok\n")?;
        self.child.stdin.take();
        if !self.child.wait()?.success() {
            return unavailable(
                "The result of the Git reference transaction could not be confirmed.",
            );
        }
        Ok(())
    }
}

impl Drop for PreparedRefUpdate {
    fn drop(&mut self) {
        // An open transaction automatically aborts when its input closes.
        self.child.stdin.take();
        let _ = self.child.wait(); // The abort exit status cannot change the prior transaction outcome.
    }
}
