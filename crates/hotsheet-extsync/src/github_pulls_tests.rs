//! HS2-SHA5NM: exact pull request requests over a fake transport, and the review decision.

use std::sync::Mutex;

use serde_json::{Value, json};

use super::*;
use crate::github::HttpResponse;

const HEAD: &str = "1111111111111111111111111111111111111111";
const OLD: &str = "2222222222222222222222222222222222222222";
const MERGE: &str = "3333333333333333333333333333333333333333";

/// Method, URL, body and headers of one request.
type Seen = (String, String, Option<Value>, Vec<(String, String)>);

#[derive(Default)]
struct Fake {
    answers: Mutex<Vec<(u16, Value)>>,
    seen: Mutex<Vec<Seen>>,
}

impl Fake {
    fn answering(answers: Vec<(u16, Value)>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().rev().collect()),
            ..Self::default()
        }
    }

    fn seen(&self) -> Vec<(String, String, Option<Value>)> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .map(|(method, url, body, _)| (method.clone(), url.clone(), body.clone()))
            .collect()
    }
}

impl GitHubTransport for Fake {
    fn request(
        &self,
        method: &str,
        url: &str,
        headers: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        self.seen.lock().unwrap().push((
            method.into(),
            url.into(),
            body.cloned(),
            headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
        ));
        let (status, body) = self
            .answers
            .lock()
            .unwrap()
            .pop()
            .ok_or("no answer scripted")?;
        Ok(HttpResponse {
            status,
            headers: Default::default(),
            body: body.to_string(),
        })
    }
}

fn pull(state: &str, merged: bool) -> Value {
    json!({
        "number": 7,
        "html_url": "https://github.com/acme/widgets/pull/7",
        "state": state,
        "merged": merged,
        "merge_commit_sha": merged.then_some(MERGE),
        "head": {"sha": HEAD, "ref": "review/HS-1"},
        "base": {"sha": OLD, "ref": "main"},
        "updated_at": "2026-12-20T00:00:00Z",
        "mergeable_state": "clean",
        "title": "synthetic title is never read",
        "body": "synthetic body is never read"
    })
}

fn review(id: u64, reviewer: &str, state: &str, commit: &str) -> Review {
    Review {
        id,
        reviewer: Some(reviewer.into()),
        state: state.into(),
        commit_id: Some(commit.into()),
    }
}

#[test]
fn hs2_sha5nm_create_get_and_merge_send_exact_requests_without_bypass_parameters() {
    let fake = Fake::answering(vec![
        (201, pull("open", false)),
        (200, pull("open", false)),
        (
            200,
            json!({"merged": true, "sha": MERGE, "message": "Pull Request successfully merged"}),
        ),
    ]);
    let pulls = GitHubPulls::new(&fake, "http://127.0.0.1:9/", "synthetic-token");
    let created = pulls
        .create("acme/widgets", "review/HS-1", "main", "HS-1 Title", "Body")
        .unwrap();
    assert_eq!(created.number, 7);
    assert_eq!(created.head_sha, HEAD);
    assert_eq!(created.head_ref, "review/HS-1");
    assert_eq!(created.base_ref, "main");
    assert!(!created.merged);
    let read = pulls.get("acme/widgets", 7).unwrap();
    assert_eq!(read.mergeable_state.as_deref(), Some("clean"));
    assert_eq!(
        pulls
            .merge("acme/widgets", 7, HEAD, MergeMethod::default())
            .unwrap(),
        MERGE
    );
    let seen = fake.seen();
    assert_eq!(
        seen,
        [
            (
                "POST".to_owned(),
                "http://127.0.0.1:9/repos/acme/widgets/pulls".to_owned(),
                Some(
                    json!({"title": "HS-1 Title", "head": "review/HS-1", "base": "main", "body": "Body"})
                )
            ),
            (
                "GET".to_owned(),
                "http://127.0.0.1:9/repos/acme/widgets/pulls/7".to_owned(),
                None
            ),
            (
                "PUT".to_owned(),
                "http://127.0.0.1:9/repos/acme/widgets/pulls/7/merge".to_owned(),
                Some(json!({"sha": HEAD, "merge_method": "merge"}))
            ),
        ]
    );
    // The merge body names only the head guard and the method: no admin or bypass field.
    let merge_body = seen[2].2.as_ref().unwrap().as_object().unwrap();
    assert_eq!(merge_body.len(), 2);
    let headers = &fake.seen.lock().unwrap()[0].3;
    assert!(headers.contains(&("Authorization".into(), "Bearer synthetic-token".into())));
    assert!(headers.contains(&("X-GitHub-Api-Version".into(), "2022-11-28".into())));
}

#[test]
fn hs2_sha5nm_refusals_carry_the_status_and_github_message() {
    let fake = Fake::answering(vec![
        (
            405,
            json!({"message": "Required status check \"CI\" is expected."}),
        ),
        (
            409,
            json!({"message": "Head branch was modified. Review and try the merge again."}),
        ),
        (
            200,
            json!({"merged": false, "sha": null, "message": "not mergeable"}),
        ),
    ]);
    let pulls = GitHubPulls::new(&fake, "https://api.github.com", "t");
    let refused = pulls
        .merge("acme/widgets", 7, HEAD, MergeMethod::Squash)
        .unwrap_err();
    assert_eq!(refused.status, Some(405));
    assert!(refused.message.contains("Required status check"));
    let moved = pulls
        .merge("acme/widgets", 7, HEAD, MergeMethod::Rebase)
        .unwrap_err();
    assert_eq!(moved.status, Some(409));
    assert!(
        pulls
            .merge("acme/widgets", 7, HEAD, MergeMethod::Merge)
            .is_err()
    );
    assert_eq!(
        fake.seen()[0].2,
        Some(json!({"sha": HEAD, "merge_method": "squash"}))
    );
    assert_eq!(
        fake.seen()[1].2,
        Some(json!({"sha": HEAD, "merge_method": "rebase"}))
    );
}

#[test]
fn hs2_sha5nm_find_open_matches_the_review_branch_and_reviews_page_until_short() {
    let mut list_item = pull("open", false);
    list_item.as_object_mut().unwrap().remove("merged");
    let page: Vec<Value> = (1..=100)
        .map(|id| json!({"id": id, "user": {"login": "reviewer"}, "state": "COMMENTED", "commit_id": HEAD, "body": "never read"}))
        .collect();
    let fake = Fake::answering(vec![
        (200, json!([list_item])),
        (200, json!(page)),
        (
            200,
            json!([{"id": 101, "user": null, "state": "APPROVED", "commit_id": HEAD}]),
        ),
    ]);
    let pulls = GitHubPulls::new(&fake, "https://api.github.com", "t");
    let found = pulls.find_open("acme/widgets", "review/HS-1").unwrap();
    assert_eq!(found.unwrap().number, 7);
    let reviews = pulls.reviews("acme/widgets", 7).unwrap();
    assert_eq!(reviews.len(), 101);
    assert_eq!(reviews[0].reviewer.as_deref(), Some("reviewer"));
    assert_eq!(reviews[0].commit_id.as_deref(), Some(HEAD));
    assert_eq!(reviews[100].reviewer, None);
    let urls: Vec<String> = fake.seen().into_iter().map(|(_, url, _)| url).collect();
    assert_eq!(
        urls,
        [
            "https://api.github.com/repos/acme/widgets/pulls?state=open&head=acme:review/HS-1&per_page=100",
            "https://api.github.com/repos/acme/widgets/pulls/7/reviews?per_page=100&page=1",
            "https://api.github.com/repos/acme/widgets/pulls/7/reviews?per_page=100&page=2",
        ]
    );
}

#[test]
fn hs2_sha5nm_review_decision_uses_each_reviewers_latest_deciding_review() {
    use ReviewDecision::*;
    assert_eq!(review_decision(&[], HEAD), Pending);
    assert_eq!(
        review_decision(&[review(1, "a", "COMMENTED", HEAD)], HEAD),
        Pending
    );
    assert_eq!(
        review_decision(&[review(1, "a", "APPROVED", HEAD)], HEAD),
        Approved
    );
    // A later comment does not override an approval or a change request.
    assert_eq!(
        review_decision(
            &[
                review(1, "a", "CHANGES_REQUESTED", HEAD),
                review(2, "a", "COMMENTED", HEAD)
            ],
            HEAD
        ),
        ChangesRequested
    );
    // Any outstanding change request beats another reviewer's approval.
    assert_eq!(
        review_decision(
            &[
                review(1, "a", "APPROVED", HEAD),
                review(2, "b", "CHANGES_REQUESTED", HEAD)
            ],
            HEAD
        ),
        ChangesRequested
    );
    // Re-approval after a change request clears it.
    assert_eq!(
        review_decision(
            &[
                review(1, "a", "CHANGES_REQUESTED", OLD),
                review(2, "a", "APPROVED", HEAD)
            ],
            HEAD
        ),
        Approved
    );
    // A dismissal clears a reviewer's decision.
    assert_eq!(
        review_decision(
            &[
                review(1, "a", "CHANGES_REQUESTED", HEAD),
                review(2, "a", "DISMISSED", HEAD)
            ],
            HEAD
        ),
        Pending
    );
    // A change request on an older head awaits re-review, even beside an approval.
    assert_eq!(
        review_decision(
            &[
                review(1, "a", "CHANGES_REQUESTED", OLD),
                review(2, "b", "APPROVED", HEAD)
            ],
            HEAD
        ),
        Pending
    );
    // Order by id, not by position.
    assert_eq!(
        review_decision(
            &[
                review(5, "a", "APPROVED", HEAD),
                review(3, "a", "CHANGES_REQUESTED", HEAD)
            ],
            HEAD
        ),
        Approved
    );
}
