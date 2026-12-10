//! HS2-7H0S8R: the Jenkins watch source and the CI gate API for `jenkins`, offline. A
//! scripted REST port stands in for Jenkins' JSON API with the shapes and status codes
//! its documentation gives (<https://www.jenkins.io/doc/book/using/remote-access-api/>:
//! `GET job/<name>/api/json?tree=...`, a job's `_class` and `builds` with `number`,
//! `result`, `building`, `url` and the Git plugin's `BuildData` action
//! `lastBuiltRevision.SHA1` and `branch[].name`
//! (<https://plugins.jenkins.io/git/#plugin-content-remote-api>); a multibranch project's
//! branch job is `job/<project>/job/<branch>`; a build is stopped with
//! `POST <build>/stop`, answered with a redirect). HS2-SSKBRB: a Pipeline build's
//! stages come from the Pipeline: REST API plugin's `GET <build>/wfapi/describe`
//! (<https://github.com/jenkinsci/pipeline-stage-view-plugin/blob/master/rest-api/README.md>:
//! the run's `id`, `name`, `status`, times and `stages[]` with `id`, `name`, `status`,
//! `startTimeMillis` and `durationMillis`); a Jenkins without the plugin answers 404.
//! HS2-PJ64A4: past the 30 newest builds, a deeper read asks `allBuilds` with the remote
//! access API's documented range syntax (`tree=allBuilds[...]{M,N}`, from the M-th
//! element inclusive to the N-th exclusive; a property the job does not export is
//! absent from the answer).
//! No test makes a network call. Synthetic data only.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use common::{CHECKOUT, Fixture, fixture};
use hotsheet_jobs::{
    ApiMethod, ApiRequest, ApiResponse, ApiUnavailable, CiProvider, CiRun, CiTarget,
    CiWatchOptions, GateState, GithubApi, JENKINS_KIND, JenkinsHistoryMode, JenkinsSource, Monitor,
    MonitorConfig, Status, StepStatus, ci_outcome, ensure_ci_watch, gate_state, rewatch_ci,
};
use serde_json::{Value, json};

const SHA: &str = "1111111111111111111111111111111111111111";
const NEWER: &str = "2222222222222222222222222222222222222222";
/// The `tree` filter every read sends, percent-encoded.
const TREE: &str = "_class%2Cbuilds%5Bnumber%2Cresult%2Cbuilding%2Curl%2Cactions%5BlastBuiltRevision%5BSHA1%2Cbranch%5Bname%5D%5D%5D%5D%7B0%2C30%7D";
const BOUNDED_TREE: &str = "_class%2Cbuilds%5Bnumber%2Cresult%2Cbuilding%2Curl%2Cactions%5BlastBuiltRevision%5BSHA1%2Cbranch%5Bname%5D%5D%5D%5D%7B0%2C100%7D";
const FREESTYLE: &str = "hudson.model.FreeStyleProject";
const MULTIBRANCH: &str = "org.jenkinsci.plugins.workflow.multibranch.WorkflowMultiBranchProject";

#[derive(Default)]
struct Fake {
    routes: BTreeMap<String, (u16, String)>,
    log: Vec<ApiRequest>,
}

#[derive(Clone, Default)]
struct FakeJenkins(Arc<Mutex<Fake>>);

impl FakeJenkins {
    fn serve(&self, path: &str, status: u16, body: Value) {
        self.0
            .lock()
            .unwrap()
            .routes
            .insert(path.to_owned(), (status, body.to_string()));
    }

    /// What `GET <job>/api/json?tree=...` answers.
    fn job(&self, job: &str, class: &str, builds: Vec<Value>) {
        self.job_with_tree(job, class, TREE, builds);
    }

    fn job_with_tree(&self, job: &str, class: &str, tree: &str, builds: Vec<Value>) {
        self.serve(
            &format!("{job}/api/json?tree={tree}"),
            200,
            json!({"_class": class, "builds": builds}),
        );
    }

    fn requests(&self, method: ApiMethod) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .log
            .iter()
            .filter(|request| request.method == method)
            .map(|request| request.path.clone())
            .collect()
    }
}

impl GithubApi for FakeJenkins {
    fn send(&mut self, request: &ApiRequest) -> Result<ApiResponse, ApiUnavailable> {
        let mut fake = self.0.lock().unwrap();
        fake.log.push(request.clone());
        let Some((status, body)) = fake.routes.get(&request.path).cloned() else {
            // Jenkins answers an unknown job with an HTML 404 page.
            return Ok(ApiResponse {
                status: 404,
                etag: None,
                retry_after_ms: None,
                body: "<html><body>Not Found</body></html>".into(),
            });
        };
        Ok(ApiResponse {
            status,
            etag: None,
            retry_after_ms: (status == 429).then_some(30_000),
            body,
        })
    }
}

/// A build of `commit` on `branch` as the Git plugin's `BuildData` records it; the
/// first action is another action the tree filter leaves empty.
fn build(number: u64, commit: &str, branch: &str, result: Option<&str>, building: bool) -> Value {
    json!({
        "_class": "hudson.model.FreeStyleBuild",
        "number": number,
        "result": result,
        "building": building,
        "url": format!("https://jenkins.example.test/job/widgets/{number}/"),
        "actions": [
            {"_class": "hudson.model.CauseAction"},
            {"_class": "hudson.plugins.git.util.BuildData",
             "lastBuiltRevision": {"SHA1": commit, "branch": [{"name": branch}]}}
        ]
    })
}

/// What `GET <build>/wfapi/describe` answers, in the README's shape.
fn describe(number: u64, status: &str, stages: &[(&str, &str, &str)]) -> Value {
    let stages: Vec<Value> = stages
        .iter()
        .map(|(id, name, status)| {
            json!({
                "_links": {"self": {"href": format!(
                    "/jenkins/job/widgets/{number}/execution/node/{id}/wfapi/describe")}},
                "id": id, "name": name, "status": status,
                "startTimeMillis": 1_413_461_275_770_u64, "durationMillis": 5228
            })
        })
        .collect();
    json!({
        "_links": {"self": {"href": format!("/jenkins/job/widgets/{number}/wfapi/describe")}},
        "id": "2026-11-01_10-00-00", "name": format!("#{number}"), "status": status,
        "startTimeMillis": 1_413_461_275_770_u64, "endTimeMillis": 1_413_461_285_999_u64,
        "durationMillis": 10229, "stages": stages
    })
}

fn steps_seen(fx: &Fixture, id: &str) -> Vec<(String, String, StepStatus)> {
    fx.get(id)
        .steps
        .into_iter()
        .map(|step| (step.id, step.label, step.status))
        .collect()
}

fn describes(api: &FakeJenkins) -> usize {
    api.requests(ApiMethod::Get)
        .iter()
        .filter(|path| path.ends_with("/wfapi/describe"))
        .count()
}

fn target() -> CiTarget {
    CiTarget::jenkins("widgets", SHA, "*", "main").unwrap()
}

fn watcher(fx: &Fixture, api: &FakeJenkins) -> Monitor {
    watcher_with_source(fx, JenkinsSource::new(api.clone()))
}

fn watcher_with_source(fx: &Fixture, source: JenkinsSource<FakeJenkins>) -> Monitor {
    let mut monitor = Monitor::new(
        fx.store.clone(),
        "monitor-a",
        MonitorConfig {
            poll_ms: 100,
            max_poll_ms: 400,
            max_error_ms: 1_600,
            idle_exit_ms: 2_000,
            ..MonitorConfig::default()
        },
    );
    monitor.register(Box::new(source));
    monitor
}

fn step(fx: &Fixture, monitor: &mut Monitor) {
    fx.clock.advance(400);
    monitor.tick().unwrap();
}

/// A tick after any error backoff, including the fake's 429 `Retry-After`.
fn after_backoff(fx: &Fixture, monitor: &mut Monitor) {
    fx.clock.advance(30_000);
    monitor.tick().unwrap();
}

fn gate_of(fx: &Fixture, target: &CiTarget) -> GateState {
    gate_state(&fx.store, CHECKOUT, target).unwrap().state
}

fn gate(fx: &Fixture) -> GateState {
    gate_of(fx, &target())
}

#[test]
fn hs2_7h0s8r_a_jenkins_target_names_its_job_and_attests_exact_coverage_only() {
    let target = target();
    assert_eq!(target.provider, CiProvider::Jenkins);
    assert!(!target.provider.attests_ancestors());
    let external = target.external(None);
    assert_eq!(external.system, JENKINS_KIND);
    assert_eq!(CiTarget::parse(&external).unwrap().0, target);
    assert_eq!(target.job_key(), "jenkins:widgets:main:*");
    assert!(CiTarget::jenkins("team/sub/widgets", SHA, "*", "main").is_ok());
    for refused in [
        "",
        "team//widgets",
        "/widgets",
        "wid gets",
        "team/../x",
        "a/b/c/d/e/f/g/h/i/j/k",
    ] {
        assert!(
            CiTarget::jenkins(refused, SHA, "*", "main").is_err(),
            "{refused:?}"
        );
    }
    // A Jenkins build has no workflow of its own.
    assert!(CiTarget::jenkins("widgets", SHA, "CI", "main").is_err());
    assert_eq!(
        CiTarget::for_provider(CiProvider::Jenkins, "widgets", SHA, "*", "main").unwrap(),
        target
    );
}

#[test]
fn hs2_7h0s8r_a_commits_build_is_followed_to_green_without_client_polling() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    assert_eq!(job.kind.name, JENKINS_KIND);
    assert_eq!(gate(&fx), GateState::Pending);

    // No build of the commit yet: another commit's build is not it.
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(40, NEWER, "origin/main", Some("SUCCESS"), false)],
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).status, Status::Waiting);

    // Building: no result yet.
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![
            build(41, SHA, "origin/main", None, true),
            build(40, NEWER, "origin/main", Some("SUCCESS"), false),
        ],
    );
    step(&fx, &mut monitor);
    let running = fx.get(&job.id);
    assert_eq!(running.status, Status::Running);
    assert_eq!(running.latest["run_id"], "41");
    assert_eq!(running.latest["run_status"], "building");

    // The same answer again rewrites nothing.
    let revision = fx.get(&job.id).revision;
    fx.clock.advance(100);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).revision, revision);

    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(
            41,
            SHA,
            "refs/remotes/origin/main",
            Some("SUCCESS"),
            false,
        )],
    );
    step(&fx, &mut monitor);
    let done = fx.get(&job.id);
    assert_eq!(done.status, Status::Succeeded);
    let run = CiRun {
        id: 41,
        attempt: 1,
        head_sha: SHA.into(),
        url: Some("https://jenkins.example.test/job/widgets/41/".into()),
        artifact: None,
    };
    assert_eq!(gate(&fx), GateState::Green { run: run.clone() });
    let outcome = ci_outcome(&done).unwrap();
    assert_eq!(outcome.gate, GateState::Green { run });
    assert_eq!(
        outcome.summary.as_deref(),
        Some("Jenkins build 41 passed for 1111111")
    );
    assert_eq!(
        done.outcome.as_ref().unwrap().refs["run_conclusion"],
        "SUCCESS"
    );
    // Every read is a GET of the job with the tree filter; nothing else was asked.
    assert!(api.requests(ApiMethod::Post).is_empty());
}

#[test]
fn hs2_7h0s8r_only_a_build_of_the_commit_itself_on_the_branch_counts() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    // A later commit's success never covers the commit: no ancestry is known. The
    // commit built for another branch, or by a build without BuildData, does not count.
    let mut library_only = build(53, NEWER, "origin/main", Some("SUCCESS"), false);
    library_only["actions"].as_array_mut().unwrap().push(
        json!({"_class": "hudson.plugins.git.util.BuildData",
            "lastBuiltRevision": {"SHA1": "3333333333333333333333333333333333333333",
                "branch": [{"name": "origin/main"}]}}),
    );
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![
            build(54, NEWER, "origin/main", Some("SUCCESS"), false),
            library_only,
            build(52, SHA, "origin/feature/main", Some("SUCCESS"), false),
            json!({"number": 51, "result": "SUCCESS", "building": false, "actions": [{}, null]}),
        ],
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert_eq!(gate(&fx), GateState::Pending);
    assert_eq!(fx.get(&job.id).status, Status::Waiting);

    // A shared library checkout adds a second BuildData; the matching one counts. An
    // older successful build of the commit wins over a newer unstable rebuild.
    let mut with_library = build(55, SHA, "origin/main", Some("SUCCESS"), false);
    with_library["actions"].as_array_mut().unwrap().insert(
        1,
        json!({"_class": "hudson.plugins.git.util.BuildData",
            "lastBuiltRevision": {"SHA1": NEWER, "branch": [{"name": "master"}]}}),
    );
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![
            build(56, SHA, "origin/main", Some("UNSTABLE"), false),
            with_library,
        ],
    );
    step(&fx, &mut monitor);
    assert!(matches!(gate(&fx), GateState::Green { run } if run.id == 55 && run.head_sha == SHA));
}

#[test]
fn hs2_7h0s8r_a_multibranch_project_is_read_through_its_branch_job() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let target = CiTarget::jenkins("team/widgets", SHA, "*", "release/1.0").unwrap();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target, &CiWatchOptions::default()).unwrap();
    let project = "job/team/job/widgets";
    let branch_job = format!("{project}/job/release%252F1.0");
    api.serve(
        &format!("{project}/api/json?tree={TREE}"),
        200,
        json!({"_class": MULTIBRANCH}),
    );
    // Not indexed yet: the branch job answers 404, and the gate waits.
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).status, Status::Waiting);
    assert_eq!(gate_of(&fx, &target), GateState::Pending);

    // A branch job's builds are the branch's own; BuildData names the plain branch.
    api.job(
        &branch_job,
        "org.jenkinsci.plugins.workflow.job.WorkflowJob",
        vec![build(3, SHA, "release/1.0", Some("FAILURE"), false)],
    );
    step(&fx, &mut monitor);
    assert!(matches!(gate_of(&fx, &target), GateState::Red { run } if run.id == 3));
    // The project's class is read once; later polls go to the branch job directly.
    let reads = api.requests(ApiMethod::Get);
    assert_eq!(
        reads
            .iter()
            .filter(|path| path.starts_with(&format!("{project}/api/json")))
            .count(),
        1
    );
}

#[test]
fn hs2_7h0s8r_red_is_not_judged_again_and_stop_reaches_only_the_commits_build() {
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(61, SHA, "origin/main", Some("FAILURE"), false)],
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert!(matches!(gate(&fx), GateState::Red { run } if run.id == 61));
    rewatch_ci(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    step(&fx, &mut monitor);
    assert_eq!(
        gate(&fx),
        GateState::Pending,
        "the judged build is not judged again"
    );
    // A rebuild is a new build number: judged.
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![
            build(62, SHA, "origin/main", Some("SUCCESS"), false),
            build(61, SHA, "origin/main", Some("FAILURE"), false),
        ],
    );
    step(&fx, &mut monitor);
    assert!(matches!(gate(&fx), GateState::Green { run } if run.id == 62));

    // Stop: a POST to the commit's own unfinished build, once asked.
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(
        &fx.store,
        CHECKOUT,
        &target(),
        &CiWatchOptions {
            ticket: None,
            can_cancel: true,
        },
    )
    .unwrap();
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(81, SHA, "origin/main", None, true)],
    );
    api.serve("job/widgets/81/stop", 302, json!(null));
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert!(api.requests(ApiMethod::Post).is_empty());
    fx.store.request_cancel(CHECKOUT, &job.id).unwrap();
    step(&fx, &mut monitor);
    assert_eq!(api.requests(ApiMethod::Post), ["job/widgets/81/stop"]);
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(81, SHA, "origin/main", Some("ABORTED"), false)],
    );
    step(&fx, &mut monitor);
    assert_eq!(gate(&fx), GateState::Cancelled);
}

/// HS2-SG75V9: a refused read is retried and records why, through the shared status
/// classification every CI source uses.
#[test]
fn hs2_sg75v9_a_refused_read_records_why() {
    for (status, reason) in [
        (401, "credentials"),
        (403, "credentials"),
        (429, "rate_limited"),
        (503, "server"),
    ] {
        let fx = fixture();
        let api = FakeJenkins::default();
        let job =
            ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
        api.serve(
            &format!("job/widgets/api/json?tree={TREE}"),
            status,
            json!({"message": "synthetic"}),
        );
        watcher(&fx, &api).tick().unwrap();
        let seen = fx.get(&job.id);
        assert_eq!(seen.latest["unreachable_reason"], reason, "{status}");
        assert_eq!(seen.latest["watch"], "retrying", "{status}");
    }
}

#[test]
fn hs2_7h0s8r_credentials_and_rate_limits_keep_the_last_observation_and_404_ends_it() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(41, SHA, "origin/main", None, true)],
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    // 401 (bad token), 403 (no permission) and 429 are transient: still running,
    // nothing judged.
    for status in [401, 403, 429, 503] {
        api.serve(
            &format!("job/widgets/api/json?tree={TREE}"),
            status,
            json!({"message": "synthetic"}),
        );
        step(&fx, &mut monitor);
        let seen = fx.get(&job.id);
        assert_eq!(seen.status, Status::Running, "{status}");
        assert_eq!(seen.latest["run_id"], "41");
        assert!(seen.outcome.is_none());
        assert_eq!(gate(&fx), GateState::Pending);
    }
    // A job that does not exist (or is hidden from these credentials) ends the watch
    // without a verdict.
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert_eq!(gate(&fx), GateState::Unknown);
}

#[test]
fn hs2_sskbrb_a_pipeline_builds_stages_are_its_steps_until_the_build_finishes() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job(
        "job/widgets",
        "org.jenkinsci.plugins.workflow.job.WorkflowJob",
        vec![build(41, SHA, "origin/main", None, true)],
    );
    api.serve(
        "job/widgets/41/wfapi/describe",
        200,
        describe(
            41,
            "IN_PROGRESS",
            &[("5", "Build", "SUCCESS"), ("8", "Test", "IN_PROGRESS")],
        ),
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    let running = fx.get(&job.id);
    assert_eq!(running.status, Status::Running);
    assert_eq!(running.latest["current_step"], "Test");
    assert_eq!(
        steps_seen(&fx, &job.id),
        [
            (
                "stage-5".to_owned(),
                "Build".to_owned(),
                StepStatus::Succeeded
            ),
            ("stage-8".to_owned(), "Test".to_owned(), StepStatus::Active),
        ]
    );
    // The same builds and stages again rewrite nothing; a running build is read again.
    let revision = running.revision;
    let read = describes(&api);
    fx.clock.advance(100);
    monitor.tick().unwrap();
    assert_eq!(fx.get(&job.id).revision, revision);
    assert!(describes(&api) > read);

    // A new stage while the build list is unchanged is a new observation.
    api.serve(
        "job/widgets/41/wfapi/describe",
        200,
        describe(
            41,
            "PAUSED_PENDING_INPUT",
            &[
                ("5", "Build", "SUCCESS"),
                ("8", "Test", "SUCCESS"),
                ("10", "Deploy", "PAUSED_PENDING_INPUT"),
            ],
        ),
    );
    step(&fx, &mut monitor);
    let paused = fx.get(&job.id);
    assert!(paused.revision > revision);
    assert_eq!(paused.latest["current_step"], "Deploy");
    assert_eq!(paused.steps[2].status, StepStatus::Active);

    // Finished: the final stages are reported with the verdict, then not read again.
    api.job(
        "job/widgets",
        "org.jenkinsci.plugins.workflow.job.WorkflowJob",
        vec![build(41, SHA, "origin/main", Some("FAILURE"), false)],
    );
    api.serve(
        "job/widgets/41/wfapi/describe",
        200,
        describe(
            41,
            "FAILED",
            &[
                ("5", "Build", "SUCCESS"),
                ("8", "Test", "UNSTABLE"),
                ("10", "Deploy", "ABORTED"),
                ("12", "Publish", "NOT_EXECUTED"),
            ],
        ),
    );
    step(&fx, &mut monitor);
    let done = fx.get(&job.id);
    assert_eq!(done.status, Status::Failed);
    let statuses: Vec<StepStatus> = done.steps.iter().map(|s| s.status).collect();
    assert_eq!(
        statuses,
        [
            StepStatus::Succeeded,
            StepStatus::Failed,
            StepStatus::Cancelled,
            StepStatus::Skipped
        ]
    );
    let before = describes(&api);
    rewatch_ci(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    step(&fx, &mut monitor);
    step(&fx, &mut monitor);
    assert_eq!(
        describes(&api),
        before,
        "a finished build's stages are kept"
    );
}

#[test]
fn hs2_sskbrb_without_the_rest_api_plugin_the_watch_reports_no_steps_and_stops_asking() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![build(41, SHA, "origin/main", None, true)],
    );
    // No route: the fake answers Jenkins' HTML 404.
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    let running = fx.get(&job.id);
    assert_eq!(running.status, Status::Running);
    assert!(running.steps.is_empty());
    assert!(!running.latest.contains_key("current_step"));
    assert_eq!(describes(&api), 1);
    // A newer build of the same job is not described either; the gate still judges.
    api.job(
        "job/widgets",
        FREESTYLE,
        vec![
            build(42, SHA, "origin/main", Some("SUCCESS"), false),
            build(41, SHA, "origin/main", Some("ABORTED"), false),
        ],
    );
    step(&fx, &mut monitor);
    assert!(matches!(gate(&fx), GateState::Green { run } if run.id == 42));
    assert_eq!(describes(&api), 1);
    assert!(fx.get(&job.id).steps.is_empty());
}

#[test]
fn hs2_sskbrb_describe_errors_retry_or_drop_the_steps_and_empty_stages_are_an_empty_list() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job(
        "job/widgets",
        "org.jenkinsci.plugins.workflow.job.WorkflowJob",
        vec![build(41, SHA, "origin/main", None, true)],
    );
    // A run that has not reached its first stage yet has no stages.
    api.serve(
        "job/widgets/41/wfapi/describe",
        200,
        describe(41, "IN_PROGRESS", &[]),
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert!(steps_seen(&fx, &job.id).is_empty());
    assert_eq!(fx.get(&job.id).status, Status::Running);
    api.serve(
        "job/widgets/41/wfapi/describe",
        200,
        describe(41, "IN_PROGRESS", &[("5", "Build", "IN_PROGRESS")]),
    );
    step(&fx, &mut monitor);
    assert_eq!(fx.get(&job.id).latest["current_step"], "Build");
    // A spent limit or a server error is retried: the last observation stays.
    for status in [429, 500, 503] {
        api.serve(
            "job/widgets/41/wfapi/describe",
            status,
            json!({"message": "synthetic"}),
        );
        let read = describes(&api);
        after_backoff(&fx, &mut monitor);
        assert!(describes(&api) > read, "{status} was read");
        let seen = fx.get(&job.id);
        assert_eq!(seen.status, Status::Running, "{status}");
        assert_eq!(seen.latest["current_step"], "Build", "{status}");
        assert_eq!(seen.steps.len(), 1, "{status}");
    }
    // A describe the credentials may not read, or an unreadable body: no new steps (the
    // last tree stays), and the gate is still judged from the build list.
    for (status, body) in [
        (403, json!({"message": "synthetic"})),
        (200, json!("not a run")),
    ] {
        api.serve("job/widgets/41/wfapi/describe", status, body);
        let revision = fx.get(&job.id).revision;
        after_backoff(&fx, &mut monitor);
        let seen = fx.get(&job.id);
        assert!(seen.revision > revision, "{status} was observed");
        assert_eq!(seen.status, Status::Running, "{status}");
        assert_eq!(seen.steps.len(), 1, "{status}");
    }
    // The describe answers again: the new stages replace the tree, and the build's
    // verdict arrives with them.
    api.job(
        "job/widgets",
        "org.jenkinsci.plugins.workflow.job.WorkflowJob",
        vec![build(41, SHA, "origin/main", Some("SUCCESS"), false)],
    );
    api.serve(
        "job/widgets/41/wfapi/describe",
        200,
        describe(
            41,
            "SUCCESS",
            &[("5", "Build", "SUCCESS"), ("7", "Test", "SUCCESS")],
        ),
    );
    after_backoff(&fx, &mut monitor);
    let done = fx.get(&job.id);
    assert_eq!(done.status, Status::Succeeded);
    assert_eq!(done.steps.len(), 2);
}

/// HS2-PJ64A4: the percent-encoded `tree` of a deeper read of `allBuilds{from, from+100}`.
fn deep_tree(from: usize) -> String {
    format!(
        "allBuilds[number,result,building,url,actions[lastBuiltRevision[SHA1,branch[name]]]]{{{from},{}}}",
        from + 100
    )
    .replace(',', "%2C")
    .replace('[', "%5B")
    .replace(']', "%5D")
    .replace('{', "%7B")
    .replace('}', "%7D")
}

/// HS2-PJ64A4: what a deeper read of `job` from `from` answers.
fn deep(api: &FakeJenkins, job: &str, from: usize, builds: Vec<Value>) {
    api.serve(
        &format!("{job}/api/json?tree={}", deep_tree(from)),
        200,
        json!({"_class": FREESTYLE, "allBuilds": builds}),
    );
}

/// HS2-PJ64A4: successful builds of a later commit, numbered `newest` down to `oldest`.
fn others(newest: u64, oldest: u64) -> Vec<Value> {
    (oldest..=newest)
        .rev()
        .map(|number| build(number, NEWER, "origin/main", Some("SUCCESS"), false))
        .collect()
}

/// HS2-PJ64A4: the deeper reads asked so far, by their first element.
fn deep_reads(api: &FakeJenkins) -> Vec<usize> {
    api.requests(ApiMethod::Get)
        .iter()
        .filter_map(|path| {
            let range = path.split("allBuilds").nth(1)?;
            let from = range.rsplit("%7B").next()?.split("%2C").next()?;
            from.parse().ok()
        })
        .collect()
}

#[test]
fn hs2_pj64a4_a_commits_build_beyond_the_newest_30_is_found_in_a_deeper_slice() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    // Thirty newer builds of a later commit fill the first read.
    api.job("job/widgets", FREESTYLE, others(200, 171));
    let mut slice = others(170, 71);
    slice[20] = build(150, SHA, "origin/main", Some("SUCCESS"), false);
    deep(&api, "job/widgets", 30, slice);
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert!(matches!(gate(&fx), GateState::Green { run } if run.id == 150));
    assert_eq!(fx.get(&job.id).status, Status::Succeeded);
    // One deeper read found it; nothing beyond it was asked.
    assert_eq!(deep_reads(&api), [30]);

    // No deeper read when the first read is short (the job has no more builds) or
    // holds the commit's build.
    for first in [
        others(200, 180),
        vec![build(201, SHA, "origin/main", None, true)]
            .into_iter()
            .chain(others(200, 171))
            .collect(),
    ] {
        let fx = fixture();
        let api = FakeJenkins::default();
        ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
        api.job("job/widgets", FREESTYLE, first);
        let mut monitor = watcher(&fx, &api);
        monitor.tick().unwrap();
        step(&fx, &mut monitor);
        assert!(deep_reads(&api).is_empty());
        assert_eq!(gate(&fx), GateState::Pending);
    }
}

#[test]
fn hs2_pj64a4_a_spent_budget_stays_pending_and_a_later_slice_is_found_in_budget() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job("job/widgets", FREESTYLE, others(400, 371));
    deep(&api, "job/widgets", 30, others(370, 271));
    deep(&api, "job/widgets", 130, others(270, 171));
    deep(&api, "job/widgets", 230, others(170, 71));
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    // Three slices per poll, then the gate waits: pending, never failed.
    assert_eq!(deep_reads(&api), [30, 130, 230]);
    let waiting = fx.get(&job.id);
    assert_eq!(waiting.status, Status::Waiting);
    assert!(waiting.outcome.is_none());
    assert_eq!(gate(&fx), GateState::Pending);
    // The same answers again: the budget is spent again and nothing is rewritten.
    let revision = waiting.revision;
    fx.clock.advance(100);
    monitor.tick().unwrap();
    assert_eq!(deep_reads(&api).len(), 6);
    assert_eq!(fx.get(&job.id).revision, revision);

    // The commit's failed build in the third slice is judged, read once per poll.
    let mut third = others(170, 71);
    third[99] = build(71, SHA, "origin/main", Some("FAILURE"), false);
    deep(&api, "job/widgets", 230, third);
    step(&fx, &mut monitor);
    assert!(matches!(gate(&fx), GateState::Red { run } if run.id == 71));
    assert_eq!(deep_reads(&api).len(), 9);
}

#[test]
fn hs2_pj64a4_shifted_slices_short_or_empty_slices_and_the_floor_end_the_search() {
    // A build arriving between reads shifts every offset by one: the slice repeats its
    // neighbour's last build. The commit's build listed twice is judged once.
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job("job/widgets", FREESTYLE, others(200, 171));
    deep(&api, "job/widgets", 30, others(171, 72));
    let shifted: Vec<Value> = [
        build(72, NEWER, "origin/main", Some("SUCCESS"), false),
        build(71, SHA, "origin/main", None, true),
        build(71, SHA, "origin/main", None, true),
    ]
    .into_iter()
    .chain(others(70, 0))
    .collect();
    deep(&api, "job/widgets", 130, shifted);
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    let running = fx.get(&job.id);
    assert_eq!(running.status, Status::Running);
    assert_eq!(running.latest["run_id"], "71");
    assert_eq!(deep_reads(&api), [30, 130]);

    // A short slice and an empty slice each end the search.
    for slice in [others(170, 121), Vec::new()] {
        let fx = fixture();
        let api = FakeJenkins::default();
        ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
        api.job("job/widgets", FREESTYLE, others(200, 171));
        deep(&api, "job/widgets", 30, slice);
        let mut monitor = watcher(&fx, &api);
        monitor.tick().unwrap();
        assert_eq!(deep_reads(&api), [30]);
        assert_eq!(gate(&fx), GateState::Pending);
    }

    // After a rewatch, a slice reaching the judged build ends the search: nothing older
    // can be judged, and the judged build is not judged again.
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job("job/widgets", FREESTYLE, others(200, 171));
    let mut slice = others(170, 71);
    slice[20] = build(150, SHA, "origin/main", Some("FAILURE"), false);
    deep(&api, "job/widgets", 30, slice.clone());
    deep(&api, "job/widgets", 130, others(70, 0));
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert!(matches!(gate(&fx), GateState::Red { run } if run.id == 150));
    rewatch_ci(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    step(&fx, &mut monitor);
    assert_eq!(gate(&fx), GateState::Pending);
    assert_eq!(deep_reads(&api), [30, 30]);
    // A first read that already reaches the floor asks nothing deeper.
    api.job("job/widgets", FREESTYLE, others(179, 150));
    step(&fx, &mut monitor);
    assert_eq!(deep_reads(&api), [30, 30]);
    assert_eq!(gate(&fx), GateState::Pending);
}

#[test]
fn hs2_pj64a4_without_all_builds_the_job_is_not_asked_again_and_errors_retry_or_end() {
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job("job/widgets", FREESTYLE, others(200, 171));
    // A Jenkins that does not export the property leaves it out of the answer.
    api.serve(
        &format!("job/widgets/api/json?tree={}", deep_tree(30)),
        200,
        json!({"_class": FREESTYLE}),
    );
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    step(&fx, &mut monitor);
    assert_eq!(deep_reads(&api), [30]);
    assert_eq!(gate(&fx), GateState::Pending);

    // 401, 403, 429 and server errors on a deeper read are retried; the gate waits.
    let fx = fixture();
    let api = FakeJenkins::default();
    let job = ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job("job/widgets", FREESTYLE, others(200, 171));
    let mut monitor = watcher(&fx, &api);
    for status in [401, 403, 429, 500, 503] {
        api.serve(
            &format!("job/widgets/api/json?tree={}", deep_tree(30)),
            status,
            json!({"message": "synthetic"}),
        );
        after_backoff(&fx, &mut monitor);
        assert!(fx.get(&job.id).outcome.is_none(), "{status}");
        assert_eq!(gate(&fx), GateState::Pending, "{status}");
    }
    // An unreadable body is retried too, and the build is found once Jenkins answers.
    api.serve(
        &format!("job/widgets/api/json?tree={}", deep_tree(30)),
        200,
        json!("not a job"),
    );
    after_backoff(&fx, &mut monitor);
    assert_eq!(gate(&fx), GateState::Pending);
    let mut slice = others(170, 71);
    slice[0] = build(170, SHA, "origin/main", Some("SUCCESS"), false);
    deep(&api, "job/widgets", 30, slice);
    after_backoff(&fx, &mut monitor);
    assert!(matches!(gate(&fx), GateState::Green { run } if run.id == 170));

    // A job gone between the reads ends the watch without a verdict.
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();
    api.job("job/widgets", FREESTYLE, others(200, 171));
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert_eq!(deep_reads(&api), [30]);
    assert_eq!(gate(&fx), GateState::Unknown);
}

#[test]
fn hs2_pj64a4_a_multibranch_projects_deeper_read_goes_to_its_branch_job() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let target = CiTarget::jenkins("team/widgets", SHA, "*", "release/1.0").unwrap();
    ensure_ci_watch(&fx.store, CHECKOUT, &target, &CiWatchOptions::default()).unwrap();
    let project = "job/team/job/widgets";
    let branch_job = format!("{project}/job/release%252F1.0");
    api.serve(
        &format!("{project}/api/json?tree={TREE}"),
        200,
        json!({"_class": MULTIBRANCH}),
    );
    let branch_builds = |numbers: std::ops::RangeInclusive<u64>| -> Vec<Value> {
        numbers
            .rev()
            .map(|number| build(number, NEWER, "release/1.0", Some("SUCCESS"), false))
            .collect()
    };
    api.job(
        &branch_job,
        "org.jenkinsci.plugins.workflow.job.WorkflowJob",
        branch_builds(171..=200),
    );
    let mut slice = branch_builds(71..=170);
    slice[5] = build(165, SHA, "release/1.0", Some("SUCCESS"), false);
    deep(&api, &branch_job, 30, slice);
    let mut monitor = watcher(&fx, &api);
    monitor.tick().unwrap();
    assert!(matches!(gate_of(&fx, &target), GateState::Green { run } if run.id == 165));
    assert!(
        api.requests(ApiMethod::Get)
            .iter()
            .filter(|path| path.contains("allBuilds"))
            .all(|path| path.starts_with(&format!("{branch_job}/api/json")))
    );
    assert_eq!(deep_reads(&api), [30]);
}

fn bounded_watcher(fx: &Fixture, api: &FakeJenkins) -> Monitor {
    let history = JenkinsHistoryMode::from_setting(Some("bounded-newest-100"));
    watcher_with_source(fx, JenkinsSource::new(api.clone()).with_history(history))
}

fn history_requests(api: &FakeJenkins) -> Vec<String> {
    api.requests(ApiMethod::Get)
        .into_iter()
        .filter(|path| path.contains("/api/json?tree="))
        .collect()
}

#[test]
fn hs2_x9detr_the_hundredth_build_can_cover_an_ordinary_gate_in_one_read() {
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();

    let mut builds = others(200, 101);
    builds[40] = build(160, SHA, "origin/main", Some("FAILURE"), false);
    builds[99] = build(101, SHA, "origin/main", Some("SUCCESS"), false);
    api.job_with_tree("job/widgets", FREESTYLE, BOUNDED_TREE, builds);

    bounded_watcher(&fx, &api).tick().unwrap();

    assert!(matches!(gate(&fx), GateState::Green { run } if run.id == 101));
    assert_eq!(
        history_requests(&api),
        [format!("job/widgets/api/json?tree={BOUNDED_TREE}")]
    );
}

#[test]
fn hs2_x9detr_other_branches_and_builds_beyond_the_window_leave_the_gate_pending() {
    let fx = fixture();
    let api = FakeJenkins::default();
    ensure_ci_watch(&fx.store, CHECKOUT, &target(), &CiWatchOptions::default()).unwrap();

    let mut builds = others(200, 101);
    builds[10] = build(190, SHA, "origin/other", Some("SUCCESS"), false);
    // Even an endpoint returning too many rows cannot widen the configured window.
    builds.push(build(100, SHA, "origin/main", Some("SUCCESS"), false));
    api.job_with_tree("job/widgets", FREESTYLE, BOUNDED_TREE, builds);
    deep(
        &api,
        "job/widgets",
        100,
        vec![build(100, SHA, "origin/main", Some("SUCCESS"), false)],
    );

    let mut monitor = bounded_watcher(&fx, &api);
    monitor.tick().unwrap();
    step(&fx, &mut monitor);

    assert_eq!(gate(&fx), GateState::Pending);
    let request = format!("job/widgets/api/json?tree={BOUNDED_TREE}");
    assert_eq!(history_requests(&api), [request.clone(), request]);
}

#[test]
fn hs2_x9detr_the_bounded_multibranch_watch_uses_its_branch_and_rewatch_floor() {
    let fx = fixture();
    let api = FakeJenkins::default();
    let target = CiTarget::jenkins("team/widgets", SHA, "*", "release/1.0").unwrap();
    ensure_ci_watch(&fx.store, CHECKOUT, &target, &CiWatchOptions::default()).unwrap();
    let project = "job/team/job/widgets";
    let branch_job = format!("{project}/job/release%252F1.0");
    let job_class = "org.jenkinsci.plugins.workflow.job.WorkflowJob";
    api.job_with_tree(project, MULTIBRANCH, BOUNDED_TREE, Vec::new());
    let mut builds = others(200, 101);
    builds[35] = build(165, SHA, "release/1.0", Some("FAILURE"), false);
    api.job_with_tree(&branch_job, job_class, BOUNDED_TREE, builds.clone());
    let mut monitor = bounded_watcher(&fx, &api);

    monitor.tick().unwrap();
    assert!(matches!(gate_of(&fx, &target), GateState::Red { run } if run.id == 165));
    rewatch_ci(&fx.store, CHECKOUT, &target, &CiWatchOptions::default()).unwrap();
    builds[36] = build(164, SHA, "release/1.0", Some("SUCCESS"), false);
    api.job_with_tree(&branch_job, job_class, BOUNDED_TREE, builds);
    step(&fx, &mut monitor);
    step(&fx, &mut monitor);

    assert_eq!(gate_of(&fx, &target), GateState::Pending);
    assert_eq!(
        history_requests(&api),
        [
            format!("{project}/api/json?tree={BOUNDED_TREE}"),
            format!("{branch_job}/api/json?tree={BOUNDED_TREE}"),
            format!("{project}/api/json?tree={BOUNDED_TREE}"),
            format!("{branch_job}/api/json?tree={BOUNDED_TREE}"),
            format!("{branch_job}/api/json?tree={BOUNDED_TREE}"),
        ]
    );
}
