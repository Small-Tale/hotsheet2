use std::time::{SystemTime, UNIX_EPOCH};

use hotsheet_ticketing::ProviderError;

use crate::github::HttpResponse;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProviderHttpPolicy {
    GitHub,
    GitLab,
    Jira,
}

impl ProviderHttpPolicy {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Jira => "Jira",
        }
    }

    fn rate_limited_403(self, response: &HttpResponse) -> bool {
        match self {
            Self::GitHub => false,
            Self::GitLab => {
                response.headers.contains_key("retry-after")
                    || response
                        .headers
                        .get("ratelimit-remaining")
                        .map(String::as_str)
                        == Some("0")
            }
            Self::Jira => false,
        }
    }

    fn default_retry_after(self) -> Option<u64> {
        match self {
            Self::GitHub => Some(60),
            Self::GitLab | Self::Jira => None,
        }
    }
}

pub(crate) fn unavailable(connection_id: &str, message: impl Into<String>) -> ProviderError {
    ProviderError::Unavailable {
        connection_id: connection_id.into(),
        message: message.into(),
        retry_after_seconds: None,
    }
}

pub(crate) fn classify_status(
    policy: ProviderHttpPolicy,
    connection_id: &str,
    url: &str,
    response: HttpResponse,
) -> Result<HttpResponse, ProviderError> {
    if (200..=299).contains(&response.status) {
        return Ok(response);
    }

    let github_delay = (policy == ProviderHttpPolicy::GitHub)
        .then(|| {
            crate::github_rate_limit::delay_seconds(
                response.status,
                &response.headers,
                &response.body,
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs(),
            )
        })
        .flatten();
    let rate_limited = github_delay.is_some()
        || response.status == 429
        || (response.status == 403 && policy.rate_limited_403(&response));
    if rate_limited {
        return Err(ProviderError::RateLimited {
            connection_id: connection_id.into(),
            retry_after_seconds: github_delay.or_else(|| retry_after_seconds(policy, &response)),
        });
    }

    match response.status {
        401 | 403 => Err(ProviderError::Authentication {
            connection_id: connection_id.into(),
            message: response_message(policy, &response.body),
        }),
        404 | 410 => Err(ProviderError::NotFound {
            connection_id: connection_id.into(),
            native_id: url.rsplit('/').next().unwrap_or(url).into(),
        }),
        500..=599 => Err(ProviderError::Unavailable {
            connection_id: connection_id.into(),
            message: format!(
                "{} returned {}: {}",
                policy.name(),
                response.status,
                response_message(policy, &response.body)
            ),
            retry_after_seconds: retry_after_header(&response),
        }),
        _ => Err(ProviderError::Conflict {
            ticket: url.into(),
            message: conflict_message(policy, &response),
        }),
    }
}

fn retry_after_seconds(policy: ProviderHttpPolicy, response: &HttpResponse) -> Option<u64> {
    retry_after_header(response)
        .or_else(|| {
            (policy == ProviderHttpPolicy::GitHub)
                .then(|| {
                    response
                        .headers
                        .get("x-ratelimit-reset")
                        .and_then(|value| value.parse::<u64>().ok())
                        .map(|reset| {
                            reset
                                .saturating_sub(
                                    SystemTime::now()
                                        .duration_since(UNIX_EPOCH)
                                        .unwrap_or_default()
                                        .as_secs(),
                                )
                                .max(1)
                        })
                })
                .flatten()
        })
        .or_else(|| policy.default_retry_after())
}

fn retry_after_header(response: &HttpResponse) -> Option<u64> {
    response
        .headers
        .get("retry-after")
        .and_then(|value| value.parse().ok())
}

fn conflict_message(policy: ProviderHttpPolicy, response: &HttpResponse) -> String {
    let message = response_message(policy, &response.body);
    match policy {
        ProviderHttpPolicy::GitHub if !matches!(response.status, 409 | 412 | 422) => {
            format!("GitHub returned {}: {message}", response.status)
        }
        _ => message,
    }
}

/// A provider error body's human message, or the raw body when it carries none.
pub(crate) fn response_message(policy: ProviderHttpPolicy, body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|value| match policy {
            ProviderHttpPolicy::Jira => value
                .get("errorMessages")
                .and_then(serde_json::Value::as_array)
                .and_then(|messages| messages.first())
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
            ProviderHttpPolicy::GitHub | ProviderHttpPolicy::GitLab => value
                .get("message")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        })
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| body.to_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    fn response(status: u16, headers: &[(&str, &str)]) -> HttpResponse {
        HttpResponse {
            status,
            headers: headers
                .iter()
                .map(|(name, value)| ((*name).into(), (*value).into()))
                .collect::<HashMap<_, _>>(),
            body: r#"{"message":"synthetic failure"}"#.into(),
        }
    }

    #[test]
    fn hs2_2yam7f_provider_403_hooks_keep_limits_separate_from_authentication() {
        assert!(matches!(
            classify_status(
                ProviderHttpPolicy::GitHub,
                "github-1",
                "https://example.invalid/issues/1",
                response(403, &[("x-ratelimit-remaining", "0")]),
            ),
            Err(ProviderError::RateLimited {
                retry_after_seconds: Some(60),
                ..
            })
        ));
        assert!(matches!(
            classify_status(
                ProviderHttpPolicy::GitLab,
                "gitlab-1",
                "https://example.invalid/issues/1",
                response(403, &[("retry-after", "12")]),
            ),
            Err(ProviderError::RateLimited {
                retry_after_seconds: Some(12),
                ..
            })
        ));
        assert!(matches!(
            classify_status(
                ProviderHttpPolicy::Jira,
                "jira-1",
                "https://example.invalid/issue/ABC-1",
                response(403, &[("retry-after", "12")]),
            ),
            Err(ProviderError::Authentication { .. })
        ));
    }

    #[test]
    fn hs2_2yam7f_every_provider_shares_gone_and_unavailable_classification() {
        for policy in [
            ProviderHttpPolicy::GitHub,
            ProviderHttpPolicy::GitLab,
            ProviderHttpPolicy::Jira,
        ] {
            assert!(matches!(
                classify_status(
                    policy,
                    "connection-1",
                    "https://example.invalid/issues/42",
                    response(410, &[]),
                ),
                Err(ProviderError::NotFound { native_id, .. }) if native_id == "42"
            ));
            assert!(matches!(
                classify_status(
                    policy,
                    "connection-1",
                    "https://example.invalid/issues/42",
                    response(503, &[("retry-after", "7")]),
                ),
                Err(ProviderError::Unavailable {
                    retry_after_seconds: Some(7),
                    ..
                })
            ));
        }
    }

    #[test]
    fn hs2_2yam7f_transport_failures_are_unavailable_without_leaking_a_url() {
        let error = unavailable("connection-1", "connection refused");
        assert!(matches!(
            error,
            ProviderError::Unavailable {
                connection_id,
                message,
                retry_after_seconds: None,
            } if connection_id == "connection-1" && message == "connection refused"
        ));
    }
}
