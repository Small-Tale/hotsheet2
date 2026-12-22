//! HS2-17HVNP: the HTTP side of the Buildkite and CircleCI watches, the shared REST
//! port (`hotsheet_jobs::GithubApi`) over the same HTTP transport as GitHub and GitLab.
//! Each provider's token comes from its environment variable and is sent in its own
//! header; it lives in memory only and is never written to a Job, a log, or the process
//! journal. The API root is configurable for tests and self-hosted endpoints, HTTPS only
//! except loopback HTTP.
//!
//! - Buildkite REST v2 (<https://buildkite.com/docs/apis/rest-api>): root
//!   `https://api.buildkite.com/v2` (`HOTSHEET_BUILDKITE_API_URL`), token
//!   `BUILDKITE_API_TOKEN` as `Authorization: Bearer`. A spent limit answers 429 with
//!   `RateLimit-Reset`, the seconds until it resets
//!   (<https://buildkite.com/docs/apis/rest-api/limits>).
//! - CircleCI API v2 (<https://circleci.com/docs/api/v2/index.html>): root
//!   `https://circleci.com/api/v2` (`HOTSHEET_CIRCLECI_API_URL`), token `CIRCLECI_TOKEN`
//!   as `Circle-Token`. A spent limit answers 429 with `Retry-After`.
//! - HS2-7H0S8R: Jenkins' JSON API
//!   (<https://www.jenkins.io/doc/book/using/remote-access-api/>): every Jenkins is
//!   self-hosted, so there is no default root; `HOTSHEET_JENKINS_URL` names it. The user
//!   `JENKINS_USER` and API token `JENKINS_API_TOKEN` are sent as HTTP Basic, which
//!   Jenkins accepts without a CSRF crumb.
//! - HS2-JZ1DD2: Azure DevOps Build REST 7.1
//!   (<https://learn.microsoft.com/en-us/rest/api/azure/devops/build/?view=azure-devops-rest-7.1>):
//!   root `https://dev.azure.com` (`HOTSHEET_AZURE_DEVOPS_API_URL`), personal access token
//!   `AZURE_DEVOPS_EXT_PAT` (the Azure CLI's variable) as HTTP Basic with an empty user
//!   (<https://learn.microsoft.com/en-us/azure/devops/organizations/accounts/use-personal-access-tokens-to-authenticate>).
//!   A spent limit answers 429 with `Retry-After`.
//! - HS2-BWF72S: Bitbucket Cloud REST 2.0
//!   (<https://developer.atlassian.com/cloud/bitbucket/rest/intro/#authentication>):
//!   root `https://api.bitbucket.org/2.0` (`HOTSHEET_BITBUCKET_API_URL`). A repository or
//!   workspace access token `BITBUCKET_ACCESS_TOKEN` goes as `Authorization: Bearer`;
//!   otherwise `BITBUCKET_USERNAME` with `BITBUCKET_API_TOKEN` (an Atlassian API token or
//!   an app password) goes as HTTP Basic.
//!
//! HS2-YFF3T3: reads follow redirects as every client does; a write (a cancel or stop)
//! is sent once and its redirect is the answer. Following it would drop the credentials
//! and turn a `POST` into a `GET` (`hotsheet_http`), so a Jenkins stop, which answers
//! with a redirect to the build, read as refused on a controller that needs a login.

use base64::Engine;
use hotsheet_extsync::github::{GitHubTransport, UreqGitHubTransport};
use hotsheet_jobs::{ApiMethod, ApiRequest, ApiResponse, ApiUnavailable, GithubApi};
use std::collections::HashMap;
use std::time::Duration;

/// A provider's requested delay is honored up to this long.
const MAX_RETRY_AFTER_MS: u64 = 60 * 60 * 1000;
/// Without credentials there is nothing to retry quickly.
const NO_TOKEN_RETRY_MS: u64 = 60_000;

/// How a credential is sent.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scheme {
    /// The token as the header's whole value.
    Raw,
    /// `Bearer <token>`.
    Bearer,
    /// HS2-7H0S8R: `Basic base64(<user>:<token>)`; the user from `user_env`, or empty.
    Basic { user_env: Option<&'static str> },
}

/// One way to authenticate: a token variable, the header it goes in and its scheme.
#[derive(Clone, Copy, Debug)]
struct Credential {
    token_env: &'static str,
    header: &'static str,
    scheme: Scheme,
}

/// One provider's REST settings.
#[derive(Clone, Copy, Debug)]
pub(super) struct RestProvider {
    /// `None` when the provider is only ever self-hosted (HS2-7H0S8R).
    default_api: Option<&'static str>,
    url_env: &'static str,
    /// Tried in order; the first one fully configured is used.
    credentials: &'static [Credential],
}

pub(super) const BUILDKITE: RestProvider = RestProvider {
    default_api: Some("https://api.buildkite.com/v2"),
    url_env: "HOTSHEET_BUILDKITE_API_URL",
    credentials: &[Credential {
        token_env: "BUILDKITE_API_TOKEN",
        header: "Authorization",
        scheme: Scheme::Bearer,
    }],
};

pub(super) const CIRCLECI: RestProvider = RestProvider {
    default_api: Some("https://circleci.com/api/v2"),
    url_env: "HOTSHEET_CIRCLECI_API_URL",
    credentials: &[Credential {
        token_env: "CIRCLECI_TOKEN",
        header: "Circle-Token",
        scheme: Scheme::Raw,
    }],
};

/// HS2-7H0S8R: a Jenkins controller, named by `HOTSHEET_JENKINS_URL`.
pub(super) const JENKINS: RestProvider = RestProvider {
    default_api: None,
    url_env: "HOTSHEET_JENKINS_URL",
    credentials: &[Credential {
        token_env: "JENKINS_API_TOKEN",
        header: "Authorization",
        scheme: Scheme::Basic {
            user_env: Some("JENKINS_USER"),
        },
    }],
};

/// HS2-JZ1DD2: Azure DevOps Services, or a server named by
/// `HOTSHEET_AZURE_DEVOPS_API_URL`.
pub(super) const AZURE_PIPELINES: RestProvider = RestProvider {
    default_api: Some("https://dev.azure.com"),
    url_env: "HOTSHEET_AZURE_DEVOPS_API_URL",
    credentials: &[Credential {
        token_env: "AZURE_DEVOPS_EXT_PAT",
        header: "Authorization",
        scheme: Scheme::Basic { user_env: None },
    }],
};

/// HS2-BWF72S: Bitbucket Cloud, an access token first, else a user and API token.
pub(super) const BITBUCKET_PIPELINES: RestProvider = RestProvider {
    default_api: Some("https://api.bitbucket.org/2.0"),
    url_env: "HOTSHEET_BITBUCKET_API_URL",
    credentials: &[
        Credential {
            token_env: "BITBUCKET_ACCESS_TOKEN",
            header: "Authorization",
            scheme: Scheme::Bearer,
        },
        Credential {
            token_env: "BITBUCKET_API_TOKEN",
            header: "Authorization",
            scheme: Scheme::Basic {
                user_env: Some("BITBUCKET_USERNAME"),
            },
        },
    ],
};

/// A trimmed, non-empty environment value.
fn env_value(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

impl RestProvider {
    /// The first fully configured credential as a header, read fresh on every request
    /// through `lookup`, with the variable that holds its token.
    fn authorization(
        self,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Option<(&'static str, String, &'static str)> {
        self.credentials.iter().find_map(|credential| {
            let token = lookup(credential.token_env)?;
            let value = match credential.scheme {
                Scheme::Raw => token,
                Scheme::Bearer => format!("Bearer {token}"),
                Scheme::Basic { user_env } => {
                    let user = match user_env {
                        Some(name) => lookup(name)?,
                        None => String::new(),
                    };
                    let pair = format!("{user}:{token}");
                    format!(
                        "Basic {}",
                        base64::engine::general_purpose::STANDARD.encode(pair)
                    )
                }
            };
            Some((credential.header, value, credential.token_env))
        })
    }

    /// For `job watch status`: the variable of the configured token, never the token.
    pub(super) fn token_source(self) -> Option<&'static str> {
        self.authorization(env_value).map(|(_, _, source)| source)
    }
}

/// The API root to use, or `None` when the configured one must not receive a token.
fn api_base(provider: RestProvider, configured: Option<&str>) -> Option<String> {
    let base = configured
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .or(provider.default_api)?
        .trim_end_matches('/');
    let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .into_iter()
        .any(|prefix| {
            base.strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        });
    (base.starts_with("https://") || loopback).then(|| base.to_owned())
}

/// `Retry-After` in seconds, or for a spent limit `RateLimit-Reset` in seconds.
fn retry_after_ms(status: u16, headers: &std::collections::HashMap<String, String>) -> Option<u64> {
    let number = |name: &str| headers.get(name)?.trim().parse::<u64>().ok();
    let seconds = number("retry-after").or_else(|| {
        (status == 429)
            .then(|| number("ratelimit-reset"))
            .flatten()
            .map(|seconds| seconds.max(1))
    })?;
    Some(seconds.saturating_mul(1000).min(MAX_RETRY_AFTER_MS))
}

pub(super) struct UreqCiRestApi {
    provider: RestProvider,
    base: Option<String>,
    transport: UreqGitHubTransport,
}

impl UreqCiRestApi {
    pub(super) fn new(provider: RestProvider) -> Self {
        let configured = std::env::var(provider.url_env).ok();
        Self {
            provider,
            base: api_base(provider, configured.as_deref()),
            transport: UreqGitHubTransport,
        }
    }
}

impl GithubApi for UreqCiRestApi {
    fn send(&mut self, request: &ApiRequest) -> Result<ApiResponse, ApiUnavailable> {
        let unavailable = ApiUnavailable::no_credentials(NO_TOKEN_RETRY_MS);
        let base = self.base.clone().ok_or(unavailable)?;
        let (header, value, _) = self.provider.authorization(env_value).ok_or(unavailable)?;
        deliver(&self.transport, &base, (header, value), request)
    }
}

/// One request to the provider's API root with its credential header. A read goes through
/// the shared transport; a write is sent once without following a redirect (HS2-YFF3T3).
fn deliver(
    transport: &UreqGitHubTransport,
    base: &str,
    authorization: (&'static str, String),
    request: &ApiRequest,
) -> Result<ApiResponse, ApiUnavailable> {
    let mut headers = vec![
        authorization,
        ("Accept", "application/json".to_owned()),
        ("User-Agent", "hotsheet-cli".to_owned()),
    ];
    if let Some(etag) = &request.if_none_match {
        headers.push(("If-None-Match", etag.clone()));
    }
    let method = match request.method {
        ApiMethod::Get => "GET",
        ApiMethod::Post => "POST",
        ApiMethod::Put => "PUT",
        ApiMethod::Patch => "PATCH",
    };
    let url = format!("{base}/{}", request.path);
    let (status, response_headers, body) = if request.method == ApiMethod::Get {
        let response = transport
            .request(method, &url, &headers, request.body.as_ref())
            .map_err(|_| ApiUnavailable::offline())?;
        (response.status, response.headers, response.body)
    } else {
        send_once(method, &url, &headers, request.body.as_ref())
            .map_err(|_| ApiUnavailable::offline())?
    };
    Ok(ApiResponse {
        status,
        etag: response_headers.get("etag").cloned(),
        retry_after_ms: retry_after_ms(status, &response_headers),
        body,
    })
}

/// HS2-YFF3T3: send a write once and return its answer, a redirect included, with the
/// response headers by lowercase name. `max_redirects(0)` hands the 3xx back instead of
/// following it without the credentials.
fn send_once(
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: Option<&serde_json::Value>,
) -> Result<(u16, HashMap<String, String>, String), String> {
    let agent = hotsheet_http::build(
        hotsheet_http::config()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30))),
    );
    let mut builder = ureq::http::Request::builder().method(method).uri(url);
    for (name, value) in headers {
        builder = builder.header(*name, value);
    }
    let result = match body {
        Some(body) => builder
            .header("Content-Type", "application/json")
            .body(body.to_string().into_bytes())
            .map(|request| agent.run(request)),
        // HS2-W485AT: an empty write is framed as `content-length: 0`. A `()` body goes out
        // chunked, and a controller that never reads the chunk terminator resets the
        // connection on close, which on Windows discards the answer.
        None => builder
            .body(Vec::<u8>::new())
            .map(|request| agent.run(request)),
    };
    let mut response = result
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let mut names = HashMap::new();
    for name in response.headers().keys() {
        if let Some(value) = hotsheet_http::header(&response, name.as_str()) {
            names
                .entry(name.as_str().to_ascii_lowercase())
                .or_insert_with(|| value.to_string());
        }
    }
    let text = response
        .body_mut()
        .read_to_string()
        .map_err(|error| error.to_string())?;
    Ok((status, names, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HS2-YFF3T3: a loopback controller that needs a login: every request without the
    /// Basic credentials is refused, and the stop answers with a redirect to the build.
    /// Returns its root and each request's line and whether it carried credentials.
    fn login_required_controller(
        answers: usize,
    ) -> (
        String,
        std::sync::mpsc::Receiver<(String, bool, bool)>,
        std::thread::JoinHandle<()>,
    ) {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", listener.local_addr().unwrap());
        let (seen, requests) = std::sync::mpsc::channel();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(answers) {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let (mut authorized, mut chunked, mut length) = (false, false, 0usize);
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    let header = header.trim_end().to_owned();
                    if header.is_empty() {
                        break;
                    }
                    let lower = header.to_ascii_lowercase();
                    authorized |= lower.starts_with("authorization: basic ");
                    chunked |= lower.starts_with("transfer-encoding:");
                    if let Some(value) = lower.strip_prefix("content-length: ") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                std::io::Read::read_exact(&mut reader, &mut body).unwrap();
                let request = line.trim_end().to_owned();
                let reply = if !authorized {
                    "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
                } else if request.starts_with("POST /job/widgets/81/stop ") {
                    "HTTP/1.1 302 Found\r\nLocation: /job/widgets/81/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_owned()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}"
                        .to_owned()
                };
                seen.send((request, authorized, chunked)).unwrap();
                stream.write_all(reply.as_bytes()).unwrap();
            }
        });
        (root, requests, server)
    }

    /// HS2-YFF3T3: the stop goes once, with its credentials, and its redirect is the
    /// answer the Jenkins source counts as accepted. Before, the transport followed it as
    /// a `GET` without the credentials and the controller's 403 read as a refused stop.
    #[test]
    fn hs2_yff3t3_a_write_is_sent_once_and_its_redirect_is_the_answer() {
        let (root, requests, server) = login_required_controller(2);
        let authorization = ("Authorization", "Basic Y2ktYm90OnQwa2Vu".to_owned());
        let stop = ApiRequest {
            method: ApiMethod::Post,
            path: "job/widgets/81/stop".to_owned(),
            if_none_match: None,
            body: None,
        };
        let answer = deliver(&UreqGitHubTransport, &root, authorization.clone(), &stop).unwrap();
        assert_eq!(answer.status, 302);
        assert_eq!(
            requests.recv().unwrap(),
            ("POST /job/widgets/81/stop HTTP/1.1".to_owned(), true, false),
            "HS2-W485AT: the bodiless write is framed by its length, never chunked"
        );
        // A read still goes through the shared transport with its credentials.
        let read = ApiRequest {
            method: ApiMethod::Get,
            path: "job/widgets/api/json".to_owned(),
            if_none_match: None,
            body: None,
        };
        let answer = deliver(&UreqGitHubTransport, &root, authorization, &read).unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(
            requests.recv().unwrap(),
            ("GET /job/widgets/api/json HTTP/1.1".to_owned(), true, false)
        );
        server.join().unwrap();
        // Nothing followed the redirect.
        assert!(requests.try_recv().is_err());
    }

    #[test]
    fn hs2_17hvnp_a_token_is_only_ever_sent_over_https_or_to_this_machine() {
        for provider in [
            BUILDKITE,
            CIRCLECI,
            JENKINS,
            AZURE_PIPELINES,
            BITBUCKET_PIPELINES,
        ] {
            assert_eq!(api_base(provider, None).as_deref(), provider.default_api);
            assert_eq!(
                api_base(provider, Some("http://127.0.0.1:9/v2/")).as_deref(),
                Some("http://127.0.0.1:9/v2")
            );
            assert_eq!(
                api_base(provider, Some("https://ci.example.test/api/v2")).as_deref(),
                Some("https://ci.example.test/api/v2")
            );
            for refused in ["http://ci.example.test", "http://localhost.example.test"] {
                assert_eq!(api_base(provider, Some(refused)), None, "{refused}");
            }
        }
        let all = |name: &str| Some(format!("value-of-{name}"));
        assert_eq!(
            BUILDKITE.authorization(all),
            Some((
                "Authorization",
                "Bearer value-of-BUILDKITE_API_TOKEN".to_owned(),
                "BUILDKITE_API_TOKEN"
            ))
        );
        assert_eq!(
            CIRCLECI.authorization(all),
            Some((
                "Circle-Token",
                "value-of-CIRCLECI_TOKEN".to_owned(),
                "CIRCLECI_TOKEN"
            ))
        );
    }

    #[test]
    fn hs2_bwf72s_bitbucket_prefers_an_access_token_then_user_and_api_token() {
        let lookup = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        let all = lookup(&[
            ("BITBUCKET_ACCESS_TOKEN", "acc"),
            ("BITBUCKET_USERNAME", "ci-bot"),
            ("BITBUCKET_API_TOKEN", "t0ken"),
        ]);
        assert_eq!(
            BITBUCKET_PIPELINES.authorization(all),
            Some((
                "Authorization",
                "Bearer acc".to_owned(),
                "BITBUCKET_ACCESS_TOKEN"
            ))
        );
        let basic = lookup(&[
            ("BITBUCKET_USERNAME", "ci-bot"),
            ("BITBUCKET_API_TOKEN", "t0ken"),
        ]);
        assert_eq!(
            BITBUCKET_PIPELINES.authorization(basic),
            Some((
                "Authorization",
                // base64("ci-bot:t0ken")
                "Basic Y2ktYm90OnQwa2Vu".to_owned(),
                "BITBUCKET_API_TOKEN"
            ))
        );
        // An API token without its user is not a credential.
        assert_eq!(
            BITBUCKET_PIPELINES.authorization(lookup(&[("BITBUCKET_API_TOKEN", "t0ken")])),
            None
        );
        assert_eq!(
            api_base(BITBUCKET_PIPELINES, None).as_deref(),
            Some("https://api.bitbucket.org/2.0")
        );
    }

    #[test]
    fn hs2_jz1dd2_an_azure_pat_goes_as_basic_with_an_empty_user() {
        let pat = |name: &str| (name == "AZURE_DEVOPS_EXT_PAT").then(|| "p4t".to_owned());
        assert_eq!(
            AZURE_PIPELINES.authorization(pat),
            Some((
                "Authorization",
                // base64(":p4t")
                "Basic OnA0dA==".to_owned(),
                "AZURE_DEVOPS_EXT_PAT"
            ))
        );
        assert_eq!(AZURE_PIPELINES.authorization(|_| None), None);
        assert_eq!(
            api_base(AZURE_PIPELINES, None).as_deref(),
            Some("https://dev.azure.com")
        );
    }

    #[test]
    fn hs2_7h0s8r_jenkins_needs_its_url_and_sends_user_and_token_as_basic() {
        // Every Jenkins is self-hosted: without a configured root nothing is sent.
        assert_eq!(api_base(JENKINS, None), None);
        assert_eq!(api_base(JENKINS, Some("  ")), None);
        let lookup = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        let both = lookup(&[("JENKINS_USER", "ci-bot"), ("JENKINS_API_TOKEN", "t0ken")]);
        assert_eq!(
            JENKINS.authorization(both),
            Some((
                "Authorization",
                // base64("ci-bot:t0ken")
                "Basic Y2ktYm90OnQwa2Vu".to_owned(),
                "JENKINS_API_TOKEN"
            ))
        );
        // A token without its user, or a user without a token, is not a credential.
        assert_eq!(
            JENKINS.authorization(lookup(&[("JENKINS_API_TOKEN", "t0ken")])),
            None
        );
        assert_eq!(
            JENKINS.authorization(lookup(&[("JENKINS_USER", "ci-bot")])),
            None
        );
    }

    #[test]
    fn hs2_17hvnp_rate_limits_set_the_retry() {
        let headers = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        // CircleCI: Retry-After seconds.
        assert_eq!(
            retry_after_ms(429, &headers(&[("retry-after", "7")])),
            Some(7_000)
        );
        // Buildkite: seconds until the spent limit resets.
        assert_eq!(
            retry_after_ms(
                429,
                &headers(&[("ratelimit-remaining", "0"), ("ratelimit-reset", "42")])
            ),
            Some(42_000)
        );
        assert_eq!(
            retry_after_ms(200, &headers(&[("ratelimit-reset", "42")])),
            None
        );
        assert_eq!(
            retry_after_ms(429, &headers(&[("retry-after", "999999")])),
            Some(MAX_RETRY_AFTER_MS)
        );
    }
}
