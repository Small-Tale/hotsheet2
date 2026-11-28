use hotsheet_model::{AttachmentActorRole, NoteActor, Priority, StartedPhase, Status, Timestamp};
use hotsheet_plugin_host::ticket_source_mapping::{
    decode_query, decode_update, encode_query, encode_update,
};
use hotsheet_plugin_protocol::{Payload, Transport, code, ticket_source::method, v1};
use hotsheet_ticketing::{ProviderPatch, SortKey, TicketCollection};

const TRANSPORTS: [Transport; 2] = [Transport::Json, Transport::Protobuf];

#[test]
fn hs2_5p32mr_core_query_retains_filters_and_cross_source_ordering() {
    let request = v1::TicketSourceQueryRequest {
        connection_id: "current-connection".into(),
        filters: Some(v1::TicketSourceFilters {
            status: Some("started".into()),
            collection: Some("queue".into()),
            priority: Some("low".into()),
            category: Some("bug".into()),
            tags: vec!["synthetic".into(), "queue".into()],
            text: Some("search".into()),
            up_next_only: true,
            open_only: true,
            close_reason: Some("not_planned".into()),
            closed: Some(false),
            assignee: Some("synthetic-user".into()),
            review_requested: Some("synthetic-reviewer".into()),
            review_by: Some("synthetic-requester".into()),
            needs_review: Some(true),
            ai_created: Some(false),
            claimed: Some(false),
            blocked: Some(false),
            group: Some("synthetic".into()),
            group_ids: vec!["synthetic-id".into()],
            has_group: Some(true),
            created_after: Some("2026-01-01T00:00:00Z".into()),
            created_before: Some("2026-02-01T00:00:00Z".into()),
            updated_after: Some("2026-02-02T00:00:00Z".into()),
            updated_before: Some("2026-03-01T00:00:00Z".into()),
            completed_after: Some("2026-03-02T00:00:00Z".into()),
            completed_before: Some("2026-04-01T00:00:00Z".into()),
            verified_after: Some("2026-04-02T00:00:00Z".into()),
            verified_before: Some("2026-05-01T00:00:00Z".into()),
            has_attachment: Some(true),
            has_media_annotation: Some(false),
            attachment_patterns: vec!["*.png".into()],
            min_confidence: Some(0),
            max_confidence: Some(100),
            sort: Some("confidence".into()),
            descending: true,
        }),
        limit: Some(20),
        page_after: None,
        after_key: Some(v1::TicketSourceMergeKey {
            ticket: Some(v1::TicketSourceRef {
                connection_id: "previous-connection".into(),
                native_id: "007:beta".into(),
            }),
            title: "Synthetic boundary".into(),
            created_at: "2026-03-04T00:00:00Z".into(),
            updated_at: "2026-04-05T00:00:00Z".into(),
            priority_rank: 1,
            status_rank: 2,
            confidence_rank: 255,
        }),
    };
    for transport in TRANSPORTS {
        let wire_request = Payload::encode(transport, &request);
        let query = decode_query(method::QUERY.decode_request(&wire_request).unwrap()).unwrap();
        assert_eq!(query.status, Some(Status::Started));
        assert_eq!(query.collection, Some(TicketCollection::Queue));
        assert_eq!(query.sort, SortKey::Confidence);
        let cursor = query.after_key.as_ref().unwrap();
        assert_eq!(cursor.connection_id, "current-connection");
        assert_eq!(cursor.key.qualified_id, "previous-connection:007:beta");
        assert_eq!(
            encode_query(&request.connection_id, &query).unwrap(),
            request
        );
        assert!(encode_query("wrong-connection", &query).is_err());
    }
}

#[test]
fn hs2_5p32mr_core_patch_retains_clears_empty_fields_and_attribution() {
    let ticket = v1::TicketSourceRef {
        connection_id: "synthetic-connection".into(),
        native_id: "007".into(),
    };
    let now = Timestamp::new("2026-04-28T16:00:00+08:00");
    let patch = ProviderPatch {
        expected_token: Some("W/\"synthetic:raw/7\"".into()),
        title: Some(String::new()),
        details: Some("Synthetic details".into()),
        category: None,
        priority: Some(Priority::High),
        status: Some(Status::Started),
        started_phase: Some(Some(StartedPhase::Working)),
        tags: Some(vec![]),
        up_next: Some(false),
        blocked_by: Some(vec!["dependency".into()]),
        blocked_reason: Some(Some(String::new())),
        group: Some(None),
        actor: Some(NoteActor {
            role: AttachmentActorRole::Ai,
            id: Some("synthetic-actor".into()),
        }),
    };
    let request = encode_update(ticket.clone(), &now, &patch).unwrap();
    for transport in TRANSPORTS {
        let request = Payload::encode(transport, &request);
        let (decoded_ticket, decoded_now, decoded_patch) =
            decode_update(method::UPDATE.decode_request(&request).unwrap()).unwrap();
        assert_eq!(decoded_ticket, ticket);
        assert_eq!(decoded_now, now);
        assert_eq!(decoded_patch, patch);
    }
}

#[test]
fn hs2_5p32mr_invalid_model_values_fail_without_reflecting_raw_values() {
    let private_value = "synthetic-input-never-in-diagnostic";
    let error = decode_query(v1::TicketSourceQueryRequest {
        filters: Some(v1::TicketSourceFilters {
            status: Some(private_value.into()),
            ..Default::default()
        }),
        ..Default::default()
    })
    .unwrap_err();
    assert_eq!(error.code, code::INVALID_ARGUMENT);
    assert!(!error.message.contains(private_value));

    let error = decode_query(v1::TicketSourceQueryRequest {
        filters: Some(v1::TicketSourceFilters {
            max_confidence: Some(101),
            ..Default::default()
        }),
        ..Default::default()
    })
    .unwrap_err();
    assert_eq!(error.code, code::INVALID_ARGUMENT);
}
