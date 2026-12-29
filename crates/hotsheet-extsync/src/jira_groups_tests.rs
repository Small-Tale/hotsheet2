//! HS2-PQ4A2C: a Jira source's `hs-group:<id>` labels, end to end through the adapter
//! against the stateful REST v3 fake the Trash tests use. Synthetic issues only.

use super::*;
use hotsheet_model::{Priority, Ulid};
use hotsheet_ticketing::groups::{GroupDirectory, GroupMember};
use hotsheet_ticketing::store::StoreError;
use hotsheet_ticketing::{MutationContext, ProviderDraft, TicketProvider};

const SPRINT: &str = "0123456789";
const LAUNCH: &str = "ABCDEFGHJK";

fn grouped(fake: &Arc<FakeJira>, group_labels: bool) -> JiraProvider {
    JiraProvider::new(
        JiraConfig {
            connection_id: "jira-eng".into(),
            project_key: "ENG".into(),
            base_url: "https://jira.test".into(),
            email: "synthetic@example.com".into(),
            api_root: None,
            token: "fixture-token".into(),
            default: false,
            up_next_label: "up-next".into(),
            group_labels,
        },
        fake.clone(),
    )
}

/// The issue's labels in name order: Jira keeps a list, and the order is not the contract.
fn labels(fake: &FakeJira, key: &str) -> Vec<String> {
    let mut labels = fake.labels(key);
    labels.sort();
    labels
}

fn set_group(jira: &JiraProvider, key: &str, group: Option<&str>) -> ApiTicket {
    jira.update(
        key,
        now(),
        ProviderPatch {
            group: Some(group.map(str::to_owned)),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn hs2_pq4a2c_jira_reads_the_first_group_label_only_when_turned_on() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed(
        "ENG-1",
        "new",
        &["hs-group:ABCDEFGHJK", "customer", "hs-group:0123456789"],
    );
    let on = grouped(&fake, true);
    assert!(on.descriptor().capabilities.groups);
    let ticket = on.get("ENG-1").unwrap();
    assert_eq!(ticket.group.as_deref(), Some(LAUNCH));
    assert_eq!(ticket.tags, ["customer"]);
    let off = grouped(&fake, false);
    assert!(!off.descriptor().capabilities.groups);
    let ticket = off.get("ENG-1").unwrap();
    assert_eq!(ticket.group, None);
    assert_eq!(
        ticket.tags,
        ["hs-group:ABCDEFGHJK", "customer", "hs-group:0123456789"]
    );
    let puts = fake.count("PUT");
    assert!(matches!(
        off.update(
            "ENG-1",
            now(),
            ProviderPatch {
                group: Some(None),
                ..Default::default()
            }
        ),
        Err(ProviderError::Unsupported {
            capability: "groups",
            ..
        })
    ));
    assert_eq!(fake.count("PUT"), puts);
}

#[test]
fn hs2_pq4a2c_jira_group_writes_replace_keep_and_survive_trash() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed(
        "ENG-1",
        "new",
        &[
            "customer",
            "up-next",
            "hs-group:ABCDEFGHJK",
            "hs-group:0123456789",
        ],
    );
    let jira = grouped(&fake, true);
    // A change removes every group label and adds the new one in the same write.
    let ticket = set_group(&jira, "ENG-1", Some(SPRINT));
    assert_eq!(ticket.group.as_deref(), Some(SPRINT));
    assert!(ticket.up_next);
    assert_eq!(
        labels(&fake, "ENG-1"),
        ["customer", "hs-group:0123456789", "up-next"]
    );
    // A tag edit (whose tags never carry group labels) keeps the group label.
    jira.update(
        "ENG-1",
        now(),
        ProviderPatch {
            tags: Some(vec!["triaged".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        labels(&fake, "ENG-1"),
        ["hs-group:0123456789", "triaged", "up-next"]
    );
    // Trash and Restore keep it.
    let trashed = delete(&jira, "ENG-1");
    assert_eq!(trashed.status, Status::Deleted);
    assert_eq!(trashed.group.as_deref(), Some(SPRINT));
    let restored = jira.restore("ENG-1", now()).unwrap();
    assert_eq!(restored.group.as_deref(), Some(SPRINT));
    assert!(fake.labels("ENG-1").contains(&"hs-group:0123456789".into()));
    // Clear, then refill.
    assert_eq!(set_group(&jira, "ENG-1", None).group, None);
    assert_eq!(labels(&fake, "ENG-1"), ["triaged", "up-next"]);
    assert_eq!(
        set_group(&jira, "ENG-1", Some(LAUNCH)).group.as_deref(),
        Some(LAUNCH)
    );
    assert_eq!(
        labels(&fake, "ENG-1"),
        ["hs-group:ABCDEFGHJK", "triaged", "up-next"]
    );
}

#[test]
fn hs2_pq4a2c_jira_create_sends_the_label_and_refuses_a_name() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    let jira = grouped(&fake, true);
    let draft = |group: &str| ProviderDraft {
        group: Some(group.into()),
        title: "Grouped".into(),
        category: "Task".into(),
        priority: Priority::Default,
        status: Status::NotStarted,
        details: String::new(),
        tags: vec!["customer".into()],
        up_next: false,
        blocked_by: vec![],
        transfer: None,
        created_by: None,
        due_on: None,
        milestone: None,
    };
    let ctx = || MutationContext {
        now: now(),
        generated_id: Ulid::new(),
    };
    // The fake has no create route, so only the request body is checked.
    let _ = jira.create(ctx(), draft(SPRINT));
    let (url, body) = fake.last("POST");
    assert!(url.ends_with("/rest/api/3/issue"), "{url}");
    assert_eq!(
        body.unwrap()["fields"]["labels"],
        json!(["customer", "hs-group:0123456789"])
    );
    let posts = fake.count("POST");
    assert!(matches!(
        jira.create(ctx(), draft("Sprint")),
        Err(ProviderError::Store(StoreError::GroupRegistryRequired(_)))
    ));
    assert_eq!(fake.count("POST"), posts);
}

#[test]
fn hs2_pq4a2c_jira_directory_and_merge_regroup_members_once() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed("ENG-1", "new", &["hs-group:0123456789"]);
    fake.seed("ENG-2", "done", &["hs-group:0123456789"]);
    fake.seed("ENG-3", "new", &["hotsheet-trash", "hs-group:0123456789"]);
    fake.seed("ENG-4", "new", &["customer"]);
    fake.seed("ENG-5", "new", &["hs-group:ABCDEFGHJK"]);
    let jira = grouped(&fake, true);
    let directory = jira.group_directory().unwrap();
    let member = |id: &str, value: &str, live| GroupMember {
        id: id.into(),
        value: value.into(),
        live,
    };
    assert_eq!(
        directory.members(),
        [
            member("ENG-1", SPRINT, true),
            member("ENG-2", SPRINT, true),
            member("ENG-3", SPRINT, false),
            member("ENG-5", LAUNCH, true),
        ]
    );
    // Through the shared provider workflow, as the server and CLI call it.
    let (into, write) = hotsheet_ticketing::groups::provider::merge(&jira, SPRINT, LAUNCH).unwrap();
    assert_eq!(into.summary.id, LAUNCH);
    assert_eq!(write.updated, 2);
    assert_eq!(
        write
            .provider_tickets
            .iter()
            .map(|ticket| ticket.native_id.as_str())
            .collect::<Vec<_>>(),
        ["ENG-1", "ENG-2", "ENG-3"]
    );
    for key in ["ENG-1", "ENG-2", "ENG-3"] {
        assert!(
            fake.labels(key).contains(&"hs-group:ABCDEFGHJK".into()),
            "{key}"
        );
    }
    assert_eq!(fake.labels("ENG-4"), ["customer"]);
    // A rerun over the stale directory finds nobody left and writes nothing.
    let puts = fake.count("PUT");
    let again = jira
        .set_group_of_members(&directory, SPRINT, Some(LAUNCH), "Merge ticket groups")
        .unwrap();
    assert_eq!(again.updated, 0);
    assert_eq!(fake.count("PUT"), puts);
    assert!(
        jira.set_group_of_members(&GroupDirectory::default(), LAUNCH, None, "m")
            .unwrap()
            .provider_tickets
            .is_empty()
    );
}
