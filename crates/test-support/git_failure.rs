//! HS2-1M55MT: what a test fixture reports when a `git` command it runs fails.
//!
//! A loaded gate saw a fixture's `git init` fail to copy the template's `info/exclude`
//! (HS2-6WW0JV), and the panic kept only part of git's message. The report here keeps
//! everything a recurrence needs to name its cause:
//!
//! - the arguments and the working directory;
//! - whether that directory and its `.git` still existed afterwards;
//! - the exit status and git's complete stdout and stderr, whose `die_errno` lines carry the
//!   operating system's reason;
//! - for a command that could not start at all, the I/O error kind and `errno`;
//! - the temp directory the process uses.
//!
//! Include with `#[path = "../../test-support/git_failure.rs"] mod git_failure;`.

use std::path::Path;
use std::process::Output;

/// The panic text for `git <args>` run in `cwd`, given what running it returned.
pub fn describe(args: &[&str], cwd: &Path, result: &std::io::Result<Output>) -> String {
    let mut report = format!(
        "git {args:?} failed in {} (directory exists: {}, .git exists: {}; temp dir: {})",
        cwd.display(),
        cwd.is_dir(),
        cwd.join(".git").exists(),
        std::env::temp_dir().display(),
    );
    match result {
        Ok(output) => {
            report.push_str(&format!(
                "\nstatus: {}\nstderr:\n{}\nstdout:\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr),
                String::from_utf8_lossy(&output.stdout),
            ));
        }
        Err(error) => {
            report.push_str(&format!(
                "\ncould not run git: {error} (kind: {:?}, errno: {:?})",
                error.kind(),
                error.raw_os_error(),
            ));
        }
    }
    report
}

/// Panic with [`describe`] unless `result` is a successful run; return its output otherwise.
pub fn expect_success(args: &[&str], cwd: &Path, result: std::io::Result<Output>) -> Output {
    match result {
        Ok(output) if output.status.success() => output,
        other => panic!("{}", describe(args, cwd, &other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-1M55MT: a failed run keeps git's whole stderr, its status and the directory state;
    /// a run that could not start keeps the error kind and errno.
    #[test]
    fn hs2_1m55mt_the_report_keeps_stderr_status_errno_and_context() {
        let dir = tempfile::tempdir().unwrap();
        let failed = hotsheet_ticketing::git::command()
            .args(["definitely-not-a-git-command"])
            .current_dir(dir.path())
            .output();
        let report = describe(&["definitely-not-a-git-command"], dir.path(), &failed);
        assert!(report.contains("definitely-not-a-git-command"), "{report}");
        assert!(report.contains("directory exists: true"), "{report}");
        assert!(report.contains(".git exists: false"), "{report}");
        // HS2-0KW12M: the status is the platform's own rendering (`exit status: 1` on Unix,
        // `exit code: 1` on Windows) of git's exit code 1.
        let status = failed.as_ref().unwrap().status;
        assert_eq!(status.code(), Some(1), "{report}");
        assert!(report.contains(&format!("status: {status}\n")), "{report}");
        #[cfg(unix)]
        assert!(report.contains("status: exit status: 1"), "{report}");
        // git's own complaint, verbatim, reaches the report.
        let stderr = String::from_utf8_lossy(&failed.as_ref().unwrap().stderr).into_owned();
        assert!(!stderr.trim().is_empty());
        assert!(report.contains(stderr.trim()), "{report}");

        let missing = dir.path().join("gone");
        let unstartable = hotsheet_ticketing::git::command()
            .arg("status")
            .current_dir(&missing)
            .output();
        let report = describe(&["status"], &missing, &unstartable);
        assert!(report.contains("directory exists: false"), "{report}");
        // The operating system's reason reaches the report on every platform; Windows names
        // a missing working directory with its own error code (HS2-0KW12M).
        let error = unstartable
            .as_ref()
            .expect_err("git cannot start in a missing directory");
        assert!(error.raw_os_error().is_some(), "{report}");
        assert!(
            report.contains(&format!(
                "(kind: {:?}, errno: {:?})",
                error.kind(),
                error.raw_os_error()
            )),
            "{report}"
        );
        #[cfg(unix)]
        {
            assert!(report.contains("kind: NotFound"), "{report}");
            assert!(report.contains("errno: Some(2)"), "{report}");
        }

        let ok = hotsheet_ticketing::git::command()
            .arg("--version")
            .current_dir(dir.path())
            .output();
        assert!(
            expect_success(&["--version"], dir.path(), ok)
                .status
                .success()
        );
    }
}
