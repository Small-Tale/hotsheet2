use std::io::Cursor;

use hotsheet_plugin_protocol::ticket_source::method;
use hotsheet_plugin_protocol::wire::{MessageReader, write_message};
use hotsheet_plugin_protocol::{Message, Payload, Transport, code, v1};
use serde_json::json;

const TRANSPORTS: [Transport; 2] = [Transport::Json, Transport::Protobuf];

#[test]
fn hs2_5p32mr_configure_round_trips_and_redacts_credentials() {
    let synthetic_credential = "example-credential";
    let request = v1::TicketSourceConfigureRequest {
        connection_id: "tracker-2".into(),
        locator: "example.invalid/projects/synthetic".into(),
        settings: [("mode".into(), "project".into())].into(),
        credentials: [("token".into(), synthetic_credential.into())].into(),
    };
    for transport in TRANSPORTS {
        let mut frame = Vec::new();
        write_message(
            &mut frame,
            transport,
            &Message::Request {
                id: 8,
                method: method::CONFIGURE.name().into(),
                payload: Payload::encode(transport, &request),
                deadline_ms: 0,
            },
        )
        .unwrap();
        let mut reader = MessageReader::new(Cursor::new(frame), transport);
        let Some(Message::Request {
            method, payload, ..
        }) = reader.read().unwrap()
        else {
            panic!("expected a configure request");
        };
        assert_eq!(method, method::CONFIGURE.name());
        let decoded = method::CONFIGURE.decode_request(&payload).unwrap();
        assert!(decoded == request);
        assert!(!format!("{decoded:?}").contains(synthetic_credential));
    }

    let malformed = Payload::Json(json!({"credentials": synthetic_credential}));
    let error = method::CONFIGURE.decode_request(&malformed).unwrap_err();
    assert_eq!(error.code, code::INVALID_ARGUMENT);
    assert!(!error.message.contains(synthetic_credential));
}

#[test]
fn hs2_5p32mr_watch_preserves_opaque_cursors_and_connection_scoped_ids() {
    for transport in TRANSPORTS {
        for cursor in [None, Some(String::new()), Some("opaque:007+%/=".into())] {
            let request = v1::TicketSourceWatchRequest {
                connection_id: "tracker-2".into(),
                cursor,
            };
            let decoded = Payload::encode(transport, &request)
                .decode::<v1::TicketSourceWatchRequest>()
                .unwrap();
            assert_eq!(decoded, request);
        }

        let event = v1::TicketSourceChange {
            ticket: Some(v1::TicketSourceRef {
                connection_id: "tracker-2".into(),
                native_id: "007".into(),
            }),
            kind: v1::TicketSourceChangeKind::Delete as i32,
            cursor: "opaque:008+%/=".into(),
        };
        let decoded = Payload::encode(transport, &event)
            .decode::<v1::TicketSourceChange>()
            .unwrap();
        assert_eq!(decoded, event);
    }
}

#[test]
fn hs2_5p32mr_attachment_stream_preserves_offset_and_binary_data() {
    let chunk = v1::TicketSourceChunk {
        offset: 16 * 1024 * 1024,
        data: vec![0, 1, 127, 128, 255],
    };
    for transport in TRANSPORTS {
        let mut frame = Vec::new();
        write_message(
            &mut frame,
            transport,
            &Message::StreamItem {
                id: 12,
                payload: Payload::encode(transport, &chunk),
            },
        )
        .unwrap();
        let mut reader = MessageReader::new(Cursor::new(frame), transport);
        let Some(Message::StreamItem { id, payload }) = reader.read().unwrap() else {
            panic!("expected an attachment chunk");
        };
        assert_eq!(id, 12);
        assert_eq!(payload.decode::<v1::TicketSourceChunk>().unwrap(), chunk);
    }
}

#[test]
fn hs2_5p32mr_query_preserves_false_limits_and_opaque_sort_position() {
    let request = v1::TicketSourceQueryAfterRequest {
        connection_id: "tracker-2".into(),
        filters: Some(v1::TicketSourceFilters {
            closed: Some(false),
            has_attachment: Some(true),
            max_confidence: Some(0),
            ..Default::default()
        }),
        after: Some(v1::TicketSourceMergeKey {
            ticket: Some(v1::TicketSourceRef {
                connection_id: "tracker-1".into(),
                native_id: "007".into(),
            }),
            confidence_rank: 255,
            ..Default::default()
        }),
        resume: Some("cursor:0007".into()),
        limit: 30,
    };
    for transport in TRANSPORTS {
        let payload = Payload::encode(transport, &request);
        assert_eq!(
            method::QUERY_AFTER.decode_request(&payload).unwrap(),
            request
        );
    }
    let Payload::Json(json) = Payload::encode(Transport::Json, &request) else {
        panic!("expected JSON");
    };
    assert_eq!(json["filters"]["closed"], false);
    assert_eq!(json["filters"]["maxConfidence"], 0);
    assert_eq!(json["after"]["ticket"]["nativeId"], "007");
}

#[test]
fn hs2_5p32mr_update_preserves_unchanged_clear_and_explicit_empty_fields() {
    use v1::ticket_source_string_change::Change;

    let request = v1::TicketSourceUpdateRequest {
        expected_token: Some("W/\"etag:0007\"".into()),
        up_next: Some(false),
        title: Some(String::new()),
        tags: Some(v1::TicketSourceStrings { values: vec![] }),
        group: Some(v1::TicketSourceStringChange {
            change: Some(Change::Clear(v1::Empty {})),
        }),
        blocked_reason: Some(v1::TicketSourceStringChange {
            change: Some(Change::Set(String::new())),
        }),
        ..Default::default()
    };
    for transport in TRANSPORTS {
        let payload = Payload::encode(transport, &request);
        assert_eq!(method::UPDATE.decode_request(&payload).unwrap(), request);
    }
    let Payload::Json(json) = Payload::encode(Transport::Json, &request) else {
        panic!("expected JSON");
    };
    assert_eq!(json["group"], json!({"clear": {}}));
    assert_eq!(json["blockedReason"], json!({"set": ""}));
    assert_eq!(json["tags"], json!({}));
    assert!(json.get("category").is_none());
}

#[test]
fn hs2_5p32mr_auth_and_webhook_payloads_keep_bytes_and_redact_diagnostics() {
    use v1::ticket_source_complete_auth_response::State;

    let marker = "example-private-auth-data";
    let auth = v1::TicketSourceCompleteAuthResponse {
        state: Some(State::Authorized(v1::TicketSourceAuthCredentials {
            values: [("token".into(), marker.into())].into(),
        })),
    };
    let webhook = v1::TicketSourceWebhookRequest {
        connection_id: "tracker-2".into(),
        headers: vec![
            v1::TicketSourceHeader {
                name: "x-signature".into(),
                value: marker.as_bytes().to_vec(),
            },
            v1::TicketSourceHeader {
                name: "x-signature".into(),
                value: vec![0xff, 0x80],
            },
        ],
        body: [b"{\"synthetic\":".as_slice(), marker.as_bytes(), b"}"].concat(),
    };
    for transport in TRANSPORTS {
        let decoded = method::COMPLETE_AUTH
            .decode_reply(&Payload::encode(transport, &auth))
            .unwrap();
        assert_eq!(decoded, auth);
        assert!(!format!("{decoded:?}").contains(marker));

        let decoded = method::HANDLE_WEBHOOK
            .decode_request(&Payload::encode(transport, &webhook))
            .unwrap();
        assert_eq!(decoded, webhook);
        assert_eq!(format!("{decoded:?}"), "TicketSourceWebhookRequest { .. }");
    }

    let malformed = Payload::Json(json!({"authorized": {"values": marker}}));
    let error = method::COMPLETE_AUTH.decode_reply(&malformed).unwrap_err();
    assert_eq!(error.code, code::INVALID_ARGUMENT);
    assert!(!error.message.contains(marker));
}

#[test]
fn hs2_5p32mr_upload_keeps_polyline_arrows_and_open_freehand_shapes() {
    use v1::ticket_source_annotation::Shape;

    let point = |x, y| v1::TicketSourcePoint { x, y };
    let request = v1::TicketSourceBeginAttachmentUploadRequest {
        size_bytes: 107,
        attachment: Some(v1::TicketSourceAttachment {
            id: "synthetic-attachment".into(),
            annotations: vec![
                v1::TicketSourceAnnotation {
                    id: "synthetic-arrow".into(),
                    shape: Some(Shape::Arrow(v1::TicketSourceArrow {
                        points: vec![point(1, 1), point(7, 11), point(13, 3)],
                        end_head: Some("closed".into()),
                        ..Default::default()
                    })),
                    ..Default::default()
                },
                v1::TicketSourceAnnotation {
                    id: "synthetic-freehand".into(),
                    shape: Some(Shape::Freehand(v1::TicketSourceFreehand {
                        points: vec![point(7, 2), point(3, 7)],
                        closed: Some(false),
                    })),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }),
        ..Default::default()
    };
    for transport in TRANSPORTS {
        let payload = Payload::encode(transport, &request);
        assert_eq!(
            method::BEGIN_ATTACHMENT_UPLOAD
                .decode_request(&payload)
                .unwrap(),
            request
        );
    }
}
