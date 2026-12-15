//! HS2-M5JYV8: the actual migration lock helper owns locks until stdin EOF.

#[path = "../../test-support/coverage_profile.rs"]
mod coverage_profile;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use predicates::prelude::*;

const WAIT_LIMIT: Duration = Duration::from_secs(30);

fn lock_command(root: &Path, paths: &[&Path]) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-migrate"));
    command
        .current_dir(root)
        .env("HOTSHEET_HOME", root)
        .env(
            coverage_profile::ENV,
            coverage_profile::child_path(root.join("migration-lock-%p-%m.profraw")),
        )
        .arg("--hold-job-lock")
        .args(paths)
        .stdin(Stdio::null());
    command
}

struct LockOwner(Child);

impl LockOwner {
    fn start(root: &Path, path: &Path) -> Self {
        let mut owner = Self(
            lock_command(root, &[path])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut stdout = BufReader::new(owner.0.stdout.take().unwrap());
        let (ready, acquired) = mpsc::sync_channel(1);
        let reader = thread::spawn(move || {
            let mut line = String::new();
            let readiness = stdout.read_line(&mut line).map(|_| line);
            drop(ready.send(readiness));
        });
        let line = acquired
            .recv_timeout(WAIT_LIMIT)
            .expect("migration lock owner did not report readiness")
            .unwrap();
        reader.join().unwrap();
        assert_eq!(line, "locked\n");
        owner
    }

    fn release_by_eof(mut self) {
        drop(self.0.stdin.take());
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                assert!(
                    status.success(),
                    "migration lock owner exited with {status}"
                );
                return;
            }
            assert!(
                Instant::now() < deadline,
                "migration lock owner ignored EOF"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for LockOwner {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            // Reap the synthetic owner even if the readiness or EOF assertion fails.
            drop(self.0.kill());
            drop(self.0.wait());
        }
    }
}

#[test]
fn hs2_m5jyv8_contended_second_lock_releases_only_the_contenders_first_lock() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path();
    let checkout = root.join("checkout.lock");
    let store = root.join("store.lock");
    std::fs::write(&checkout, b"existing checkout lockfile").unwrap();
    std::fs::write(&store, b"existing store lockfile").unwrap();

    let owner = LockOwner::start(root, &store);
    let probe = |paths: &[&Path]| {
        let mut command = assert_cmd::Command::from_std(lock_command(root, paths));
        command.timeout(WAIT_LIMIT).assert()
    };

    probe(&[&checkout, &store])
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "Migration repository is already owned",
        ));
    probe(&[&checkout]).success().stdout("locked\n");
    probe(&[&store])
        .failure()
        .stdout(predicate::str::is_empty())
        .stderr(predicate::str::contains(
            "Migration repository is already owned",
        ));

    owner.release_by_eof();
    probe(&[&checkout, &store]).success().stdout("locked\n");
    assert_eq!(
        std::fs::read(checkout).unwrap(),
        b"existing checkout lockfile"
    );
    assert_eq!(std::fs::read(store).unwrap(), b"existing store lockfile");
}
