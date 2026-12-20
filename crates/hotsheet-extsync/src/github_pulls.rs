//! GitHub pull requests for PR-review integration (HS2-SHA5NM).
//!
//! The coordinator's `pr-open`, `pr-sync` and `pr-merge` commands use this small REST
//! client: create a pull request, read it and its reviews, and merge it. Every request
//! goes through a [`GitHubTransport`], so tests answer with a fake transport or a
//! loopback server. The client never sends an administrator or protection-bypass
//! parameter: a merge carries only the expected head SHA and the merge method, and GitHub
//! refuses it unless branch protection's required reviews and checks are satisfied.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::github::GitHubTransport;

const PAGE: usize = 100;
/// Reviews read per pull request at most; a review history longer than this is refused
/// rather than read partially.
const MAX_REVIEW_PAGES: usize = 10;

/// A failed pull request request, with the HTTP status when GitHub answered.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct PullError {
    pub status: Option<u16>,
    pub message: String,
}

impl PullError {
    fn transport(error: String) -> Self {
        Self {
            status: None,
            message: format!("GitHub request failed: {error}"),
        }
    }
}

/// How GitHub should merge an approved pull request.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeMethod {
    /// A merge commit: the reviewed head commit reaches `main` unchanged.
    #[default]
    Merge,
    Squash,
    Rebase,
}

impl MergeMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Squash => "squash",
            Self::Rebase => "rebase",
        }
    }
}

/// The pull request fields the coordinator reads. No title, body or author.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRequest {
    pub number: u64,
    pub html_url: String,
    /// `open` or `closed`.
    pub state: String,
    pub merged: bool,
    pub merge_commit_sha: Option<String>,
    pub head_sha: String,
    pub head_ref: String,
    pub base_ref: String,
    pub updated_at: String,
    /// GitHub's mergeability summary: `clean` means every required review and check
    /// passed and the branch merges; `blocked`, `behind`, `dirty`, `unstable` or `unknown`
    /// do not. Absent while GitHub is still computing it.
    pub mergeable_state: Option<String>,
}

#[derive(Deserialize)]
struct WireRef {
    sha: String,
    #[serde(rename = "ref")]
    name: String,
}

#[derive(Deserialize)]
struct WirePull {
    number: u64,
    html_url: String,
    state: String,
    #[serde(default)]
    merged: bool,
    #[serde(default)]
    merged_at: Option<String>,
    #[serde(default)]
    merge_commit_sha: Option<String>,
    head: WireRef,
    base: WireRef,
    updated_at: String,
    #[serde(default)]
    mergeable_state: Option<String>,
}

impl From<WirePull> for PullRequest {
    fn from(wire: WirePull) -> Self {
        Self {
            number: wire.number,
            html_url: wire.html_url,
            state: wire.state,
            // The list endpoint omits `merged`; `merged_at` is set in both shapes.
            merged: wire.merged || wire.merged_at.is_some(),
            merge_commit_sha: wire.merge_commit_sha,
            head_sha: wire.head.sha,
            head_ref: wire.head.name,
            base_ref: wire.base.name,
            updated_at: wire.updated_at,
            mergeable_state: wire.mergeable_state,
        }
    }
}

/// One submitted review: who, what and on which commit. No review text.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Review {
    pub id: u64,
    /// The reviewer's login (GitHub's `user.login`); `None` for a deleted account.
    #[serde(default, rename = "user", deserialize_with = "login")]
    pub reviewer: Option<String>,
    /// `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED`, `DISMISSED` or `PENDING`.
    pub state: String,
    #[serde(default)]
    pub commit_id: Option<String>,
}

fn login<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    #[derive(Deserialize)]
    struct User {
        login: String,
    }
    Ok(Option::<User>::deserialize(deserializer)?.map(|user| user.login))
}

/// What the reviews decide about the current head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewDecision {
    /// No decision yet, or only stale change requests on an older head.
    Pending,
    ChangesRequested,
    Approved,
}

/// The review decision: each reviewer's latest deciding review (approve, request
/// changes or dismissal; comments never override one) counts. Any outstanding change
/// request on `head_sha` decides [`ReviewDecision::ChangesRequested`]; otherwise at least
/// one approval decides [`ReviewDecision::Approved`]. A change request on an older head
/// awaits re-review: it is neither a return nor an approval, and GitHub's own merge
/// protection still holds the pull request.
pub fn review_decision(reviews: &[Review], head_sha: &str) -> ReviewDecision {
    let mut latest: BTreeMap<&str, &Review> = BTreeMap::new();
    for review in reviews {
        let Some(reviewer) = review.reviewer.as_deref() else {
            continue;
        };
        if matches!(
            review.state.as_str(),
            "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED"
        ) {
            // Reviews arrive in submission order; ids increase with it.
            let newer = latest.get(reviewer).is_none_or(|seen| seen.id < review.id);
            if newer {
                latest.insert(reviewer, review);
            }
        }
    }
    let requested = latest.values().filter(|r| r.state == "CHANGES_REQUESTED");
    let mut outstanding = false;
    for review in requested {
        if review.commit_id.as_deref() == Some(head_sha) {
            return ReviewDecision::ChangesRequested;
        }
        outstanding = true;
    }
    if !outstanding && latest.values().any(|r| r.state == "APPROVED") {
        ReviewDecision::Approved
    } else {
        ReviewDecision::Pending
    }
}

/// A pull request client for one API root and token.
pub struct GitHubPulls<'a> {
    transport: &'a dyn GitHubTransport,
    api_base: String,
    // HS2-SHA5NM: redacted in Debug and exposed only at the transport (HS2-N1JXBZ).
    token: hotsheet_sync::secret::SecretString,
}

impl<'a> GitHubPulls<'a> {
    pub fn new(transport: &'a dyn GitHubTransport, api_base: &str, token: &str) -> Self {
        Self {
            transport,
            api_base: api_base.trim_end_matches('/').to_owned(),
            token: token.into(),
        }
    }

    fn headers(&self) -> Vec<(&'static str, String)> {
        vec![
            ("Authorization", format!("Bearer {}", self.token.expose())),
            ("Accept", "application/vnd.github+json".to_owned()),
            ("X-GitHub-Api-Version", "2022-11-28".to_owned()),
            ("User-Agent", "hotsheet-cli".to_owned()),
        ]
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<String, PullError> {
        let url = format!("{}/{path}", self.api_base);
        let response = self
            .transport
            .request(method, &url, &self.headers(), body)
            .map_err(PullError::transport)?;
        if (200..300).contains(&response.status) {
            return Ok(response.body);
        }
        let detail = serde_json::from_str::<Value>(&response.body)
            .ok()
            .and_then(|value| {
                value
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        Err(PullError {
            status: Some(response.status),
            message: format!(
                "GitHub answered {} to {method} {path}{}",
                response.status,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            ),
        })
    }

    fn decode<T: serde::de::DeserializeOwned>(body: &str) -> Result<T, PullError> {
        serde_json::from_str(body).map_err(|error| PullError {
            status: None,
            message: format!("GitHub returned an unexpected pull request shape: {error}"),
        })
    }

    /// `POST /repos/{repository}/pulls`.
    pub fn create(
        &self,
        repository: &str,
        head: &str,
        base: &str,
        title: &str,
        body: &str,
    ) -> Result<PullRequest, PullError> {
        let payload = json!({"title": title, "head": head, "base": base, "body": body});
        let wire: WirePull = Self::decode(&self.send(
            "POST",
            &format!("repos/{repository}/pulls"),
            Some(&payload),
        )?)?;
        Ok(wire.into())
    }

    /// The open pull request whose head is `branch` in the same repository, if any.
    pub fn find_open(
        &self,
        repository: &str,
        branch: &str,
    ) -> Result<Option<PullRequest>, PullError> {
        let owner = repository.split('/').next().unwrap_or_default();
        let wire: Vec<WirePull> = Self::decode(&self.send(
            "GET",
            &format!("repos/{repository}/pulls?state=open&head={owner}:{branch}&per_page={PAGE}"),
            None,
        )?)?;
        Ok(wire
            .into_iter()
            .map(PullRequest::from)
            .find(|pull| pull.head_ref == branch))
    }

    /// `GET /repos/{repository}/pulls/{number}`.
    pub fn get(&self, repository: &str, number: u64) -> Result<PullRequest, PullError> {
        let wire: WirePull = Self::decode(&self.send(
            "GET",
            &format!("repos/{repository}/pulls/{number}"),
            None,
        )?)?;
        Ok(wire.into())
    }

    /// Every submitted review, oldest first.
    pub fn reviews(&self, repository: &str, number: u64) -> Result<Vec<Review>, PullError> {
        let mut reviews = Vec::new();
        for page in 1..=MAX_REVIEW_PAGES {
            let batch: Vec<Review> = Self::decode(&self.send(
                "GET",
                &format!("repos/{repository}/pulls/{number}/reviews?per_page={PAGE}&page={page}"),
                None,
            )?)?;
            let full = batch.len() == PAGE;
            reviews.extend(batch);
            if !full {
                return Ok(reviews);
            }
        }
        Err(PullError {
            status: None,
            message: format!(
                "pull request #{number} has more than {} reviews; decide it on GitHub",
                PAGE * MAX_REVIEW_PAGES
            ),
        })
    }

    /// `PUT /repos/{repository}/pulls/{number}/merge`, guarded by the expected head SHA.
    /// Returns the merge commit SHA.
    pub fn merge(
        &self,
        repository: &str,
        number: u64,
        head_sha: &str,
        method: MergeMethod,
    ) -> Result<String, PullError> {
        #[derive(Deserialize)]
        struct Merged {
            merged: bool,
            sha: Option<String>,
            #[serde(default)]
            message: String,
        }
        let payload = json!({"sha": head_sha, "merge_method": method.as_str()});
        let merged: Merged = Self::decode(&self.send(
            "PUT",
            &format!("repos/{repository}/pulls/{number}/merge"),
            Some(&payload),
        )?)?;
        match (merged.merged, merged.sha) {
            (true, Some(sha)) => Ok(sha),
            _ => Err(PullError {
                status: None,
                message: format!("GitHub did not merge #{number}: {}", merged.message),
            }),
        }
    }

    /// `PATCH /repos/{repository}/pulls/{number}` to `closed`. Used by the live test's
    /// cleanup; the coordinator never closes a reviewer's pull request.
    pub fn close(&self, repository: &str, number: u64) -> Result<PullRequest, PullError> {
        let wire: WirePull = Self::decode(&self.send(
            "PATCH",
            &format!("repos/{repository}/pulls/{number}"),
            Some(&json!({"state": "closed"})),
        )?)?;
        Ok(wire.into())
    }
}

#[cfg(test)]
#[path = "github_pulls_tests.rs"]
mod tests;
