//! HS2-3SJ8JX: provider ticket process claims through a bound backend. Sessions are
//! separate homes (separate token stores) sharing one backend. The Git-ref cases use a
//! real bare remote that a test takes offline and back. Connection and native ids are
//! synthetic GitHub-, GitLab- and Jira-shaped values.

use std::path::Path;

use crate::clock::ManualClock;
use crate::codec::{ClaimKey, StaticKeyProvider};
use crate::gitref::GitRefBackend;
use crate::local::LocalBackend;

use super::*;

/// One synthetic connection and native id per provider shape.
const TICKETS: [(&str, &str); 3] = [
    ("github-small-tale-demo", "42"),
    ("gitlab-demo-group", "17"),
    ("jira-demo", "DEMO-7"),
];
const LEASE: Duration = Duration::from_secs(60);

fn key(byte: u8) -> Arc<StaticKeyProvider> {
    Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([byte; 32])))
}

fn bound(backend: Arc<dyn ClaimBackend>, keying: HolderKeying) -> BoundSource {
    BoundSource {
        configuration: "shared".into(),
        binding_scope: "machine",
        offline: OfflinePolicy::FailClosed,
        keying,
        backend,
    }
}

/// A session: its own home (token store) resolving every connection to `source`.
fn session(home: &Path, source: Option<BoundSource>) -> TicketClaims {
    TicketClaims::with_resolver(home, Arc::new(move |_: &str| Ok(source.clone())))
}

struct Local {
    dir: tempfile::TempDir,
    clock: Arc<ManualClock>,
    backend: Arc<LocalBackend>,
}

/// A backend clock far from this machine's, so a client-clock expiry would show.
const BACKEND_EPOCH_MS: u64 = 1_000_000_000_000;

fn local() -> Local {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(BACKEND_EPOCH_MS));
    let backend = Arc::new(LocalBackend::new(
        dir.path().join("backend"),
        clock.clone(),
        key(7),
    ));
    Local {
        dir,
        clock,
        backend,
    }
}

impl Local {
    fn session(&self, name: &str) -> TicketClaims {
        session(
            &self.dir.path().join(name),
            Some(bound(self.backend.clone(), HolderKeying::Required)),
        )
    }
}

#[test]
fn hs2_3sj8jx_an_unbound_connection_is_explicitly_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let claims = session(dir.path(), None);
    for (connection, native) in TICKETS {
        let error = claims
            .claim(connection, native, "worker-a", None, LEASE)
            .unwrap_err();
        assert_eq!(error.code(), "unsupported");
        assert!(
            error.to_string().contains("resource source bind"),
            "{error}"
        );
        assert_eq!(
            claims.status(connection, native, None).unwrap_err().code(),
            "unsupported"
        );
        assert_eq!(
            claims
                .renew(connection, native, "worker-a", LEASE)
                .unwrap_err()
                .code(),
            "unsupported"
        );
        assert_eq!(
            claims
                .release(connection, native, "worker-a")
                .unwrap_err()
                .code(),
            "unsupported"
        );
    }
}

#[test]
fn hs2_p3jfzw_provider_focus_refuses_new_claims_but_allows_renew_and_release() {
    use hotsheet_ticketing::milestones::MilestoneRegistry;
    use hotsheet_ticketing::settings::{FOCUSED_MILESTONES_SETTING, Scope, Settings};
    let local = local();
    let project = local.dir.path().join("project");
    let home = local.dir.path().join("session");
    std::fs::create_dir(&project).unwrap();
    let beta = MilestoneRegistry::for_checkout(&project)
        .create("Beta", None, None)
        .unwrap();
    let settings = Settings::for_project(&project);
    let mut claims = local.session("session");
    claims.focus_context = Some((home, Some(project)));
    let (connection, native) = TICKETS[0];
    claims
        .claim(connection, native, "worker", None, LEASE)
        .unwrap();
    settings
        .set(
            FOCUSED_MILESTONES_SETTING,
            serde_json::json!([beta.id]),
            Scope::Shared,
        )
        .unwrap();
    assert_eq!(
        claims
            .claim(connection, "another", "worker", None, LEASE)
            .unwrap_err()
            .code(),
        "milestone_focus_unavailable"
    );
    assert!(claims.require_focus_support(connection).is_err());
    claims.renew(connection, native, "worker", LEASE).unwrap();
    assert!(claims.release(connection, native, "worker").unwrap());
    settings
        .set(
            FOCUSED_MILESTONES_SETTING,
            serde_json::json!([]),
            Scope::Shared,
        )
        .unwrap();
    claims
        .claim(connection, "another", "worker", None, LEASE)
        .unwrap();
}

#[test]
fn hs2_3sj8jx_the_open_resolver_reads_the_source_binding() {
    use hotsheet_ticketing::claim_backends::{BackendConfiguration, Scope};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let claims = TicketClaims::open(home, None);
    assert!(claims.bound("github-small-tale-demo").unwrap().is_none());
    let scope = Scope::Machine {
        home: home.to_path_buf(),
    };
    scope
        .update(|registry| {
            registry.upsert_configuration(BackendConfiguration::new(
                "machine-local",
                BackendKind::Local,
            )?)?;
            registry.bind_source("github-small-tale-demo", "machine-local");
            Ok(())
        })
        .unwrap();
    let source = claims.bound("github-small-tale-demo").unwrap().unwrap();
    assert_eq!(source.configuration, "machine-local");
    assert_eq!(source.keying, HolderKeying::Required);
    assert!(claims.bound("jira-demo").unwrap().is_none());
    let claimed = claims
        .claim(
            "github-small-tale-demo",
            "42",
            "worker-a",
            Some("Session A"),
            LEASE,
        )
        .unwrap();
    assert_eq!(claimed.holder.unwrap().holder, "Session A");
    assert!(
        claims
            .release("github-small-tale-demo", "42", "worker-a")
            .unwrap()
    );
}

#[test]
fn hs2_3sj8jx_two_sessions_contend_and_the_loser_sees_the_decrypted_holder() {
    let f = local();
    let (a, b) = (f.session("a"), f.session("b"));
    for (connection, native) in TICKETS {
        let won = a
            .claim(connection, native, "worker-a", Some("Session A"), LEASE)
            .unwrap();
        let holder = won.holder.clone().unwrap();
        assert!(holder.mine);
        assert_eq!(holder.holder, "Session A");
        assert_eq!(holder.guarantee, Guarantee::ExclusiveWithFencing);
        assert!(won.automatic_handoff_safe && !won.provisional);

        let lost = b
            .claim(connection, native, "worker-b", Some("Session B"), LEASE)
            .unwrap_err();
        let TicketClaimError::Held { holder, .. } = &lost else {
            panic!("{lost}");
        };
        assert_eq!(holder.holder, "Session A");
        assert!(!holder.mine);
        assert_eq!(lost.code(), "held_by");

        let seen = b.status(connection, native, Some("worker-b")).unwrap();
        assert_eq!(seen.holder.as_ref().unwrap().holder, "Session A");
        assert!(!seen.holder.unwrap().mine);
        // B never held it, so it has nothing to renew or release.
        assert_eq!(
            b.renew(connection, native, "worker-b", LEASE)
                .unwrap_err()
                .code(),
            "not_held"
        );
        assert!(!b.release(connection, native, "worker-b").unwrap());
        assert!(a.status(connection, native, None).unwrap().holder.is_some());
    }
}

#[test]
fn hs2_3sj8jx_keyed_holder_fields_never_reach_the_backend_in_plain() {
    let f = local();
    f.session("a")
        .claim(
            "jira-demo",
            "DEMO-7",
            "worker-secret-id",
            Some("Label Text"),
            LEASE,
        )
        .unwrap();
    let claim = f
        .backend
        .get(&ticket_resource("jira-demo", "DEMO-7").unwrap())
        .unwrap()
        .unwrap();
    let stored = serde_json::to_string(&claim.metadata).unwrap();
    assert!(claim.metadata[WORKER_KEY].starts_with(crate::codec::HMAC_PREFIX));
    assert!(claim.metadata[LABEL_KEY].starts_with(crate::codec::ENC_PREFIX));
    assert!(!stored.contains("worker-secret-id") && !stored.contains("Label Text"));

    // A reader with another key cannot read the label and cannot tell it is its own.
    let other = Arc::new(LocalBackend::new(
        f.dir.path().join("backend"),
        f.clock.clone(),
        key(9),
    ));
    let reader = session(
        &f.dir.path().join("reader"),
        Some(bound(other, HolderKeying::Required)),
    );
    let seen = reader
        .status("jira-demo", "DEMO-7", Some("worker-secret-id"))
        .unwrap();
    let holder = seen.holder.unwrap();
    assert_eq!(holder.holder, UNREADABLE_HOLDER);
    assert!(!holder.mine);
}

#[test]
fn hs2_3sj8jx_expiry_follows_the_backend_clock_and_the_lapsed_holder_loses() {
    let f = local();
    let (a, b) = (f.session("a"), f.session("b"));
    let (connection, native) = TICKETS[0];
    a.claim(connection, native, "worker-a", None, LEASE)
        .unwrap();
    // The backend clock sits decades from this machine's: still live by the backend.
    assert!(a.renew(connection, native, "worker-a", LEASE).is_ok());
    f.clock.advance_ms(59_000);
    assert_eq!(
        b.claim(connection, native, "worker-b", None, LEASE)
            .unwrap_err()
            .code(),
        "held_by"
    );
    f.clock.advance_ms(2_000);
    let taken = b
        .claim(connection, native, "worker-b", None, LEASE)
        .unwrap();
    assert!(taken.holder.unwrap().mine);
    // A's renew is refused naming the loss, and its stale token is cleaned up.
    let lost = a.renew(connection, native, "worker-a", LEASE).unwrap_err();
    assert_eq!(lost.code(), "lost", "{lost}");
    assert_eq!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "not_held"
    );
}

#[test]
fn hs2_3sj8jx_a_repeat_claim_by_the_holder_renews_and_release_cleans_up() {
    let f = local();
    let a = f.session("a");
    let (connection, native) = TICKETS[1];
    let first = a
        .claim(connection, native, "worker-a", None, LEASE)
        .unwrap();
    f.clock.advance_ms(30_000);
    let again = a
        .claim(connection, native, "worker-a", None, LEASE)
        .unwrap();
    let (first, again) = (first.holder.unwrap(), again.holder.unwrap());
    assert_eq!(first.claim_id, again.claim_id);
    assert!(again.expires_at_ms > first.expires_at_ms);

    assert!(a.release(connection, native, "worker-a").unwrap());
    assert!(
        fs::read_dir(f.dir.path().join("a").join(LOCAL_ROOT_DIR).join(TOKENS_DIR))
            .unwrap()
            .next()
            .is_none()
    );
    // Idempotent, and the ticket is free for anyone.
    assert!(!a.release(connection, native, "worker-a").unwrap());
    assert!(a.status(connection, native, None).unwrap().holder.is_none());
    f.session("b")
        .claim(connection, native, "worker-b", None, LEASE)
        .unwrap();
}

#[test]
fn hs2_3sj8jx_a_lapsed_claim_release_still_cleans_up() {
    let f = local();
    let a = f.session("a");
    let (connection, native) = TICKETS[2];
    a.claim(connection, native, "worker-a", None, LEASE)
        .unwrap();
    f.clock.advance_ms(61_000);
    assert!(!a.release(connection, native, "worker-a").unwrap());
    assert_eq!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "not_held"
    );
}

#[test]
fn hs2_3sj8jx_resource_names_are_qualified_and_never_collide() {
    let raw = ticket_resource("jira-demo", "DEMO-7").unwrap();
    assert_eq!(raw.to_string(), "tickets.jira-demo/DEMO-7");
    // The same native id under two connections is two resources.
    assert_ne!(
        ticket_resource("github-a", "42").unwrap(),
        ticket_resource("github-b", "42").unwrap()
    );
    // Ids outside the grammar, or shaped like the digest form, are digested.
    let odd = ticket_resource("GitHub.Upper", "group/project#12").unwrap();
    assert!(odd.namespace().as_str().starts_with("tickets-h."));
    assert!(odd.resource().starts_with("x."));
    let shaped = ticket_resource("jira-demo", "x.abc").unwrap();
    assert_ne!(shaped.resource(), "x.abc");
    assert_eq!(ticket_resource("jira-demo", "x.abc").unwrap(), shaped);
    assert_eq!(ticket_resource("", "1").unwrap_err().code(), "invalid");
}

// --- Git-ref backend over a real bare remote: fail-closed, provisional, conflicts ---

struct Remote {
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

fn remote() -> Remote {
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
    Remote { dir, a, b }
}

impl Remote {
    fn session(&self, repo: &Path, offline: OfflinePolicy, keyed: bool) -> TicketClaims {
        let home = repo.join("machine-home");
        let keys: Option<Arc<dyn crate::codec::KeyProvider>> = keyed.then(|| {
            let provider: Arc<dyn crate::codec::KeyProvider> = key(3);
            provider
        });
        let backend = Arc::new(GitRefBackend::new(
            &home, "shared", repo, "origin", offline, keys,
        ));
        let mut source = bound(
            backend,
            if keyed {
                HolderKeying::Required
            } else {
                HolderKeying::Plain
            },
        );
        source.offline = offline;
        session(&home, Some(source))
    }

    fn offline(&self, repo: &Path) {
        let gone = self.dir.path().join("gone.git");
        git(
            repo,
            &["remote", "set-url", "origin", gone.to_str().unwrap()],
        );
    }

    fn reconnect(&self, repo: &Path) {
        let bare = self.dir.path().join("remote.git");
        git(
            repo,
            &["remote", "set-url", "origin", bare.to_str().unwrap()],
        );
    }
}

#[test]
fn hs2_3sj8jx_fail_closed_refuses_while_the_backend_is_unreachable() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::FailClosed, true);
    r.offline(&r.a);
    let (connection, native) = TICKETS[0];
    let error = a
        .claim(connection, native, "worker-a", None, LEASE)
        .unwrap_err();
    assert_eq!(error.code(), "backend_unreachable", "{error}");
    r.reconnect(&r.a);
    // Nothing was recorded: there is nothing to renew.
    assert_eq!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "not_held"
    );
    assert!(a.claim(connection, native, "worker-a", None, LEASE).is_ok());
}

#[test]
fn hs2_3sj8jx_a_provisional_claim_is_never_exclusive_and_reconciles_on_reconnect() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::Provisional, true);
    let (connection, native) = TICKETS[2];
    r.offline(&r.a);
    let provisional = a
        .claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    assert!(provisional.provisional);
    assert!(!provisional.automatic_handoff_safe);
    assert_eq!(
        provisional.holder.as_ref().unwrap().guarantee,
        Guarantee::AdvisoryOnly
    );
    let seen = a.status(connection, native, Some("worker-a")).unwrap();
    assert!(seen.provisional && !seen.automatic_handoff_safe);

    r.reconnect(&r.a);
    let confirmed = a.renew(connection, native, "worker-a", LEASE).unwrap();
    assert!(!confirmed.provisional);
    assert!(confirmed.automatic_handoff_safe);
    assert_eq!(
        confirmed.holder.unwrap().guarantee,
        Guarantee::ExclusiveWithFencing
    );
    // Another machine now sees the confirmed holder through the remote.
    let b = r.session(&r.b, OfflinePolicy::Provisional, true);
    let held = b
        .claim(connection, native, "worker-b", None, LEASE)
        .unwrap_err();
    let TicketClaimError::Held { holder, .. } = held else {
        panic!("{held}");
    };
    assert_eq!(holder.holder, "Session A");
}

#[test]
fn hs2_3sj8jx_a_provisional_claim_that_lost_is_a_conflict_until_released() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::Provisional, true);
    let b = r.session(&r.b, OfflinePolicy::Provisional, true);
    let (connection, native) = TICKETS[0];
    r.offline(&r.a);
    a.claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    b.claim(connection, native, "worker-b", Some("Session B"), LEASE)
        .unwrap();
    r.reconnect(&r.a);

    let conflict = a.renew(connection, native, "worker-a", LEASE).unwrap_err();
    assert_eq!(conflict.code(), "conflict", "{conflict}");
    assert!(conflict.to_string().contains("Session B"), "{conflict}");
    let seen = a.status(connection, native, Some("worker-a")).unwrap();
    assert_eq!(seen.conflict.as_deref(), Some("Session B"));
    assert!(!seen.automatic_handoff_safe);
    // Neither renew nor a fresh claim clears it; only a release does.
    assert_eq!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "conflict"
    );
    assert_eq!(
        a.claim(connection, native, "worker-a", None, LEASE)
            .unwrap_err()
            .code(),
        "conflict"
    );
    assert!(!a.release(connection, native, "worker-a").unwrap());
    assert!(
        a.status(connection, native, Some("worker-a"))
            .unwrap()
            .conflict
            .is_none()
    );
    // The winner is untouched.
    let winner = b.status(connection, native, Some("worker-b")).unwrap();
    assert!(winner.automatic_handoff_safe);
    assert!(winner.holder.unwrap().mine);
}

#[test]
fn hs2_3sj8jx_a_configuration_without_a_key_writes_plain_holders() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::FailClosed, false);
    let (connection, native) = TICKETS[1];
    let claimed = a
        .claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    let holder = claimed.holder.unwrap();
    assert_eq!(holder.holder, "Session A");
    assert!(holder.mine);
    let b = r.session(&r.b, OfflinePolicy::FailClosed, false);
    let seen = b.status(connection, native, Some("worker-b")).unwrap();
    assert_eq!(seen.holder.unwrap().holder, "Session A");
}

#[test]
fn hs2_3sj8jx_a_configured_key_that_is_missing_fails_closed() {
    let r = remote();
    // The configuration names a key (Required) but the backend has none.
    let home = r.a.join("machine-home");
    let backend = Arc::new(GitRefBackend::new(
        &home,
        "shared",
        &r.a,
        "origin",
        OfflinePolicy::FailClosed,
        None,
    ));
    let a = session(&home, Some(bound(backend.clone(), HolderKeying::Required)));
    let (connection, native) = TICKETS[2];
    let error = a
        .claim(connection, native, "worker-a", None, LEASE)
        .unwrap_err();
    assert_eq!(error.code(), "unsupported", "{error}");
    assert!(
        backend
            .get(&ticket_resource(connection, native).unwrap())
            .unwrap()
            .is_none()
    );
}

#[test]
fn hs2_jz7rg9_a_claim_lost_on_this_machine_is_told_to_its_worker_once() {
    let f = local();
    // One machine (one token store), two workers.
    let machine = f.session("machine");
    let (connection, native) = TICKETS[1];
    machine
        .claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    // The live holder is the record's own claim: nothing is lost.
    assert!(machine.reconcile(connection, native).unwrap().is_empty());
    f.clock.advance_ms(61_000);
    // Lapsed with no new holder: not a loss to tell.
    assert!(machine.reconcile(connection, native).unwrap().is_empty());
    machine
        .claim(connection, native, "worker-b", Some("Session B"), LEASE)
        .unwrap();

    let losses = machine.reconcile(connection, native).unwrap();
    assert_eq!(losses.len(), 1, "{losses:?}");
    let loss = &losses[0];
    assert_eq!(loss.worker, "worker-a");
    assert_eq!(loss.holder, "Session B");
    assert!(!loss.conflict);
    // Found once; pending until told.
    assert!(machine.reconcile(connection, native).unwrap().is_empty());
    assert_eq!(machine.pending_losses().unwrap(), losses);

    assert!(machine.take_notices(&["worker-b"]).unwrap().is_empty());
    let told = machine.take_notices(&["worker-a"]).unwrap();
    assert_eq!(told.len(), 1);
    assert!(
        told[0].message.contains("gitlab-demo-group/17") && told[0].message.contains("Session B"),
        "{}",
        told[0].message
    );
    assert!(!told[0].message.contains("worker-a"));
    assert!(machine.take_notices(&["worker-a"]).unwrap().is_empty());
    assert!(machine.pending_losses().unwrap().is_empty());

    // The worker's next renew still reports the loss and cleans up.
    assert_eq!(
        machine
            .renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "lost"
    );
    assert_eq!(
        machine
            .renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "not_held"
    );
    // The winner is untouched.
    assert!(
        machine
            .status(connection, native, Some("worker-b"))
            .unwrap()
            .automatic_handoff_safe
    );
}

#[test]
fn hs2_jz7rg9_acknowledging_a_released_loss_is_harmless() {
    let f = local();
    let machine = f.session("machine");
    let (connection, native) = TICKETS[0];
    machine
        .claim(connection, native, "worker-a", None, LEASE)
        .unwrap();
    f.clock.advance_ms(61_000);
    machine
        .claim(connection, native, "worker-b", None, LEASE)
        .unwrap();
    let losses = machine.reconcile(connection, native).unwrap();
    assert_eq!(losses.len(), 1);
    assert!(!machine.release(connection, native, "worker-a").unwrap());
    machine.acknowledge(&losses).unwrap();
    assert!(machine.pending_losses().unwrap().is_empty());
}

#[test]
fn hs2_jz7rg9_reconcile_turns_a_lost_provisional_claim_into_a_conflict() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::Provisional, true);
    let b = r.session(&r.b, OfflinePolicy::Provisional, true);
    let (connection, native) = TICKETS[2];
    r.offline(&r.a);
    a.claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    b.claim(connection, native, "worker-b", Some("Session B"), LEASE)
        .unwrap();
    r.reconnect(&r.a);

    let losses = a.reconcile(connection, native).unwrap();
    assert_eq!(losses.len(), 1);
    assert!(losses[0].conflict);
    assert_eq!(losses[0].holder, "Session B");
    let notices = a.take_notices(&["worker-a"]).unwrap();
    assert!(
        notices[0].message.contains("conflict"),
        "{}",
        notices[0].message
    );
    let seen = a.status(connection, native, Some("worker-a")).unwrap();
    assert_eq!(seen.conflict.as_deref(), Some("Session B"));
    assert!(!seen.automatic_handoff_safe);
    assert_eq!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "conflict"
    );
    assert!(!a.release(connection, native, "worker-a").unwrap());
    assert!(a.pending_losses().unwrap().is_empty());
}

#[test]
fn hs2_jz7rg9_a_promoted_provisional_claim_is_never_a_false_conflict() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::Provisional, true);
    let (connection, native) = TICKETS[0];
    r.offline(&r.a);
    a.claim(connection, native, "worker-a", None, LEASE)
        .unwrap();
    r.reconnect(&r.a);
    // Before the promoting renew the remote names no holder.
    assert!(a.reconcile(connection, native).unwrap().is_empty());
    assert!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap()
            .automatic_handoff_safe
    );
    // After it, the remote holder is this record's own claim.
    assert!(a.reconcile(connection, native).unwrap().is_empty());
    assert!(a.pending_losses().unwrap().is_empty());
}

#[test]
fn hs2_t0enzg_display_names_live_holders_from_one_list_and_leaves_out_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        session(dir.path(), None)
            .display("github-small-tale-demo", &["42"])
            .unwrap()
            .is_none(),
        "an unbound connection shows nothing"
    );
    let f = local();
    let (a, viewer) = (f.session("a"), f.session("viewer"));
    let connection = "github-small-tale-demo";
    // `x.7` is outside the resource grammar's plain form: it is stored hashed.
    for native in ["42", "x.7"] {
        a.claim(connection, native, "worker-a", Some("Session A"), LEASE)
            .unwrap();
    }
    // Another connection's claim on the same native id is a different resource.
    a.claim("gitlab-demo-group", "42", "worker-a", Some("Other"), LEASE)
        .unwrap();
    let shown = viewer
        .display(connection, &["42", "x.7", "43"])
        .unwrap()
        .unwrap();
    assert_eq!(
        shown.keys().map(String::as_str).collect::<Vec<_>>(),
        ["42", "x.7"]
    );
    let row = &shown["42"];
    assert_eq!(row.holder.as_deref(), Some("Session A"));
    assert!(!row.provisional && row.lost.is_none());
    let live = f
        .backend
        .get(&ticket_resource(connection, "42").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(row.expires_at.as_deref(), Some(live.expires_at.as_str()));
    // Nothing for an empty page; after expiry on the backend clock, nothing at all.
    assert!(viewer.display(connection, &[]).unwrap().unwrap().is_empty());
    f.clock.advance_ms(61_000);
    assert!(
        viewer
            .display(connection, &["42", "x.7"])
            .unwrap()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn hs2_t0enzg_display_shows_the_unreadable_marker_without_the_key() {
    let f = local();
    f.session("a")
        .claim("jira-demo", "DEMO-7", "worker-a", Some("Label Text"), LEASE)
        .unwrap();
    let other = Arc::new(LocalBackend::new(
        f.dir.path().join("backend"),
        f.clock.clone(),
        key(9),
    ));
    let reader = session(
        &f.dir.path().join("reader"),
        Some(bound(other, HolderKeying::Required)),
    );
    let shown = reader.display("jira-demo", &["DEMO-7"]).unwrap().unwrap();
    assert_eq!(shown["DEMO-7"].holder.as_deref(), Some(UNREADABLE_HOLDER));
    assert!(!serde_json::to_string(&shown).unwrap().contains("worker-a"));
}

#[test]
fn hs2_t0enzg_display_shows_a_loss_until_it_is_told_and_its_new_holder() {
    let f = local();
    let machine = f.session("machine");
    let (connection, native) = TICKETS[1];
    machine
        .claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    f.clock.advance_ms(61_000);
    machine
        .claim(connection, native, "worker-b", Some("Session B"), LEASE)
        .unwrap();
    assert_eq!(machine.reconcile(connection, native).unwrap().len(), 1);
    let shown = machine.display(connection, &[native]).unwrap().unwrap();
    let row = &shown[native];
    assert_eq!(row.holder.as_deref(), Some("Session B"));
    let lost = row.lost.as_ref().unwrap();
    assert_eq!(
        (lost.worker.as_str(), lost.holder.as_str()),
        ("worker-a", "Session B")
    );
    assert!(!lost.detected_at.is_empty());
    // Told once: the loss no longer shows, the live holder still does.
    machine.take_notices(&["worker-a"]).unwrap();
    let shown = machine.display(connection, &[native]).unwrap().unwrap();
    assert!(shown[native].lost.is_none());
    assert_eq!(shown[native].holder.as_deref(), Some("Session B"));
}

#[test]
fn hs2_t0enzg_display_marks_provisional_offline_and_a_conflict_after_reconnect() {
    let r = remote();
    let a = r.session(&r.a, OfflinePolicy::Provisional, true);
    let b = r.session(&r.b, OfflinePolicy::Provisional, true);
    let (connection, native) = TICKETS[0];
    r.offline(&r.a);
    a.claim(connection, native, "worker-a", Some("Session A"), LEASE)
        .unwrap();
    // The remote cannot be listed: the ticket this machine holds is read on its own.
    let shown = a.display(connection, &[native, "43"]).unwrap().unwrap();
    let row = &shown[native];
    assert_eq!(row.holder.as_deref(), Some("Session A"));
    assert!(
        row.provisional,
        "a provisional claim never shows as exclusive"
    );
    assert!(!shown.contains_key("43"));

    b.claim(connection, native, "worker-b", Some("Session B"), LEASE)
        .unwrap();
    r.reconnect(&r.a);
    assert_eq!(
        a.renew(connection, native, "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "conflict"
    );
    let shown = a.display(connection, &[native]).unwrap().unwrap();
    let row = &shown[native];
    assert_eq!(row.holder.as_deref(), Some("Session B"));
    assert!(!row.provisional);
    assert_eq!(row.lost.as_ref().unwrap().holder, "Session B");
    // Released, the conflict is gone; the winner still shows.
    assert!(!a.release(connection, native, "worker-a").unwrap());
    let shown = a.display(connection, &[native]).unwrap().unwrap();
    assert!(shown[native].lost.is_none());
    // A machine with nothing recorded cannot read an offline remote: the error surfaces.
    r.offline(&r.b);
    assert!(b.display(connection, &["99"]).is_err());
}

#[test]
fn hs2_sfq7c0_live_targets_list_each_connections_live_claims_only() {
    let local = local();
    let a = local.session("a");
    let (github, issue) = TICKETS[0];
    let (jira, key) = TICKETS[2];
    assert!(a.live_targets(github).unwrap().is_empty());
    a.claim(github, issue, "worker-a", None, LEASE).unwrap();
    a.claim(jira, key, "worker-a", None, LEASE).unwrap();
    assert_eq!(
        a.live_targets(github).unwrap(),
        [ticket_resource(github, issue).unwrap().to_string()]
    );
    // Another session sees the same backend state.
    assert_eq!(local.session("b").live_targets(jira).unwrap().len(), 1);
    // A lapsed claim is not live.
    local.clock.advance_ms(61_000);
    assert!(a.live_targets(github).unwrap().is_empty());
    let unbound = session(&local.dir.path().join("c"), None);
    assert_eq!(
        unbound.live_targets(github).unwrap_err().code(),
        "unsupported"
    );
}
