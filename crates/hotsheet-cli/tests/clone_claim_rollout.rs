//! HS2-ATVEY9 headless E2E: the controlled two-clone validation of opting an existing,
//! unbound Git ticket store into a shared `git_ref` claim backend. Two clones of one bare
//! remote, each under its own machine home (its own host id), start unbound the way the
//! incident's homes did. One clone opts in with the idempotent CLI commands, the binding
//! reaches the other clone through an ordinary sync, and from then on the two homes cannot
//! both hold one ticket: a clone that has not pulled the holder's claim is refused, a release
//! hands over at once, a lapsed lease hands over and the old holder learns it, a claim held
//! before the opt-in keeps its holder, and a provisional offline claim settles against the
//! remote. Synthetic names only; the native credential store is denied.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use hotsheet_ticketing::gitref_cas::{GitRefCas, RefMarker, TICKET_REF_PREFIX};

fn cli(home: &Path, store: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(workspace_bin::path("hotsheet-cli"));
    command
        .arg("-C")
        .arg(store)
        .args(args)
        .env("HOTSHEET_HOME", home)
        .env("HOTSHEET_NATIVE_SECRETS", "deny")
        .env_remove("HOTSHEET_STORE")
        .env_remove("HOTSHEET_ACTOR_ROLE")
        .env_remove("HOTSHEET_ACTOR_ID")
        .env_remove("HOTSHEET_WORKER_ID")
        .current_dir(store)
        .stdin(Stdio::null());
    command
}

fn ok(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn refused(output: Output) -> String {
    assert!(
        !output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    String::from_utf8(output.stderr).unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let status = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn identity(dir: &Path, name: &str) {
    git(dir, &["config", "user.name", name]);
    git(
        dir,
        &["config", "user.email", &format!("{name}@example.invalid")],
    );
    git(dir, &["config", "maintenance.auto", "false"]);
}

struct Fleet {
    root: tempfile::TempDir,
    bare: PathBuf,
    home_a: PathBuf,
    home_b: PathBuf,
    a: PathBuf,
    b: PathBuf,
    slug: String,
}

impl Fleet {
    fn run(&self, on: Clone, args: &[&str]) -> Output {
        let (home, store) = self.clone_paths(on);
        cli(home, store, args).output().unwrap()
    }

    fn clone_paths(&self, on: Clone) -> (&Path, &Path) {
        match on {
            Clone::A => (&self.home_a, &self.a),
            Clone::B => (&self.home_b, &self.b),
        }
    }

    fn claim(&self, on: Clone, worker: &str) -> Output {
        self.run(on, &["claim", &self.slug, "--worker", worker])
    }

    fn renew(&self, on: Clone, worker: &str) -> Output {
        self.run(on, &["renew", &self.slug, "--worker", worker])
    }

    fn sync(&self, on: Clone) {
        ok(self.run(on, &["sync"]));
    }

    fn show(&self, on: Clone) -> String {
        ok(self.run(on, &["show", &self.slug]))
    }

    /// The idempotent headless opt-in: one project-scoped `git_ref` configuration and the
    /// store's identity bound to it. Returns the two JSON answers.
    fn opt_in(&self, on: Clone, offline: Option<&str>) -> (String, String) {
        let (_, store) = self.clone_paths(on);
        let project = store.to_str().unwrap();
        let mut add = vec![
            "resource",
            "backend",
            "add",
            "shared",
            "--kind",
            "git-ref",
            "--project",
            project,
        ];
        if let Some(policy) = offline {
            add.extend(["--offline", policy]);
        }
        let added = ok(self.run(on, &add));
        let bound = ok(self.run(
            on,
            &[
                "resource",
                "source",
                "bind",
                "--store",
                project,
                "--backend",
                "shared",
                "--project",
                project,
            ],
        ));
        (added, bound)
    }

    /// Both clones bound: `a` opts in and publishes, `b` pulls the binding.
    fn opted_in(&self, offline: Option<&str>) {
        self.opt_in(Clone::A, offline);
        self.sync(Clone::A);
        self.sync(Clone::B);
    }

    /// Stand in for the clock passing: rewrite the ticket's marker on the shared remote so
    /// its lease ended a minute ago (the holder's machine stopped renewing).
    /// The ticket claim markers on the shared remote.
    fn markers(&self) -> Vec<RefMarker> {
        GitRefCas::new(&self.a, "origin")
            .list(TICKET_REF_PREFIX)
            .unwrap()
            .into_iter()
            .map(|(_, marker)| marker)
            .collect()
    }

    fn lapse_marker(&self) {
        let cas = GitRefCas::new(&self.a, "origin");
        let markers = cas.list(TICKET_REF_PREFIX).unwrap();
        assert_eq!(markers.len(), 1, "{markers:?}");
        let (refname, marker) = &markers[0];
        let past = marker.acquired_at_ms.saturating_sub(60_000);
        assert!(cas.renew(refname, &marker.claim_id, past).unwrap().is_ok());
    }

    fn take_offline(&self, on: Clone) {
        let (_, store) = self.clone_paths(on);
        let gone = self.root.path().join("gone.git");
        git(
            store,
            &["remote", "set-url", "origin", gone.to_str().unwrap()],
        );
    }

    fn bring_online(&self, on: Clone) {
        let (_, store) = self.clone_paths(on);
        git(
            store,
            &["remote", "set-url", "origin", self.bare.to_str().unwrap()],
        );
    }
}

#[derive(Clone, Copy)]
enum Clone {
    A,
    B,
}

/// An unbound store on two machine homes, as before the rollout: `a` created and published
/// one ticket; `b` cloned it.
fn fleet() -> Fleet {
    let root = tempfile::tempdir().unwrap();
    let bare = root.path().join("store.git");
    let (a, b) = (root.path().join("a.hs2"), root.path().join("b.hs2"));
    let (home_a, home_b) = (root.path().join("home-a"), root.path().join("home-b"));
    git(
        root.path(),
        &[
            "init",
            "--quiet",
            "--bare",
            "-b",
            "main",
            bare.to_str().unwrap(),
        ],
    );
    git(&bare, &["config", "maintenance.auto", "false"]);
    std::fs::create_dir_all(&a).unwrap();
    ok(cli(&home_a, &a, &["init", "--prefix", "CL"])
        .output()
        .unwrap());
    identity(&a, "a");
    git(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
    let created = ok(
        cli(&home_a, &a, &["new", "--title", "synthetic shared ticket"])
            .output()
            .unwrap(),
    );
    let slug = created
        .split_whitespace()
        .find(|word| word.starts_with("CL-"))
        .expect("created slug")
        .to_owned();
    git(&a, &["add", "-A"]);
    git(&a, &["commit", "-q", "--allow-empty", "-m", "seed"]);
    // The isolated Git config may name the first branch `master`; the remote's is `main`.
    git(&a, &["branch", "-M", "main"]);
    git(&a, &["push", "-q", "-u", "origin", "main"]);
    git(
        root.path(),
        &["clone", "-q", bare.to_str().unwrap(), b.to_str().unwrap()],
    );
    identity(&b, "b");
    Fleet {
        root,
        bare,
        home_a,
        home_b,
        a,
        b,
        slug,
    }
}

fn change(json: &str) -> String {
    let value: serde_json::Value = serde_json::from_str(json).unwrap();
    value["change"].as_str().unwrap_or_default().to_owned()
}

#[test]
fn hs2_atvey9_the_opt_in_is_idempotent_and_reaches_an_existing_clone_by_sync() {
    let f = fleet();
    let (added, bound) = f.opt_in(Clone::A, None);
    assert_eq!(
        (change(&added), change(&bound)),
        ("created".into(), "created".into())
    );
    let (added, bound) = f.opt_in(Clone::A, None);
    assert_eq!(
        (change(&added), change(&bound)),
        ("unchanged".into(), "unchanged".into())
    );
    f.sync(Clone::A);
    f.sync(Clone::B);
    // The binding is committed in the store, so the other clone already has it.
    let (added, bound) = f.opt_in(Clone::B, None);
    assert_eq!(
        (change(&added), change(&bound)),
        ("unchanged".into(), "unchanged".into())
    );
    let listed = ok(f.run(
        Clone::B,
        &[
            "resource",
            "backend",
            "list",
            "--project",
            f.b.to_str().unwrap(),
        ],
    ));
    assert!(listed.contains("git_ref"), "{listed}");
}

/// The incident: the second home had not pulled the first home's claim. Bound, it is refused
/// at once instead of both homes holding live leases.
#[test]
fn hs2_atvey9_a_clone_that_has_not_pulled_the_holders_claim_is_refused() {
    let f = fleet();
    f.opted_in(None);
    ok(f.claim(Clone::A, "worker-a"));
    let message = refused(f.claim(Clone::B, "worker-b"));
    assert!(message.contains("is claimed by 'worker-a'"), "{message}");
    // The refused clone's ticket is repaired to name the holder, without a sync.
    let shown = f.show(Clone::B);
    assert!(shown.contains("claimed_by: worker-a"), "{shown}");
    // The holder works on undisturbed.
    ok(f.renew(Clone::A, "worker-a"));
}

#[test]
fn hs2_atvey9_a_release_hands_the_ticket_to_the_other_clone_at_once() {
    let f = fleet();
    f.opted_in(None);
    ok(f.claim(Clone::A, "worker-a"));
    ok(f.run(Clone::A, &["release", &f.slug, "--worker", "worker-a"]));
    // No sync: the remote marker, not the frontmatter, says the ticket is free.
    ok(f.claim(Clone::B, "worker-b"));
    let message = refused(f.claim(Clone::A, "worker-a"));
    assert!(message.contains("is claimed by 'worker-b'"), "{message}");
}

#[test]
fn hs2_atvey9_a_lapsed_lease_hands_over_and_the_old_holder_learns_it() {
    let f = fleet();
    f.opted_in(None);
    ok(f.claim(Clone::A, "worker-a"));
    f.lapse_marker();
    ok(f.claim(Clone::B, "worker-b"));
    let message = refused(f.renew(Clone::A, "worker-a"));
    assert!(message.contains("worker-b"), "{message}");
    let shown = f.show(Clone::A);
    assert!(shown.contains("claimed_by: worker-b"), "{shown}");
    ok(f.renew(Clone::B, "worker-b"));
}

/// Rollout with a live claim: a claim taken while the store was unbound has no marker on the
/// remote. The other clone, which pulled that claim with the binding, is still refused by it.
/// The holder's renew cannot tell that attempt from a shared claim whose marker went missing,
/// so it refuses (HS2-XKAMKG) and the documented rollout step applies: the holder releases
/// and claims again, which puts the claim on the remote.
#[test]
fn hs2_atvey9_a_claim_held_before_the_opt_in_is_reclaimed_through_the_backend() {
    let f = fleet();
    ok(f.claim(Clone::A, "worker-a"));
    f.sync(Clone::A);
    f.opted_in(None);
    let message = refused(f.claim(Clone::B, "worker-b"));
    assert!(message.contains("worker-a"), "{message}");
    assert!(f.markers().is_empty());
    let message = refused(f.renew(Clone::A, "worker-a"));
    assert!(
        message.contains("inspect the unverified shared claim"),
        "{message}"
    );
    ok(f.run(Clone::A, &["release", &f.slug, "--worker", "worker-a"]));
    ok(f.claim(Clone::A, "worker-a"));
    ok(f.renew(Clone::A, "worker-a"));
    let markers = f.markers();
    assert_eq!(markers.len(), 1, "{markers:?}");
    assert_eq!(markers[0].worker, "worker-a");
    let message = refused(f.claim(Clone::B, "worker-b"));
    assert!(message.contains("worker-a"), "{message}");
}

#[test]
fn hs2_atvey9_a_provisional_offline_claim_settles_against_the_remote() {
    let f = fleet();
    f.opted_in(Some("provisional"));
    f.take_offline(Clone::B);
    // Unreachable remote: the provisional policy grants a local claim.
    ok(f.claim(Clone::B, "worker-b"));
    // Meanwhile the reachable clone takes the backend claim.
    ok(f.claim(Clone::A, "worker-a"));
    f.bring_online(Clone::B);
    // Back online, the provisional claim settles: the remote holder wins.
    let message = refused(f.renew(Clone::B, "worker-b"));
    assert!(message.contains("worker-a"), "{message}");
    let shown = f.show(Clone::B);
    assert!(shown.contains("claimed_by: worker-a"), "{shown}");
}
