//! GitHub `hs-group:<id>` label mapping (HS2-PQ4A2C), against fixtures shaped like the
//! REST API's issue objects (labels as `{"name": ...}` objects, in the issue's order).

use super::*;
use hotsheet_ticketing::groups::{GroupDirectory, GroupMember};
use hotsheet_ticketing::store::StoreError;
use std::collections::VecDeque;

type Request = (String, String, Option<Value>);

#[derive(Default)]
struct FakeTransport {
    responses: Mutex<VecDeque<HttpResponse>>,
    requests: Mutex<Vec<Request>>,
}

impl FakeTransport {
    fn with(responses: Vec<HttpResponse>) -> Arc<Self> {
        Arc::new(Self {
            responses: Mutex::new(responses.into()),
            requests: Mutex::default(),
        })
    }
}

impl GitHubTransport for FakeTransport {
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

fn response(status: u16, body: Value) -> HttpResponse {
    HttpResponse {
        status,
        headers: HashMap::new(),
        body: body.to_string(),
    }
}

/// A REST issue object with GitHub's label shape.
fn labeled(number: u64, labels: &[&str]) -> Value {
    json!({
        "number": number,
        "title": "widget",
        "body": "details",
        "state": "open",
        "state_reason": null,
        "html_url": format!("https://github.com/acme/widgets/issues/{number}"),
        "created_at": "2026-08-26T00:00:00Z",
        "updated_at": "2026-08-26T00:01:00Z",
        "closed_at": null,
        "labels": labels.iter().map(|name| json!({"name": name})).collect::<Vec<_>>(),
        "assignees": [],
        "pull_request": null
    })
}

fn closed_issue(number: u64, state_reason: &str, labels: &[&str]) -> Value {
    let mut value = labeled(number, labels);
    value["state"] = json!("closed");
    value["state_reason"] = json!(state_reason);
    value["closed_at"] = json!("2026-08-27T00:00:00Z");
    value
}

fn patch_body(transport: &FakeTransport, index: usize) -> Value {
    let requests = transport.requests.lock_or_recover();
    assert_eq!(requests[index].0, "PATCH", "request {index} is a PATCH");
    requests[index].2.clone().expect("PATCH body")
}

fn label_names(body: &Value) -> Vec<String> {
    body["labels"]
        .as_array()
        .expect("labels array")
        .iter()
        .map(|label| label.as_str().unwrap().to_string())
        .collect()
}

fn provider(transport: Arc<dyn GitHubTransport>) -> GitHubProvider {
    let mut config = GitHubConfig::new("github-main", "acme/widgets", "test-token");
    config.api_base = "https://api.test".into();
    GitHubProvider::new(config, transport)
}

const SPRINT: &str = "0123456789";
const LAUNCH: &str = "ABCDEFGHJK";

fn grouped_provider(transport: Arc<dyn GitHubTransport>) -> GitHubProvider {
    let mut config =
        GitHubConfig::new("github-main", "acme/widgets", "test-token").with_group_labels(true);
    config.api_base = "https://api.test".into();
    GitHubProvider::new(config, transport)
}

fn sorted(mut labels: Vec<String>) -> Vec<String> {
    labels.sort();
    labels
}

fn ctx() -> MutationContext {
    MutationContext {
        now: ts(),
        generated_id: hotsheet_model::Ulid::new(),
    }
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
fn hs2_pq4a2c_setting_turns_on_groups_and_the_group_filter() {
    let on = grouped_provider(FakeTransport::with(vec![]));
    assert!(on.descriptor().capabilities.groups);
    assert!(
        on.descriptor()
            .capabilities
            .query_fields
            .contains(&"group".to_owned())
    );
    let off = provider(FakeTransport::with(vec![]));
    assert!(!off.descriptor().capabilities.groups);
    assert!(
        !off.descriptor()
            .capabilities
            .query_fields
            .contains(&"group".to_owned())
    );
    let connection = ProviderConnection {
        id: "github-main".into(),
        provider: "github".into(),
        locator: "acme/widgets".into(),
        name: None,
        default: false,
        settings: json!({"group_labels": true}),
        disabled: false,
    };
    assert!(crate::descriptor(&connection).unwrap().capabilities.groups);
}

#[test]
fn hs2_pq4a2c_reads_the_first_group_label_and_never_shows_one_as_a_tag() {
    let labels = [
        "category:bug",
        "hs-group:not-an-id",
        "hs-group:ABCDEFGHJK",
        "customer",
        "hs-group:0123456789",
    ];
    let on = grouped_provider(FakeTransport::with(vec![response(
        200,
        labeled(1, &labels),
    )]));
    let ticket = on.get_light("1");
    assert_eq!(ticket.group.as_deref(), Some(LAUNCH));
    assert_eq!(ticket.tags, ["customer"]);
    // Off: the labels are ordinary tags and the ticket is ungrouped, as before.
    let off = provider(FakeTransport::with(vec![response(
        200,
        labeled(1, &labels),
    )]));
    let ticket = off.get_light("1");
    assert_eq!(ticket.group, None);
    assert_eq!(
        ticket.tags,
        [
            "hs-group:not-an-id",
            "hs-group:ABCDEFGHJK",
            "customer",
            "hs-group:0123456789"
        ]
    );
}

impl GitHubProvider {
    fn get_light(&self, number: &str) -> ApiTicket {
        self.api_ticket(self.issue(number).unwrap(), vec![])
    }
}

#[test]
fn hs2_pq4a2c_mapping_off_refuses_group_writes_before_any_request() {
    let transport = FakeTransport::with(vec![]);
    let off = provider(transport.clone());
    for group in [Some(SPRINT), None] {
        assert!(matches!(
            off.update("1", ts(), group_patch(group)),
            Err(ProviderError::Unsupported {
                capability: "groups",
                ..
            })
        ));
    }
    assert!(off.group_directory().is_err());
    assert!(
        off.set_group_of_members(&GroupDirectory::default(), SPRINT, None, "m")
            .is_err()
    );
    assert!(transport.requests.lock_or_recover().is_empty());
}

#[test]
fn hs2_pq4a2c_group_change_replaces_every_group_label_in_one_write() {
    let before = labeled(
        1,
        &[
            "category:bug",
            "priority:high",
            "customer",
            "hs-group:ABCDEFGHJK",
            "hs-group:0123456789",
        ],
    );
    let after = labeled(
        1,
        &[
            "category:bug",
            "priority:high",
            "customer",
            "hs-group:0123456789",
        ],
    );
    let transport = FakeTransport::with(vec![response(200, before), response(200, after)]);
    let github = grouped_provider(transport.clone());
    let ticket = github.update("1", ts(), group_patch(Some(SPRINT))).unwrap();
    assert_eq!(ticket.group.as_deref(), Some(SPRINT));
    assert_eq!(ticket.tags, ["customer"]);
    assert_eq!(
        label_names(&patch_body(&transport, 1)),
        [
            "category:bug",
            "customer",
            "hs-group:0123456789",
            "priority:high"
        ]
    );
}

#[test]
fn hs2_pq4a2c_edits_that_leave_the_group_alone_keep_its_labels_exactly() {
    let current = labeled(
        1,
        &[
            "category:bug",
            "priority:high",
            "customer",
            "hs-group:ABCDEFGHJK",
            "hs-group:0123456789",
        ],
    );
    let transport = FakeTransport::with(vec![
        response(200, current.clone()),
        response(200, current.clone()),
        response(200, current.clone()),
        response(200, current.clone()),
    ]);
    let github = grouped_provider(transport.clone());
    // A tag edit (whose tags never carry group labels) and an Up Next toggle.
    github
        .update(
            "1",
            ts(),
            ProviderPatch {
                tags: Some(vec!["customer".into(), "urgent".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    github
        .update(
            "1",
            ts(),
            ProviderPatch {
                up_next: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        label_names(&patch_body(&transport, 1)),
        [
            "category:bug",
            "customer",
            "hs-group:0123456789",
            "hs-group:ABCDEFGHJK",
            "priority:high",
            "urgent"
        ]
    );
    assert_eq!(
        label_names(&patch_body(&transport, 3)),
        [
            "category:bug",
            "customer",
            "hs-group:0123456789",
            "hs-group:ABCDEFGHJK",
            "priority:high",
            "up-next"
        ]
    );
}

#[test]
fn hs2_pq4a2c_trash_close_and_restore_keep_the_group_label() {
    let open = labeled(1, &["category:bug", "priority:high", "hs-group:0123456789"]);
    let mut trashed = closed_issue(
        1,
        "not_planned",
        &[
            "category:bug",
            "priority:high",
            trash::TRASH_LABEL,
            "deleted-from:started",
            "hs-group:0123456789",
        ],
    );
    trashed["number"] = json!(1);
    let reopened = labeled(
        1,
        &[
            "category:bug",
            "priority:high",
            "status:started",
            "hs-group:0123456789",
        ],
    );
    let closed = closed_issue(
        1,
        "completed",
        &["category:bug", "priority:high", "hs-group:0123456789"],
    );
    let transport = FakeTransport::with(vec![
        // Delete: read, write.
        response(200, open.clone()),
        response(200, trashed.clone()),
        // Restore: read, write.
        response(200, trashed),
        response(200, reopened.clone()),
        // Close: read, write.
        response(200, reopened),
        response(200, closed),
    ]);
    let github = grouped_provider(transport.clone());
    let deleted = github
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
    assert_eq!(deleted.group.as_deref(), Some(SPRINT));
    assert!(label_names(&patch_body(&transport, 1)).contains(&"hs-group:0123456789".into()));
    let restored = github.restore("1", ts()).unwrap();
    assert_eq!(restored.group.as_deref(), Some(SPRINT));
    assert!(label_names(&patch_body(&transport, 3)).contains(&"hs-group:0123456789".into()));
    let completed = github
        .close("1", ts(), CloseReason::Completed, None)
        .unwrap();
    assert_eq!(completed.group.as_deref(), Some(SPRINT));
    assert!(label_names(&patch_body(&transport, 5)).contains(&"hs-group:0123456789".into()));
}

#[test]
fn hs2_pq4a2c_create_writes_the_group_label_and_refuses_names() {
    let created = labeled(
        7,
        &["category:task", "priority:default", "hs-group:0123456789"],
    );
    let transport = FakeTransport::with(vec![response(201, created)]);
    let github = grouped_provider(transport.clone());
    let draft = |group: &str| ProviderDraft {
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
        group: Some(group.into()),
        milestone: None,
        due_on: None,
    };
    let ticket = github.create(ctx(), draft(SPRINT)).unwrap();
    assert_eq!(ticket.group.as_deref(), Some(SPRINT));
    {
        let requests = transport.requests.lock_or_recover();
        assert_eq!(requests[0].0, "POST");
        assert_eq!(
            sorted(label_names(requests[0].2.as_ref().unwrap())),
            ["category:task", "hs-group:0123456789", "priority:default"]
        );
    }
    // A name needs the project registry; nothing reaches GitHub.
    assert!(matches!(
        github.create(ctx(), draft("Sprint")),
        Err(ProviderError::Store(StoreError::GroupRegistryRequired(_)))
    ));
    assert_eq!(transport.requests.lock_or_recover().len(), 1);
}

#[test]
fn hs2_pq4a2c_directory_lists_every_grouped_issue_with_trash_not_live() {
    let mut trashed = closed_issue(
        3,
        "not_planned",
        &[trash::TRASH_LABEL, "hs-group:0123456789"],
    );
    trashed["number"] = json!(3);
    let transport = FakeTransport::with(vec![response(
        200,
        json!([
            labeled(1, &["hs-group:0123456789"]),
            labeled(2, &["customer"]),
            trashed,
            labeled(4, &["hs-group:ABCDEFGHJK"]),
        ]),
    )]);
    let github = grouped_provider(transport.clone());
    let directory = github.group_directory().unwrap();
    assert_eq!(
        directory.members(),
        [
            GroupMember {
                id: "1".into(),
                value: SPRINT.into(),
                live: true
            },
            GroupMember {
                id: "3".into(),
                value: SPRINT.into(),
                live: false
            },
            GroupMember {
                id: "4".into(),
                value: LAUNCH.into(),
                live: true
            },
        ]
    );
    let summaries = directory.summaries(None);
    assert_eq!(summaries.len(), 2);
    assert!(summaries.iter().all(|group| group.count == 1));
    let requests = transport.requests.lock_or_recover();
    assert!(requests[0].1.contains("state=all"), "{}", requests[0].1);
}

#[test]
fn hs2_pq4a2c_regroup_rereads_each_member_and_skips_one_that_already_left() {
    let directory = GroupDirectory::new([
        GroupMember {
            id: "1".into(),
            value: SPRINT.into(),
            live: true,
        },
        GroupMember {
            id: "2".into(),
            value: SPRINT.into(),
            live: true,
        },
        GroupMember {
            id: "3".into(),
            value: SPRINT.into(),
            live: false,
        },
    ]);
    let mut trashed = closed_issue(
        3,
        "not_planned",
        &[trash::TRASH_LABEL, "hs-group:0123456789"],
    );
    trashed["number"] = json!(3);
    let mut trashed_after = trashed.clone();
    trashed_after["labels"] =
        json!([{"name": trash::TRASH_LABEL}, {"name": "hs-group:ABCDEFGHJK"}]);
    let transport = FakeTransport::with(vec![
        // 1: re-read, update read, write.
        response(200, labeled(1, &["hs-group:0123456789"])),
        response(200, labeled(1, &["hs-group:0123456789"])),
        response(200, labeled(1, &["hs-group:ABCDEFGHJK"])),
        // 2 moved to another group since the directory was read: skipped.
        response(200, labeled(2, &["hs-group:ABCDEFGHJK"])),
        // 3 is in Trash: regrouped so Restore lands in the new group, not counted live.
        response(200, trashed.clone()),
        response(200, trashed),
        response(200, trashed_after),
    ]);
    let github = grouped_provider(transport.clone());
    let write = github
        .set_group_of_members(&directory, SPRINT, Some(LAUNCH), "Merge ticket groups")
        .unwrap();
    assert_eq!(write.updated, 1);
    assert_eq!(
        write
            .provider_tickets
            .iter()
            .map(|ticket| (ticket.native_id.as_str(), ticket.group.as_deref()))
            .collect::<Vec<_>>(),
        [("1", Some(LAUNCH)), ("3", Some(LAUNCH))]
    );
    let requests = transport.requests.lock_or_recover();
    assert_eq!(
        requests
            .iter()
            .map(|request| request.0.as_str())
            .collect::<Vec<_>>(),
        ["GET", "GET", "PATCH", "GET", "GET", "GET", "PATCH"]
    );
    assert_eq!(
        sorted(label_names(requests[2].2.as_ref().unwrap())),
        ["category:issue", "hs-group:ABCDEFGHJK", "priority:default"]
    );
}

#[test]
fn hs2_pq4a2c_ungroup_removes_the_label_and_a_rerun_is_a_no_op() {
    let directory = GroupDirectory::new([GroupMember {
        id: "1".into(),
        value: SPRINT.into(),
        live: true,
    }]);
    let transport = FakeTransport::with(vec![
        response(200, labeled(1, &["customer", "hs-group:0123456789"])),
        response(200, labeled(1, &["customer", "hs-group:0123456789"])),
        response(200, labeled(1, &["customer"])),
        // The rerun's re-read finds the label gone and writes nothing.
        response(200, labeled(1, &["customer"])),
    ]);
    let github = grouped_provider(transport.clone());
    let write = github
        .set_group_of_members(&directory, SPRINT, None, "Ungroup tickets")
        .unwrap();
    assert_eq!(write.updated, 1);
    assert_eq!(write.provider_tickets[0].group, None);
    assert!(
        !label_names(&patch_body(&transport, 2))
            .iter()
            .any(|label| label.starts_with("hs-group:"))
    );
    let again = github
        .set_group_of_members(&directory, SPRINT, None, "Ungroup tickets")
        .unwrap();
    assert_eq!(again.updated, 0);
    assert!(again.provider_tickets.is_empty());
    assert_eq!(transport.requests.lock_or_recover().len(), 4);
}
