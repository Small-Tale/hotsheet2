//! Pinned GitHub.com transport for managed publication evidence.

use std::io::Read;
use std::time::Duration;

use hotsheet_sync::secret::SecretString;
use hotsheet_ticketing::managed_completion::{GithubRepository, GithubRun};
use serde::de::DeserializeOwned;
use ureq::http::{HeaderValue, Request, StatusCode};

pub const GITHUB_API_ORIGIN: &str = "https://api.github.com";
const MAX_RESPONSE_BYTES: u64 = 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum PublicationCiError {
    #[error("invalid reviewed GitHub repository or run id")]
    Selector,
    #[error("a GitHub.com credential is unavailable")]
    Credential,
    #[error("the reviewed GitHub.com CI request could not be completed")]
    Unavailable,
    #[error("the reviewed GitHub.com CI request returned HTTP {0}")]
    Status(u16),
    #[error("the reviewed GitHub.com CI response was invalid")]
    Response,
}

/// Read a single run using an already selected GitHub.com credential. The caller
/// still verifies the repository ID, exact attempt, workflow and commit ancestry.
pub fn read_run(
    credential: &SecretString,
    repository: &str,
    run_id: u64,
) -> Result<GithubRun, PublicationCiError> {
    read_reviewed(run_request(credential, repository, run_id)?)
}

/// Resolve the numeric identity of the already-reviewed repository. The
/// authorizing caller still compares the returned slug and selected ID.
pub fn read_repository(
    credential: &SecretString,
    repository: &str,
) -> Result<GithubRepository, PublicationCiError> {
    read_reviewed(repository_request(credential, repository)?)
}

fn read_reviewed<T: DeserializeOwned>(request: Request<()>) -> Result<T, PublicationCiError> {
    let mut response = reviewed_agent()
        .run(request)
        .map_err(|_| PublicationCiError::Unavailable)?;
    let status = response.status();
    let reader = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .reader();
    decode_response(status, reader)
}

fn reviewed_agent() -> ureq::Agent {
    hotsheet_http::build(
        hotsheet_http::config()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(30))),
    )
}

fn run_request(
    credential: &SecretString,
    repository: &str,
    run_id: u64,
) -> Result<Request<()>, PublicationCiError> {
    if run_id == 0 {
        return Err(PublicationCiError::Selector);
    }
    reviewed_request(credential, repository, &format!("/actions/runs/{run_id}"))
}

fn repository_request(
    credential: &SecretString,
    repository: &str,
) -> Result<Request<()>, PublicationCiError> {
    reviewed_request(credential, repository, "")
}

fn reviewed_request(
    credential: &SecretString,
    repository: &str,
    suffix: &str,
) -> Result<Request<()>, PublicationCiError> {
    let part = |value: &str| {
        !value.is_empty()
            && !matches!(value, "." | "..")
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    if !repository
        .split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
    {
        return Err(PublicationCiError::Selector);
    }
    if credential.expose().trim().is_empty() {
        return Err(PublicationCiError::Credential);
    }
    let mut auth = HeaderValue::from_str(&format!("Bearer {}", credential.expose()))
        .map_err(|_| PublicationCiError::Credential)?;
    auth.set_sensitive(true);
    Request::get(format!("{GITHUB_API_ORIGIN}/repos/{repository}{suffix}"))
        .header("Authorization", auth)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("User-Agent", "hotsheet-cli")
        .body(())
        .map_err(|_| PublicationCiError::Selector)
}

fn decode_response<T: DeserializeOwned>(
    status: StatusCode,
    body: impl Read,
) -> Result<T, PublicationCiError> {
    if status != StatusCode::OK {
        return Err(PublicationCiError::Status(status.as_u16()));
    }
    serde_json::from_reader(body).map_err(|_| PublicationCiError::Response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hs2_ydf0p6_exact_run_transport_pins_the_host_and_disables_redirects() {
        let credential = SecretString::from("synthetic-token");
        let request = run_request(&credential, "example/widget", 74).unwrap();
        assert_eq!(request.method(), ureq::http::Method::GET);
        assert_eq!(
            request.uri().to_string(),
            "https://api.github.com/repos/example/widget/actions/runs/74"
        );
        assert!(request.headers()["Authorization"].is_sensitive());
        assert_eq!(reviewed_agent().config().max_redirects(), 0);
        for repository in [
            "",
            "example/../widget",
            "https://other.invalid/example/widget",
        ] {
            assert!(matches!(
                run_request(&credential, repository, 74),
                Err(PublicationCiError::Selector)
            ));
        }
        assert!(matches!(
            run_request(&SecretString::default(), "example/widget", 74),
            Err(PublicationCiError::Credential)
        ));
    }

    #[test]
    fn hs2_12befv_repository_identity_uses_the_pinned_authenticated_route() {
        let credential = SecretString::from("synthetic-token");
        let request = repository_request(&credential, "example/widget").unwrap();
        assert_eq!(
            request.uri().to_string(),
            "https://api.github.com/repos/example/widget"
        );
        assert!(request.headers()["Authorization"].is_sensitive());
        assert_eq!(reviewed_agent().config().max_redirects(), 0);
        assert!(repository_request(&credential, "outside.invalid/example/widget").is_err());
        assert!(
            decode_response::<GithubRepository>(
                StatusCode::FOUND,
                br#"{"id":42,"full_name":"example/widget"}"#.as_slice()
            )
            .is_err()
        );
        assert!(
            decode_response::<GithubRepository>(
                StatusCode::OK,
                br#"{"id":42,"full_name":"example/widget"}"#.as_slice()
            )
            .is_ok()
        );
    }

    #[test]
    fn hs2_ydf0p6_exact_run_transport_refuses_redirects_and_invalid_bodies() {
        for status in [
            StatusCode::FOUND,
            StatusCode::TEMPORARY_REDIRECT,
            StatusCode::FORBIDDEN,
            StatusCode::PARTIAL_CONTENT,
        ] {
            assert!(matches!(
                decode_response::<GithubRun>(status, std::io::empty()),
                Err(PublicationCiError::Status(code)) if code == status.as_u16()
            ));
        }
        assert!(matches!(
            decode_response::<GithubRun>(StatusCode::OK, std::io::empty()),
            Err(PublicationCiError::Response)
        ));
        let fixture = br#"{
            "id":74,"run_attempt":3,"name":"CI","path":".github/workflows/ci.yml",
            "event":"push","status":"completed","conclusion":"success","head_branch":"main",
            "head_sha":"1111111111111111111111111111111111111111",
            "repository":{ "id":6,"full_name":"example/widget" }
        }"#;
        assert!(decode_response::<GithubRun>(StatusCode::OK, fixture.as_slice()).is_ok());
    }
}
