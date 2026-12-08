use std::time::Duration;

use hotsheet_model::{AttachmentActorRole, NoteActor, Priority, StartedPhase, Status, Timestamp};
use hotsheet_plugin_host::ticket_source_mapping::{
    decode_mutation_timing, decode_query, decode_update, encode_mutation_timing, encode_query,
    encode_update,
};
use hotsheet_plugin_protocol::{Payload, Transport, code, ticket_source::method, v1};
use hotsheet_ticketing::provider::ProviderMutationTiming;
use hotsheet_ticketing::{ProviderPatch, SortKey, TicketCollection};

const TRANSPORTS: [Transport; 2] = [Transport::Json, Transport::Protobuf];

#[test]
fn hs2_5p32mr_mutation_timing_preserves_all_provider_phases_in_both_transports() {
    let timing = ProviderMutationTiming {
        remote_read: Duration::from_nanos(9_007_199_254_740_993),
        token_check: Duration::from_nanos(7),
        remote_write: Duration::from_millis(13),
        acknowledgement: Duration::from_micros(523),
        queue_wait: Duration::ZERO,
    };
    let encoded = encode_mutation_timing(timing);
    for transport in TRANSPORTS {
        let payload = Payload::encode(transport, &encoded);
        let decoded = payload.decode::<v1::TicketSourceMutationTiming>().unwrap();
        assert_eq!(decode_mutation_timing(decoded), timing);
    }
}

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
            milestone_ids: Some(v1::TicketSourceStrings {
                values: vec!["7K3M9P2QXA".into()],
            }),
            has_milestone: Some(false),
            due_before: Some("2026-06-30".into()),
            due_milestone_ids: vec!["4N8R2T6VWX".into()],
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
        assert_eq!(query.milestone_ids, Some(vec!["7K3M9P2QXA".to_string()]));
        assert_eq!(query.has_milestone, Some(false));
        assert_eq!(query.due_before.as_deref(), Some("2026-06-30"));
        assert_eq!(query.due_milestone_ids, vec!["4N8R2T6VWX".to_string()]);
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
        milestone: Some(Some("7K3M9P2QXA".into())),
        due_on: Some(None),
        actor: Some(NoteActor {
            role: AttachmentActorRole::Ai,
            id: Some("synthetic-actor".into()),
            on_behalf_of: None,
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

#[test]
fn hs2_5p32mr_ticket_projection_preserves_external_markers_and_media() {
    use hotsheet_plugin_host::ticket_source_ticket::{decode_ticket, encode_ticket};
    use v1::ticket_source_annotation::Shape;

    let id = v1::TicketSourceRef {
        connection_id: "source-a".into(),
        native_id: "007".into(),
    };
    let point = |x, y| v1::TicketSourcePoint { x, y };
    let bounds = v1::TicketSourceRectangle {
        x: 1,
        y: 1,
        width: 20,
        height: 10,
    };
    let response = v1::TicketSourceTicket {
        ticket: Some(id.clone()),
        native_url: Some("https://example.invalid/issues/007".into()),
        concurrency_token: Some("W/\"synthetic-007\"".into()),
        slug: "SYN-7".into(),
        title: "Synthetic ticket".into(),
        details: "Synthetic details".into(),
        category: "bug".into(),
        priority: "default".into(),
        status: "started".into(),
        latest_confidence: Some(0),
        transfer_operation_id: Some("opaque:operation".into()),
        transferred_from: Some("historic unqualified provenance".into()),
        claim_started_at: Some("2026-05-01T04:00:01Z".into()),
        source_schema: Some(2),
        milestone: Some("7K3M9P2QXA".into()),
        due_on: Some("2026-06-30".into()),
        notes: vec![v1::TicketSourceNote {
            id: "synthetic-note".into(),
            kind: "feedback_needed".into(),
            confidence: Some(0),
            kind_explicit: true,
            text: "Synthetic note".into(),
            actor: Some(v1::TicketSourceActor {
                role: "ai".into(),
                id: Some("synthetic-agent".into()),
                display_name: None,
                on_behalf_of: None,
            }),
            ..Default::default()
        }],
        attachments: vec![v1::TicketSourceAttachment {
            id: "synthetic-file".into(),
            filename: "synthetic.png".into(),
            purpose: Some("correctness_evidence".into()),
            actor: Some(v1::TicketSourceActor {
                role: "human".into(),
                id: Some("synthetic-reviewer".into()),
                display_name: Some("Synthetic reviewer".into()),
                on_behalf_of: None,
            }),
            annotations: vec![
                v1::TicketSourceAnnotation {
                    id: "synthetic-arrow".into(),
                    bounds: Some(bounds),
                    shape: Some(Shape::Arrow(v1::TicketSourceArrow {
                        start_head: Some("none".into()),
                        end_head: Some("closed".into()),
                        points: vec![point(1, 1), point(8, 9), point(14, 2)],
                    })),
                    ..Default::default()
                },
                v1::TicketSourceAnnotation {
                    id: "synthetic-freehand".into(),
                    bounds: Some(bounds),
                    shape: Some(Shape::Freehand(v1::TicketSourceFreehand {
                        points: vec![point(5, 7), point(8, 9)],
                        closed: Some(false),
                    })),
                    ..Default::default()
                },
            ],
            crop: Some(bounds),
            revision: Some("opaque:revision:5".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    for transport in TRANSPORTS {
        let reply = Payload::encode(transport, &response);
        let ticket =
            decode_ticket(&id.connection_id, method::GET.decode_reply(&reply).unwrap()).unwrap();
        assert_eq!(ticket.qualified_id, "source-a:007");
        assert_eq!(
            ticket.transferred_from.as_deref(),
            Some("historic unqualified provenance")
        );
        assert_eq!(ticket.milestone.as_deref(), Some("7K3M9P2QXA"));
        assert_eq!(ticket.due_on.as_deref(), Some("2026-06-30"));
        assert!(ticket.pending_operation_ids.is_empty());
        assert!(ticket.auto_context.is_empty());
        assert_eq!(encode_ticket(ticket).unwrap(), response);
    }
    let error = decode_ticket("another-source", response).unwrap_err();
    assert_eq!(error.code, code::INVALID_ARGUMENT);
}

#[test]
fn hs2_5p32mr_provider_mutation_inputs_keep_idempotency_and_note_presence() {
    use hotsheet_model::NoteKind;
    use hotsheet_plugin_host::ticket_source_mapping::{
        decode_add_note, decode_create, decode_edit_note,
    };
    use v1::ticket_source_confidence_change::Change as ConfidenceChange;
    use v1::ticket_source_string_change::Change;

    let generated_id = "01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let mutation = v1::TicketSourceMutation {
        now: "2026-04-28T16:00:00+08:00".into(),
        generated_id: generated_id.into(),
    };
    let create = v1::TicketSourceCreateRequest {
        connection_id: "target-connection".into(),
        mutation: Some(mutation.clone()),
        title: "Synthetic transfer".into(),
        priority: "default".into(),
        status: "started".into(),
        transfer: Some(v1::TicketSourceTransfer {
            operation_id: "transfer-007".into(),
            source: Some(v1::TicketSourceRef {
                connection_id: "source-connection".into(),
                native_id: "001".into(),
            }),
        }),
        milestone: Some("7K3M9P2QXA".into()),
        due_on: Some("2026-06-30".into()),
        ..Default::default()
    };
    let append = v1::TicketSourceAddNoteRequest {
        mutation: Some(mutation),
        kind: "regular".into(),
        kind_explicit: true,
        summary: Some(String::new()),
        confidence: Some(0),
        human_edited: true,
        response_to: Some("synthetic-feedback-1".into()),
        text: "Synthetic note".into(),
        ..Default::default()
    };
    let edit = v1::TicketSourceEditNoteRequest {
        summary: Some(v1::TicketSourceStringChange {
            change: Some(Change::Set(String::new())),
        }),
        confidence: Some(v1::TicketSourceConfidenceChange {
            change: Some(ConfidenceChange::Clear(v1::Empty {})),
        }),
        response_to: Some(v1::TicketSourceStringChange {
            change: Some(Change::Clear(v1::Empty {})),
        }),
        allow_feedback_prompt_edit: true,
        ..Default::default()
    };
    for transport in TRANSPORTS {
        let (context, draft) = decode_create(
            method::CREATE
                .decode_request(&Payload::encode(transport, &create))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(context.generated_id.to_string(), generated_id);
        let provenance = draft.transfer.unwrap();
        assert_eq!(provenance.operation_id, "transfer-007");
        assert_eq!(provenance.source.qualified(), "source-connection:001");
        assert_eq!(draft.milestone.as_deref(), Some("7K3M9P2QXA"));
        assert_eq!(draft.due_on.as_deref(), Some("2026-06-30"));

        let (context, kind, note, text) = decode_add_note(
            method::ADD_NOTE
                .decode_request(&Payload::encode(transport, &append))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(context.generated_id.to_string(), generated_id);
        assert_eq!(kind, NoteKind::Regular);
        assert_eq!(text, "Synthetic note");
        assert!(note.kind_explicit && note.human_edited);
        assert_eq!(note.summary, Some(String::new()));
        assert_eq!(note.confidence.unwrap().get(), 0);
        assert_eq!(note.response_to.as_deref(), Some("synthetic-feedback-1"));

        let edited = decode_edit_note(
            method::EDIT_NOTE
                .decode_request(&Payload::encode(transport, &edit))
                .unwrap(),
        )
        .unwrap();
        assert_eq!(edited.text, None);
        assert_eq!(edited.summary, Some(Some(String::new())));
        assert_eq!(edited.confidence, Some(None));
        assert_eq!(edited.response_to, Some(None));
        assert!(edited.allow_feedback_prompt_edit);
    }
}

/// HS2-F8SSG1: milestone filters keep presence across both transports. An absent list
/// leaves milestones unfiltered, while a present empty list matches nothing; patches
/// keep set, clear and leave distinct for both fields.
#[test]
fn hs2_f8ssg1_milestone_filters_and_changes_keep_presence() {
    use hotsheet_ticketing::TicketQuery;

    for milestone_ids in [None, Some(vec![]), Some(vec!["7K3M9P2QXA".to_string()])] {
        let query = TicketQuery {
            milestone_ids: milestone_ids.clone(),
            ..Default::default()
        };
        let request = encode_query("synthetic-connection", &query).unwrap();
        for transport in TRANSPORTS {
            let wire = Payload::encode(transport, &request);
            let decoded = decode_query(method::QUERY.decode_request(&wire).unwrap()).unwrap();
            assert_eq!(decoded.milestone_ids, milestone_ids);
            assert_eq!(decoded.has_milestone, None);
            assert_eq!(decoded.due_before, None);
            assert!(decoded.due_milestone_ids.is_empty());
        }
    }

    let ticket = v1::TicketSourceRef {
        connection_id: "synthetic-connection".into(),
        native_id: "007".into(),
    };
    let now = Timestamp::new("2026-04-28T16:00:00Z");
    for (milestone, due_on) in [
        (None, None),
        (Some(None), Some(Some("2026-06-30".to_string()))),
        (Some(Some("7K3M9P2QXA".to_string())), Some(None)),
    ] {
        let patch = ProviderPatch {
            milestone,
            due_on,
            ..Default::default()
        };
        let request = encode_update(ticket.clone(), &now, &patch).unwrap();
        for transport in TRANSPORTS {
            let wire = Payload::encode(transport, &request);
            let (_, _, decoded) =
                decode_update(method::UPDATE.decode_request(&wire).unwrap()).unwrap();
            assert_eq!(decoded, patch);
        }
    }
}

/// HS2-F8SSG1: a summary carries its remote-host activity count in both transports.
#[test]
fn hs2_f8ssg1_summary_carries_remote_activity() {
    for transport in TRANSPORTS {
        let summary = v1::TicketSourceSummary {
            active: 4,
            remote_active: 3,
            ..Default::default()
        };
        let decoded = Payload::encode(transport, &summary)
            .decode::<v1::TicketSourceSummary>()
            .unwrap();
        assert_eq!((decoded.active, decoded.remote_active), (4, 3));
    }
}

#[test]
fn hs2_bzq5v6_plugin_creator_carries_ai_for_human_and_refuses_it_off_ai() {
    use hotsheet_plugin_host::ticket_source_ticket::{decode_ticket, encode_ticket};

    let ticket = |role: &str, on_behalf_of: Option<&str>| v1::TicketSourceTicket {
        ticket: Some(v1::TicketSourceRef {
            connection_id: "source-a".into(),
            native_id: "008".into(),
        }),
        slug: "SYN-8".into(),
        title: "Synthetic requested ticket".into(),
        category: "task".into(),
        priority: "default".into(),
        status: "not_started".into(),
        created_at: "2026-05-01T04:00:00Z".into(),
        updated_at: "2026-05-01T04:00:00Z".into(),
        created_by: Some(v1::TicketSourceActor {
            role: role.into(),
            id: Some("synthetic-agent".into()),
            display_name: None,
            on_behalf_of: on_behalf_of.map(str::to_owned),
        }),
        ..Default::default()
    };
    let decoded = decode_ticket("source-a", ticket("ai", Some("human"))).unwrap();
    let creator = decoded.created_by.clone().unwrap();
    assert!(creator.ai_for_human(), "{creator:?}");
    let encoded = encode_ticket(decoded).unwrap();
    assert_eq!(
        encoded.created_by.unwrap().on_behalf_of.as_deref(),
        Some("human")
    );
    // An older plugin that never sets the field keeps an ordinary AI creator.
    let plain = decode_ticket("source-a", ticket("ai", None)).unwrap();
    assert!(plain.created_by.unwrap().ai_initiated());
    for (role, principal) in [("human", "human"), ("system", "human"), ("ai", "team")] {
        assert!(
            decode_ticket("source-a", ticket(role, Some(principal))).is_err(),
            "{role} {principal}"
        );
    }
}
