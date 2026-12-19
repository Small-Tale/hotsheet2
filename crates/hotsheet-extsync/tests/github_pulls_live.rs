//! HS2-SHA5NM: opt-in live check of the pull request client against the approved
//! disposable GitHub test repository. The test is `#[ignore]`d and refuses to write
//! without `HOTSHEET_GITHUB_LIVE_WRITE=1`, so the default suite never touches GitHub:
//!
//! ```text
//! op run --env-file=.env -- env HOTSHEET_GITHUB_LIVE_WRITE=1 \
//!   HOTSHEET_GITHUB_LIVE_REPO=<owner>/<test-repository> \
//!   cargo nextest run -p hotsheet-extsync --test github_pulls_live --run-ignored only --no-capture
//! ```
//!
//! It creates a throwaway branch with one synthetic file, opens a pull request from it,
//! reads the pull request and its reviews back, closes it unmerged and deletes the
//! branch. It never merges. Pull request numbers are printed; the token never is.

use base64::Engine;
use hotsheet_extsync::github_pulls::{GitHubPulls, ReviewDecision, review_decision};
use hotsheet_extsync::{GitHubTransport, UreqGitHubTransport};
use serde_json::{Value, json};

const API: &str = "https://api.github.com";

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set for this live test"))
}

fn call(token: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
    let headers = [
        ("Authorization", format!("Bearer {token}")),
        ("Accept", "application/vnd.github+json".to_owned()),
        ("X-GitHub-Api-Version", "2022-11-28".to_owned()),
        ("User-Agent", "hotsheet-live-test".to_owned()),
    ];
    let response = UreqGitHubTransport
        .request(method, &format!("{API}/{path}"), &headers, body)
        .unwrap();
    assert!(
        (200..300).contains(&response.status),
        "{method} {path} answered {}",
        response.status
    );
    serde_json::from_str(&response.body).unwrap_or(Value::Null)
}

#[test]
#[ignore = "writes the live GitHub test repository; set HOTSHEET_GITHUB_LIVE_REPO and HOTSHEET_GITHUB_LIVE_WRITE=1 (token from HOTSHEET_GITHUB_LIVE_TOKEN or the github-live keychain entry)"]
fn hs2_sha5nm_live_pull_request_opens_reads_and_closes() {
    assert_eq!(
        std::env::var("HOTSHEET_GITHUB_LIVE_WRITE").as_deref(),
        Ok("1"),
        "write access to the live test repository must be opted into with HOTSHEET_GITHUB_LIVE_WRITE=1"
    );
    let repository = env("HOTSHEET_GITHUB_LIVE_REPO");
    let token = hotsheet_extsync::live_credentials::github_live_token();
    let repo = call(&token, "GET", &format!("repos/{repository}"), None);
    let base = repo["default_branch"].as_str().unwrap().to_owned();
    let base_sha = call(
        &token,
        "GET",
        &format!("repos/{repository}/git/ref/heads/{base}"),
        None,
    )["object"]["sha"]
        .as_str()
        .unwrap()
        .to_owned();
    let branch = format!(
        "review/HS2-SHA5NM-live-{}",
        time::OffsetDateTime::now_utc().unix_timestamp()
    );
    call(
        &token,
        "POST",
        &format!("repos/{repository}/git/refs"),
        Some(&json!({"ref": format!("refs/heads/{branch}"), "sha": base_sha})),
    );
    let content = base64::engine::general_purpose::STANDARD.encode("synthetic live check\n");
    let file = branch.replace('/', "-");
    call(
        &token,
        "PUT",
        &format!("repos/{repository}/contents/hs2-sha5nm-live/{file}.txt"),
        Some(
            &json!({"message": "HS2-SHA5NM synthetic live check", "content": content, "branch": branch}),
        ),
    );
    let transport = UreqGitHubTransport;
    let pulls = GitHubPulls::new(&transport, API, &token);
    let opened = pulls
        .create(
            &repository,
            &branch,
            &base,
            "HS2-SHA5NM synthetic live check",
            "Synthetic pull request opened and closed by the HS2-SHA5NM live test.",
        )
        .unwrap();
    println!("opened pull request #{}", opened.number);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let found = pulls.find_open(&repository, &branch).unwrap().unwrap();
        assert_eq!(found.number, opened.number);
        let read = pulls.get(&repository, opened.number).unwrap();
        assert_eq!(read.head_ref, branch);
        assert_eq!(read.base_ref, base);
        assert!(!read.merged);
        let reviews = pulls.reviews(&repository, opened.number).unwrap();
        assert_eq!(
            review_decision(&reviews, &read.head_sha),
            ReviewDecision::Pending
        );
    }));
    let closed = pulls.close(&repository, opened.number).unwrap();
    assert_eq!(closed.state, "closed");
    assert!(!closed.merged);
    call(
        &token,
        "DELETE",
        &format!("repos/{repository}/git/refs/heads/{branch}"),
        None,
    );
    println!(
        "closed pull request #{} and deleted its branch",
        opened.number
    );
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}
