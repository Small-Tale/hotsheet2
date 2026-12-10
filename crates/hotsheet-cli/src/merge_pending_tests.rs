//! Transition coverage for `merge-pending/<SLUG>` pruning over a temp repo with a bare
//! remote (HS2-ZTG8FD): merged, cherry-picked, partial, open, unknown, malformed, rerun.
//! HS2-R91GM7 adds the named integration rules, including patches changed in cherry-pick.

use super::*;
use std::collections::BTreeMap;

fn run(dir: &Path, args: &[&str]) -> String {
    let output = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

struct Fixture {
    _root: tempfile::TempDir,
    clone: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let remote = root.path().join("remote.git");
        let clone = root.path().join("clone");
        std::fs::create_dir(&remote).unwrap();
        run(&remote, &["init", "--quiet", "--bare"]);
        run(
            root.path(),
            &["clone", "--quiet", remote.to_str().unwrap(), "clone"],
        );
        let fixture = Self { _root: root, clone };
        fixture.commit("base.txt", "base");
        run(&fixture.clone, &["push", "--quiet", "origin", "HEAD:main"]);
        fixture
    }

    fn commit(&self, file: &str, text: &str) -> String {
        self.commit_as(file, text, file)
    }

    fn commit_as(&self, file: &str, text: &str, message: &str) -> String {
        std::fs::write(self.clone.join(file), text).unwrap();
        run(&self.clone, &["add", file]);
        run(&self.clone, &["commit", "--quiet", "-m", message]);
        run(&self.clone, &["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// Create `merge-pending/<name>` from main with one commit per file and push it.
    fn pending(&self, name: &str, files: &[&str]) -> Vec<String> {
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", name, "origin/main"],
        );
        let commits = files.iter().map(|file| self.commit(file, file)).collect();
        run(
            &self.clone,
            &[
                "push",
                "--quiet",
                "origin",
                &format!("HEAD:refs/heads/{PREFIX}{name}"),
            ],
        );
        commits
    }

    /// Create `merge-pending/<name>` from main with one `(file, subject)` commit each.
    fn pending_as(&self, name: &str, commits: &[(&str, &str)]) -> Vec<String> {
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", name, "origin/main"],
        );
        let shas = commits
            .iter()
            .map(|(file, subject)| self.commit_as(file, &format!("{file} branch\n"), subject))
            .collect();
        run(
            &self.clone,
            &[
                "push",
                "--quiet",
                "origin",
                &format!("HEAD:refs/heads/{PREFIX}{name}"),
            ],
        );
        shas
    }

    /// Ship `(file, subject)` commits whose content differs from the branch's, as a
    /// cherry-pick whose patch changed while resolving a conflict (new patch-id).
    fn ship_modified(&self, commits: &[(&str, &str)]) {
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", "ship", "origin/main"],
        );
        for (file, subject) in commits {
            self.commit_as(file, &format!("{file} resolved\n"), subject);
        }
        run(&self.clone, &["push", "--quiet", "origin", "HEAD:main"]);
    }

    /// Put `commits` on the shipping branch by cherry-pick (new SHAs, same patches).
    fn ship_by_cherry_pick(&self, commits: &[String]) {
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", "ship", "origin/main"],
        );
        for commit in commits {
            run(&self.clone, &["cherry-pick", commit]);
        }
        run(&self.clone, &["push", "--quiet", "origin", "HEAD:main"]);
    }

    /// Fast-forward-free merge of a pending branch into the shipping branch.
    fn ship_by_merge(&self, name: &str) {
        run(&self.clone, &["fetch", "--quiet", "origin"]);
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", "ship", "origin/main"],
        );
        run(
            &self.clone,
            &[
                "merge",
                "--quiet",
                "--no-ff",
                "-m",
                "merge",
                &format!("origin/{PREFIX}{name}"),
            ],
        );
        run(&self.clone, &["push", "--quiet", "origin", "HEAD:main"]);
    }

    fn remote_branches(&self) -> Vec<String> {
        run(
            &self.clone,
            &["ls-remote", "--heads", "origin", "merge-pending/*"],
        )
        .lines()
        .filter_map(|line| line.split('\t').nth(1))
        .map(|name| name.trim_start_matches("refs/heads/").to_owned())
        .collect()
    }

    fn prune(&self, apply: bool, statuses: &BTreeMap<&str, Status>) -> PruneReport {
        let options = PruneOptions {
            project: self.clone.clone(),
            remote: "origin".into(),
            shipping: None,
            apply,
            fetch: true,
        };
        prune(&options, &|slug| Ok(statuses.get(slug).copied())).unwrap()
    }
}

fn verdict<'a>(report: &'a PruneReport, branch: &str) -> &'a BranchVerdict {
    report
        .branches
        .iter()
        .find(|verdict| verdict.branch == format!("{PREFIX}{branch}"))
        .unwrap_or_else(|| panic!("no verdict for {branch}: {report:#?}"))
}

#[test]
fn hs2_ztg8fd_parses_slug_label_and_rejects_malformed_names() {
    assert_eq!(
        parse_slug("merge-pending/HS2-FZAE4Y").as_deref(),
        Some("HS2-FZAE4Y")
    );
    assert_eq!(
        parse_slug("merge-pending/HS2-FZAE4Y-batch-2").as_deref(),
        Some("HS2-FZAE4Y")
    );
    assert_eq!(parse_slug("merge-pending/HS-12").as_deref(), Some("HS-12"));
    for malformed in [
        "merge-pending/",
        "merge-pending/batch-2",
        "merge-pending/hs2-fzae4y",
        "merge-pending/HS2",
        "merge-pending/HS2-",
        "merge-pending/2HS-ABC",
        "merge-pending/HS2-FZAE4Y-",
        "merge-pending/HS2-FZAE4Y-a/b",
        "merge-pending/HS2-FZ/AE",
        "feature/HS2-FZAE4Y",
    ] {
        assert_eq!(parse_slug(malformed), None, "{malformed}");
    }
}

#[test]
fn hs2_ztg8fd_prunes_only_integrated_branches_of_closed_tickets_and_is_idempotent() {
    let fixture = Fixture::new();
    fixture.pending("HS-MERGED", &["merged.txt"]);
    let picked = fixture.pending("HS-PICKED-batch-2", &["picked-a.txt", "picked-b.txt"]);
    let partial = fixture.pending("HS-PARTIAL", &["partial-a.txt", "partial-b.txt"]);
    fixture.pending("HS-OPEN", &["open.txt"]);
    fixture.pending("HS-UNKNOWN", &["unknown.txt"]);
    fixture.pending("batch-2", &["malformed.txt"]);
    fixture.pending("HS-MOVED", &["moved.txt"]);
    fixture.ship_by_merge("HS-MERGED");
    fixture.ship_by_cherry_pick(&picked);
    fixture.ship_by_cherry_pick(&partial[..1]);
    fixture.ship_by_merge("HS-OPEN");
    fixture.ship_by_merge("HS-MOVED");
    let statuses = BTreeMap::from([
        ("HS-MERGED", Status::Completed),
        ("HS-PICKED", Status::Verified),
        ("HS-PARTIAL", Status::Completed),
        ("HS-OPEN", Status::Started),
        ("HS-MOVED", Status::Moved),
    ]);

    let dry = fixture.prune(false, &statuses);
    assert_eq!(dry.shipping, "origin/main");
    assert_eq!(dry.fetch_error, None);
    let expect = |report: &PruneReport, branch, action, reason, unintegrated| {
        let verdict = verdict(report, branch);
        assert_eq!(
            (verdict.action, verdict.reason, verdict.unintegrated),
            (action, reason, unintegrated),
            "{branch}"
        );
    };
    expect(&dry, "HS-MERGED", Action::WouldDelete, None, 0);
    expect(&dry, "HS-PICKED-batch-2", Action::WouldDelete, None, 0);
    expect(
        &dry,
        "HS-PARTIAL",
        Action::Kept,
        Some(KeepReason::UnintegratedCommits),
        1,
    );
    expect(
        &dry,
        "HS-OPEN",
        Action::Kept,
        Some(KeepReason::TicketOpen),
        0,
    );
    expect(
        &dry,
        "HS-MOVED",
        Action::Kept,
        Some(KeepReason::TicketMoved),
        0,
    );
    expect(
        &dry,
        "HS-UNKNOWN",
        Action::Kept,
        Some(KeepReason::UnknownSlug),
        1,
    );
    expect(
        &dry,
        "batch-2",
        Action::Kept,
        Some(KeepReason::MalformedName),
        1,
    );
    assert_eq!(
        verdict(&dry, "HS-PICKED-batch-2").slug.as_deref(),
        Some("HS-PICKED")
    );
    assert_eq!(
        fixture.remote_branches().len(),
        7,
        "a dry run deletes nothing"
    );

    let applied = fixture.prune(true, &statuses);
    expect(&applied, "HS-MERGED", Action::Deleted, None, 0);
    expect(&applied, "HS-PICKED-batch-2", Action::Deleted, None, 0);
    let mut remaining = fixture.remote_branches();
    remaining.sort();
    assert_eq!(
        remaining,
        [
            "merge-pending/HS-MOVED",
            "merge-pending/HS-OPEN",
            "merge-pending/HS-PARTIAL",
            "merge-pending/HS-UNKNOWN",
            "merge-pending/batch-2",
        ]
    );

    // A rerun neither deletes nor reports the pruned branches again.
    let rerun = fixture.prune(true, &statuses);
    assert_eq!(rerun.branches.len(), 5);
    assert!(
        rerun
            .branches
            .iter()
            .all(|verdict| verdict.action == Action::Kept)
    );

    // Once the open ticket closes and the rest of the partial branch ships, both go.
    fixture.ship_by_cherry_pick(&partial[1..]);
    let mut closed = statuses.clone();
    closed.insert("HS-OPEN", Status::Archive);
    let later = fixture.prune(true, &closed);
    expect(&later, "HS-OPEN", Action::Deleted, None, 0);
    expect(&later, "HS-PARTIAL", Action::Deleted, None, 0);
    assert_eq!(fixture.remote_branches().len(), 3);
}

#[test]
fn hs2_ztg8fd_reports_an_unreachable_remote_and_a_failed_delete() {
    let fixture = Fixture::new();
    fixture.pending("HS-DONE", &["done.txt"]);
    fixture.ship_by_merge("HS-DONE");
    run(&fixture.clone, &["fetch", "--quiet", "origin"]);
    // The remote disappears: the fetch fails, verdicts use the last fetched refs, and
    // the eligible branch's delete is reported rather than silently skipped.
    run(
        &fixture.clone,
        &["remote", "set-url", "origin", "/nonexistent/remote.git"],
    );
    let statuses = BTreeMap::from([("HS-DONE", Status::Completed)]);
    let report = fixture.prune(true, &statuses);
    assert!(report.fetch_error.is_some());
    let done = verdict(&report, "HS-DONE");
    assert_eq!(done.action, Action::DeleteFailed);
    assert!(done.error.is_some());
}

#[test]
fn hs2_ztg8fd_rejects_a_shipping_ref_that_does_not_resolve() {
    let fixture = Fixture::new();
    let options = PruneOptions {
        project: fixture.clone.clone(),
        remote: "origin".into(),
        shipping: Some("origin/no-such-branch".into()),
        apply: false,
        fetch: false,
    };
    let error = prune(&options, &|_| Ok(None)).unwrap_err();
    assert!(error.to_string().contains("origin/no-such-branch"));
}

#[test]
fn hs2_r91gm7_subject_rule_needs_the_exact_subject_led_by_the_own_slug() {
    assert!(subject_leads_with_slug("HS-AB Fix it", "HS-AB"));
    assert!(subject_leads_with_slug("HS-AB HS-CD Fix both", "HS-AB"));
    for subject in [
        "HS-ABC Fix it",
        "HS-AB: Fix it",
        "Fix HS-AB",
        "",
        "hs-ab Fix",
    ] {
        assert!(!subject_leads_with_slug(subject, "HS-AB"), "{subject}");
    }
}

#[test]
fn hs2_r91gm7_reports_the_rule_for_each_integration_shape() {
    let fixture = Fixture::new();
    // Cherry-picked with unchanged patches onto a moved main, so the SHAs are new.
    let picked = fixture.pending_as(
        "HS-PICKED",
        &[
            ("picked-a.txt", "HS-PICKED Pick a"),
            ("picked-b.txt", "HS-PICKED Pick b"),
        ],
    );
    // Partially integrated: one patch shipped, one never.
    let partial = fixture.pending_as(
        "HS-PARTIAL",
        &[
            ("partial-a.txt", "HS-PARTIAL Ship a"),
            ("partial-b.txt", "HS-PARTIAL Keep b"),
        ],
    );
    // Merged: every commit reachable from main.
    fixture.pending_as("HS-MERGED", &[("merged.txt", "HS-MERGED Merge it")]);
    fixture.ship_by_merge("HS-MERGED");
    fixture.ship_by_cherry_pick(&picked);
    fixture.ship_by_cherry_pick(&partial[..1]);
    // Patch modified during cherry-pick, subject led by the branch's own slug.
    fixture.pending_as(
        "HS-MODIFIED-batch-1",
        &[("modified.txt", "HS-MODIFIED Change during pick")],
    );
    fixture.ship_modified(&[("modified.txt", "HS-MODIFIED Change during pick")]);
    // Not integrated at all, even though its subject is led by its own slug.
    fixture.pending_as("HS-NEVER", &[("never.txt", "HS-NEVER Not shipped")]);
    // Stacked branch: a changed patch of another ticket is never matched by subject.
    fixture.pending_as(
        "HS-STACKED",
        &[
            ("stack-base.txt", "HS-OTHER Base work"),
            ("stack-top.txt", "HS-STACKED Top work"),
        ],
    );
    fixture.ship_modified(&[
        ("stack-base.txt", "HS-OTHER Base work"),
        ("stack-top.txt", "HS-STACKED Top work"),
    ]);
    // Changed patch whose subject mentions, but is not led by, the slug.
    fixture.pending_as("HS-LOOSE", &[("loose.txt", "Fix HS-LOOSE later")]);
    fixture.ship_modified(&[("loose.txt", "Fix HS-LOOSE later")]);
    // Subject match, but the ticket is still open.
    fixture.pending_as("HS-OPEN", &[("open.txt", "HS-OPEN Still going")]);
    fixture.ship_modified(&[("open.txt", "HS-OPEN Still going")]);

    let statuses = BTreeMap::from([
        ("HS-MERGED", Status::Completed),
        ("HS-PICKED", Status::Completed),
        ("HS-MODIFIED", Status::Archive),
        ("HS-PARTIAL", Status::Completed),
        ("HS-NEVER", Status::Completed),
        ("HS-STACKED", Status::Completed),
        ("HS-OTHER", Status::Completed),
        ("HS-LOOSE", Status::Completed),
        ("HS-OPEN", Status::Started),
    ]);
    let dry = fixture.prune(false, &statuses);
    let summary = |branch| {
        let verdict = verdict(&dry, branch);
        (
            verdict.action,
            verdict.reason,
            verdict.rule,
            verdict.patch_equivalent,
            verdict.subject_matched,
            verdict.unintegrated,
        )
    };
    use Action::{Kept, WouldDelete};
    use IntegrationRule::{Ancestor, OwnSlugSubject, PatchId};
    let unintegrated = Some(KeepReason::UnintegratedCommits);
    assert_eq!(
        summary("HS-MERGED"),
        (WouldDelete, None, Some(Ancestor), 0, 0, 0)
    );
    assert_eq!(
        summary("HS-PICKED"),
        (WouldDelete, None, Some(PatchId), 2, 0, 0)
    );
    // HS2-NNFFXA: a changed patch is reported by its subject but kept for review.
    assert_eq!(
        summary("HS-MODIFIED-batch-1"),
        (
            Kept,
            Some(KeepReason::ChangedPatches),
            Some(OwnSlugSubject),
            0,
            1,
            0
        )
    );
    assert_eq!(summary("HS-PARTIAL"), (Kept, unintegrated, None, 1, 0, 1));
    assert_eq!(summary("HS-NEVER"), (Kept, unintegrated, None, 0, 0, 1));
    assert_eq!(summary("HS-STACKED"), (Kept, unintegrated, None, 0, 1, 1));
    assert_eq!(summary("HS-LOOSE"), (Kept, unintegrated, None, 0, 0, 1));
    assert_eq!(
        summary("HS-OPEN"),
        (
            Kept,
            Some(KeepReason::TicketOpen),
            Some(OwnSlugSubject),
            0,
            1,
            0
        )
    );
    // The unmatched commits are named for human review.
    let partial_left = &verdict(&dry, "HS-PARTIAL").unintegrated_commits;
    assert_eq!(partial_left.len(), 1);
    assert!(
        partial_left[0].ends_with(" HS-PARTIAL Keep b"),
        "{partial_left:?}"
    );
    assert!(verdict(&dry, "HS-STACKED").unintegrated_commits[0].ends_with(" HS-OTHER Base work"));
    assert_eq!(
        fixture.remote_branches().len(),
        8,
        "a dry run deletes nothing"
    );

    // Apply deletes exactly the two branches whose content shipped, of closed tickets.
    let applied = fixture.prune(true, &statuses);
    let deleted: Vec<_> = applied
        .branches
        .iter()
        .filter(|verdict| verdict.action == Action::Deleted)
        .map(|verdict| verdict.branch.as_str())
        .collect();
    assert_eq!(
        deleted,
        ["merge-pending/HS-MERGED", "merge-pending/HS-PICKED"]
    );
    assert_eq!(fixture.remote_branches().len(), 6);
}

impl Fixture {
    /// Create `merge-pending/<name>` from main with one commit writing `text` to `file`.
    fn pending_text(&self, name: &str, file: &str, text: &str, subject: &str) -> String {
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", name, "origin/main"],
        );
        let sha = self.commit_as(file, text, subject);
        run(
            &self.clone,
            &[
                "push",
                "--quiet",
                "origin",
                &format!("HEAD:refs/heads/{PREFIX}{name}"),
            ],
        );
        sha
    }

    /// Ship one commit writing `text` to `file` on the shipping branch.
    fn ship_text(&self, file: &str, text: &str, subject: &str) {
        run(
            &self.clone,
            &["checkout", "--quiet", "-B", "ship", "origin/main"],
        );
        self.commit_as(file, text, subject);
        run(&self.clone, &["push", "--quiet", "origin", "HEAD:main"]);
    }
}

#[test]
fn hs2_nnffxa_a_whitespace_only_difference_keeps_the_branch() {
    let fixture = Fixture::new();
    let intended = "const GREETING: &str = \"Hello,  world\";\n";
    let shipped = "const GREETING: &str = \"Hello, world\";\n";
    // Shipped under the branch's own subject, as a restack that lost a space would be.
    fixture.pending_text("HS-SPACE", "literal.rs", intended, "HS-SPACE Greet");
    // Shipped under another subject: no rule may vouch for it.
    let indented = "fn main() {\n    run();\n}\n";
    fixture.pending_text("HS-INDENT", "indent.rs", indented, "HS-INDENT Indent");
    fixture.ship_text("literal.rs", shipped, "HS-SPACE Greet");
    fixture.ship_text("indent.rs", "fn main() {\n\trun();\n}\n", "Reformat main");
    // The scenario is the one `git cherry` misses: it calls both patches shipped.
    run(&fixture.clone, &["fetch", "--quiet", "origin"]);
    for branch in ["HS-SPACE", "HS-INDENT"] {
        let cherry = run(
            &fixture.clone,
            &["cherry", "origin/main", &format!("origin/{PREFIX}{branch}")],
        );
        assert!(cherry.starts_with('-'), "{branch}: {cherry}");
    }
    let statuses = BTreeMap::from([
        ("HS-SPACE", Status::Completed),
        ("HS-INDENT", Status::Archive),
    ]);
    let applied = fixture.prune(true, &statuses);
    let space = verdict(&applied, "HS-SPACE");
    assert_eq!(
        (
            space.action,
            space.reason,
            space.rule,
            space.patch_equivalent,
            space.subject_matched
        ),
        (
            Action::Kept,
            Some(KeepReason::ChangedPatches),
            Some(IntegrationRule::OwnSlugSubject),
            0,
            1
        )
    );
    let indent = verdict(&applied, "HS-INDENT");
    assert_eq!(
        (
            indent.action,
            indent.reason,
            indent.rule,
            indent.patch_equivalent
        ),
        (Action::Kept, Some(KeepReason::UnintegratedCommits), None, 0)
    );
    assert!(indent.unintegrated_commits[0].ends_with(" HS-INDENT Indent"));
    assert_eq!(fixture.remote_branches().len(), 2, "nothing was deleted");
}

#[test]
fn hs2_nnffxa_an_identical_shipped_patch_is_pruned() {
    let fixture = Fixture::new();
    let text = "const GREETING: &str = \"Hello,  world\";\n";
    let sha = fixture.pending_text("HS-SAME", "literal.rs", text, "HS-SAME Greet");
    // A cherry-pick onto a moved main: new SHA, verbatim-identical patch.
    fixture.ship_text("other.rs", "other\n", "Move main");
    fixture.ship_by_cherry_pick(&[sha]);
    let applied = fixture.prune(true, &BTreeMap::from([("HS-SAME", Status::Completed)]));
    let same = verdict(&applied, "HS-SAME");
    assert_eq!(
        (same.action, same.reason, same.rule, same.patch_equivalent),
        (Action::Deleted, None, Some(IntegrationRule::PatchId), 1)
    );
    assert!(fixture.remote_branches().is_empty());
}

#[test]
fn hs2_nnffxa_a_merge_commit_off_the_shipping_branch_is_never_judged_by_patch() {
    let fixture = Fixture::new();
    let side = fixture.pending_text("HS-SIDE", "side.rs", "side\n", "HS-SIDE Side");
    let top = fixture.pending_text("HS-MERGEY", "top.rs", "top\n", "HS-MERGEY Top");
    run(
        &fixture.clone,
        &[
            "merge",
            "--quiet",
            "--no-ff",
            "-m",
            "HS-MERGEY Merge side",
            &side,
        ],
    );
    run(
        &fixture.clone,
        &[
            "push",
            "--quiet",
            "--force",
            "origin",
            &format!("HEAD:refs/heads/{PREFIX}HS-MERGEY"),
        ],
    );
    // Both patches ship verbatim; only the merge commit itself is left to judge.
    fixture.ship_by_cherry_pick(&[side, top]);
    let report = fixture.prune(
        false,
        &BTreeMap::from([
            ("HS-MERGEY", Status::Completed),
            ("HS-SIDE", Status::Completed),
        ]),
    );
    let merged = verdict(&report, "HS-MERGEY");
    assert_eq!(merged.action, Action::Kept);
    assert_eq!(merged.reason, Some(KeepReason::UnintegratedCommits));
    // Every other commit is on main, by ancestry or verbatim patch; only the merge is left.
    assert_eq!(merged.unintegrated, 1);
    assert!(
        merged
            .unintegrated_commits
            .iter()
            .any(|commit| commit.ends_with(" HS-MERGEY Merge side")),
        "{merged:?}"
    );
}
