//! Persisted-grant transitions of the `oauth_refresh` strategy (HS2-BTPA9Q). Synthetic
//! values only.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use hotsheet_sync::LockExt;

use super::fixtures::{FakeClock, FakeTokenEndpoint, MemorySecrets};
use super::*;

const T0: i64 = 1_800_000_000;

fn minted(access: &str, expires_in: Option<i64>, refresh: Option<&str>) -> MintedToken {
    MintedToken {
        access_token: access.into(),
        expires_in,
        refresh_token: refresh.map(SecretString::from),
        details: serde_json::Map::new(),
    }
}

/// A secret store that counts writes and reads.
#[derive(Clone, Default)]
struct Counting {
    inner: MemorySecrets,
    sets: Arc<AtomicUsize>,
    gets: Arc<AtomicUsize>,
}

impl SecretStore for Counting {
    fn set(&self, account: &str, secret: &str) -> Result<(), SecretError> {
        self.sets.fetch_add(1, Ordering::SeqCst);
        self.inner.set(account, secret)
    }
    fn get(&self, account: &str) -> Result<Option<String>, SecretError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.get(account)
    }
    fn delete(&self, account: &str) -> Result<bool, SecretError> {
        self.inner.delete(account)
    }
}

fn stored(secrets: &impl SecretStore, account: &str) -> Grant {
    serde_json::from_str(&secrets.get(account).unwrap().unwrap()).unwrap()
}

fn oauth_resolver(
    secrets: &Counting,
    account: &str,
    clock: &FakeClock,
    endpoint: &FakeTokenEndpoint,
) -> (Resolver<Counting>, CredentialRef) {
    let mut resolver = Resolver::new(secrets.clone(), Box::new(clock.clone()));
    let reference = CredentialRef(format!("ref-{account}"));
    resolver.register(
        reference.clone(),
        Source::OAuthRefresh {
            grant: Box::new(SecretGrant::new(secrets.clone(), account)),
            endpoint: Box::new(endpoint.clone()),
        },
        Capabilities::of(&[Strategy::OAuthRefresh]),
    );
    (resolver, reference)
}

fn calls(endpoint: &FakeTokenEndpoint) -> usize {
    endpoint.calls.load(Ordering::SeqCst)
}

/// A minted access token outlives the process: a new resolver (a new CLI process, empty
/// cache) returns the persisted token without minting until it is due.
#[test]
fn hs2_btpa9q_a_valid_persisted_token_is_reused_by_a_new_process() {
    let secrets = Counting::default();
    secrets.set("synthetic:reuse", "refresh-1").unwrap();
    let clock = FakeClock::at(T0);
    let endpoint = FakeTokenEndpoint::default();
    endpoint.answer(Ok(minted("access-1", Some(600), None)));
    let (first, reference) = oauth_resolver(&secrets, "synthetic:reuse", &clock, &endpoint);
    assert_eq!(first.resolve(&reference, "c").unwrap().value, "access-1");
    drop(first);
    // A later process.
    clock.advance(600 - EXPIRY_MARGIN - 1);
    let (second, reference) = oauth_resolver(&secrets, "synthetic:reuse", &clock, &endpoint);
    let resolved = second.resolve(&reference, "c").unwrap();
    assert_eq!(
        resolved,
        Resolved {
            value: "access-1".into(),
            expires_at: T0 + 600
        }
    );
    assert_eq!(calls(&endpoint), 1, "the persisted token is reused");
    // Inside the margin of a fresh process: due, so it refreshes with the kept grant.
    clock.advance(1);
    endpoint.answer(Ok(minted("access-2", Some(600), None)));
    let (third, reference) = oauth_resolver(&secrets, "synthetic:reuse", &clock, &endpoint);
    assert_eq!(third.resolve(&reference, "c").unwrap().value, "access-2");
    assert_eq!(*endpoint.seen.lock_or_recover(), ["refresh-1", "refresh-1"]);
}

/// The minted access token, its expiry, provider details and the rotated refresh token land
/// in one write; a refresh that does not rotate keeps the previous refresh token.
#[test]
fn hs2_btpa9q_a_refresh_saves_access_and_rotated_refresh_in_one_write() {
    let secrets = Counting::default();
    secrets.set("synthetic:rotate", "refresh-1").unwrap();
    let writes_before = secrets.sets.load(Ordering::SeqCst);
    let clock = FakeClock::at(T0);
    let endpoint = FakeTokenEndpoint::default();
    let mut rotated = minted("access-1", Some(600), Some("refresh-2"));
    rotated
        .details
        .insert("token_type".into(), serde_json::json!("bearer"));
    endpoint.answer(Ok(rotated));
    let (resolver, reference) = oauth_resolver(&secrets, "synthetic:rotate", &clock, &endpoint);
    resolver.resolve(&reference, "c").unwrap();
    assert_eq!(secrets.sets.load(Ordering::SeqCst) - writes_before, 1);
    let grant = stored(&secrets, "synthetic:rotate");
    assert_eq!(
        grant.access_token.as_ref().map(SecretString::expose),
        Some("access-1")
    );
    assert_eq!(
        grant.refresh_token.as_ref().map(SecretString::expose),
        Some("refresh-2")
    );
    assert_eq!(grant.expires_at, Some(T0 + 600));
    assert_eq!(grant.details["token_type"], "bearer");
    // Not rotated: the previous refresh token stays with the new access token.
    clock.advance(600);
    resolver.invalidate(&reference);
    endpoint.answer(Ok(minted("access-2", Some(600), None)));
    assert_eq!(resolver.resolve(&reference, "c").unwrap().value, "access-2");
    assert_eq!(secrets.sets.load(Ordering::SeqCst) - writes_before, 2);
    let grant = stored(&secrets, "synthetic:rotate");
    assert_eq!(
        grant.refresh_token.as_ref().map(SecretString::expose),
        Some("refresh-2")
    );
    assert_eq!(grant.expires_at, Some(T0 + 1200));
    assert!(grant.details.is_empty(), "details follow the latest mint");
    assert_eq!(*endpoint.seen.lock_or_recover(), ["refresh-1", "refresh-2"]);
}

/// Revoked and transient endpoint failures leave the persisted grant untouched; a revoked
/// grant also clears the cache, and the next successful refresh recovers.
#[test]
fn hs2_btpa9q_revoked_and_transient_failures_write_nothing() {
    let secrets = Counting::default();
    let account = "synthetic:failures";
    let expired = Grant {
        refresh_token: Some("refresh-1".into()),
        access_token: Some("access-old".into()),
        expires_at: Some(T0 - 1),
        details: serde_json::Map::new(),
    };
    SecretGrant::new(secrets.clone(), account)
        .save(&expired)
        .unwrap();
    let writes = || secrets.sets.load(Ordering::SeqCst);
    let before = writes();
    let clock = FakeClock::at(T0);
    let endpoint = FakeTokenEndpoint::default();
    let (resolver, reference) = oauth_resolver(&secrets, account, &clock, &endpoint);
    endpoint.answer(Err(EndpointError::Revoked));
    assert_eq!(
        resolver.resolve(&reference, "c"),
        Err(CredentialError::Revoked(reference.0.clone()))
    );
    endpoint.answer(Err(EndpointError::Failed("synthetic timeout".into())));
    assert_eq!(
        resolver.resolve(&reference, "c"),
        Err(CredentialError::Source("synthetic timeout".into()))
    );
    assert_eq!(writes(), before);
    assert_eq!(stored(&secrets, account), expired);
    endpoint.answer(Ok(minted("access-new", Some(600), None)));
    assert_eq!(
        resolver.resolve(&reference, "c").unwrap().value,
        "access-new"
    );
    assert_eq!(calls(&endpoint), 3);
}

/// No stored grant, a due grant without a refresh token and an unreadable grant fail
/// explicitly without calling the endpoint.
#[test]
fn hs2_btpa9q_missing_refreshless_and_malformed_grants_fail_explicitly() {
    let secrets = Counting::default();
    let clock = FakeClock::at(T0);
    let endpoint = FakeTokenEndpoint::default();
    let (resolver, reference) = oauth_resolver(&secrets, "synthetic:absent", &clock, &endpoint);
    assert_eq!(
        resolver.resolve(&reference, "c"),
        Err(CredentialError::Missing(reference.0.clone()))
    );
    SecretGrant::new(secrets.clone(), "synthetic:no-refresh")
        .save(&Grant {
            access_token: Some("access-old".into()),
            expires_at: Some(T0),
            ..Grant::default()
        })
        .unwrap();
    let (resolver, reference) = oauth_resolver(&secrets, "synthetic:no-refresh", &clock, &endpoint);
    assert_eq!(
        resolver.resolve(&reference, "c"),
        Err(CredentialError::Expired(reference.0.clone()))
    );
    secrets.set("synthetic:malformed", "{not json").unwrap();
    let (resolver, reference) = oauth_resolver(&secrets, "synthetic:malformed", &clock, &endpoint);
    assert!(matches!(
        resolver.resolve(&reference, "c"),
        Err(CredentialError::Source(reason)) if reason.starts_with("stored grant is invalid")
    ));
    assert_eq!(calls(&endpoint), 0);
}

/// A grant whose access token does not expire is reused indefinitely.
#[test]
fn hs2_btpa9q_a_non_expiring_access_token_is_reused() {
    let secrets = Counting::default();
    secrets.set("synthetic:forever", "refresh-1").unwrap();
    let clock = FakeClock::at(T0);
    let endpoint = FakeTokenEndpoint::default();
    endpoint.answer(Ok(minted("access-forever", None, None)));
    let (resolver, reference) = oauth_resolver(&secrets, "synthetic:forever", &clock, &endpoint);
    assert_eq!(
        resolver.resolve(&reference, "c").unwrap().expires_at,
        i64::MAX
    );
    assert_eq!(stored(&secrets, "synthetic:forever").expires_at, None);
    clock.advance(10 * 365 * 24 * 3600);
    let (later, reference) = oauth_resolver(&secrets, "synthetic:forever", &clock, &endpoint);
    assert_eq!(
        later.resolve(&reference, "c").unwrap().value,
        "access-forever"
    );
    assert_eq!(calls(&endpoint), 1);
}

/// A store hook that refuses (GitHub's re-check of its reviewed read) stops the refresh
/// before the endpoint or before the token is handed out.
#[test]
fn hs2_btpa9q_a_refused_check_or_save_returns_no_token() {
    struct Guarded {
        inner: SecretGrant<MemorySecrets>,
        refuse_refresh: bool,
        refuse_save: bool,
    }
    impl GrantStore for Guarded {
        fn load(&self) -> Result<Option<Grant>, CredentialError> {
            self.inner.load()
        }
        fn save(&self, grant: &Grant) -> Result<(), CredentialError> {
            if self.refuse_save {
                return Err(CredentialError::Source("synthetic save refusal".into()));
            }
            self.inner.save(grant)
        }
        fn before_refresh(&self) -> Result<(), CredentialError> {
            if self.refuse_refresh {
                return Err(CredentialError::Source("synthetic check refusal".into()));
            }
            Ok(())
        }
        fn lock_key(&self) -> String {
            self.inner.lock_key()
        }
    }
    let secrets = MemorySecrets::default();
    secrets.set("synthetic:guarded", "refresh-1").unwrap();
    let endpoint = FakeTokenEndpoint::default();
    let capabilities = Capabilities::of(&[Strategy::OAuthRefresh]);
    let reference = CredentialRef("synthetic-guarded".into());
    let store = |refuse_refresh, refuse_save| Guarded {
        inner: SecretGrant::new(secrets.clone(), "synthetic:guarded"),
        refuse_refresh,
        refuse_save,
    };
    assert_eq!(
        resolve_grant(
            &reference,
            &store(true, false),
            &endpoint,
            &capabilities,
            T0,
            "c"
        ),
        Err(CredentialError::Source("synthetic check refusal".into()))
    );
    assert_eq!(calls(&endpoint), 0);
    endpoint.answer(Ok(minted("access-1", Some(600), Some("refresh-2"))));
    assert_eq!(
        resolve_grant(
            &reference,
            &store(false, true),
            &endpoint,
            &capabilities,
            T0,
            "c"
        ),
        Err(CredentialError::Source("synthetic save refusal".into()))
    );
    assert_eq!(calls(&endpoint), 1);
    assert_eq!(
        secrets.get("synthetic:guarded").unwrap().as_deref(),
        Some("refresh-1")
    );
    // A provider without oauth_refresh never reads the grant.
    let counting = Counting::default();
    assert_eq!(
        resolve_grant(
            &reference,
            &SecretGrant::new(counting.clone(), "synthetic:static-only"),
            &endpoint,
            &Capabilities::of(&[Strategy::Static]),
            T0,
            "c"
        ),
        Err(CredentialError::Unsupported {
            strategy: "oauth_refresh"
        })
    );
    assert_eq!(counting.gets.load(Ordering::SeqCst), 0);
}

/// Two callers that both find the grant due mint once: the second waits for the refresh
/// lock, reads the grant again and reuses the token the first one saved. Without the lock
/// and re-read, a rotating provider would see the old refresh token twice.
#[test]
fn hs2_btpa9q_concurrent_refreshes_of_one_grant_mint_once() {
    struct Signalled {
        inner: SecretGrant<MemorySecrets>,
        loaded: Mutex<Option<mpsc::Sender<()>>>,
    }
    impl GrantStore for Signalled {
        fn load(&self) -> Result<Option<Grant>, CredentialError> {
            let grant = self.inner.load();
            if let Some(loaded) = self.loaded.lock_or_recover().take() {
                loaded.send(()).unwrap();
            }
            grant
        }
        fn reload(&self) -> Result<Option<Grant>, CredentialError> {
            self.inner.load()
        }
        fn save(&self, grant: &Grant) -> Result<(), CredentialError> {
            self.inner.save(grant)
        }
        fn lock_key(&self) -> String {
            self.inner.lock_key()
        }
    }
    struct Blocking {
        entered: mpsc::Sender<()>,
        proceed: Mutex<mpsc::Receiver<()>>,
        calls: AtomicUsize,
    }
    impl TokenEndpoint for Blocking {
        fn refresh(&self, refresh_token: &str) -> Result<MintedToken, EndpointError> {
            assert_eq!(refresh_token, "refresh-1");
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.entered.send(()).unwrap();
            self.proceed.lock_or_recover().recv().unwrap();
            Ok(minted("access-shared", Some(600), Some("refresh-2")))
        }
    }
    let secrets = MemorySecrets::default();
    let account = "synthetic:concurrent";
    secrets.set(account, "refresh-1").unwrap();
    let capabilities = Capabilities::of(&[Strategy::OAuthRefresh]);
    let reference = CredentialRef("synthetic-concurrent".into());
    let (entered_tx, entered_rx) = mpsc::channel();
    let (proceed_tx, proceed_rx) = mpsc::channel();
    let (loaded_tx, loaded_rx) = mpsc::channel();
    let first_endpoint = Blocking {
        entered: entered_tx,
        proceed: Mutex::new(proceed_rx),
        calls: AtomicUsize::new(0),
    };
    // The second caller must never mint; if it did, it fails at once instead of blocking.
    let second_endpoint = FakeTokenEndpoint::default();
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            let store = SecretGrant::new(secrets.clone(), account);
            resolve_grant(&reference, &store, &first_endpoint, &capabilities, T0, "a")
        });
        // The first caller holds the refresh lock inside the endpoint.
        entered_rx.recv().unwrap();
        let second = scope.spawn(|| {
            let store = Signalled {
                inner: SecretGrant::new(secrets.clone(), account),
                loaded: Mutex::new(Some(loaded_tx)),
            };
            resolve_grant(&reference, &store, &second_endpoint, &capabilities, T0, "b")
        });
        // The second caller has seen the due grant and now heads for the lock.
        loaded_rx.recv().unwrap();
        proceed_tx.send(()).unwrap();
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(first.unwrap().value, "access-shared");
    assert_eq!(second.unwrap().value, "access-shared");
    assert_eq!(first_endpoint.calls.load(Ordering::SeqCst), 1);
    assert_eq!(calls(&second_endpoint), 0);
    let grant = stored(&secrets, account);
    assert_eq!(
        grant.refresh_token.as_ref().map(SecretString::expose),
        Some("refresh-2")
    );
}

/// The grant prints redacted, and the audit events of a refresh and a persisted reuse name
/// the outcome but never a token.
#[test]
fn hs2_btpa9q_grants_and_their_audit_events_never_show_a_token() {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock_or_recover().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let grant = Grant {
        refresh_token: Some("refresh-secret".into()),
        access_token: Some("access-secret".into()),
        expires_at: Some(T0),
        details: serde_json::Map::new(),
    };
    let printed = format!("{grant:?}");
    assert!(
        !printed.contains("refresh-secret") && !printed.contains("access-secret"),
        "{printed}"
    );
    let capture = Capture::default();
    let writer = capture.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .with_ansi(false)
        .finish();
    let secrets = MemorySecrets::default();
    secrets.set("synthetic:audit", "refresh-secret").unwrap();
    let endpoint = FakeTokenEndpoint::default();
    endpoint.answer(Ok(minted(
        "access-secret",
        Some(600),
        Some("rotated-secret"),
    )));
    let store = SecretGrant::new(secrets, "synthetic:audit");
    let capabilities = Capabilities::of(&[Strategy::OAuthRefresh]);
    let reference = CredentialRef("synthetic-audit".into());
    tracing::subscriber::with_default(subscriber, || {
        resolve_grant(
            &reference,
            &store,
            &endpoint,
            &capabilities,
            T0,
            "audit-consumer",
        )
        .unwrap();
        resolve_grant(
            &reference,
            &store,
            &endpoint,
            &capabilities,
            T0,
            "audit-consumer",
        )
        .unwrap();
    });
    let log = String::from_utf8(capture.0.lock_or_recover().clone()).unwrap();
    assert_eq!(log.matches("credential resolved").count(), 2, "{log}");
    assert!(
        log.contains("refreshed") && log.contains("persisted") && log.contains("oauth_refresh"),
        "{log}"
    );
    assert!(
        !log.contains("access-secret")
            && !log.contains("refresh-secret")
            && !log.contains("rotated-secret"),
        "{log}"
    );
}
