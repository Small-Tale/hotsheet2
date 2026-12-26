//! HS2-VGPV7R: `is=` search states filter in the real HTTP index before the response bound.

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use hotsheet_model::{AttachmentActorRole, NoteActor, Priority, Status, Timestamp, Ulid};
use hotsheet_server::{AppState, app};
use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, TicketPatch, ops};
use tower::ServiceExt;

const SECRET: &str = "synthetic-secret";

#[tokio::test]
async fn hs2_vgpv7r_lifecycle_states_filter_before_the_bounded_http_list() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(directory.path(), &StoreMetadata::new("SY")).unwrap();
    let now = Timestamp::new("2026-12-03T00:00:00Z");
    for (title, status, ai) in [
        ("Synthetic started person", Status::Started, false),
        ("Synthetic started AI", Status::Started, true),
        ("Synthetic queued AI", Status::NotStarted, true),
        ("Synthetic completed", Status::Completed, false),
        ("Synthetic backlog", Status::Backlog, false),
    ] {
        let ticket = ops::create_by(
            &store,
            Ulid::new(),
            "SY",
            now.clone(),
            NewTicket {
                title: title.into(),
                ..Default::default()
            },
            ai.then_some(NoteActor {
                role: AttachmentActorRole::Ai,
                id: None,
                on_behalf_of: None,
            }),
        )
        .unwrap();
        ops::update(
            &store,
            &ticket.id,
            now.clone(),
            TicketPatch {
                status: Some(status),
                ..Default::default()
            },
        )
        .unwrap();
        // HS2-M9F08J: a live lease on the started person ticket, an expired one on the AI one.
        let lease = match title {
            "Synthetic started person" => Some("2999-01-01T00:00:00Z"),
            "Synthetic started AI" => Some("2000-01-01T00:00:00Z"),
            _ => None,
        };
        if let Some(lease) = lease {
            let mut claimed = store.read_ticket(&ticket.id).unwrap();
            claimed.claimed_by = Some("fixture-worker".into());
            claimed.claim_lease_expires_at = Some(Timestamp::new(lease));
            store.write_ticket(&claimed).unwrap();
        }
    }
    let router = app(AppState::new(store, SECRET.into()).unwrap());
    let list = |query: &'static str| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .uri(format!("/tickets?{query}"))
                        .header("x-hotsheet-secret", SECRET)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                    .unwrap();
            (status, body)
        }
    };
    let titles = |body: &serde_json::Value| {
        let mut titles = body
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["title"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        titles.sort();
        titles
    };

    let (status, body) = list("is=started,ai-created&limit=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(titles(&body), ["Synthetic started AI"]);

    let (status, body) = list("is=open").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        titles(&body),
        [
            "Synthetic queued AI",
            "Synthetic started AI",
            "Synthetic started person"
        ]
    );

    let (_, body) = list("is=closed").await;
    assert_eq!(titles(&body), ["Synthetic completed"]);
    let (_, body) = list("is=backlogged").await;
    assert_eq!(titles(&body), ["Synthetic backlog"]);
    let (_, body) = list("is=started,completed").await;
    assert!(titles(&body).is_empty());
    let (_, body) = list("is=").await;
    assert_eq!(titles(&body).len(), 5);

    let (status, body) = list("is=active").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(titles(&body), ["Synthetic started person"]);

    for unsupported in ["is=waiting-on-you", "is=started,nope"] {
        let (status, _) = list(unsupported).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{unsupported}");
    }
}

/// HS2-27QCGC: `expr=` evaluates a Boolean search in the index before the bounded list, and
/// refuses a term only the client can evaluate with a stable code.
#[tokio::test]
async fn hs2_27qcgc_boolean_expressions_filter_in_the_http_index() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init_git(directory.path(), &StoreMetadata::new("SY")).unwrap();
    let now = Timestamp::new("2026-12-04T00:00:00Z");
    for (title, status, tags) in [
        ("Synthetic login bug", Status::Started, vec!["ui"]),
        ("Synthetic search feature", Status::NotStarted, vec!["ui"]),
        ("Synthetic cleanup", Status::Completed, vec![]),
    ] {
        // HS2-F3WJ5Z: the login bug is a human intake; the search feature an AI split.
        let creator = match title {
            "Synthetic login bug" => Some(NoteActor::new(
                AttachmentActorRole::Human,
                Some("ux-review".into()),
            )),
            "Synthetic search feature" => Some(NoteActor::new(
                AttachmentActorRole::Ai,
                Some("claude-split".into()),
            )),
            _ => None,
        };
        let ticket = ops::create_by(
            &store,
            Ulid::new(),
            "SY",
            now.clone(),
            NewTicket {
                title: title.into(),
                tags: tags.into_iter().map(str::to_owned).collect(),
                // HS2-QZQQAD: only the cleanup has a chosen priority.
                priority: if title == "Synthetic cleanup" {
                    Priority::High
                } else {
                    Priority::Default
                },
                ..Default::default()
            },
            creator,
        )
        .unwrap();
        ops::update(
            &store,
            &ticket.id,
            now.clone(),
            TicketPatch {
                status: Some(status),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let router = app(AppState::new(store, SECRET.into()).unwrap());
    let list = |query: String| {
        let router = router.clone();
        async move {
            let response = router
                .oneshot(
                    Request::builder()
                        .uri(format!("/tickets?{query}"))
                        .header("x-hotsheet-secret", SECRET)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body: serde_json::Value =
                serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                    .unwrap();
            (status, body)
        }
    };
    let encode = |text: &str| {
        text.replace('%', "%25")
            .replace(' ', "%20")
            .replace('(', "%28")
            .replace(')', "%29")
            .replace(':', "%3A")
            .replace('<', "%3C")
    };
    let (status, body) = list(format!(
        "expr={}&limit=1",
        encode("tag:ui AND NOT is:started")
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_eq!(body[0]["title"], "Synthetic search feature");
    let (_, body) = list(format!(
        "expr={}",
        encode("(is:closed OR login) AND NOT tag:ui")
    ))
    .await;
    assert_eq!(body.as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body[0]["title"], "Synthetic cleanup");

    let (status, body) = list(format!("expr={}", encode("has:commit OR tag:ui"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "search_expression_unsupported", "{body}");
    // HS2-958JQ1: milestone terms run server-side; due dates are still the client's.
    let (status, body) = list(format!("expr={}", encode("NOT has:milestone AND tag:ui"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 2);
    let (status, body) = list(format!("expr={}", encode("due:<7d OR tag:ui"))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "search_expression_unsupported", "{body}");
    // HS2-F3WJ5Z: `created-by:` runs in the index, alone or inside a Boolean expression.
    let (status, body) = list(format!(
        "expr={}",
        encode("tag:ui AND created-by:ux-review")
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body[0]["title"], "Synthetic login bug");
    let (_, body) = list(format!("expr={}", encode("created-by:ai"))).await;
    assert_eq!(body.as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body[0]["title"], "Synthetic search feature");
    let (_, body) = list(format!("expr={}", encode("NOT created-by:human"))).await;
    assert_eq!(body.as_array().unwrap().len(), 2, "{body}");
    // HS2-QZQQAD: `priority:` runs in the index, alone or inside a Boolean expression.
    let (status, body) = list(format!("expr={}", encode("priority:default"))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 2, "{body}");
    let (status, body) = list(format!(
        "expr={}",
        encode("NOT priority:default OR created-by:ai")
    ))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body.as_array().unwrap().len(), 2, "{body}");
    let (_, body) = list(format!("expr={}", encode("priority:high AND NOT tag:ui"))).await;
    assert_eq!(body.as_array().unwrap().len(), 1, "{body}");
    assert_eq!(body[0]["title"], "Synthetic cleanup");
}
