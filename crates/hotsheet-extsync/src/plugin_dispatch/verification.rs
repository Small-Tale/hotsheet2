//! Reserved account-free verification fixtures using the real provider parsers.

use std::sync::{Arc, Mutex};

use hotsheet_plugin_protocol::ticket_source::VERIFICATION_CONNECTION_ID;
use hotsheet_plugin_protocol::{PluginError, v1};
use hotsheet_ticketing::ProviderConnection;
use serde_json::{Value, json};

use super::{FirstPartySource, SharedProvider, provider_error};
use crate::{
    GitHubConfig, GitHubProvider, GitHubTransport, GitLabConfig, GitLabProvider, HttpResponse,
    JiraConfig, JiraProvider,
};

pub(super) use hotsheet_plugin_protocol::ticket_source::VERIFICATION_LOCATOR as LOCATOR;
const ENDPOINT: &str = "https://ticket-source-fixture.invalid";
const TITLE: &str = "Synthetic ticket";
const CREATED: &str = "2026-01-01T00:00:00Z";
const UPDATED: &str = "2026-01-01T00:01:00Z";
const AFTER_EDIT: &str = "2026-01-01T00:02:00Z";

pub(super) fn provider(
    kind: FirstPartySource,
    request: v1::TicketSourceConfigureRequest,
) -> Result<SharedProvider, PluginError> {
    if request.connection_id != VERIFICATION_CONNECTION_ID
        || !request.settings.is_empty()
        || !request.credentials.is_empty()
    {
        return Err(PluginError::invalid_argument(
            "the verification fixture needs its reserved connection and no credentials or settings",
        ));
    }
    let connection = ProviderConnection {
        id: request.connection_id,
        provider: kind.name().into(),
        locator: match kind {
            FirstPartySource::Jira => "SYNTH",
            _ => "synthetic/project",
        }
        .into(),
        name: None,
        default: false,
        settings: json!({
            "api_base": ENDPOINT,
            "base_url": ENDPOINT,
            "email": "nobody@example.invalid",
        }),
        disabled: false,
    };
    let transport = Arc::new(FixtureTransport {
        kind,
        state: Mutex::new(FixtureState {
            title: TITLE.into(),
            edited: false,
        }),
    });
    Ok(match kind {
        FirstPartySource::GitHub => Arc::new(GitHubProvider::new(
            GitHubConfig::from_connection(&connection, "").map_err(provider_error)?,
            transport,
        )),
        FirstPartySource::GitLab => Arc::new(GitLabProvider::new(
            GitLabConfig::from_connection(&connection, "").map_err(provider_error)?,
            transport,
        )),
        FirstPartySource::Jira => Arc::new(JiraProvider::new(
            JiraConfig::from_connection(&connection, "").map_err(provider_error)?,
            transport,
        )),
    })
}

struct FixtureTransport {
    kind: FirstPartySource,
    state: Mutex<FixtureState>,
}

struct FixtureState {
    title: String,
    edited: bool,
}

impl GitHubTransport for FixtureTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        _headers: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let path = url
            .split('?')
            .next()
            .unwrap_or_default()
            .strip_prefix(ENDPOINT);
        let edit = match (self.kind, method, path) {
            (FirstPartySource::GitHub, "PATCH", Some("/repos/synthetic/project/issues/42"))
            | (FirstPartySource::GitLab, "PUT", Some("/projects/synthetic%2Fproject/issues/42")) => {
                body.and_then(|body| body.get("title"))
                    .and_then(Value::as_str)
            }
            (FirstPartySource::Jira, "PUT", Some("/rest/api/3/issue/SYNTH-42")) => body
                .and_then(|body| body.pointer("/fields/summary"))
                .and_then(Value::as_str),
            _ => None,
        };
        if let Some(title) = edit {
            let mut state = self.state.lock().map_err(|_| "fixture state unavailable")?;
            state.title = title.into();
            state.edited = true;
            return Ok(HttpResponse {
                status: 200,
                headers: Default::default(),
                body: self.issue(&state).to_string(),
            });
        }
        let state = self.state.lock().map_err(|_| "fixture state unavailable")?;
        let body = match self.kind {
            FirstPartySource::GitHub => match (method, path) {
                ("GET", Some("/repos/synthetic/project/issues")) => {
                    Some(json!([self.issue(&state)]))
                }
                ("GET", Some("/repos/synthetic/project/issues/42")) => Some(self.issue(&state)),
                ("GET", Some("/repos/synthetic/project/issues/42/comments")) => Some(json!([])),
                _ => None,
            },
            FirstPartySource::GitLab => match (method, path) {
                ("GET", Some("/projects/synthetic%2Fproject/issues")) => {
                    Some(json!([self.issue(&state)]))
                }
                ("GET", Some("/projects/synthetic%2Fproject/issues/42")) => {
                    Some(self.issue(&state))
                }
                ("GET", Some("/projects/synthetic%2Fproject/issues/42/notes")) => Some(json!([])),
                _ => None,
            },
            FirstPartySource::Jira => match (method, path) {
                ("POST", Some("/rest/api/3/search/jql")) => {
                    Some(json!({"issues":[self.issue(&state)],"isLast":true}))
                }
                ("GET", Some("/rest/api/3/issue/SYNTH-42")) => Some(self.issue(&state)),
                ("GET", Some("/rest/api/3/issue/SYNTH-42/comment")) => {
                    Some(json!({"total":0,"comments":[]}))
                }
                _ => None,
            },
        };
        Ok(HttpResponse {
            status: if body.is_some() { 200 } else { 404 },
            headers: Default::default(),
            body: body.unwrap_or(Value::Null).to_string(),
        })
    }
}

impl FixtureTransport {
    fn issue(&self, state: &FixtureState) -> Value {
        let updated = if state.edited { AFTER_EDIT } else { UPDATED };
        match self.kind {
            FirstPartySource::GitHub => json!({
                "number":42,"title":state.title,"body":"Fixture only","state":"open",
                "html_url":format!("{ENDPOINT}/synthetic/project/issues/42"),
                "created_at":CREATED,"updated_at":updated,"labels":[],"assignees":[],
            }),
            FirstPartySource::GitLab => json!({
                "iid":42,"title":state.title,"description":"Fixture only","state":"opened",
                "web_url":format!("{ENDPOINT}/synthetic/project/-/issues/42"),
                "created_at":CREATED,"updated_at":updated,"labels":[],"assignees":[],
            }),
            FirstPartySource::Jira => json!({
                "key":"SYNTH-42",
                "fields":{
                    "summary":state.title,"status":{"statusCategory":{"key":"new"}},
                    "issuetype":{"name":"Task"},"labels":[],"created":CREATED,"updated":updated,
                },
            }),
        }
    }
}
