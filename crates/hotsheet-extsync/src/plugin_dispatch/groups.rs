//! The group directory and group rewrite RPCs (HS2-9953F3) for the first-party sources,
//! which answer them only when their connection turns on `hs-group:<id>` labels
//! (HS2-PQ4A2C). A connection with the mapping off does not list the `groups` feature, so
//! the host refuses before calling; a call that arrives anyway is refused as unsupported.

use hotsheet_plugin_protocol::{PluginError, v1};
use hotsheet_ticketing::groups::{GroupDirectory, GroupMember};

use super::{TicketSourceDispatcher, encode_scoped_ticket, provider_error};

impl TicketSourceDispatcher {
    pub(super) fn group_directory(
        &self,
        request: v1::TicketSourceDescribeRequest,
    ) -> Result<v1::TicketSourceGroupDirectory, PluginError> {
        let directory = self
            .provider(&request.connection_id)?
            .group_directory()
            .map_err(provider_error)?;
        Ok(encode_directory(&directory))
    }

    pub(super) fn set_group_of_members(
        &self,
        request: v1::TicketSourceSetGroupOfMembersRequest,
    ) -> Result<v1::TicketSourceGroupWrite, PluginError> {
        let id = request.connection_id;
        let provider = self.provider(&id)?;
        let directory = decode_directory(request.directory.unwrap_or_default());
        let write = provider
            .set_group_of_members(
                &directory,
                &request.from_key,
                request.to.as_deref(),
                &request.message,
            )
            .map_err(provider_error)?;
        Ok(v1::TicketSourceGroupWrite {
            tickets: write
                .provider_tickets
                .into_iter()
                .map(|ticket| encode_scoped_ticket(&id, ticket))
                .collect::<Result<_, _>>()?,
            updated: write.updated as u64,
        })
    }
}

fn encode_directory(directory: &GroupDirectory) -> v1::TicketSourceGroupDirectory {
    v1::TicketSourceGroupDirectory {
        members: directory
            .members()
            .iter()
            .map(|member| v1::TicketSourceGroupMember {
                native_id: member.id.clone(),
                value: member.value.clone(),
                live: member.live,
            })
            .collect(),
    }
}

fn decode_directory(directory: v1::TicketSourceGroupDirectory) -> GroupDirectory {
    GroupDirectory::new(directory.members.into_iter().map(|member| GroupMember {
        id: member.native_id,
        value: member.value,
        live: member.live,
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};

    use hotsheet_plugin_protocol::code;
    use hotsheet_sync::LockExt;
    use serde_json::{Value, json};

    use super::*;
    use crate::{GitHubConfig, GitHubProvider, GitHubTransport, HttpResponse};

    const SPRINT: &str = "0123456789";
    const LAUNCH: &str = "ABCDEFGHJK";

    #[derive(Default)]
    struct Fake {
        responses: Mutex<VecDeque<Value>>,
        methods: Mutex<Vec<String>>,
    }

    impl GitHubTransport for Fake {
        fn request(
            &self,
            method: &str,
            _: &str,
            _: &[(&str, String)],
            _: Option<&Value>,
        ) -> Result<HttpResponse, String> {
            self.methods.lock_or_recover().push(method.into());
            let body = self
                .responses
                .lock_or_recover()
                .pop_front()
                .ok_or("unexpected request")?;
            Ok(HttpResponse {
                status: 200,
                headers: HashMap::new(),
                body: body.to_string(),
            })
        }
    }

    fn issue(number: u64, labels: &[&str]) -> Value {
        json!({
            "number": number, "title": "widget", "body": "", "state": "open",
            "state_reason": null,
            "html_url": format!("https://github.com/acme/widgets/issues/{number}"),
            "created_at": "2026-08-26T00:00:00Z", "updated_at": "2026-08-26T00:01:00Z",
            "closed_at": null,
            "labels": labels.iter().map(|name| json!({"name": name})).collect::<Vec<_>>(),
            "assignees": [], "pull_request": null
        })
    }

    /// A dispatcher whose GitHub binding decodes the wire settings the way the shipped
    /// executable does, over a fake transport.
    fn dispatcher(fake: Arc<Fake>) -> TicketSourceDispatcher {
        TicketSourceDispatcher::new(move |request| {
            let on = match request.settings.get("group_labels") {
                Some(raw) => serde_json::from_str::<Value>(raw).unwrap() == json!(true),
                None => false,
            };
            let mut config = GitHubConfig::new(request.connection_id, "acme/widgets", "token")
                .with_group_labels(on);
            config.api_base = "https://api.test".into();
            Ok(Arc::new(GitHubProvider::new(config, fake.clone())))
        })
    }

    fn configure(dispatcher: &TicketSourceDispatcher, settings: &[(&str, &str)]) {
        dispatcher
            .configure(v1::TicketSourceConfigureRequest {
                connection_id: "github-main".into(),
                locator: "acme/widgets".into(),
                settings: settings
                    .iter()
                    .map(|(key, value)| ((*key).into(), (*value).into()))
                    .collect(),
                credentials: HashMap::new(),
            })
            .unwrap();
    }

    fn describe() -> v1::TicketSourceDescribeRequest {
        v1::TicketSourceDescribeRequest {
            connection_id: "github-main".into(),
        }
    }

    #[test]
    fn hs2_pq4a2c_groups_are_advertised_and_served_only_when_turned_on() {
        let fake = Arc::new(Fake::default());
        let source = dispatcher(fake.clone());
        configure(&source, &[]);
        let features = source.describe(describe()).unwrap().features;
        assert!(!features.contains(&"groups".to_owned()));
        let refused = source.group_directory(describe()).unwrap_err();
        assert_eq!(refused.code, code::UNSUPPORTED);
        assert!(fake.methods.lock_or_recover().is_empty());

        configure(&source, &[("group_labels", "true")]);
        let features = source.describe(describe()).unwrap().features;
        assert!(features.contains(&"groups".to_owned()));
        let description = source.describe(describe()).unwrap();
        assert!(description.query_fields.contains(&"group".to_owned()));
    }

    #[test]
    fn hs2_pq4a2c_directory_and_regroup_cross_the_wire_with_native_ids() {
        let fake = Arc::new(Fake::default());
        fake.responses.lock_or_recover().extend([
            // GroupDirectory: one issue page.
            json!([
                issue(1, &["hs-group:0123456789"]),
                issue(2, &["customer"]),
                issue(3, &["hs-group:ABCDEFGHJK"]),
            ]),
            // SetGroupOfMembers for issue 1: re-read, update read, write.
            issue(1, &["hs-group:0123456789"]),
            issue(1, &["hs-group:0123456789"]),
            issue(
                1,
                &["category:issue", "hs-group:ABCDEFGHJK", "priority:default"],
            ),
        ]);
        let source = dispatcher(fake.clone());
        configure(&source, &[("group_labels", "true")]);
        let directory = source.group_directory(describe()).unwrap();
        assert_eq!(
            directory
                .members
                .iter()
                .map(|member| (
                    member.native_id.as_str(),
                    member.value.as_str(),
                    member.live
                ))
                .collect::<Vec<_>>(),
            [("1", SPRINT, true), ("3", LAUNCH, true)]
        );
        let write = source
            .set_group_of_members(v1::TicketSourceSetGroupOfMembersRequest {
                connection_id: "github-main".into(),
                directory: Some(directory),
                from_key: SPRINT.into(),
                to: Some(LAUNCH.into()),
                message: "Merge ticket groups".into(),
            })
            .unwrap();
        assert_eq!(write.updated, 1);
        assert_eq!(write.tickets.len(), 1);
        let ticket = &write.tickets[0];
        assert_eq!(ticket.ticket.as_ref().unwrap().native_id, "1");
        assert_eq!(ticket.group.as_deref(), Some(LAUNCH));
        assert_eq!(
            *fake.methods.lock_or_recover(),
            ["GET", "GET", "GET", "PATCH"]
        );
    }
}
