//! HS2-WJF0D8: the Git-ref claim backend against a real bare remote and two clones.
//! Homes are temporary directories; no configuration names a credential, so nothing
//! reaches a credential store.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hotsheet_ticketing::claim_backends::{BackendConfiguration, BackendKind, Scope};

use super::*;
use crate::ClaimService;
use crate::codec::FileKeyProvider;

struct Fixture {
    dir: tempfile::TempDir,
    a: PathBuf,
    b: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let ok = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let bare = dir.path().join("remote.git");
    git(
        dir.path(),
        &["init", "--quiet", "--bare", bare.to_str().unwrap()],
    );
    git(&bare, &["config", "maintenance.auto", "false"]);
    let mut clones = Vec::new();
    for name in ["a", "b"] {
        let path = dir.path().join(name);
        git(dir.path(), &["init", "--quiet", path.to_str().unwrap()]);
        git(&path, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(&path, &["config", "maintenance.auto", "false"]);
        clones.push(path);
    }
    let b = clones.pop().unwrap();
    let a = clones.pop().unwrap();
    Fixture { dir, a, b }
}

fn backend(repo: &Path, offline: OfflinePolicy) -> GitRefBackend {
    GitRefBackend::new(
        &repo.join("machine-home"),
        "shared",
        repo,
        "origin",
        offline,
        None,
    )
}

fn target() -> ResourceRef {
    ResourceRef::parse("vm/runner").unwrap()
}

fn request() -> AcquireRequest {
    AcquireRequest::new(Duration::from_secs(60))
}

fn offline_clone(f: &Fixture, repo: &Path) {
    let gone = f.dir.path().join("gone.git");
    git(
        repo,
        &["remote", "set-url", "origin", gone.to_str().unwrap()],
    );
}

fn reconnect(f: &Fixture, repo: &Path) {
    let remote = f.dir.path().join("remote.git");
    git(
        repo,
        &["remote", "set-url", "origin", remote.to_str().unwrap()],
    );
}

#[test]
fn hs2_wjf0d8_one_grant_across_two_clones_with_token_scoped_renew_and_release() {
    let f = fixture();
    let (a, b) = (
        backend(&f.a, OfflinePolicy::FailClosed),
        backend(&f.b, OfflinePolicy::FailClosed),
    );
    let grant = a.acquire(&target(), &request()).unwrap();
    assert_eq!(grant.claim.guarantee, Guarantee::ExclusiveWithFencing);
    match b.acquire(&target(), &request()) {
        Err(ClaimError::HeldBy { holder }) => assert_eq!(holder.claim_id, grant.claim.claim_id),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        b.get(&target()).unwrap().unwrap().claim_id,
        grant.claim.claim_id
    );
    assert_eq!(b.list(&target().namespace().clone()).unwrap().len(), 1);
    assert_eq!(
        b.namespaces().unwrap(),
        vec![Namespace::parse("vm").unwrap()]
    );
    b.verify_fencing(&target(), grant.claim.fencing_token)
        .unwrap();

    // Another machine renews with the token alone; a tampered token is refused.
    let renewed = b
        .renew(grant.renewal_token.expose(), Duration::from_secs(600))
        .unwrap();
    assert!(renewed.expires_at_ms > grant.claim.expires_at_ms);
    let mut tampered = grant.renewal_token.expose().to_owned();
    tampered.pop();
    tampered.push(if grant.renewal_token.expose().ends_with('A') {
        'B'
    } else {
        'A'
    });
    assert!(matches!(
        b.renew(&tampered, Duration::from_secs(60)),
        Err(ClaimError::TokenInvalid)
    ));

    a.release(grant.renewal_token.expose()).unwrap();
    assert!(b.get(&target()).unwrap().is_none());
    assert!(matches!(
        a.release(grant.renewal_token.expose()),
        Err(ClaimError::TokenInvalid)
    ));
    let next = b.acquire(&target(), &request()).unwrap();
    assert!(next.claim.fencing_token > grant.claim.fencing_token);
    assert!(matches!(
        a.verify_fencing(&target(), grant.claim.fencing_token),
        Err(ClaimError::NotHolder)
    ));
    assert!(matches!(
        a.renew(grant.renewal_token.expose(), Duration::from_secs(60)),
        Err(ClaimError::NotHolder)
    ));
}

#[test]
fn hs2_wjf0d8_offline_fail_closed_and_provisional_modes() {
    let f = fixture();
    offline_clone(&f, &f.a);
    let closed = backend(&f.a, OfflinePolicy::FailClosed);
    assert!(matches!(
        closed.acquire(&target(), &request()),
        Err(ClaimError::BackendUnreachable(_))
    ));
    assert!(matches!(
        closed.get(&target()),
        Err(ClaimError::BackendUnreachable(_))
    ));

    let open = backend(&f.a, OfflinePolicy::Provisional);
    let grant = open.acquire(&target(), &request()).unwrap();
    assert_eq!(
        grant.claim.guarantee,
        Guarantee::AdvisoryOnly,
        "never exclusive"
    );
    assert_eq!(
        open.get(&target()).unwrap().unwrap().guarantee,
        Guarantee::AdvisoryOnly
    );
    let renewed = open
        .renew(grant.renewal_token.expose(), Duration::from_secs(120))
        .unwrap();
    assert_eq!(renewed.guarantee, Guarantee::AdvisoryOnly);
    open.release(grant.renewal_token.expose()).unwrap();
}

#[test]
fn hs2_1sxbk9_provisional_renew_promotes_one_claim_and_revokes_its_fallback() {
    let f = fixture();
    let a = backend(&f.a, OfflinePolicy::Provisional);
    let b = backend(&f.b, OfflinePolicy::FailClosed);
    let target = target();
    let metadata = BTreeMap::from([("label".to_owned(), "plain:synthetic runner".to_owned())]);
    offline_clone(&f, &f.a);
    let grant = a
        .acquire(&target, &request().with_metadata(metadata.clone()))
        .unwrap();
    let renewal = grant.renewal_token.expose();
    assert_eq!(grant.claim.guarantee, Guarantee::AdvisoryOnly);
    assert_eq!(
        a.renew(renewal, Duration::from_secs(90)).unwrap().guarantee,
        Guarantee::AdvisoryOnly
    );
    reconnect(&f, &f.a);
    let forged = token::mint(&target, &grant.claim.claim_id).unwrap();
    assert!(matches!(
        a.renew(&forged, Duration::from_secs(60)),
        Err(ClaimError::TokenInvalid)
    ));
    assert!(b.get(&target).unwrap().is_none());
    let claim = a.renew(renewal, Duration::from_secs(120)).unwrap();
    assert_eq!(claim.claim_id, grant.claim.claim_id);
    assert_eq!(claim.acquired_at_ms, grant.claim.acquired_at_ms);
    assert_eq!(claim.metadata, metadata);
    assert_eq!(claim.guarantee, Guarantee::ExclusiveWithFencing);
    assert_eq!(b.get(&target).unwrap().unwrap(), claim);
    b.verify_fencing(&target, claim.fencing_token).unwrap();
    assert_ne!(claim.fencing_token, grant.claim.fencing_token);
    assert_eq!(
        b.renew(renewal, Duration::from_secs(180))
            .unwrap()
            .fencing_token,
        claim.fencing_token
    );
    b.release(renewal).unwrap();
    assert!(matches!(
        a.renew(renewal, Duration::from_secs(60)),
        Err(ClaimError::TokenInvalid)
    ));
    offline_clone(&f, &f.a);
    assert!(a.get(&target).unwrap().is_none());
    assert!(matches!(
        a.renew(renewal, Duration::from_secs(60)),
        Err(ClaimError::TokenInvalid)
    ));
}

#[test]
fn hs2_1sxbk9_a_reconnection_conflict_names_the_remote_holder_and_retires_the_loser() {
    let f = fixture();
    Scope::Project { root: f.a.clone() }
        .update(|registry| {
            let mut configured = BackendConfiguration::new("shared", BackendKind::GitRef)?;
            configured.offline = OfflinePolicy::Provisional;
            registry.upsert_configuration(configured)?;
            registry.bind_namespace("vm", "shared");
            Ok(())
        })
        .unwrap();
    let a = ClaimService::new(f.a.join("machine-home")).with_project(&f.a);
    let b = backend(&f.b, OfflinePolicy::FailClosed);
    let target = target();
    offline_clone(&f, &f.a);
    let provisional = a
        .acquire(&target, Duration::from_secs(60), None, &BTreeMap::new())
        .unwrap();
    let winner = b
        .acquire(
            &target,
            &request().with_metadata(BTreeMap::from([("label".into(), "plain:peer".into())])),
        )
        .unwrap();
    reconnect(&f, &f.a);
    let error = a
        .request(
            "POST",
            "/resource-claim-token/renew",
            &serde_json::json!({
                "renewal_token": provisional.renewal_token.expose(),
                "duration_ms": 60_000,
            }),
        )
        .unwrap_err();
    assert_eq!(error.code(), "held_by");
    assert_eq!(crate::http_status(&error), 409);
    assert_eq!(error.holder(), Some(&winner.claim));
    assert!(error.to_string().contains(&winner.claim.claim_id));
    assert_eq!(b.get(&target).unwrap(), Some(winner.claim));
    offline_clone(&f, &f.a);
    assert!(a.show(&target).unwrap().is_none());
}

#[test]
fn hs2_1sxbk9_reconnect_cannot_promote_an_expired_local_token() {
    use crate::clock::ManualClock;

    let f = fixture();
    let mut a = backend(&f.a, OfflinePolicy::Provisional);
    let clock = Arc::new(ManualClock::new(1_000));
    let root = f.dir.path().join("test-provisional-home");
    let key = Arc::new(FileKeyProvider::new(root.join("key")));
    a.fallback = LocalBackend::new(root, clock.clone(), key);
    a.clock = clock.clone();
    let target = target();
    offline_clone(&f, &f.a);
    let grant = a.acquire(&target, &request()).unwrap();
    clock.set_ms(grant.claim.expires_at_ms);
    reconnect(&f, &f.a);
    assert!(matches!(
        a.renew(grant.renewal_token.expose(), Duration::from_secs(60)),
        Err(ClaimError::Expired)
    ));
    assert!(a.get(&target).unwrap().is_none());
}

/// HS2-1SXBK9: local Git read still works, but the client never sees a successful push.
/// When the wrapper lets receive-pack run, its error follows a real publication.
#[cfg(unix)]
fn lose_push_reply(f: &Fixture, publish: bool) {
    use std::os::unix::fs::PermissionsExt;

    let wrapper = f.dir.path().join("unreliable-receive-pack");
    let receive = if publish {
        "git receive-pack \"$@\" || exit $?\n"
    } else {
        ""
    };
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\nprintf 'push\\n' >> \"$0.attempts\"\n{receive}exit 42\n"),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o700)).unwrap();
    git(
        &f.a,
        &[
            "config",
            "remote.origin.receivepack",
            wrapper.to_str().unwrap(),
        ],
    );
}

#[cfg(unix)]
#[test]
fn hs2_1sxbk9_an_unconfirmed_promotion_recovers_an_existing_marker_only() {
    for (publish, release_before_retry) in [(true, false), (true, true), (false, false)] {
        let f = fixture();
        let a = backend(&f.a, OfflinePolicy::Provisional);
        let b = backend(&f.b, OfflinePolicy::FailClosed);
        let target = target();
        offline_clone(&f, &f.a);
        let grant = a.acquire(&target, &request()).unwrap();
        let renewal = grant.renewal_token.expose();
        reconnect(&f, &f.a);
        lose_push_reply(&f, publish);
        assert!(matches!(
            a.renew(renewal, Duration::from_secs(60)),
            Err(ClaimError::BackendUnreachable(_))
        ));
        let attempts = f.dir.path().join("unreliable-receive-pack.attempts");
        assert_eq!(std::fs::read_to_string(attempts).unwrap(), "push\n");
        drop(a);
        let a = backend(&f.a, OfflinePolicy::Provisional);
        git(&f.a, &["config", "--unset", "remote.origin.receivepack"]);
        assert_eq!(b.get(&target).unwrap().is_some(), publish);
        if publish {
            if !release_before_retry {
                let recovered = a.renew(renewal, Duration::from_secs(60)).unwrap();
                assert_eq!(recovered.claim_id, grant.claim.claim_id);
                assert_eq!(recovered.guarantee, Guarantee::ExclusiveWithFencing);
            }
            b.release(renewal).unwrap();
        }
        assert!(matches!(
            a.renew(renewal, Duration::from_secs(60)),
            Err(ClaimError::TokenInvalid)
        ));
        let next = b.acquire(&target, &request()).unwrap();
        assert_ne!(next.claim.claim_id, grant.claim.claim_id);
    }
}

#[test]
fn hs2_wjf0d8_metadata_without_a_key_is_plain_only_and_waits_are_refused() {
    let f = fixture();
    let a = backend(&f.a, OfflinePolicy::FailClosed);
    assert!(matches!(a.codecs(), Err(ClaimError::Unsupported(_))));
    let mut metadata = BTreeMap::new();
    metadata.insert("label".to_owned(), "plain:runner".to_owned());
    let grant = a
        .acquire(&target(), &request().with_metadata(metadata.clone()))
        .unwrap();
    assert_eq!(grant.claim.metadata, metadata);
    assert_eq!(a.capabilities().wait, WaitMechanism::None);
    assert!(matches!(
        a.wait_free(&target(), Duration::from_secs(1)),
        Err(ClaimError::Unsupported(_))
    ));
    assert!(matches!(
        a.acquire_wait(&target(), &request(), Duration::ZERO),
        Err(ClaimError::WaitTimedOut { .. })
    ));
}

#[test]
fn hs2_wjf0d8_a_project_binding_serves_its_namespace_through_the_remote() {
    let f = fixture();
    let home = f.dir.path().join("home");
    for project in [&f.a, &f.b] {
        Scope::Project {
            root: project.clone(),
        }
        .update(|r| {
            r.upsert_configuration(BackendConfiguration::new("shared", BackendKind::GitRef)?)?;
            r.bind_namespace("vm", "shared");
            Ok(())
        })
        .unwrap();
    }
    let take = |project: &Path| {
        ClaimService::new(&home).with_project(project).acquire(
            &target(),
            Duration::from_secs(60),
            None,
            &BTreeMap::new(),
        )
    };
    take(&f.a).unwrap();
    assert_eq!(take(&f.b).unwrap_err().code(), "held_by");
    let shown = ClaimService::new(&home)
        .with_project(&f.b)
        .request(
            "GET",
            "/resource-claims/vm/runner",
            &serde_json::Value::Null,
        )
        .unwrap();
    assert_eq!(shown["capabilities"]["backend"], "git_ref");
    assert_eq!(shown["configuration"], "shared");
    assert_eq!(shown["held"], true);
    // The machine scope never sees the project's namespace.
    assert!(ClaimService::new(&home).show(&target()).unwrap().is_none());
}

#[test]
fn hs2_322zsz_the_git_ref_backend_passes_the_conformance_suite() {
    let f = fixture();
    let backend = backend(&f.a, OfflinePolicy::FailClosed);
    crate::conformance::run(&crate::conformance::Fixture {
        backend: &backend,
        namespace: Namespace::parse("conformance").unwrap(),
        advance: &std::thread::sleep,
        short_lease: Duration::from_millis(900),
    });
}

#[test]
fn hs2_cr4sta_a_wait_on_the_git_ref_backend_is_refused_with_the_way_out_named() {
    let f = fixture();
    let backend = backend(&f.a, OfflinePolicy::FailClosed);
    let held = backend.acquire(&target(), &request()).unwrap();
    let refused = backend
        .acquire_wait(&target(), &request(), Duration::from_secs(5))
        .unwrap_err();
    assert_eq!(refused.code(), "unsupported");
    assert!(refused.to_string().contains("upstash-redis"), "{refused}");
    let check = backend
        .wait_free(&target(), Duration::from_secs(5))
        .unwrap_err();
    assert_eq!(check.code(), "unsupported");
    assert!(check.to_string().contains("bind this namespace"), "{check}");
    // A zero-timeout wait is a try-now that still names the holder.
    match backend.acquire_wait(&target(), &request(), Duration::ZERO) {
        Err(ClaimError::WaitTimedOut { holder }) => {
            assert_eq!(holder.claim_id, held.claim.claim_id)
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn hs2_k9zrkq_a_lapsed_release_clears_the_marker_and_answers_expired() {
    use crate::clock::ManualClock;

    let f = fixture();
    let mut a = backend(&f.a, OfflinePolicy::FailClosed);
    let b = backend(&f.b, OfflinePolicy::FailClosed);
    let clock = Arc::new(ManualClock::new(1_000));
    a.clock = clock.clone();
    let grant = a.acquire(&target(), &request()).unwrap();
    // docs/36 §36.14: the first git_ref fencing token is the acquire time, not 1.
    assert_eq!(grant.claim.fencing_token, 1_000);
    clock.set_ms(grant.claim.expires_at_ms);
    assert!(matches!(
        a.release(grant.renewal_token.expose()),
        Err(ClaimError::Expired)
    ));
    // The slot is cleared and the token revoked.
    let refname = GitRefBackend::refname(&target());
    assert!(a.cas.read(&refname).unwrap().is_none());
    assert!(matches!(
        a.release(grant.renewal_token.expose()),
        Err(ClaimError::TokenInvalid)
    ));
    // docs/36 §36.2: with the marker deleted, a released claim's latest fencing token
    // cannot be told from one never issued, and both are refused as invalid.
    assert!(matches!(
        a.verify_fencing(&target(), grant.claim.fencing_token),
        Err(ClaimError::Invalid(_))
    ));
    let next = b.acquire(&target(), &request()).unwrap();
    assert!(next.claim.fencing_token > grant.claim.fencing_token);
}

#[test]
fn hs2_k9zrkq_a_live_release_succeeds_and_its_fencing_token_is_then_invalid() {
    let f = fixture();
    let a = backend(&f.a, OfflinePolicy::FailClosed);
    let grant = a.acquire(&target(), &request()).unwrap();
    let released = a.release(grant.renewal_token.expose()).unwrap();
    assert_eq!(released.claim_id, grant.claim.claim_id);
    assert!(matches!(
        a.verify_fencing(&target(), grant.claim.fencing_token),
        Err(ClaimError::Invalid(_))
    ));
}

/// HS2-Q9HWQC: an acquire push whose answer is lost, though the remote may have applied it,
/// withdraws its own marker before reporting, so no claim is left that nobody holds a token
/// for; and it never also takes a local advisory grant, since the remote may hold the claim.
#[cfg(unix)]
#[test]
fn hs2_q9hwqc_an_unconfirmed_acquire_push_leaves_no_orphaned_marker() {
    for (publish, offline) in [
        (true, OfflinePolicy::FailClosed),
        (true, OfflinePolicy::Provisional),
        (false, OfflinePolicy::Provisional),
    ] {
        let f = fixture();
        let a = backend(&f.a, offline);
        let b = backend(&f.b, OfflinePolicy::FailClosed);
        lose_push_reply(&f, publish);
        let error = a.acquire(&target(), &request()).unwrap_err();
        assert!(
            matches!(
                error,
                ClaimError::BackendUnreachable(_) | ClaimError::Storage(_)
            ),
            "{publish} {offline:?}: {error:?}"
        );
        assert!(
            b.get(&target()).unwrap().is_none(),
            "{publish} {offline:?}: the remote keeps no marker of the failed acquire"
        );
        assert!(
            a.fallback.get(&target()).unwrap().is_none(),
            "{publish} {offline:?}: no local advisory grant beside a possible remote one"
        );
        // The resource can be claimed at once rather than after the lapsed lease.
        let next = b.acquire(&target(), &request()).unwrap();
        b.release(next.renewal_token.expose()).unwrap();
    }
}
