//! HS2-SHA5NM end to end: the built `hotsheet-cli` integrates a code handoff under the
//! pr-review strategy through its real Git pushes and its real GitHub HTTP client against
//! a loopback fixture server. The project's `origin` names a github.com repository and a
//! Git `insteadOf` rewrite sends its pushes to a disposable local bare repository, so
//! nothing reaches the network; the token is synthetic.

#[allow(dead_code)] // HS2-SHA5NM: the shared process fixture also provides unused helpers.
#[path = "support/coordination.rs"]
mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use hotsheet_ticketing::git_connection_id;
use serde_json::{Value, json};
use support::{Fixture, git};

const TOKEN: &str = "synthetic-token-for-tests";
const REPO: &str = "acme/widgets";
const MERGE: &str = "9999999999999999999999999999999999999999";

#[derive(Default)]
struct GitHub {
    /// The one pull request this fixture serves, once created.
    pull: Option<Value>,
    reviews: Vec<Value>,
    /// Bumped on every change so `updated_at` always moves forward.
    revision: u32,
    seen: Vec<(String, String, Option<Value>)>,
}

impl GitHub {
    fn touch(&mut self) {
        self.revision += 1;
        let at = format!("2026-12-20T00:{:02}:00Z", self.revision);
        if let Some(pull) = self.pull.as_mut() {
            pull["updated_at"] = json!(at);
        }
    }
}

/// A minimal HTTP/1.1 GitHub pull request API on a loopback port.
#[derive(Clone)]
struct Fake {
    state: Arc<Mutex<GitHub>>,
    url: String,
}

fn respond(stream: &mut std::net::TcpStream, status: u16, body: &Value) {
    let body = body.to_string();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

impl Fake {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let state = Arc::new(Mutex::new(GitHub::default()));
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request_line = String::new();
                if reader.read_line(&mut request_line).is_err() {
                    continue;
                }
                let mut headers = BTreeMap::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
                    }
                }
                let length = headers
                    .get("content-length")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                let mut bytes = vec![0; length];
                let _ = reader.read_exact(&mut bytes);
                let body = serde_json::from_slice::<Value>(&bytes).ok();
                let mut parts = request_line.split_whitespace();
                let (method, path) = (
                    parts.next().unwrap_or("").to_owned(),
                    parts.next().unwrap_or("").to_owned(),
                );
                let mut github = shared.lock().unwrap();
                github
                    .seen
                    .push((method.clone(), path.clone(), body.clone()));
                if headers.get("authorization") != Some(&format!("Bearer {TOKEN}")) {
                    respond(&mut stream, 401, &json!({"message": "Bad credentials"}));
                    continue;
                }
                let pulls = format!("/repos/{REPO}/pulls");
                let (status, answer) = match (method.as_str(), path.as_str()) {
                    ("GET", p)
                        if p.starts_with(&format!("{pulls}?state=open&head=acme:review/")) =>
                    {
                        let open = github
                            .pull
                            .iter()
                            .filter(|pull| pull["state"] == "open")
                            .cloned()
                            .collect::<Vec<_>>();
                        (200, json!(open))
                    }
                    ("POST", p) if p == pulls => {
                        let body = body.unwrap_or_default();
                        github.pull = Some(json!({
                            "number": 7,
                            "html_url": format!("https://github.com/{REPO}/pull/7"),
                            "state": "open",
                            "merged": false,
                            "merge_commit_sha": null,
                            "head": {"sha": github.pull.as_ref().map_or(json!(null), |p| p["head"]["sha"].clone()), "ref": body["head"]},
                            "base": {"sha": "0000000000000000000000000000000000000000", "ref": body["base"]},
                            "updated_at": "2026-12-20T00:00:00Z",
                            "mergeable_state": "blocked",
                        }));
                        github.touch();
                        (201, github.pull.clone().unwrap())
                    }
                    ("GET", p) if p == format!("{pulls}/7") => match &github.pull {
                        Some(pull) => (200, pull.clone()),
                        None => (404, json!({"message": "Not Found"})),
                    },
                    ("GET", p) if p == format!("{pulls}/7/reviews?per_page=100&page=1") => {
                        (200, json!(github.reviews))
                    }
                    ("PUT", p) if p == format!("{pulls}/7/merge") => {
                        let pull = github.pull.as_mut().unwrap();
                        if pull["mergeable_state"] != "clean" {
                            (
                                405,
                                json!({"message": "Required status check \"CI\" is expected."}),
                            )
                        } else {
                            pull["state"] = json!("closed");
                            pull["merged"] = json!(true);
                            pull["merge_commit_sha"] = json!(MERGE);
                            github.touch();
                            (
                                200,
                                json!({"merged": true, "sha": MERGE, "message": "Pull Request successfully merged"}),
                            )
                        }
                    }
                    _ => (404, json!({"message": "Not Found"})),
                };
                drop(github);
                respond(&mut stream, status, &answer);
            }
        });
        Self { state, url }
    }

    /// The head the pull request reports, as GitHub would after a push.
    fn set_head(&self, sha: &str) {
        let mut github = self.state.lock().unwrap();
        let mut pull = github.pull.take().unwrap_or_else(|| json!({"head": {}}));
        pull["head"]["sha"] = json!(sha);
        github.pull = Some(pull);
        github.touch();
    }

    fn created(&self) -> bool {
        self.state
            .lock()
            .unwrap()
            .pull
            .as_ref()
            .is_some_and(|pull| pull.get("number").is_some())
    }

    fn review(&self, id: u64, state: &str, commit: &str) {
        let mut github = self.state.lock().unwrap();
        github.reviews.push(json!({
            "id": id, "user": {"login": "synthetic-reviewer"}, "state": state,
            "commit_id": commit, "body": "synthetic review text is never stored"
        }));
        github.touch();
    }

    fn mergeable(&self, state: &str) {
        let mut github = self.state.lock().unwrap();
        github.pull.as_mut().unwrap()["mergeable_state"] = json!(state);
        github.touch();
    }

    fn seen(&self) -> Vec<(String, String, Option<Value>)> {
        self.state.lock().unwrap().seen.clone()
    }
}

struct Pr {
    f: Fixture,
    github: Fake,
    remote: std::path::PathBuf,
}

impl Pr {
    fn new() -> Self {
        let f = Fixture::new();
        let remote = f.root.path().join("remote.git");
        git(
            &f.project,
            &["init", "-q", "--bare", remote.to_str().unwrap()],
        );
        let github_url = format!("https://github.com/{REPO}.git");
        git(&f.project, &["remote", "add", "origin", &github_url]);
        // Pushes and fetches of the github.com remote go to the local bare repository.
        git(
            &f.project,
            &[
                "config",
                &format!("url.{}.insteadOf", remote.display()),
                &github_url,
            ],
        );
        git(&f.project, &["push", "-q", "-u", "origin", "main"]);
        Self {
            f,
            github: Fake::start(),
            remote,
        }
    }

    fn output(&self, args: &[&str]) -> std::process::Output {
        let args = self.f.coord(args);
        self.f
            .command(&args.iter().map(String::as_str).collect::<Vec<_>>())
            .env("HOTSHEET_GITHUB_API_URL", &self.github.url)
            .env("GH_TOKEN", TOKEN)
            .env_remove("GITHUB_TOKEN")
            .output()
            .unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.output(args);
        assert!(
            out.status.success(),
            "CLI failed for {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], reason: &str) {
        let out = self.output(args);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "expected refusal for {args:?}");
        assert!(stderr.contains(reason), "{stderr}");
    }

    fn allow_and_register(&self, strategy: &str) {
        if strategy != "serial" {
            self.json(&[
                "strategy-allow",
                "--strategy",
                strategy,
                "--reason",
                "maintainer-approved code review",
            ]);
        }
        self.json(&with_id(
            "register",
            &[
                "--role",
                "integrator",
                "--strategy",
                strategy,
                "--all-participants-upgraded",
                "--lease-seconds",
                "3600",
            ],
        ));
    }

    fn phase(&self, assignment: &str) -> String {
        self.json(&["status"])["state"]["assignments"][assignment]["phase"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn remote_head(&self, branch: &str) -> String {
        git(
            &self.remote,
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
    }

    /// A reviewed code handoff of `ticket` by `worker`: a commit changing `path` on its own
    /// branch from `from`, assigned, claimed, released and handed off.
    fn handoff(
        &self,
        ticket: &hotsheet_model::Ticket,
        worker: &str,
        operation: &str,
        from: &str,
        content: &str,
    ) -> String {
        let f = &self.f;
        let base = git(&f.project, &["rev-parse", "main"]);
        let worktree = f.root.path().join(format!("worktree-{operation}"));
        git(
            &f.project,
            &[
                "worktree",
                "add",
                "-qb",
                &format!("work-{operation}"),
                worktree.to_str().unwrap(),
                from,
            ],
        );
        fs::write(worktree.join("reviewed.txt"), content).unwrap();
        git(&worktree, &["add", "reviewed.txt"]);
        git(
            &worktree,
            &[
                "commit",
                "-qm",
                &format!("{} synthetic change", ticket.slug),
            ],
        );
        let commit = git(&worktree, &["rev-parse", "HEAD"]);
        self.json(&[
            "register",
            "--role",
            "worker",
            "--id",
            worker,
            "--session",
            "worker-session",
        ]);
        self.json(&with_id(
            "assign",
            &[
                "--worker",
                worker,
                "--worker-session",
                "worker-session",
                "--operation",
                operation,
                "--connection",
                &git_connection_id(&f.store),
                "--native-id",
                &ticket.id.to_string(),
                "--slug",
                &ticket.slug,
                "--base",
                &base,
            ],
        ));
        f.cli(&["claim", &ticket.slug, "--worker", worker, "--eta", "10m"]);
        let worker_args = [
            "--id",
            worker,
            "--session",
            "worker-session",
            "--assignment",
            operation,
        ];
        self.json(&[&["worker"][..], &worker_args, &["--phase", "accepted"]].concat());
        f.cli(&["release", &ticket.slug, "--worker", worker]);
        f.cli(&[
            "edit",
            &ticket.slug,
            "--note",
            &format!("## Integration handoff\nVerified synthetic commit {commit}"),
        ]);
        self.json(
            &[
                &["worker"][..],
                &worker_args,
                &["--phase", "handoff", "--commit", &commit],
            ]
            .concat(),
        );
        commit
    }
}

const ID: [&str; 4] = ["--id", "integrator", "--session", "integrator-session"];

fn with_id<'a>(command: &'a str, extra: &[&'a str]) -> Vec<&'a str> {
    [&[command][..], &ID[..], extra].concat()
}

#[test]
fn hs2_sha5nm_pull_request_open_review_return_correction_and_protected_merge() {
    let pr = Pr::new();
    pr.allow_and_register("pr-review");
    let ticket = pr.f.ticket();
    let base = git(&pr.f.project, &["rev-parse", "main"]);
    let original = pr.handoff(&ticket, "worker-1", "op-1", &base, "first\n");
    let branch = format!("review/{}", ticket.slug);

    // Open: the exact handoff commit is pushed and the pull request opened once.
    pr.github.set_head(&original);
    let opened = pr.json(&with_id("pr-open", &["--assignment", "op-1"]));
    assert_eq!(opened["opened"], true);
    assert_eq!(opened["pull_request"]["number"], 7);
    assert_eq!(opened["pull_request"]["branch"], branch.as_str());
    assert_eq!(opened["pull_request"]["repository"], REPO);
    assert_eq!(opened["pull_request"]["head_sha"], original.as_str());
    assert!(pr.github.created());
    assert_eq!(pr.remote_head(&branch), original);
    assert_eq!(pr.phase("op-1"), "integrating");
    let created = pr
        .github
        .seen()
        .into_iter()
        .find(|(method, _, _)| method == "POST")
        .unwrap();
    let request = created.2.unwrap();
    assert_eq!(request["head"], branch.as_str());
    assert_eq!(request["base"], "main");
    assert_eq!(
        request["title"],
        format!("{} synthetic independent task", ticket.slug)
    );
    assert!(
        request["body"]
            .as_str()
            .unwrap()
            .contains(&format!("Verified handoff commit: `{original}`"))
    );
    // Replaying returns the stored pull request without another create.
    let replay = pr.json(&with_id("pr-open", &["--assignment", "op-1"]));
    assert_eq!(replay["opened"], false);
    assert_eq!(
        pr.github
            .seen()
            .iter()
            .filter(|(method, _, _)| method == "POST")
            .count(),
        1
    );
    // Nothing is merged before approval.
    pr.refused(
        &with_id("pr-merge", &["--assignment", "op-1"]),
        "needs an approved pull request",
    );

    // A webhook signal wakes a waiting integrator; pr-sync returns the handoff.
    let cursor = pr.json(&["status"])["cursor"].as_str().unwrap().to_owned();
    let mut waiter = pr.f.waiting(&[
        "next",
        "--role",
        "integrator",
        "--id",
        "integrator",
        "--session",
        "integrator-session",
        "--after",
        &cursor,
    ]);
    pr.github.review(1, "CHANGES_REQUESTED", &original);
    hotsheet_ticketing::pr_signals::record(
        &pr.f.home(),
        REPO,
        7,
        "pull_request_review",
        "delivery-1",
        "2026-12-20T00:10:00Z",
    )
    .unwrap();
    let woke = waiter.result();
    assert_eq!(woke.pull_requests.unwrap().signaled, ["op-1"]);
    let synced = pr.json(&with_id("pr-sync", &[]));
    assert_eq!(
        synced["synced"][0]["outcome"], "return_needed",
        "{synced:#}"
    );
    assert_eq!(
        synced["synced"][0]["pull_request"]["state"],
        "changes_requested"
    );
    let status = pr.json(&["status"]);
    assert_eq!(status["state"]["assignments"]["op-1"]["phase"], "blocked");
    assert!(
        status["pull_requests"]["signaled"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
    let note = status["state"]["assignments"]["op-1"]["recovery_note"]
        .as_str()
        .unwrap()
        .to_owned();
    let returned = pr.f.store.read_ticket(&ticket.id).unwrap();
    let text = &returned
        .notes
        .iter()
        .find(|n| n.id.to_string() == note)
        .expect("the review return note")
        .text;
    assert!(text.starts_with("## Review return"), "{text}");
    assert!(text.contains(&format!("https://github.com/{REPO}/pull/7")));
    assert!(text.contains(&original));
    // The returned handoff keeps its record and cannot be merged.
    let kept = pr.json(&with_id("pr-open", &["--assignment", "op-1"]));
    assert_eq!(kept["opened"], false);
    assert_eq!(kept["pull_request"]["state"], "changes_requested");
    pr.refused(
        &with_id("pr-merge", &["--assignment", "op-1"]),
        "nothing to merge",
    );

    // The correction pushes to the same review branch and updates the same pull request.
    let corrected = pr.handoff(&ticket, "worker-2", "op-2", &original, "corrected\n");
    pr.github.set_head(&corrected);
    let reopened = pr.json(&with_id("pr-open", &["--assignment", "op-2"]));
    assert_eq!(reopened["opened"], true);
    assert_eq!(reopened["pull_request"]["number"], 7);
    assert_eq!(pr.remote_head(&branch), corrected);
    assert_eq!(pr.phase("op-2"), "integrating");
    // The old change request is on an older head: the correction awaits re-review.
    let synced = pr.json(&with_id("pr-sync", &[]));
    assert_eq!(synced["synced"][0]["outcome"], "recorded");
    assert_eq!(synced["synced"][0]["pull_request"]["state"], "open");
    assert_eq!(pr.phase("op-2"), "integrating");

    // Approved but protection still blocks: pr-merge refuses without calling merge.
    pr.github.review(2, "APPROVED", &corrected);
    let synced = pr.json(&with_id("pr-sync", &["--assignment", "op-2"]));
    assert_eq!(synced["synced"][0]["pull_request"]["state"], "approved");
    pr.refused(
        &with_id("pr-merge", &["--assignment", "op-2"]),
        "as blocked, not clean",
    );
    assert!(
        !pr.github
            .seen()
            .iter()
            .any(|(method, _, _)| method == "PUT")
    );

    // Clean: merged with the head guard only, and the assignment enters CI.
    pr.github.mergeable("clean");
    let merged = pr.json(&with_id("pr-merge", &["--assignment", "op-2"]));
    assert_eq!(merged["outcome"], "merged");
    assert_eq!(merged["shipping_commit"], MERGE);
    assert_eq!(pr.phase("op-2"), "ci");
    let put = pr
        .github
        .seen()
        .into_iter()
        .find(|(method, _, _)| method == "PUT")
        .unwrap();
    assert_eq!(put.1, format!("/repos/{REPO}/pulls/7/merge"));
    assert_eq!(
        put.2.unwrap(),
        json!({"sha": corrected, "merge_method": "merge"})
    );
    // Replaying the merge reads the merged pull request and merges nothing again.
    let replay = pr.json(&with_id("pr-merge", &["--assignment", "op-2"]));
    assert_eq!(replay["outcome"], "recorded");
    assert_eq!(
        pr.github
            .seen()
            .iter()
            .filter(|(method, _, _)| method == "PUT")
            .count(),
        1
    );
    let ledger = pr.json(&["pr-list"]);
    assert_eq!(ledger["version"], 1);
    assert_eq!(
        ledger["pull_requests"]["op-1"]["state"],
        "changes_requested"
    );
    assert_eq!(ledger["pull_requests"]["op-2"]["state"], "merged");
    assert_eq!(ledger["pull_requests"]["op-2"]["merge_commit"], MERGE);
    // CI then completes it as usual.
    pr.json(&with_id(
        "mark",
        &["--assignment", "op-2", "--phase", "done"],
    ));
}

#[test]
fn hs2_sha5nm_pull_requests_need_a_pr_review_integrator_and_a_github_remote() {
    let pr = Pr::new();
    pr.allow_and_register("serial");
    let ticket = pr.f.ticket();
    let base = git(&pr.f.project, &["rev-parse", "main"]);
    pr.handoff(&ticket, "worker-1", "op-1", &base, "first\n");
    pr.refused(
        &with_id("pr-open", &["--assignment", "op-1"]),
        "pr-review strategy",
    );
    assert!(pr.github.seen().is_empty());
    assert_eq!(pr.json(&["pr-list"])["pull_requests"], json!({}));

    let pr = Pr::new();
    pr.allow_and_register("pr-review");
    git(
        &pr.f.project,
        &[
            "remote",
            "set-url",
            "origin",
            "https://gitlab.example.test/acme/widgets.git",
        ],
    );
    let ticket = pr.f.ticket();
    let base = git(&pr.f.project, &["rev-parse", "main"]);
    pr.handoff(&ticket, "worker-1", "op-1", &base, "first\n");
    pr.refused(
        &with_id("pr-open", &["--assignment", "op-1"]),
        "unsupported code host",
    );
    assert_eq!(pr.phase("op-1"), "handoff");
    assert!(pr.github.seen().is_empty());
}
