//! GitLab `hs-group:<id>` label mapping (HS2-PQ4A2C), against fixtures shaped like the
//! REST API's issue objects (labels as a string array; writes send a comma-separated list).

use super::*;
use hotsheet_sync::LockExt;
use hotsheet_ticketing::groups::{GroupDirectory, GroupMember};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

const SPRINT: &str = "0123456789";
const LAUNCH: &str = "ABCDEFGHJK";

type Request = (String, String, Option<Value>);

#[derive(Default)]
struct Fake {
    responses: Mutex<VecDeque<HttpResponse>>,
    requests: Mutex<Vec<Request>>,
}

impl HttpTransport for Fake {
    fn request(
        &self,
        method: &str,
        url: &str,
        _: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<HttpResponse, String> {
        self.requests
            .lock_or_recover()
            .push((method.into(), url.into(), body.cloned()));
        self.responses
            .lock_or_recover()
            .pop_front()
            .ok_or_else(|| "unexpected request".into())
    }
}

fn fake(responses: Vec<Value>) -> Arc<Fake> {
    Arc::new(Fake {
        responses: Mutex::new(
            responses
                .into_iter()
                .map(|body| HttpResponse {
                    status: 200,
                    headers: HashMap::new(),
                    body: body.to_string(),
                })
                .collect(),
        ),
        requests: Mutex::default(),
    })
}

fn provider(transport: Arc<Fake>, group_labels: bool) -> GitLabProvider {
    GitLabProvider::new(
        GitLabConfig {
            connection_id: "gitlab-main".into(),
            project: "acme/repo".into(),
            api_base: "https://gitlab.test/api/v4".into(),
            token: SecretString::new("token"),
            oauth: false,
            default: false,
            group_labels,
        },
        transport,
    )
}

fn issue(iid: u64, state: &str, labels: &[&str]) -> Value {
    json!({
        "iid": iid, "title": "widget", "description": "body", "state": state,
        "web_url": format!("https://gitlab.test/acme/repo/-/issues/{iid}"),
        "created_at": "2026-08-26T00:00:00Z", "updated_at": "2026-08-26T00:01:00Z",
        "closed_at": if state == "closed" { json!("2026-08-27T00:00:00Z") } else { Value::Null },
        "labels": labels, "assignees": []
    })
}

fn written_labels(fake: &Fake, index: usize) -> Vec<String> {
    let requests = fake.requests.lock_or_recover();
    requests[index].2.as_ref().unwrap()["labels"]
        .as_str()
        .unwrap()
        .split(',')
        .filter(|label| !label.is_empty())
        .map(str::to_owned)
        .collect()
}

fn ts() -> Timestamp {
    Timestamp::new("2026-08-26T01:00:00Z")
}

fn group_patch(group: Option<&str>) -> ProviderPatch {
    ProviderPatch {
        group: Some(group.map(str::to_owned)),
        ..Default::default()
    }
}

#[test]
fn hs2_pq4a2c_gitlab_reads_the_first_group_label_only_when_turned_on() {
    let labels = ["hs-group:ABCDEFGHJK", "customer", "hs-group:0123456789"];
    let on = provider(fake(vec![issue(1, "opened", &labels)]), true);
    assert!(on.descriptor().capabilities.groups);
    let ticket = on.ticket(on.issue("1").unwrap(), vec![]);
    assert_eq!(ticket.group.as_deref(), Some(LAUNCH));
    assert_eq!(ticket.tags, ["customer"]);
    let off = provider(fake(vec![issue(1, "opened", &labels)]), false);
    assert!(!off.descriptor().capabilities.groups);
    let ticket = off.ticket(off.issue("1").unwrap(), vec![]);
    assert_eq!(ticket.group, None);
    assert_eq!(ticket.tags, labels);
    let transport = fake(vec![]);
    assert!(matches!(
        provider(transport.clone(), false).update("1", ts(), group_patch(Some(SPRINT))),
        Err(ProviderError::Unsupported {
            capability: "groups",
            ..
        })
    ));
    assert!(transport.requests.lock_or_recover().is_empty());
}

#[test]
fn hs2_pq4a2c_gitlab_writes_change_keep_and_restore_the_group_label() {
    let grouped = issue(
        1,
        "opened",
        &[
            "category:bug",
            "customer",
            "hs-group:ABCDEFGHJK",
            "priority:high",
        ],
    );
    let moved = issue(
        1,
        "opened",
        &[
            "category:bug",
            "customer",
            "hs-group:0123456789",
            "priority:high",
        ],
    );
    let trashed = issue(
        1,
        "closed",
        &[
            "category:bug",
            "customer",
            "deleted-from:not-started",
            "hs-group:0123456789",
            "priority:high",
            "status:deleted",
        ],
    );
    let transport = fake(vec![
        // Group change: read, write.
        grouped,
        moved.clone(),
        // Tag edit that leaves the group alone: read, write.
        moved.clone(),
        moved.clone(),
        // Delete: read, write.
        moved,
        trashed.clone(),
        // Restore: read, write.
        trashed,
        issue(
            1,
            "opened",
            &[
                "category:bug",
                "customer",
                "hs-group:0123456789",
                "priority:high",
            ],
        ),
    ]);
    let gitlab = provider(transport.clone(), true);
    let ticket = gitlab.update("1", ts(), group_patch(Some(SPRINT))).unwrap();
    assert_eq!(ticket.group.as_deref(), Some(SPRINT));
    assert_eq!(
        written_labels(&transport, 1),
        [
            "category:bug",
            "customer",
            "hs-group:0123456789",
            "priority:high"
        ]
    );
    gitlab
        .update(
            "1",
            ts(),
            ProviderPatch {
                tags: Some(vec!["urgent".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        written_labels(&transport, 3),
        [
            "category:bug",
            "hs-group:0123456789",
            "priority:high",
            "urgent"
        ]
    );
    let deleted = gitlab
        .update(
            "1",
            ts(),
            ProviderPatch {
                status: Some(Status::Deleted),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(deleted.status, Status::Deleted);
    assert!(written_labels(&transport, 5).contains(&"hs-group:0123456789".into()));
    let restored = gitlab.restore("1", ts()).unwrap();
    assert_eq!(restored.group.as_deref(), Some(SPRINT));
    assert!(written_labels(&transport, 7).contains(&"hs-group:0123456789".into()));
}

#[test]
fn hs2_pq4a2c_gitlab_create_directory_and_ungroup() {
    let transport = fake(vec![
        // Create.
        issue(
            5,
            "opened",
            &["category:task", "hs-group:0123456789", "priority:default"],
        ),
        // Directory walk: one page with no `x-next-page`.
        json!([
            issue(5, "opened", &["hs-group:0123456789"]),
            issue(6, "opened", &["customer"]),
            issue(7, "closed", &["status:deleted", "hs-group:0123456789"]),
        ]),
        // Ungroup 5: re-read, update read, write.
        issue(5, "opened", &["hs-group:0123456789"]),
        issue(5, "opened", &["hs-group:0123456789"]),
        issue(5, "opened", &["category:issue", "priority:default"]),
        // Ungroup 7 (Trash): re-read, update read, write.
        issue(7, "closed", &["status:deleted", "hs-group:0123456789"]),
        issue(7, "closed", &["status:deleted", "hs-group:0123456789"]),
        issue(7, "closed", &["status:deleted"]),
    ]);
    let gitlab = provider(transport.clone(), true);
    let created = gitlab
        .create(
            MutationContext {
                now: ts(),
                generated_id: hotsheet_model::Ulid::new(),
            },
            ProviderDraft {
                title: "New".into(),
                category: "task".into(),
                priority: Priority::Default,
                status: Status::NotStarted,
                details: String::new(),
                tags: vec![],
                up_next: false,
                blocked_by: vec![],
                transfer: None,
                created_by: None,
                group: Some(SPRINT.into()),
                milestone: None,
                due_on: None,
            },
        )
        .unwrap();
    assert_eq!(created.group.as_deref(), Some(SPRINT));
    assert_eq!(
        written_labels(&transport, 0),
        ["category:task", "hs-group:0123456789", "priority:default"]
    );
    let directory = gitlab.group_directory().unwrap();
    assert_eq!(
        directory.members(),
        [
            GroupMember {
                id: "5".into(),
                value: SPRINT.into(),
                live: true
            },
            GroupMember {
                id: "7".into(),
                value: SPRINT.into(),
                live: false
            },
        ]
    );
    let write = gitlab
        .set_group_of_members(&directory, SPRINT, None, "Ungroup tickets")
        .unwrap();
    assert_eq!(write.updated, 1);
    assert_eq!(write.provider_tickets.len(), 2);
    assert!(write.provider_tickets.iter().all(|t| t.group.is_none()));
    assert!(
        !written_labels(&transport, 7)
            .iter()
            .any(|label| label.starts_with("hs-group:"))
    );
    assert!(
        gitlab
            .set_group_of_members(&GroupDirectory::default(), SPRINT, None, "m")
            .unwrap()
            .provider_tickets
            .is_empty()
    );
}
