//! Reserved account-free verification fixtures using the real provider parsers.

use std::sync::Arc;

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
    let transport = Arc::new(FixtureTransport(kind));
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

struct FixtureTransport(FirstPartySource);

impl GitHubTransport for FixtureTransport {
    fn request(
        &self,
        method: &str,
        url: &str,
        _headers: &[(&str, String)],
        _body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        let path = url.split('?').next().unwrap_or_default();
        let body = match self.0 {
            FirstPartySource::GitHub => match (method, path.strip_prefix(ENDPOINT)) {
                ("GET", Some("/repos/synthetic/project/issues")) => Some(json!([self.issue()])),
                ("GET", Some("/repos/synthetic/project/issues/42")) => Some(self.issue()),
                ("GET", Some("/repos/synthetic/project/issues/42/comments")) => Some(json!([])),
                _ => None,
            },
            FirstPartySource::GitLab => match (method, path.strip_prefix(ENDPOINT)) {
                ("GET", Some("/projects/synthetic%2Fproject/issues")) => {
                    Some(json!([self.issue()]))
                }
                ("GET", Some("/projects/synthetic%2Fproject/issues/42")) => Some(self.issue()),
                ("GET", Some("/projects/synthetic%2Fproject/issues/42/notes")) => Some(json!([])),
                _ => None,
            },
            FirstPartySource::Jira => match (method, path.strip_prefix(ENDPOINT)) {
                ("POST", Some("/rest/api/3/search/jql")) => {
                    Some(json!({"issues":[self.issue()],"isLast":true}))
                }
                ("GET", Some("/rest/api/3/issue/SYNTH-42")) => Some(self.issue()),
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
    fn issue(&self) -> Value {
        match self.0 {
            FirstPartySource::GitHub => json!({
                "number":42,"title":TITLE,"body":"Fixture only","state":"open",
                "html_url":format!("{ENDPOINT}/synthetic/project/issues/42"),
                "created_at":CREATED,"updated_at":UPDATED,"labels":[],"assignees":[],
            }),
            FirstPartySource::GitLab => json!({
                "iid":42,"title":TITLE,"description":"Fixture only","state":"opened",
                "web_url":format!("{ENDPOINT}/synthetic/project/-/issues/42"),
                "created_at":CREATED,"updated_at":UPDATED,"labels":[],"assignees":[],
            }),
            FirstPartySource::Jira => json!({
                "key":"SYNTH-42",
                "fields":{
                    "summary":TITLE,"status":{"statusCategory":{"key":"new"}},
                    "issuetype":{"name":"Task"},"labels":[],"created":CREATED,"updated":UPDATED,
                },
            }),
        }
    }
}
