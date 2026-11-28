use std::io::Cursor;

use hotsheet_plugin_protocol::ticket_source::{decode_configure, method};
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
                method: method::CONFIGURE.into(),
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
        assert_eq!(method, method::CONFIGURE);
        let decoded = decode_configure(&payload).unwrap();
        assert!(decoded == request);
        assert!(!format!("{decoded:?}").contains(synthetic_credential));
    }

    let malformed = Payload::Json(json!({"credentials": synthetic_credential}));
    let error = decode_configure(&malformed).unwrap_err();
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
