//! HS2-GM3FJJ: Job result notes through GitHub Issues, GitLab and Jira tickets. The real
//! provider clients run over stateful in-process fakes with each tracker's response shapes
//! and status codes; an injected [`ExternalSources`] plays the host's routing. Isolated home,
//! synthetic tickets and Jobs only: no request leaves the process.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hotsheet_extsync::{
    GitHubConfig, GitHubProvider, GitHubTransport, GitLabConfig, GitLabProvider, HttpResponse,
    JiraConfig, JiraProvider,
};
use hotsheet_jobs::{
    Acquire, ActiveStatus, Capabilities, FinalStatus, Job, JobKind, ManualClock, NewJob, Outcome,
    ProducerFamily, SequenceIds, StoreConfig, TicketLink,
};
use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::checkouts::TicketSource;
use hotsheet_ticketing::{FsStore, StoreMetadata};
use serde_json::{Value, json};

use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tracker {
    GitHub,
    GitLab,
    Jira,
}

/// A stateful issue tracker fake: one issue per seeded id, its comments, and an optional
/// forced status for every request.
struct FakeTracker {
    tracker: Tracker,
    issues: BTreeSet<String>,
    comments: Mutex<BTreeMap<String, Vec<Value>>>,
    requests: Mutex<Vec<(String, String)>>,
    forced: Mutex<Option<u16>>,
}

fn reply(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: HashMap::new(),
        body: body.to_string(),
    }
}

impl FakeTracker {
    fn new(tracker: Tracker, issue: &str) -> Arc<Self> {
        Arc::new(Self {
            tracker,
            issues: BTreeSet::from([issue.to_owned()]),
            comments: Mutex::default(),
            requests: Mutex::default(),
            forced: Mutex::default(),
        })
    }

    fn bodies(&self, issue: &str) -> Vec<String> {
        self.comments
            .lock()
            .unwrap()
            .get(issue)
            .into_iter()
            .flatten()
            .map(|comment| match self.tracker {
                Tracker::Jira => adf_text(&comment["body"]),
                _ => comment["body"].as_str().unwrap().to_owned(),
            })
            .collect()
    }

    fn posts(&self) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method == "POST")
            .count()
    }

    fn requests(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    fn issue(&self, id: &str) -> Value {
        match self.tracker {
            Tracker::GitHub => json!({
                "number": id.parse::<u64>().unwrap(), "node_id": format!("I_fake{id}"),
                "title": "Synthetic issue", "body": "Synthetic.", "state": "open",
                "state_reason": null, "html_url": format!("https://github.test/acme/repo/issues/{id}"),
                "created_at": "2026-11-01T00:00:00Z", "updated_at": "2026-11-01T00:01:00Z",
                "closed_at": null, "labels": [], "assignees": [], "pull_request": null
            }),
            Tracker::GitLab => json!({
                "iid": id.parse::<u64>().unwrap(), "title": "Synthetic issue",
                "description": "Synthetic.", "state": "opened",
                "web_url": format!("https://gitlab.test/acme/repo/-/issues/{id}"),
                "created_at": "2026-11-01T00:00:00Z", "updated_at": "2026-11-01T00:01:00Z",
                "closed_at": null, "labels": [], "assignees": []
            }),
            Tracker::Jira => json!({
                "key": id, "fields": {
                    "summary": "Synthetic issue", "description": null,
                    "status": {"statusCategory": {"key": "indeterminate"}},
                    "priority": {"name": "Medium"}, "issuetype": {"name": "Task"},
                    "labels": [], "assignee": null,
                    "created": "2026-11-01T00:00:00Z", "updated": "2026-11-01T00:01:00Z",
                    "resolutiondate": null
                }
            }),
        }
    }

    /// `(issue id, rest)` of an issue path, or `None` for another resource.
    fn route(&self, path: &str) -> Option<(String, Option<String>)> {
        let marker = match self.tracker {
            Tracker::Jira => "/issue/",
            _ => "/issues/",
        };
        let (_, rest) = path.split_once(marker)?;
        let mut parts = rest.splitn(2, '/');
        let id = parts.next()?.to_owned();
        Some((id, parts.next().map(str::to_owned)))
    }

    fn list(&self, id: &str, query: &str) -> HttpResponse {
        let comments = self
            .comments
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .unwrap_or_default();
        let first =
            !query.contains("page=") || query.contains("page=1&") || query.ends_with("page=1");
        match self.tracker {
            Tracker::Jira => {
                let first = !query.contains("startAt=") || query.contains("startAt=0");
                let page = if first { comments.clone() } else { Vec::new() };
                reply(200, json!({"total": comments.len(), "comments": page}))
            }
            _ => reply(200, json!(if first { comments } else { Vec::new() })),
        }
    }

    fn post(&self, id: &str, body: &Value) -> HttpResponse {
        let mut comments = self.comments.lock().unwrap();
        let list = comments.entry(id.to_owned()).or_default();
        let number = 1000 + list.len() as u64;
        let comment = match self.tracker {
            Tracker::GitHub => json!({
                "id": number, "body": body["body"].clone(),
                "created_at": "2026-11-26T00:00:00Z", "updated_at": "2026-11-26T00:00:00Z",
                "user": {"login": "synthetic-bot"}
            }),
            Tracker::GitLab => json!({
                "id": number, "body": body["body"].clone(), "system": false,
                "created_at": "2026-11-26T00:00:00.000Z", "updated_at": "2026-11-26T00:00:00.000Z",
                "author": {"username": "synthetic-bot"}
            }),
            Tracker::Jira => json!({
                "id": number.to_string(), "body": body["body"].clone(),
                "created": "2026-11-26T00:00:00.000+0000", "updated": "2026-11-26T00:00:00.000+0000"
            }),
        };
        list.push(comment.clone());
        reply(201, comment)
    }
}

impl GitHubTransport for FakeTracker {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        self.requests
            .lock()
            .unwrap()
            .push((method.to_owned(), url.to_owned()));
        if let Some(status) = *self.forced.lock().unwrap() {
            return Ok(reply(status, json!({"message": "Synthetic failure"})));
        }
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let Some((id, rest)) = self.route(path) else {
            return Ok(reply(200, json!([])));
        };
        if !self.issues.contains(&id) {
            return Ok(match self.tracker {
                Tracker::Jira => reply(404, json!({"errorMessages": ["Issue does not exist"]})),
                _ => reply(404, json!({"message": "Not Found"})),
            });
        }
        let comments = match self.tracker {
            Tracker::GitHub => "comments",
            Tracker::GitLab => "notes",
            Tracker::Jira => "comment",
        };
        Ok(match (method, rest.as_deref()) {
            ("GET", None) => reply(200, self.issue(&id)),
            ("GET", Some(rest)) if rest == comments => self.list(&id, query),
            ("POST", Some(rest)) if rest == comments => self.post(&id, body.unwrap()),
            ("GET", Some(_)) => match self.tracker {
                Tracker::Jira => reply(200, json!({"values": [], "histories": [], "total": 0})),
                _ => reply(200, json!([])),
            },
            _ => reply(404, json!({"message": "Not Found"})),
        })
    }
}

/// The plain text of an Atlassian document.
fn adf_text(node: &Value) -> String {
    let mut text = node["text"].as_str().unwrap_or_default().to_owned();
    for child in node["content"].as_array().into_iter().flatten() {
        if !text.is_empty() && child["type"] == "paragraph" {
            text.push('\n');
        }
        text.push_str(&adf_text(child));
    }
    text
}

/// The host's routing as a fake: an opened provider per connection id, and a disabled set
/// the route refuses before opening anything.
#[derive(Default)]
struct Route {
    providers: BTreeMap<String, Arc<dyn TicketProvider>>,
    disabled: Mutex<BTreeSet<String>>,
    opened: AtomicUsize,
}

impl ExternalSources for Route {
    fn write(
        &self,
        _: &str,
        source: &TicketSource,
        write: &mut ProviderWrite<'_>,
    ) -> Result<(), ResultFailure> {
        if self
            .disabled
            .lock()
            .unwrap()
            .contains(&source.connection_id)
        {
            return Err(ResultFailure::Disabled);
        }
        let provider = self
            .providers
            .get(&source.connection_id)
            .ok_or(ResultFailure::Unlinked)?;
        self.opened.fetch_add(1, Ordering::SeqCst);
        write(provider.as_ref()).map_err(|error| failure_of(&error))
    }
}

struct Fixture {
    home: tempfile::TempDir,
    checkout: String,
    clock: Arc<ManualClock>,
    jobs: JobStore,
    route: Route,
    github: Arc<FakeTracker>,
    gitlab: Arc<FakeTracker>,
    jira: Arc<FakeTracker>,
}

const LINKS: [(&str, &str, &str); 3] = [
    ("github-main", "github", "acme/repo"),
    ("gitlab-main", "gitlab", "acme/repo"),
    ("jira-main", "jira", "ENG"),
];

impl Fixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let store =
            FsStore::init_git(home.path().join("store"), &StoreMetadata::new("HS")).unwrap();
        let registry = home.path().join("checkouts.json");
        let checkout = CheckoutRegistry::new(&registry)
            .register(&project, Some("project"), None, vec![store.root().into()])
            .unwrap()
            .id;
        // Link the provider connections, as `provider connect` does.
        let mut saved: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
        let sources = saved["checkouts"][0]["sources"].as_array_mut().unwrap();
        for (connection_id, provider, locator) in LINKS {
            sources.push(json!({
                "connection_id": connection_id, "provider": provider, "locator": locator
            }));
        }
        std::fs::write(&registry, saved.to_string()).unwrap();

        let github = FakeTracker::new(Tracker::GitHub, "42");
        let gitlab = FakeTracker::new(Tracker::GitLab, "7");
        let jira = FakeTracker::new(Tracker::Jira, "ENG-9");
        let mut github_config = GitHubConfig::new("github-main", "acme/repo", "synthetic-token");
        github_config.api_base = "https://api.github.test".into();
        let route = Route {
            providers: BTreeMap::from([
                (
                    "github-main".to_owned(),
                    Arc::new(GitHubProvider::new(github_config, github.clone()))
                        as Arc<dyn TicketProvider>,
                ),
                (
                    "gitlab-main".to_owned(),
                    Arc::new(GitLabProvider::new(
                        GitLabConfig {
                            connection_id: "gitlab-main".into(),
                            project: "acme/repo".into(),
                            api_base: "https://gitlab.test/api/v4".into(),
                            token: SecretString::new("synthetic-token"),
                            oauth: false,
                            default: false,
                            group_labels: false,
                        },
                        gitlab.clone(),
                    )),
                ),
                (
                    "jira-main".to_owned(),
                    Arc::new(JiraProvider::new(
                        JiraConfig {
                            connection_id: "jira-main".into(),
                            project_key: "ENG".into(),
                            base_url: "https://jira.test".into(),
                            email: "synthetic@example.test".into(),
                            api_root: None,
                            token: SecretString::new("synthetic-token"),
                            default: false,
                            up_next_label: "up-next".into(),
                            group_labels: false,
                        },
                        jira.clone(),
                    )),
                ),
            ]),
            ..Route::default()
        };
        let clock = Arc::new(ManualClock::at(1_000_000));
        let jobs = JobStore::with(
            home.path(),
            clock.clone(),
            Arc::new(SequenceIds::default()),
            StoreConfig::default(),
        );
        Self {
            home,
            checkout,
            clock,
            jobs,
            route,
            github,
            gitlab,
            jira,
        }
    }

    fn finish(&self, connection_id: &str, native_id: &str, status: FinalStatus) -> Job {
        let job = self
            .jobs
            .create(NewJob {
                checkout_id: self.checkout.clone(),
                kind: JobKind {
                    family: ProducerFamily::Reported,
                    name: "synthetic-tests".into(),
                },
                job_key: "synthetic:key".into(),
                title: "Synthetic private title".into(),
                capabilities: Capabilities::default(),
                ticket: Some(TicketLink {
                    connection_id: connection_id.into(),
                    native_id: native_id.into(),
                }),
                external: None,
                retry_of: None,
                url: None,
            })
            .unwrap();
        let (_, token) = self
            .jobs
            .acquire(
                &self.checkout,
                &job.id,
                Acquire {
                    owner: "producer".into(),
                    status: ActiveStatus::Running,
                    launch_id: None,
                    external: None,
                },
            )
            .unwrap();
        self.clock.advance(7_000);
        self.jobs
            .finish(&self.checkout, &job.id, &token, status, Outcome::default())
            .unwrap()
    }

    fn deliver(&self) -> ResultDelivery {
        deliver_checkout_with(self.home.path(), &self.jobs, &self.checkout, &self.route).unwrap()
    }

    fn registry(&self) -> CheckoutRegistry {
        CheckoutRegistry::new(self.home.path().join("checkouts.json"))
    }

    fn summary(&self, job: &Job) -> ResultSummary {
        ResultSummary::of(&self.jobs.get(&self.checkout, &job.id).unwrap(), true).unwrap()
    }
}

#[test]
fn hs2_gm3fjj_each_provider_gets_one_marked_comment_and_retries_post_nothing() {
    let fx = Fixture::new();
    for (connection_id, native_id, fake) in [
        ("github-main", "42", &fx.github),
        ("gitlab-main", "7", &fx.gitlab),
        ("jira-main", "ENG-9", &fx.jira),
    ] {
        let job = fx.finish(connection_id, native_id, FinalStatus::Failed);
        assert_eq!(
            fx.deliver().delivered,
            vec![job.id.clone()],
            "{connection_id}"
        );
        let bodies = fake.bodies(native_id);
        assert_eq!(bodies.len(), 1, "{connection_id}");
        let body = &bodies[0];
        assert!(
            body.contains("## Job result: failed"),
            "{connection_id}: {body}"
        );
        assert!(body.contains("Duration: 7s"));
        assert!(body.contains(&format!("<!-- hotsheet-note-id:{} -->", job.id)));
        assert!(!body.contains("private"), "no Job title or feed text");

        // A crash after the provider write and before the acknowledgement repeats the
        // write: the marker scan finds the comment and posts nothing.
        let summary = fx.summary(&job);
        for _ in 0..2 {
            assert_eq!(
                deliver_summary_with(&fx.registry(), &fx.route, &summary),
                Ok(())
            );
        }
        assert_eq!(fake.posts(), 1, "{connection_id}");
        // Later passes, restarts and retention never queue it again.
        fx.jobs.prepare_results(&fx.checkout).unwrap();
        assert_eq!(fx.deliver(), ResultDelivery::default());
        assert_eq!(fake.posts(), 1);
    }
    // Each comment went to its own tracker only.
    assert_eq!(fx.github.bodies("42").len(), 1);
    assert_eq!(fx.gitlab.bodies("7").len(), 1);
    assert_eq!(fx.jira.bodies("ENG-9").len(), 1);
}

#[test]
fn hs2_gm3fjj_provider_status_codes_become_fixed_codes() {
    let fx = Fixture::new();
    // 404 for an issue that does not exist, and ids each tracker cannot represent, drop.
    for (connection_id, native_id) in [
        ("github-main", "404"),
        ("github-main", "not-a-number"),
        ("gitlab-main", "-7"),
        ("jira-main", "ENG-404"),
    ] {
        fx.finish(connection_id, native_id, FinalStatus::Succeeded);
    }
    let report = fx.deliver();
    assert_eq!(report.dropped.len(), 4, "{report:?}");
    assert!(
        report
            .dropped
            .iter()
            .all(|skip| skip.code == ResultFailure::TicketMissing)
    );
    assert!(fx.jobs.pending_results(&fx.checkout).unwrap().is_empty());

    // Authentication, rate limits and server errors keep the result pending.
    let job = fx.finish("github-main", "42", FinalStatus::Succeeded);
    for status in [401, 403, 429, 500, 503] {
        *fx.github.forced.lock().unwrap() = Some(status);
        let report = fx.deliver();
        assert_eq!(report.pending.len(), 1, "{status}");
        assert_eq!(
            report.pending[0].code,
            ResultFailure::Unavailable,
            "{status}"
        );
    }
    assert_eq!(fx.github.posts(), 0);
    *fx.github.forced.lock().unwrap() = None;
    assert_eq!(fx.deliver().delivered, vec![job.id]);
    assert_eq!(fx.github.bodies("42").len(), 1);
}

#[test]
fn hs2_gm3fjj_disabled_unlinked_and_unopenable_sources_stay_pending_without_requests() {
    let fx = Fixture::new();
    fx.route
        .disabled
        .lock()
        .unwrap()
        .insert("gitlab-main".into());
    let disabled = fx.finish("gitlab-main", "7", FinalStatus::Succeeded);
    // A connection the checkout does not link.
    let unlinked = fx.finish("jira-unconfigured", "ENG-9", FinalStatus::Succeeded);
    let report = fx.deliver();
    let code = |id: &str| {
        report
            .pending
            .iter()
            .find(|skip| skip.job_id == id)
            .map(|skip| skip.code)
    };
    assert_eq!(code(&disabled.id), Some(ResultFailure::Disabled));
    assert_eq!(code(&unlinked.id), Some(ResultFailure::Unlinked));
    assert_eq!(
        fx.gitlab.requests(),
        0,
        "a disabled source is never contacted"
    );

    // Without external routing every external source reports `unsupported`.
    assert_eq!(
        deliver_summary(&fx.registry(), &fx.summary(&disabled)),
        Err(ResultFailure::Unsupported)
    );
    let report =
        deliver_checkout_with(fx.home.path(), &fx.jobs, &fx.checkout, &NoExternalSources).unwrap();
    assert!(
        report
            .pending
            .iter()
            .any(|skip| skip.job_id == disabled.id && skip.code == ResultFailure::Unsupported)
    );

    // Re-enabled: the pending result lands once.
    fx.route.disabled.lock().unwrap().clear();
    assert!(fx.deliver().delivered.contains(&disabled.id));
    assert_eq!(fx.gitlab.bodies("7").len(), 1);
}

#[test]
fn hs2_gm3fjj_only_the_linked_connection_declaring_notes_is_written() {
    let source = TicketSource {
        connection_id: "github-main".into(),
        provider: "github".into(),
        locator: "acme/repo".into(),
    };
    let mut descriptor = GitHubConfig::new("github-main", "acme/repo", "synthetic-token");
    descriptor.api_base = "https://api.github.test".into();
    let mut descriptor =
        GitHubProvider::new(descriptor, FakeTracker::new(Tracker::GitHub, "42")).descriptor();
    assert_eq!(accepts_result_note(&descriptor, &source).ok(), Some(()));
    descriptor.capabilities.notes = false;
    let error = accepts_result_note(&descriptor, &source).unwrap_err();
    assert_eq!(failure_of(&error), ResultFailure::Unsupported);
    descriptor.capabilities.notes = true;
    descriptor.connection_id = "github-other".into();
    let error = accepts_result_note(&descriptor, &source).unwrap_err();
    assert_eq!(failure_of(&error), ResultFailure::Unlinked);
}

#[test]
fn hs2_gm3fjj_provider_errors_map_to_fixed_codes() {
    let cases = [
        (
            ProviderError::NotFound {
                connection_id: "c".into(),
                native_id: "1".into(),
            },
            ResultFailure::TicketMissing,
        ),
        (
            ProviderError::InvalidNativeId {
                provider: "github",
                id: "x".into(),
            },
            ResultFailure::TicketMissing,
        ),
        (
            ProviderError::Disabled {
                connection_id: "c".into(),
            },
            ResultFailure::Disabled,
        ),
        (
            ProviderError::Unsupported {
                connection_id: "c".into(),
                capability: "notes",
            },
            ResultFailure::Unsupported,
        ),
        (
            ProviderError::UnknownConnection("c".into()),
            ResultFailure::Unlinked,
        ),
        (
            ProviderError::Authentication {
                connection_id: "c".into(),
                message: "synthetic".into(),
            },
            ResultFailure::Unavailable,
        ),
        (
            ProviderError::RateLimited {
                connection_id: "c".into(),
                retry_after_seconds: Some(5),
            },
            ResultFailure::Unavailable,
        ),
        (
            ProviderError::Conflict {
                ticket: "1".into(),
                message: "synthetic".into(),
            },
            ResultFailure::Unavailable,
        ),
    ];
    for (error, code) in cases {
        assert_eq!(failure_of(&error), code, "{error}");
    }
}

#[test]
fn hs2_gm3fjj_deliverer_routes_external_sources_it_was_given() {
    let fx = Fixture::new();
    let route = Arc::new(Route {
        providers: fx.route.providers.clone(),
        ..Route::default()
    });
    let mut deliverer =
        ResultDeliverer::with_sources(fx.home.path(), fx.jobs.clone(), route.clone());
    let job = fx.finish("github-main", "42", FinalStatus::Succeeded);
    let report = deliverer.changed(&fx.checkout, 0).unwrap();
    assert_eq!(report.delivered, vec![job.id]);
    assert_eq!(route.opened.load(Ordering::SeqCst), 1);
    assert_eq!(deliverer.next_retry_ms(), None);
    assert_eq!(fx.github.bodies("42").len(), 1);
}

/// An unreachable provider costs one attempt per pass, not one per pending result, and a
/// missing ticket on a source never holds back that source's other results.
#[test]
fn hs2_gm3fjj_a_failing_source_is_tried_once_per_pass() {
    let fx = Fixture::new();
    let jobs: Vec<_> = (0..3)
        .map(|_| fx.finish("github-main", "42", FinalStatus::Succeeded).id)
        .collect();
    let jira = fx.finish("jira-main", "ENG-9", FinalStatus::Succeeded);
    *fx.github.forced.lock().unwrap() = Some(503);
    for pass in 1..=2 {
        let report = fx.deliver();
        // Another source in the same pass is unaffected (delivered on the first pass).
        let expected = if pass == 1 {
            vec![jira.id.clone()]
        } else {
            Vec::new()
        };
        assert_eq!(report.delivered, expected);
        assert_eq!(report.pending.len(), 3);
        assert!(
            report
                .pending
                .iter()
                .all(|skip| skip.code == ResultFailure::Unavailable)
        );
        assert_eq!(fx.github.requests(), pass, "one request per pass");
    }
    *fx.github.forced.lock().unwrap() = None;
    let missing = fx.finish("github-main", "404", FinalStatus::Succeeded);
    let report = fx.deliver();
    assert_eq!(report.dropped[0].job_id, missing.id);
    let mut delivered = report.delivered;
    delivered.sort();
    assert_eq!(delivered, jobs);
    assert_eq!(fx.github.bodies("42").len(), 3);
}
