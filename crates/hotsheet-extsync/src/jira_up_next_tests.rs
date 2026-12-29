//! HS2-W95F5Z: a Jira source's Up Next label, end to end through the adapter against the
//! stateful REST v3 fake the Trash tests use. Synthetic issues only; no customer content.

use super::*;
use crate::jira::native_filter;
use hotsheet_model::{Priority, Ulid};
use hotsheet_ticketing::{MutationContext, ProviderDraft, SortKey, TicketProvider};

fn labeled(fake: &Arc<FakeJira>, label: &str) -> JiraProvider {
    JiraProvider::new(
        JiraConfig {
            connection_id: "jira-eng".into(),
            project_key: "ENG".into(),
            base_url: "https://jira.test".into(),
            email: "synthetic@example.com".into(),
            api_root: None,
            token: "fixture-token".into(),
            default: false,
            up_next_label: label.into(),
            group_labels: false,
        },
        fake.clone(),
    )
}

fn set_up_next(jira: &JiraProvider, key: &str, value: Option<bool>, tags: Option<&[&str]>) {
    jira.update(
        key,
        now(),
        ProviderPatch {
            up_next: value,
            tags: tags.map(|tags| tags.iter().map(|tag| (*tag).to_string()).collect()),
            ..Default::default()
        },
    )
    .unwrap();
}

fn up_next_query() -> TicketQuery {
    TicketQuery {
        up_next_only: true,
        open_only: true,
        sort: SortKey::Created,
        ..Default::default()
    }
}

fn keys(tickets: &[ApiTicket]) -> Vec<String> {
    let mut keys = tickets
        .iter()
        .map(|ticket| ticket.native_id.clone())
        .collect::<Vec<_>>();
    keys.sort();
    keys
}

fn last_jql(fake: &FakeJira) -> String {
    fake.last("POST").1.unwrap()["jql"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn hs2_w95f5z_the_label_reads_as_up_next_only_on_open_issues_and_never_as_a_tag() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed("ENG-1", "new", &["customer", "up-next"]);
    fake.seed("ENG-2", "indeterminate", &["Up-Next"]);
    fake.seed("ENG-3", "done", &["up-next"]);
    fake.seed("ENG-4", "new", &["up-next", "hotsheet-trash"]);
    fake.seed("ENG-5", "new", &["customer"]);
    let jira = provider(&fake);
    assert!(jira.descriptor().capabilities.up_next);
    let read = |key: &str| jira.get(key).unwrap();
    assert!(read("ENG-1").up_next);
    assert_eq!(read("ENG-1").tags, ["customer"]);
    // Jira matches labels without regard to case, and so does the projection.
    assert!(read("ENG-2").up_next);
    assert!(read("ENG-2").tags.is_empty());
    // Done and Trash issues are not Up Next even while they carry the label.
    assert!(!read("ENG-3").up_next);
    assert_eq!(read("ENG-4").status, Status::Deleted);
    assert!(!read("ENG-4").up_next);
    assert!(!read("ENG-5").up_next);
}

#[test]
fn hs2_w95f5z_queueing_and_clearing_add_and_remove_only_the_label() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed("ENG-1", "new", &["customer"]);
    let jira = provider(&fake);
    set_up_next(&jira, "ENG-1", Some(true), None);
    assert_eq!(fake.labels("ENG-1"), ["customer", "up-next"]);
    assert!(jira.get("ENG-1").unwrap().up_next);
    // Queueing again writes the same labels.
    set_up_next(&jira, "ENG-1", Some(true), None);
    assert_eq!(fake.labels("ENG-1"), ["customer", "up-next"]);
    // A tag edit from a client, whose tags never include the label, keeps Up Next.
    set_up_next(&jira, "ENG-1", None, Some(&["triaged"]));
    assert_eq!(fake.labels("ENG-1"), ["triaged", "up-next"]);
    assert!(jira.get("ENG-1").unwrap().up_next);
    // Clearing removes the label and nothing else; clearing again changes nothing.
    set_up_next(&jira, "ENG-1", Some(false), None);
    assert_eq!(fake.labels("ENG-1"), ["triaged"]);
    set_up_next(&jira, "ENG-1", Some(false), None);
    assert_eq!(fake.labels("ENG-1"), ["triaged"]);
    // Queue, clear, queue: the last write wins.
    set_up_next(&jira, "ENG-1", Some(true), None);
    set_up_next(&jira, "ENG-1", Some(false), None);
    set_up_next(&jira, "ENG-1", Some(true), None);
    assert_eq!(fake.labels("ENG-1"), ["triaged", "up-next"]);
}

#[test]
fn hs2_w95f5z_trash_keeps_up_next_for_an_exact_restore_and_done_issues_are_not_queued() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed("ENG-1", "new", &["up-next"]);
    fake.seed("ENG-2", "done", &[]);
    let jira = provider(&fake);
    let trashed = delete(&jira, "ENG-1");
    assert!(!trashed.up_next);
    assert_eq!(fake.labels("ENG-1"), ["hotsheet-trash", "up-next"]);
    let restored = jira.restore("ENG-1", now()).unwrap();
    assert!(restored.up_next);
    assert_eq!(fake.labels("ENG-1"), ["up-next"]);
    // Up Next applies only to open issues, as on GitHub.
    set_up_next(&jira, "ENG-2", Some(true), None);
    assert!(fake.labels("ENG-2").is_empty());
    assert!(!jira.get("ENG-2").unwrap().up_next);
}

#[test]
fn hs2_w95f5z_create_queues_a_new_issue_with_the_label() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed("ENG-7", "new", &["customer", "up-next"]);
    let jira = provider(&fake);
    let draft = |up_next: bool| ProviderDraft {
        group: None,
        title: "Queued".into(),
        category: "Task".into(),
        priority: Priority::Default,
        status: Status::NotStarted,
        details: String::new(),
        tags: vec!["customer".into(), "up-next".into()],
        up_next,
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
    for (up_next, expected) in [
        (true, json!(["customer", "up-next"])),
        (false, json!(["customer"])),
    ] {
        let _ = jira.create(ctx(), draft(up_next));
        let (url, body) = fake.last("POST");
        assert!(url.ends_with("/rest/api/3/issue"), "{url}");
        assert_eq!(body.unwrap()["fields"]["labels"], expected);
    }
}

#[test]
fn hs2_w95f5z_a_custom_label_drives_the_bounded_queue_read() {
    let fake = FakeJira::new(DeleteAccess::Allowed);
    fake.seed("ENG-1", "new", &["ready-for-ai"]);
    fake.seed("ENG-2", "indeterminate", &["ready-for-ai", "up-next"]);
    fake.seed("ENG-3", "new", &["up-next"]);
    fake.seed("ENG-4", "new", &["ready-for-ai", "hotsheet-trash"]);
    fake.seed("ENG-5", "new", &[]);
    let jira = labeled(&fake, "ready-for-ai");
    // The default name is an ordinary tag on a source with its own label.
    let second = jira.get("ENG-2").unwrap();
    assert!(second.up_next);
    assert_eq!(second.tags, ["up-next"]);
    assert!(!jira.get("ENG-3").unwrap().up_next);

    let page = jira.query_page(&up_next_query(), None, 10).unwrap();
    assert_eq!(keys(&page.items), ["ENG-1", "ENG-2"]);
    assert_eq!(
        last_jql(&fake),
        "project = ENG AND statusCategory != 3 AND labels = \"ready-for-ai\" ORDER BY created ASC"
    );
    let all = jira.query(&up_next_query()).unwrap();
    assert_eq!(keys(&all), ["ENG-1", "ENG-2"]);
    let keyset = jira.query_after(&up_next_query(), None, None, 10).unwrap();
    let keyset = keyset
        .items
        .into_iter()
        .map(|item| item.ticket)
        .collect::<Vec<_>>();
    assert_eq!(keys(&keyset), ["ENG-1", "ENG-2"]);

    // Queue then clear one more issue: the queue read follows each write.
    let set = |key: &str, value: bool| {
        jira.update(
            key,
            now(),
            ProviderPatch {
                up_next: Some(value),
                ..Default::default()
            },
        )
        .unwrap()
    };
    assert!(set("ENG-5", true).up_next);
    assert_eq!(fake.labels("ENG-5"), ["ready-for-ai"]);
    assert_eq!(
        keys(&jira.query(&up_next_query()).unwrap()),
        ["ENG-1", "ENG-2", "ENG-5"]
    );
    assert!(!set("ENG-1", false).up_next);
    assert_eq!(
        keys(&jira.query(&up_next_query()).unwrap()),
        ["ENG-2", "ENG-5"]
    );
}

#[test]
fn hs2_w95f5z_jql_escapes_the_label_and_leaves_other_reads_unchanged() {
    assert_eq!(
        native_filter(
            &TicketQuery {
                up_next_only: true,
                ..Default::default()
            },
            "a\"b"
        ),
        " AND labels = \"a\\\"b\" AND statusCategory != 3"
    );
    assert_eq!(native_filter(&TicketQuery::default(), "ready"), "");
    assert_eq!(
        native_filter(
            &TicketQuery {
                tags: vec!["customer".into()],
                ..Default::default()
            },
            "ready"
        ),
        " AND labels = \"customer\""
    );
}
