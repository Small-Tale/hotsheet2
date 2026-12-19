//! HS2-GSAA65: provider `claim-next` and the `claim-run` guard over a bound backend.
//! Sessions are separate homes (separate token stores) sharing one backend. The
//! provisional cases use the Git-ref backend over a real bare remote taken offline and
//! back. Connection ids, native ids and titles are synthetic.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hotsheet_model::{
    CloseReason, NoteKind, Priority, ReviewRequest, StartedPhase, Status, Ticket, Timestamp, Ulid,
};
use hotsheet_ticketing::{
    MutationContext, ProviderCapabilities, ProviderDescriptor, ProviderDraft, ProviderPatch,
};

use super::*;
use crate::backend::ClaimBackend;
use crate::clock::ManualClock;
use crate::codec::{ClaimKey, StaticKeyProvider};
use crate::config::OfflinePolicy;
use crate::gitref::GitRefBackend;
use crate::local::LocalBackend;
use crate::ticket_claims::{BoundSource, HolderKeying};

const GITHUB: &str = "github-small-tale-demo";
const JIRA: &str = "jira-demo";
const GITLAB: &str = "gitlab-demo-group";
const LEASE: Duration = Duration::from_secs(60);

fn ticket(connection: &str, native: &str, priority: Priority, up_next: bool) -> ApiTicket {
    let mut model = Ticket::new(
        Ulid::new(),
        format!("DEMO-{native}"),
        format!("Synthetic ticket {native}"),
        "task",
        "2026-12-01T00:00:00Z",
        "2026-12-01T00:00:00Z",
    );
    model.priority = priority;
    model.up_next = up_next;
    let mut api = ApiTicket::from_provider(&model, connection, None);
    api.native_id = native.to_owned();
    api
}

/// A provider that answers only its descriptor and its Up Next query, and counts reads.
struct FakeProvider {
    connection: String,
    provider: String,
    up_next: bool,
    tickets: Mutex<Vec<ApiTicket>>,
    queries: AtomicUsize,
}

impl FakeProvider {
    fn new(connection: &str, provider: &str, up_next: bool, tickets: Vec<ApiTicket>) -> Self {
        Self {
            connection: connection.into(),
            provider: provider.into(),
            up_next,
            tickets: Mutex::new(tickets),
            queries: AtomicUsize::new(0),
        }
    }
}

impl TicketProvider for FakeProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        let mut capabilities = ProviderCapabilities::git();
        capabilities.up_next = self.up_next;
        capabilities.claims = false;
        capabilities.native_store = false;
        ProviderDescriptor {
            ticket_prefix: None,
            color: None,
            unverified_recovery: false,
            identity_review_required: false,
            identity_mismatch: false,
            store_unavailable: false,
            connection_id: self.connection.clone(),
            provider: self.provider.clone(),
            display_name: "Demo".into(),
            locator: "demo/repo".into(),
            default: false,
            capabilities,
        }
    }
    fn query(&self, query: &TicketQuery) -> Result<Vec<ApiTicket>, ProviderError> {
        assert!(query.up_next_only && query.open_only);
        self.queries.fetch_add(1, Ordering::SeqCst);
        Ok(self.tickets.lock().unwrap().clone())
    }
    fn find_transfer(&self, _: &str) -> Result<Option<ApiTicket>, ProviderError> {
        unreachable!()
    }
    fn get(&self, _: &str) -> Result<ApiTicket, ProviderError> {
        unreachable!()
    }
    fn create(&self, _: MutationContext, _: ProviderDraft) -> Result<ApiTicket, ProviderError> {
        unreachable!()
    }
    fn update(&self, _: &str, _: Timestamp, _: ProviderPatch) -> Result<ApiTicket, ProviderError> {
        unreachable!()
    }
    fn add_note(
        &self,
        _: &str,
        _: MutationContext,
        _: NoteKind,
        _: String,
    ) -> Result<ApiTicket, ProviderError> {
        unreachable!()
    }
    fn close(
        &self,
        _: &str,
        _: Timestamp,
        _: CloseReason,
        _: Option<String>,
    ) -> Result<ApiTicket, ProviderError> {
        unreachable!()
    }
    fn assign(
        &self,
        _: &str,
        _: Timestamp,
        _: Option<Vec<String>>,
        _: Vec<ReviewRequest>,
    ) -> Result<ApiTicket, ProviderError> {
        unreachable!()
    }
    fn claim_next(
        &self,
        _: Timestamp,
        _: Timestamp,
        _: &str,
        _: Option<String>,
    ) -> Result<Option<ApiTicket>, ProviderError> {
        unreachable!("a process claim never calls the provider's own claim")
    }
    fn release(&self, _: &str, _: Timestamp, _: &str, _: bool) -> Result<ApiTicket, ProviderError> {
        unreachable!("a process claim never calls the provider's own release")
    }
    fn renew(
        &self,
        _: &str,
        _: Timestamp,
        _: Timestamp,
        _: &str,
    ) -> Result<ApiTicket, ProviderError> {
        unreachable!("a process claim never calls the provider's own renew")
    }
}

fn key(byte: u8) -> Arc<StaticKeyProvider> {
    Arc::new(StaticKeyProvider::new(ClaimKey::from_bytes([byte; 32])))
}

fn bound(
    backend: Arc<dyn ClaimBackend>,
    keying: HolderKeying,
    offline: OfflinePolicy,
) -> BoundSource {
    BoundSource {
        configuration: "shared".into(),
        binding_scope: "machine",
        offline,
        keying,
        backend,
    }
}

fn session(home: &Path, source: Option<BoundSource>) -> TicketClaims {
    TicketClaims::with_resolver(home, Arc::new(move |_: &str| Ok(source.clone())))
}

struct Local {
    dir: tempfile::TempDir,
    backend: Arc<LocalBackend>,
}

fn local() -> Local {
    let dir = tempfile::tempdir().unwrap();
    // A backend clock decades from this machine's, so client-clock expiry would show.
    let clock = Arc::new(ManualClock::new(1_000_000_000_000));
    let backend = Arc::new(LocalBackend::new(dir.path().join("backend"), clock, key(7)));
    Local { dir, backend }
}

impl Local {
    fn session(&self, name: &str) -> TicketClaims {
        session(
            &self.dir.path().join(name),
            Some(bound(
                self.backend.clone(),
                HolderKeying::Required,
                OfflinePolicy::FailClosed,
            )),
        )
    }
}

#[test]
fn hs2_gsaa65_candidates_are_open_unblocked_up_next_tickets_by_priority() {
    let mut started = ticket(GITHUB, "5", Priority::Default, true);
    started.status = Status::Started;
    let mut final_testing = ticket(GITHUB, "6", Priority::Highest, true);
    final_testing.status = Status::Started;
    final_testing.started_phase = Some(StartedPhase::FinalTesting);
    let mut blocked = ticket(GITHUB, "7", Priority::Highest, true);
    blocked.blocked_by = vec!["8".into()];
    let mut backlog = ticket(GITHUB, "9", Priority::Highest, true);
    backlog.status = Status::Backlog;
    let mut done = ticket(GITHUB, "10", Priority::Highest, true);
    done.status = Status::Completed;
    let tickets = vec![
        ticket(GITHUB, "1", Priority::Low, true),
        ticket(GITHUB, "2", Priority::High, true),
        ticket(GITHUB, "3", Priority::Highest, false),
        started,
        ticket(GITHUB, "4", Priority::High, true),
        final_testing,
        blocked,
        backlog,
        done,
    ];
    let order: Vec<String> = up_next_candidates(tickets)
        .into_iter()
        .map(|t| t.native_id)
        .collect();
    // Priority first; the provider's own order within a priority.
    assert_eq!(order, ["2", "4", "5", "1"]);
}

#[test]
fn hs2_gsaa65_an_unbound_source_is_refused_before_the_provider_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let claims = session(dir.path(), None);
    let provider = FakeProvider::new(
        GITHUB,
        "github",
        true,
        vec![ticket(GITHUB, "1", Priority::Default, true)],
    );
    let error = claims
        .claim_next(&provider, "worker-a", None, LEASE)
        .unwrap_err();
    assert_eq!(error.code(), "unsupported");
    assert!(
        error.to_string().contains("resource source bind"),
        "{error}"
    );
    assert_eq!(provider.queries.load(Ordering::SeqCst), 0);
}

#[test]
fn hs2_gsaa65_a_source_without_up_next_keeps_its_explicit_unsupported_error() {
    let l = local();
    let claims = l.session("a");
    let provider = FakeProvider::new(
        GITLAB,
        "gitlab",
        false,
        vec![ticket(GITLAB, "17", Priority::Default, true)],
    );
    let error = claims
        .claim_next(&provider, "worker-a", None, LEASE)
        .unwrap_err();
    assert_eq!(error.code(), "unsupported");
    assert!(matches!(error, ClaimNextError::UpNextUnsupported { .. }));
    assert!(error.to_string().contains("gitlab"), "{error}");
    assert_eq!(provider.queries.load(Ordering::SeqCst), 0);
    // Nothing was claimed.
    assert!(claims.status(GITLAB, "17", None).unwrap().holder.is_none());
}

#[test]
fn hs2_gsaa65_two_sessions_never_take_the_same_ticket() {
    for (connection, provider_kind, natives) in [
        (GITHUB, "github", ["41", "42"]),
        (JIRA, "jira", ["DEMO-1", "DEMO-2"]),
    ] {
        let l = local();
        let a = l.session("a");
        let b = l.session("b");
        let provider = FakeProvider::new(
            connection,
            provider_kind,
            true,
            vec![
                ticket(connection, natives[0], Priority::High, true),
                ticket(connection, natives[1], Priority::Default, true),
            ],
        );
        let first = a
            .claim_next(&provider, "worker-a", Some("Session A"), LEASE)
            .unwrap()
            .unwrap();
        assert_eq!(first.ticket.native_id, natives[0]);
        assert!(first.status.automatic_handoff_safe);
        assert!(!first.status.provisional);

        let second = b
            .claim_next(&provider, "worker-b", Some("Session B"), LEASE)
            .unwrap()
            .unwrap();
        assert_eq!(second.ticket.native_id, natives[1]);
        assert_eq!(second.held, [natives[0]]);

        // Every candidate is held now: by another session, or by the worker itself.
        assert!(
            b.claim_next(&provider, "worker-b", None, LEASE)
                .unwrap()
                .is_none()
        );
        assert!(
            a.claim_next(&provider, "worker-a", None, LEASE)
                .unwrap()
                .is_none()
        );

        // A release hands the ticket to the next caller.
        assert!(a.release(connection, natives[0], "worker-a").unwrap());
        let next = b
            .claim_next(&provider, "worker-b", None, LEASE)
            .unwrap()
            .unwrap();
        assert_eq!(next.ticket.native_id, natives[0]);
    }
}

#[test]
fn hs2_gsaa65_candidates_of_another_connection_are_never_claimed() {
    let l = local();
    let claims = l.session("a");
    let picked = claims
        .claim_first(
            GITHUB,
            vec![
                ticket(JIRA, "DEMO-1", Priority::Highest, true),
                ticket(GITHUB, "1", Priority::Default, true),
            ],
            "worker-a",
            None,
            LEASE,
        )
        .unwrap()
        .unwrap();
    assert_eq!(picked.ticket.native_id, "1");
    assert!(
        claims
            .status(JIRA, "DEMO-1", None)
            .unwrap()
            .holder
            .is_none()
    );
}

#[test]
fn hs2_gsaa65_renew_exclusive_guards_only_this_workers_confirmed_claim() {
    let l = local();
    let a = l.session("a");
    let b = l.session("b");
    a.claim(GITHUB, "42", "worker-a", Some("Session A"), LEASE)
        .unwrap();
    let status = a.renew_exclusive(GITHUB, "42", "worker-a", LEASE).unwrap();
    assert!(status.automatic_handoff_safe);
    // Another session holds nothing here.
    assert_eq!(
        b.renew_exclusive(GITHUB, "42", "worker-b", LEASE)
            .unwrap_err()
            .code(),
        "not_held"
    );
    // After release there is nothing to guard.
    assert!(a.release(GITHUB, "42", "worker-a").unwrap());
    assert_eq!(
        a.renew_exclusive(GITHUB, "42", "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "not_held"
    );
}

#[test]
fn hs2_gsaa65_exclusive_refuses_each_non_exclusive_standing() {
    let l = local();
    let a = l.session("a");
    let mut status = a.claim(GITHUB, "42", "worker-a", None, LEASE).unwrap();
    assert!(exclusive(&status).is_ok());
    let mut other = status.clone();
    other.holder.as_mut().unwrap().mine = false;
    let mut advisory = status.clone();
    advisory.automatic_handoff_safe = false;
    let mut provisional = status.clone();
    provisional.provisional = true;
    status.conflict = Some("Session B".into());
    for (case, standing) in [
        (status, "conflicted"),
        (provisional, "provisional"),
        (other, "not this worker's"),
        (advisory, "advisory"),
    ] {
        let error = exclusive(&case).unwrap_err();
        assert_eq!(error.code(), "not_exclusive");
        assert!(error.to_string().contains(standing), "{error}");
    }
}

// --- Git-ref backend over a real bare remote: provisional claims are never exclusive ---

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
    fn session(&self, repo: &Path) -> TicketClaims {
        let home = repo.join("machine-home");
        let keys: Option<Arc<dyn crate::codec::KeyProvider>> = Some(key(3));
        let backend = Arc::new(GitRefBackend::new(
            &home,
            "shared",
            repo,
            "origin",
            OfflinePolicy::Provisional,
            keys,
        ));
        session(
            &home,
            Some(bound(
                backend,
                HolderKeying::Required,
                OfflinePolicy::Provisional,
            )),
        )
    }

    fn set_url(&self, repo: &Path, name: &str) {
        let url = self.dir.path().join(name);
        git(
            repo,
            &["remote", "set-url", "origin", url.to_str().unwrap()],
        );
    }
}

#[test]
fn hs2_gsaa65_an_offline_claim_next_is_provisional_and_never_guards_claim_run() {
    let r = remote();
    let a = r.session(&r.a);
    let provider = FakeProvider::new(
        JIRA,
        "jira",
        true,
        vec![ticket(JIRA, "DEMO-7", Priority::Default, true)],
    );
    r.set_url(&r.a, "gone.git");
    let claimed = a
        .claim_next(&provider, "worker-a", Some("Session A"), LEASE)
        .unwrap()
        .unwrap();
    assert!(claimed.status.provisional);
    assert!(!claimed.status.automatic_handoff_safe);
    // While the backend is unreachable the guard refuses: the claim stays provisional.
    let refused = a
        .renew_exclusive(JIRA, "DEMO-7", "worker-a", LEASE)
        .unwrap_err();
    assert_eq!(refused.code(), "not_exclusive");
    assert!(refused.to_string().contains("provisional"), "{refused}");
    // The provisional claim is still held, and claim-next does not take it twice.
    assert!(
        a.claim_next(&provider, "worker-a", None, LEASE)
            .unwrap()
            .is_none()
    );

    // Back online, the renew confirms it and the guard accepts it.
    r.set_url(&r.a, "remote.git");
    let confirmed = a
        .renew_exclusive(JIRA, "DEMO-7", "worker-a", LEASE)
        .unwrap();
    assert!(confirmed.automatic_handoff_safe && !confirmed.provisional);
}

#[test]
fn hs2_gsaa65_a_provisional_claim_that_lost_is_a_conflict_the_guard_refuses() {
    let r = remote();
    let a = r.session(&r.a);
    let b = r.session(&r.b);
    let provider = FakeProvider::new(
        GITHUB,
        "github",
        true,
        vec![ticket(GITHUB, "42", Priority::Default, true)],
    );
    r.set_url(&r.a, "gone.git");
    let provisional = a
        .claim_next(&provider, "worker-a", Some("Session A"), LEASE)
        .unwrap()
        .unwrap();
    assert!(provisional.status.provisional);
    // Meanwhile another machine takes the ticket through the reachable remote.
    let won = b
        .claim_next(&provider, "worker-b", Some("Session B"), LEASE)
        .unwrap()
        .unwrap();
    assert!(won.status.automatic_handoff_safe);

    r.set_url(&r.a, "remote.git");
    let conflict = a
        .renew_exclusive(GITHUB, "42", "worker-a", LEASE)
        .unwrap_err();
    assert_eq!(conflict.code(), "conflict", "{conflict}");
    // The conflict blocks the guard and claim-next until the worker releases it.
    assert_eq!(
        a.renew_exclusive(GITHUB, "42", "worker-a", LEASE)
            .unwrap_err()
            .code(),
        "conflict"
    );
    assert!(
        a.claim_next(&provider, "worker-a", None, LEASE)
            .unwrap()
            .is_none()
    );
    assert!(!a.release(GITHUB, "42", "worker-a").unwrap());
}
