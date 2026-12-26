use std::time::{Duration, Instant};

use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, Job, JobKind, NewJob, Outcome,
    ProducerFamily, TicketLink,
};
use hotsheet_model::{Timestamp, Ulid};
use hotsheet_ticketing::checkouts::{CheckoutRegistry, TicketSource};
use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};

use super::*;
use crate::events::ChangeEvent;

struct Fixture {
    _directory: tempfile::TempDir,
    state: AppState,
    source: FsStore,
    checkout: String,
    ticket: Ulid,
}

impl Fixture {
    fn new() -> Self {
        Self::with_name("project")
    }

    fn with_name(name: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let primary =
            FsStore::init_git(directory.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let home = directory.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let state = AppState::new(primary, "synthetic-secret".into())
            .unwrap()
            .with_machine_home(home.clone())
            .with_checkout_registry(home.join("checkouts.json"));
        let source =
            FsStore::init_git(directory.path().join("source"), &StoreMetadata::new("HS")).unwrap();
        let project = directory.path().join(name);
        std::fs::create_dir(&project).unwrap();
        let checkout = CheckoutRegistry::new(home.join("checkouts.json"))
            .register(&project, Some("project"), None, vec![source.root().into()])
            .unwrap()
            .id;
        let ticket = ops::create(
            &source,
            Ulid::new(),
            "HS",
            Timestamp::from_datetime(time::OffsetDateTime::now_utc()),
            NewTicket {
                title: "Synthetic spawning ticket".into(),
                ..NewTicket::default()
            },
        )
        .unwrap()
        .id;
        Self {
            _directory: directory,
            state,
            source,
            checkout,
            ticket,
        }
    }

    fn finish(&self) -> Job {
        let store = JobStore::at(self.state.machine_home());
        let job = store
            .create(NewJob {
                checkout_id: self.checkout.clone(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic".into(),
                },
                job_key: "synthetic".into(),
                title: "Synthetic private title".into(),
                capabilities: Capabilities::default(),
                ticket: Some(TicketLink {
                    connection_id: TicketSource::git(self.source.root()).connection_id,
                    native_id: self.ticket.to_string(),
                }),
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let (_, token) = store
            .acquire(
                &self.checkout,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        let outcome = Outcome::default();
        // A repeated identical finish is a no-op and must not add a second note.
        for _ in 0..2 {
            store
                .finish(
                    &self.checkout,
                    &job.id,
                    &token,
                    FinalStatus::Succeeded,
                    outcome.clone(),
                )
                .unwrap();
        }
        job
    }

    fn note_ids(&self) -> Vec<String> {
        self.source
            .read_ticket(&self.ticket)
            .unwrap()
            .notes
            .iter()
            .map(|note| note.id.to_string())
            .collect()
    }

    /// Wait for the worker to write `count` notes; it reacts to events, not a timer.
    async fn notes(&self, count: usize) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let ids = self.note_ids();
            if ids.len() >= count || Instant::now() > deadline {
                return ids;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_bdh12x_server_catches_up_at_startup_and_delivers_on_job_changes() {
    verify_qualified_delivery(Fixture::new()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_v9jf3z_long_registered_checkout_routes_qualified_results() {
    let fx = Fixture::with_name(&"x".repeat(116));
    assert_eq!(fx.checkout.len(), 129);
    verify_qualified_delivery(fx).await;
}

async fn verify_qualified_delivery(fx: Fixture) {
    // A result left pending before this server started.
    let before = fx.finish();
    let _worker = spawn_job_results(fx.state.clone());
    assert_eq!(fx.notes(1).await, vec![before.id.clone()]);

    let after = fx.finish();
    let event = ChangeEvent {
        cursor: None,
        store: fx.checkout.clone(),
        kind: crate::job_watch::CHANGE_KIND.into(),
        id: String::new(),
        slug: String::new(),
        message: None,
        activity: None,
        assignment: None,
        turn: None,
        live: None,
        milestone: None,
    };
    // A repeated event delivers nothing twice.
    for _ in 0..3 {
        let _ = fx.state.events.send(event.clone());
    }
    let mut ids = fx.notes(2).await;
    ids.sort();
    let mut expected = vec![before.id.clone(), after.id.clone()];
    expected.sort();
    assert_eq!(ids, expected);
    // The note lands before the queue record is removed; wait for the removal too.
    let store = JobStore::at(fx.state.machine_home());
    let deadline = Instant::now() + Duration::from_secs(20);
    while !store.pending_results(&fx.checkout).unwrap().is_empty() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(store.pending_results(&fx.checkout).unwrap().is_empty());
    assert_eq!(fx.note_ids().len(), 2);
}

/// HS2-GM3FJJ: a stateful GitHub Issues fake with GitHub's shapes and status codes: the
/// issue, its comments (listed, created). Every request is recorded.
#[derive(Default)]
struct FakeGitHub {
    comments: std::sync::Mutex<Vec<serde_json::Value>>,
    requests: std::sync::Mutex<Vec<String>>,
}

impl hotsheet_extsync::GitHubTransport for FakeGitHub {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&serde_json::Value>,
    ) -> Result<hotsheet_extsync::HttpResponse, String> {
        use serde_json::json;
        self.requests
            .lock()
            .unwrap()
            .push(format!("{method} {url}"));
        let reply = |status: u16, body: serde_json::Value| hotsheet_extsync::HttpResponse {
            status,
            headers: std::collections::HashMap::new(),
            body: body.to_string(),
        };
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let Some(rest) = path.split("/repos/acme/repo/issues/").nth(1) else {
            return Ok(reply(200, json!([])));
        };
        let mut parts = rest.split('/');
        if parts.next() != Some("42") {
            return Ok(reply(404, json!({"message": "Not Found"})));
        }
        Ok(match (method, parts.next()) {
            ("GET", None) => reply(
                200,
                json!({
                    "number": 42, "node_id": "I_fake42", "title": "Synthetic issue",
                    "body": "Synthetic.", "state": "open", "state_reason": null,
                    "html_url": "https://github.test/acme/repo/issues/42",
                    "created_at": "2026-11-01T00:00:00Z", "updated_at": "2026-11-01T00:01:00Z",
                    "closed_at": null, "labels": [], "assignees": [], "pull_request": null
                }),
            ),
            ("GET", Some("comments")) => {
                let first = !query.contains("page=") || query.ends_with("page=1");
                let comments = self.comments.lock().unwrap().clone();
                reply(200, json!(if first { comments } else { Vec::new() }))
            }
            ("POST", Some("comments")) => {
                let mut comments = self.comments.lock().unwrap();
                let comment = json!({
                    "id": 1000 + comments.len() as u64, "body": body.unwrap()["body"].clone(),
                    "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z",
                    "user": {"login": "synthetic-bot"}
                });
                comments.push(comment.clone());
                reply(201, comment)
            }
            ("GET", Some(_)) => reply(200, json!([])),
            _ => reply(404, json!({"message": "Not Found"})),
        })
    }
}

impl FakeGitHub {
    fn bodies(&self) -> Vec<String> {
        self.comments
            .lock()
            .unwrap()
            .iter()
            .map(|comment| comment["body"].as_str().unwrap().to_owned())
            .collect()
    }

    fn posts(&self) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|request| request.starts_with("POST"))
            .count()
    }
}

/// A checkout linking two GitHub connections: `github-main`, served by the fake through the
/// server's injected provider, and `github-off`, configured on this machine and disabled.
struct ExternalFixture {
    _directory: tempfile::TempDir,
    state: AppState,
    checkout: String,
    github: std::sync::Arc<FakeGitHub>,
}

impl ExternalFixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let primary =
            FsStore::init_git(directory.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let home = directory.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let registry = home.join("checkouts.json");
        let checkout = CheckoutRegistry::new(&registry)
            .register(&project, Some("project"), None, vec![primary.root().into()])
            .unwrap()
            .id;
        let mut saved: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
        for id in ["github-main", "github-off"] {
            saved["checkouts"][0]["sources"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({
                    "connection_id": id, "provider": "github", "locator": "acme/repo"
                }));
        }
        std::fs::write(&registry, saved.to_string()).unwrap();
        hotsheet_ticketing::ProviderConfigRegistry::for_machine(&home)
            .save(&[hotsheet_ticketing::ProviderConnection {
                id: "github-off".into(),
                provider: "github".into(),
                locator: "acme/repo".into(),
                name: None,
                default: false,
                settings: serde_json::json!({"api_base": "https://api.github.test"}),
                disabled: true,
            }])
            .unwrap();
        let github = std::sync::Arc::new(FakeGitHub::default());
        let mut config =
            hotsheet_extsync::GitHubConfig::new("github-main", "acme/repo", "synthetic-token");
        config.api_base = "https://api.github.test".into();
        let state = AppState::new(primary, "synthetic-secret".into())
            .unwrap()
            .with_machine_home(home.clone())
            .with_checkout_registry(&registry)
            .with_ticket_provider(std::sync::Arc::new(hotsheet_extsync::GitHubProvider::new(
                config,
                github.clone(),
            )));
        Self {
            _directory: directory,
            state,
            checkout,
            github,
        }
    }

    fn finish(&self, connection_id: &str) -> Job {
        let store = JobStore::at(self.state.machine_home());
        let job = store
            .create(NewJob {
                checkout_id: self.checkout.clone(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic".into(),
                },
                job_key: "synthetic".into(),
                title: "Synthetic private title".into(),
                capabilities: Capabilities::default(),
                ticket: Some(TicketLink {
                    connection_id: connection_id.into(),
                    native_id: "42".into(),
                }),
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let (_, token) = store
            .acquire(
                &self.checkout,
                &job.id,
                Acquire {
                    owner: "synthetic-producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        store
            .finish(
                &self.checkout,
                &job.id,
                &token,
                FinalStatus::Succeeded,
                Outcome::default(),
            )
            .unwrap();
        job
    }

    fn changed(&self) {
        let _ = self.state.events.send(ChangeEvent {
            cursor: None,
            store: self.checkout.clone(),
            kind: crate::job_watch::CHANGE_KIND.into(),
            id: String::new(),
            slug: String::new(),
            message: None,
            activity: None,
            assignment: None,
            turn: None,
            live: None,
            milestone: None,
        });
    }

    /// Wait until the worker has posted `posts` comments and only `pending` is still queued.
    async fn settled(&self, posts: usize, pending: &str) {
        let store = JobStore::at(self.state.machine_home());
        let deadline = Instant::now() + Duration::from_secs(20);
        while (self.github.posts() < posts
            || store.pending_results(&self.checkout).unwrap() != [pending.to_owned()])
            && Instant::now() < deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hs2_gm3fjj_server_delivers_github_results_once_and_never_contacts_disabled_sources() {
    let fx = ExternalFixture::new();
    let before = fx.finish("github-main");
    let off = fx.finish("github-off");
    let _worker = spawn_job_results(fx.state.clone());
    fx.settled(1, &off.id).await;
    let store = JobStore::at(fx.state.machine_home());
    assert_eq!(
        store.pending_results(&fx.checkout).unwrap(),
        std::slice::from_ref(&off.id)
    );
    let bodies = fx.github.bodies();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains("## Job result: succeeded"));
    assert!(bodies[0].contains(&format!("<!-- hotsheet-note-id:{} -->", before.id)));
    assert!(!bodies[0].contains("private"));

    // A new result and repeated events: one more comment, none twice.
    let after = fx.finish("github-main");
    for _ in 0..3 {
        fx.changed();
    }
    fx.settled(2, &off.id).await;
    let bodies = fx.github.bodies();
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].contains(&after.id));

    // The disabled connection's result stays pending under its fixed code, and the only
    // requests ever made went to the connection that is enabled.
    let report = hotsheet_launch::job_results::deliver_checkout_with(
        fx.state.machine_home(),
        &store,
        &fx.checkout,
        &ServerSources(fx.state.clone()),
    )
    .unwrap();
    assert_eq!(report.pending.len(), 1);
    assert_eq!(report.pending[0].code, ResultFailure::Disabled);
    assert_eq!(fx.github.posts(), 2);
}
