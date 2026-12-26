use std::path::Path;

use super::*;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = crate::git::command()
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Hot Sheet Test",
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
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// A bare remote, a checkout tracking its `main`, and a second clone that pushes, the
/// two-machine sequence the ticket describes.
struct Fixture {
    _temp: tempfile::TempDir,
    checkout: std::path::PathBuf,
    other: std::path::PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let remote = temp.path().join("remote.git");
    let checkout = temp.path().join("checkout");
    let other = temp.path().join("other");
    git(
        temp.path(),
        &["init", "--quiet", "--bare", remote.to_str().unwrap()],
    );
    git(
        temp.path(),
        &["init", "--quiet", checkout.to_str().unwrap()],
    );
    git(
        &checkout,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    git(
        &checkout,
        &["remote", "add", "origin", remote.to_str().unwrap()],
    );
    git(&checkout, &["push", "--quiet", "-u", "origin", "main"]);
    git(
        temp.path(),
        &[
            "clone",
            "--quiet",
            remote.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    Fixture {
        _temp: temp,
        checkout,
        other,
    }
}

fn push_from_other(fixture: &Fixture, message: &str) -> String {
    git(
        &fixture.other,
        &["commit", "--quiet", "--allow-empty", "-m", message],
    );
    git(&fixture.other, &["push", "--quiet", "origin", "main"]);
    git(&fixture.other, &["rev-parse", "HEAD"])
}

fn checked(
    root: &Path,
    previous: Option<&Observation>,
    now: i64,
) -> (RemoteFreshness, Observation) {
    let (lookup, tracking, observation) = check(root, previous, || now).unwrap();
    let observation = observation.expect("an upstream is configured");
    (
        view(&lookup, tracking.as_deref(), Some(&observation)),
        observation,
    )
}

#[test]
fn hs2_qfczfm_selects_the_configured_upstream_not_origin_main() {
    let fixture = fixture();
    let checkout = &fixture.checkout;
    git(
        checkout,
        &[
            "remote",
            "add",
            "upstream",
            git(checkout, &["remote", "get-url", "origin"]).as_str(),
        ],
    );
    git(checkout, &["switch", "--quiet", "-c", "feature"]);
    git(
        checkout,
        &["push", "--quiet", "-u", "upstream", "feature:topic"],
    );
    let (lookup, tracking) = local_upstream(checkout, Some("feature"));
    assert_eq!(
        lookup,
        UpstreamLookup::Ready(Upstream {
            remote: "upstream".into(),
            remote_ref: "refs/heads/topic".into(),
            tracking_ref: "refs/remotes/upstream/topic".into(),
        })
    );
    assert_eq!(tracking, Some(git(checkout, &["rev-parse", "HEAD"])));
    let (freshness, _) = checked(checkout, None, 10);
    assert_eq!(freshness.state, FreshnessState::Current);
    assert_eq!(freshness.remote.as_deref(), Some("upstream"));
}

#[test]
fn hs2_qfczfm_skips_cleanly_without_a_usable_upstream() {
    let fixture = fixture();
    let checkout = &fixture.checkout;
    assert_eq!(
        local_upstream(checkout, None).0,
        UpstreamLookup::Unavailable(Unavailable::Detached)
    );
    git(checkout, &["switch", "--quiet", "-c", "local-only"]);
    assert_eq!(
        local_upstream(checkout, Some("local-only")).0,
        UpstreamLookup::Unavailable(Unavailable::NoUpstream)
    );
    git(checkout, &["branch", "--quiet", "--set-upstream-to=main"]);
    assert_eq!(
        local_upstream(checkout, Some("local-only")).0,
        UpstreamLookup::Unavailable(Unavailable::LocalUpstream)
    );
    let (lookup, _, observation) = check(checkout, None, || 1).unwrap();
    assert_eq!(observation, None, "no remote is contacted");
    let freshness = view(&lookup, None, None);
    assert_eq!(freshness.state, FreshnessState::Unavailable);
    assert_eq!(freshness.reason, Some(Unavailable::LocalUpstream));
}

#[test]
fn hs2_qfczfm_reports_a_remote_tip_change_without_fetching() {
    let fixture = fixture();
    let checkout = &fixture.checkout;
    let (first, observation) = checked(checkout, None, 100);
    assert_eq!(first.state, FreshnessState::Current);
    assert_eq!(first.checked_at_ms, Some(100));
    assert_eq!(first.last_success_ms, Some(100));

    // An unchanged tip: a repeated check is the same result.
    let (again, repeated) = checked(checkout, Some(&observation), 200);
    assert_eq!(again.state, FreshnessState::Current);
    assert!(repeated.same_result(&observation));
    assert_eq!(again.checked_at_ms, Some(200));

    let refs_before = git(checkout, &["for-each-ref"]);
    let objects_before = git(checkout, &["count-objects", "-v"]);
    let pushed = push_from_other(&fixture, "from another machine");
    let (changed, after_push) = checked(checkout, Some(&repeated), 300);
    assert_eq!(changed.state, FreshnessState::Changed);
    assert_eq!(changed.remote_tip.as_deref(), Some(pushed.as_str()));
    assert_ne!(changed.tracking_tip, changed.remote_tip);
    assert!(!after_push.same_result(&repeated));
    assert_eq!(
        git(checkout, &["for-each-ref"]),
        refs_before,
        "no ref moved"
    );
    assert_eq!(
        git(checkout, &["count-objects", "-v"]),
        objects_before,
        "no object arrived"
    );

    // An explicit fetch moves the tracking ref: the same observation now reads current.
    git(checkout, &["fetch", "--quiet", "origin"]);
    let (lookup, tracking) = local_upstream(checkout, Some("main"));
    assert_eq!(
        view(&lookup, tracking.as_deref(), Some(&after_push)).state,
        FreshnessState::Current
    );
}

#[test]
fn hs2_qfczfm_local_commits_ahead_do_not_read_as_a_remote_change() {
    let fixture = fixture();
    let checkout = &fixture.checkout;
    git(
        checkout,
        &["commit", "--quiet", "--allow-empty", "-m", "local only"],
    );
    let (ahead, observation) = checked(checkout, None, 1);
    assert_eq!(
        ahead.state,
        FreshnessState::Current,
        "the remote did not move"
    );

    // The remote now holds exactly the local HEAD, pushed without updating the tracking
    // ref: the tip changed since the last fetch, whatever HEAD is.
    let head = git(checkout, &["rev-parse", "HEAD"]);
    let remote = git(checkout, &["remote", "get-url", "origin"]);
    let tracking = git(checkout, &["rev-parse", "refs/remotes/origin/main"]);
    git(
        checkout,
        &["push", "--quiet", &remote, "HEAD:refs/heads/main"],
    );
    // Some Git versions update the tracking ref even for a push by URL (seen on Linux CI);
    // put it back so the fixture models a push from another clone.
    git(
        checkout,
        &["update-ref", "refs/remotes/origin/main", &tracking],
    );
    let (pushed, _) = checked(checkout, Some(&observation), 2);
    assert_eq!(pushed.state, FreshnessState::Changed);
    assert_eq!(pushed.remote_tip.as_deref(), Some(head.as_str()));
}

#[test]
fn hs2_qfczfm_offline_keeps_the_last_result_then_recovers() {
    let fixture = fixture();
    let checkout = &fixture.checkout;
    let (_, known) = checked(checkout, None, 10);
    let url = git(checkout, &["remote", "get-url", "origin"]);
    git(
        checkout,
        &["remote", "set-url", "origin", "/nonexistent/hs2-qfczfm.git"],
    );
    let (offline, failed) = checked(checkout, Some(&known), 20);
    assert_eq!(offline.state, FreshnessState::Unknown);
    assert_eq!(offline.remote_tip, known.remote_tip, "the last tip is kept");
    assert_eq!(offline.last_success_ms, Some(10));
    assert_eq!(offline.checked_at_ms, Some(20));
    assert!(offline.error.is_some());
    assert!(!failed.same_result(&known));

    // Repeated failures are the same result.
    let (_, failed_again) = checked(checkout, Some(&failed), 30);
    assert!(failed_again.same_result(&failed));

    git(checkout, &["remote", "set-url", "origin", &url]);
    let (recovered, back) = checked(checkout, Some(&failed_again), 40);
    assert_eq!(recovered.state, FreshnessState::Current);
    assert_eq!(recovered.error, None);
    assert_eq!(recovered.last_success_ms, Some(40));
    assert!(back.same_result(&known));
}

#[test]
fn hs2_qfczfm_a_deleted_remote_branch_is_unavailable() {
    let fixture = fixture();
    git(&fixture.checkout, &["switch", "--quiet", "-c", "gone"]);
    git(
        &fixture.checkout,
        &["push", "--quiet", "-u", "origin", "gone"],
    );
    git(
        &fixture.other,
        &["push", "--quiet", "origin", "--delete", "gone"],
    );
    let (freshness, observation) = checked(&fixture.checkout, None, 5);
    assert!(observation.missing);
    assert_eq!(freshness.state, FreshnessState::Unavailable);
    assert_eq!(freshness.reason, Some(Unavailable::RemoteBranchMissing));
    assert_eq!(freshness.checked_at_ms, Some(5));
}

#[test]
fn hs2_qfczfm_an_observation_of_another_upstream_is_ignored() {
    let upstream = Upstream {
        remote: "origin".into(),
        remote_ref: "refs/heads/main".into(),
        tracking_ref: "refs/remotes/origin/main".into(),
    };
    let other = Observation {
        remote: "origin".into(),
        remote_ref: "refs/heads/other".into(),
        remote_tip: Some("a".repeat(40)),
        missing: false,
        checked_at_ms: 1,
        last_success_ms: Some(1),
        error: None,
    };
    let lookup = UpstreamLookup::Ready(upstream.clone());
    assert_eq!(
        view(&lookup, Some("b"), Some(&other)).state,
        FreshnessState::Unchecked
    );
    let failed = observe(Some(&other), &upstream, Probe::Failed("offline".into()), 2);
    assert_eq!(
        failed.remote_tip, None,
        "another upstream's tip is not carried over"
    );
    assert_eq!(failed.last_success_ms, None);
}

#[test]
fn hs2_qfczfm_parses_and_redacts_git_output() {
    assert_eq!(
        parse_ls_remote(
            "abc\trefs/heads/main-old\ndef\trefs/heads/main\n",
            "refs/heads/main"
        ),
        Probe::Tip("def".into())
    );
    assert_eq!(parse_ls_remote("", "refs/heads/main"), Probe::Missing);
    assert_eq!(
        parse_upstream("origin\0refs/heads/main\0refs/remotes/origin/main"),
        UpstreamLookup::Ready(Upstream {
            remote: "origin".into(),
            remote_ref: "refs/heads/main".into(),
            tracking_ref: "refs/remotes/origin/main".into(),
        })
    );
    assert_eq!(
        parse_upstream("\0\0"),
        UpstreamLookup::Unavailable(Unavailable::NoUpstream)
    );
    let reason = redacted_reason(
        "\nfatal: unable to access 'https://user:secret@example.invalid/repo.git/': timeout\n",
        Some(128),
    );
    assert_eq!(
        reason,
        "fatal: unable to access 'https://example.invalid/repo.git/': timeout"
    );
    assert!(!reason.contains("secret"));
    assert_eq!(
        redacted_reason("", Some(128)),
        "git ls-remote exited with status 128"
    );
    assert_eq!(redacted_reason(&"x".repeat(500), None).chars().count(), 200);
}

#[test]
fn hs2_1xz36z_only_a_hint_for_the_followed_branch_concerns_the_checkout() {
    let fixture = fixture();
    let checkout = &fixture.checkout;
    let followed = current_upstream(checkout);
    assert_eq!(
        followed,
        UpstreamLookup::Ready(Upstream {
            remote: "origin".into(),
            remote_ref: "refs/heads/main".into(),
            tracking_ref: "refs/remotes/origin/main".into(),
        })
    );
    assert!(hint_concerns(&followed, "refs/heads/main"));
    assert!(!hint_concerns(&followed, "refs/heads/other"));
    assert!(!hint_concerns(&followed, "refs/tags/main"));
    assert!(!hint_concerns(&followed, "main"), "names are exact refs");

    // Switching branches changes which hints concern it, without a remote read.
    git(checkout, &["switch", "--quiet", "-c", "local-only"]);
    let unfollowed = current_upstream(checkout);
    assert_eq!(
        unfollowed,
        UpstreamLookup::Unavailable(Unavailable::NoUpstream)
    );
    assert!(!hint_concerns(&unfollowed, "refs/heads/main"));
    let head = git(checkout, &["rev-parse", "HEAD"]);
    git(checkout, &["switch", "--quiet", "--detach", &head]);
    assert_eq!(
        current_upstream(checkout),
        UpstreamLookup::Unavailable(Unavailable::Detached)
    );
}
