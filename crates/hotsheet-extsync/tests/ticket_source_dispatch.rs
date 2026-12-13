//! HS2-PJQ0MQ: exercise the first-party plugin executables through their trusted host.

#[path = "../../test-support/stage_bin.rs"]
mod stage_bin;
#[path = "ticket_source_dispatch/upgrade.rs"]
mod upgrade;
#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::ticket_source_mapping::encode_merge_key;
use hotsheet_plugin_host::ticket_source_ticket::decode_ticket;
use hotsheet_plugin_host::{HostConfig, PluginHost, PluginStatus};
use hotsheet_plugin_protocol::ticket_source::{
    ASSIGN_CURRENT_USER_FEATURE, ATTACHMENT_DELETE_IDS_FEATURE, ATTACHMENT_MARKUP_FEATURE,
    ATTACHMENT_READ_FEATURE, ATTACHMENT_UPLOAD_FEATURE, COMPOUND_NOTE_APPEND_FEATURE,
    FIND_TRANSFER_FEATURE, GET_RESOLVED_FEATURE, PURGE_TRASHED_FEATURE, QUERY_PAGE_FEATURE,
    RESOLVE_NATIVE_ID_FEATURE, RESTORE_FEATURE, SUMMARY_FEATURE, UPDATE_TIMING_FEATURE, method,
};
use hotsheet_plugin_protocol::{Transport, code, v1};
use hotsheet_ticketing::checkout_order::MergeKey;

const VERIFY_ID: &str = "hotsheet-verify";
const VERIFY_LOCATOR: &str = "hotsheet://verification";

#[test]
fn hs2_pjq0mq_first_party_sources_serve_json_rpc() {
    read_provider_fixtures(Transport::Json);
}

#[test]
fn hs2_pjq0mq_first_party_sources_serve_framed_protobuf() {
    read_provider_fixtures(Transport::Protobuf);
}

fn read_provider_fixtures(transport: Transport) {
    for (name, native_id) in [("github", "42"), ("gitlab", "42"), ("jira", "SYNTH-42")] {
        let root = tempfile::tempdir().expect("test directory");
        let host = start_trusted(root.path(), name, transport);

        macro_rules! call {
            ($method:ident, $request:expr) => {
                host.call_ticket_source(name, &method::$method, &$request, None)
            };
        }

        let reference = |connection: &str| v1::TicketSourceRef {
            connection_id: connection.into(),
            native_id: native_id.into(),
        };
        let missing = call!(GET, reference(VERIFY_ID)).expect_err("unconfigured");
        assert_eq!(missing.code, code::NOT_FOUND, "{name}");
        let config = v1::TicketSourceConfigureRequest {
            connection_id: VERIFY_ID.into(),
            locator: VERIFY_LOCATOR.into(),
            ..Default::default()
        };
        call!(CONFIGURE, config).expect("configure verification fixture");
        assert!(matches!(
            host.status(name),
            Some(PluginStatus::Running { transport: selected, .. }) if selected == transport
        ));

        let description = call!(
            DESCRIBE,
            v1::TicketSourceDescribeRequest {
                connection_id: VERIFY_ID.into()
            }
        )
        .expect("describe fixture");
        assert_eq!(description.connection_id, VERIFY_ID);
        assert!(!description.query_fields.is_empty(), "{name}");
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == "update"),
            "native title edits are available"
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == UPDATE_TIMING_FEATURE)
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == COMPOUND_NOTE_APPEND_FEATURE)
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == ASSIGN_CURRENT_USER_FEATURE)
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == RESTORE_FEATURE)
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == PURGE_TRASHED_FEATURE)
        );
        for expected in [ATTACHMENT_READ_FEATURE, ATTACHMENT_UPLOAD_FEATURE] {
            assert_eq!(
                description
                    .features
                    .iter()
                    .any(|feature| feature == expected),
                description
                    .features
                    .iter()
                    .any(|feature| feature == "attachments"),
                "{name} advertises {expected} for attachment-capable sources"
            );
        }

        assert_eq!(
            description
                .features
                .iter()
                .any(|feature| feature == ATTACHMENT_DELETE_IDS_FEATURE),
            description
                .features
                .iter()
                .any(|feature| feature == "attachment_delete"),
            "{name} advertises typed deletion validation only when it can delete attachments"
        );

        assert_eq!(
            description
                .features
                .iter()
                .any(|feature| feature == ATTACHMENT_MARKUP_FEATURE),
            description
                .features
                .iter()
                .any(|feature| feature == "attachment_crop"),
            "{name} advertises markup revision diagnostics only when it can crop"
        );

        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == SUMMARY_FEATURE),
            "{name} advertises source-wide summary"
        );
        let summary = call!(
            SUMMARY,
            v1::TicketSourceSummaryRequest {
                connection_id: VERIFY_ID.into(),
                now: "2026-01-02T00:00:00Z".into(),
                day_starts: vec!["2026-01-01T00:00:00Z".into(), "2026-01-02T00:00:00Z".into(),],
            }
        )
        .expect("summarize synthetic source");
        assert_eq!(summary.total, 1, "{name}");
        assert_eq!(summary.open, 1, "{name}");

        let parsed = call!(
            PARSE_NATIVE_ID,
            v1::TicketSourceParseNativeIdRequest {
                connection_id: VERIFY_ID.into(),
                input: native_id.into(),
            }
        )
        .expect("parse fixture ID");
        assert_eq!(parsed, reference(VERIFY_ID));
        let got = call!(GET, parsed).expect("read fixture ticket");
        assert_eq!(got.ticket.as_ref(), Some(&parsed));
        assert_eq!(got.title, "Synthetic ticket");
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == GET_RESOLVED_FEATURE)
        );
        assert_eq!(
            call!(GET_RESOLVED, parsed).expect("read resolved fixture detail"),
            got,
        );
        assert_eq!(
            call!(GET_RESOLVED, reference("unconfigured"))
                .unwrap_err()
                .code,
            code::NOT_FOUND,
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == RESOLVE_NATIVE_ID_FEATURE)
        );
        assert_eq!(
            call!(RESOLVE_NATIVE_ID, parsed).expect("resolve the fixture reference"),
            parsed
        );
        assert_eq!(
            call!(RESOLVE_NATIVE_ID, reference("unconfigured"))
                .unwrap_err()
                .code,
            code::NOT_FOUND,
        );

        let rows = call!(
            QUERY,
            v1::TicketSourceQueryRequest {
                connection_id: VERIFY_ID.into(),
                limit: Some(1),
                ..Default::default()
            }
        )
        .expect("query fixture");
        assert_eq!(rows.tickets.len(), 1);
        assert_eq!(rows.tickets[0].ticket.as_ref(), Some(&parsed));

        let mut collection = host
            .stream_ticket_source(
                name,
                &method::QUERY_STREAM,
                &v1::TicketSourceQueryRequest {
                    connection_id: VERIFY_ID.into(),
                    limit: Some(1),
                    ..Default::default()
                },
                Some(Duration::from_secs(10)),
            )
            .expect("open per-ticket collection stream");
        assert_eq!(
            collection.next().expect("one row").expect("scoped row"),
            rows.tickets[0]
        );
        assert!(collection.next().is_none());
        collection.finish().expect("stream terminal reply");

        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == QUERY_PAGE_FEATURE),
            "{name} advertises its existing cursor-page method"
        );
        assert!(
            description
                .features
                .iter()
                .any(|feature| feature == FIND_TRANSFER_FEATURE),
            "{name} advertises its existing transfer lookup method"
        );
        let page = call!(
            QUERY_PAGE,
            v1::TicketSourceQueryPageRequest {
                connection_id: VERIFY_ID.into(),
                limit: 1,
                ..Default::default()
            }
        )
        .expect("page fixture");
        assert_eq!(page.tickets.len(), 1);
        assert_eq!(page.tickets[0].ticket.as_ref(), Some(&parsed));
        assert_eq!(page.next_cursor, None);

        let merge_row = decode_ticket(VERIFY_ID, got).expect("domain ticket");
        let after = encode_merge_key(&MergeKey::from_ticket(&merge_row)).expect("merge key");
        let next = call!(
            QUERY_AFTER,
            v1::TicketSourceQueryAfterRequest {
                connection_id: VERIFY_ID.into(),
                limit: 1,
                after: Some(after),
                ..Default::default()
            }
        )
        .expect("query past fixture");
        assert!(next.items.is_empty());
        assert!(next.exhausted);

        let malformed = call!(UPDATE, v1::TicketSourceUpdateRequest::default())
            .expect_err("write requires qualified identity");
        assert_eq!(malformed.code, code::INVALID_ARGUMENT);
        let unsupported = call!(
            GROUP_DIRECTORY,
            v1::TicketSourceDescribeRequest {
                connection_id: VERIFY_ID.into(),
            }
        )
        .expect_err("grouped writes are unavailable");
        assert_eq!(unsupported.code, code::UNSUPPORTED);

        let update = v1::TicketSourceUpdateRequest {
            ticket: Some(parsed.clone()),
            now: "2026-01-01T00:02:00Z".into(),
            expected_token: merge_row.concurrency_token,
            title: Some("Edited synthetic ticket".into()),
            ..Default::default()
        };
        let new = call!(UPDATE, update).expect("native provider edit");
        assert_eq!(new.title, "Edited synthetic ticket");
        assert_eq!(call!(GET, parsed).expect("persisted edit").title, new.title);
        let stale = call!(UPDATE, update).expect_err("stale provider token");
        assert_eq!(stale.code, code::CONFLICT);
        assert!(stale.stale);
        let stale_token = update.expected_token.clone();
        let timed_request = v1::TicketSourceUpdateRequest {
            expected_token: new.concurrency_token,
            title: Some("Timed synthetic edit".into()),
            ..update
        };
        let timed = call!(UPDATE_TIMED, timed_request).expect("timed provider edit");
        let ticket = timed.ticket.expect("qualified updated ticket");
        assert_eq!(ticket.ticket.as_ref(), Some(&parsed));
        assert_eq!(ticket.title, "Timed synthetic edit");
        let timing = timed.timing.expect("provider measurements");
        assert!(timing.remote_read_nanos > 0);
        assert!(timing.remote_write_nanos > 0);
        assert_eq!(timing.queue_wait_nanos, 0);
        let stale = call!(
            UPDATE_TIMED,
            v1::TicketSourceUpdateRequest {
                expected_token: stale_token,
                ..timed_request
            }
        )
        .expect_err("stale timed update");
        assert_eq!(stale.code, code::CONFLICT);
        assert!(stale.stale);
        let phase = call!(
            UPDATE,
            v1::TicketSourceUpdateRequest {
                ticket: Some(parsed.clone()),
                started_phase: Some(v1::TicketSourceStringChange {
                    change: Some(v1::ticket_source_string_change::Change::Set(
                        "working".into()
                    )),
                }),
                ..Default::default()
            }
        )
        .expect_err("provider does not support started-phase writes");
        assert_eq!(phase.code, code::UNSUPPORTED);
        assert_eq!(phase.capability, "started_phase");

        let oversized = call!(
            BEGIN_ATTACHMENT_UPLOAD,
            v1::TicketSourceBeginAttachmentUploadRequest {
                ticket: Some(parsed.clone()),
                attachment: Some(v1::TicketSourceAttachment {
                    id: "synthetic-upload".into(),
                    filename: "fixture.bin".into(),
                    ..Default::default()
                }),
                size_bytes: 100 * 1024 * 1024 + 1,
            }
        )
        .expect_err("refuse an oversized declaration before staging");
        assert_eq!(oversized.code, code::INVALID_ARGUMENT);
        let upload = call!(
            BEGIN_ATTACHMENT_UPLOAD,
            v1::TicketSourceBeginAttachmentUploadRequest {
                ticket: Some(parsed.clone()),
                attachment: Some(v1::TicketSourceAttachment {
                    id: "synthetic-upload".into(),
                    filename: "fixture.bin".into(),
                    ..Default::default()
                }),
                size_bytes: 4,
            }
        )
        .expect("stage upload");
        let bad_offset = call!(
            UPLOAD_CHUNK,
            v1::TicketSourceUploadChunkRequest {
                upload: Some(upload.clone()),
                chunk: Some(v1::TicketSourceChunk {
                    offset: 7,
                    data: vec![1, 2]
                }),
            }
        )
        .expect_err("invalid file offset");
        assert_eq!(bad_offset.code, code::INVALID_ARGUMENT);
        call!(
            UPLOAD_CHUNK,
            v1::TicketSourceUploadChunkRequest {
                upload: Some(upload.clone()),
                chunk: Some(v1::TicketSourceChunk {
                    offset: 0,
                    data: vec![1, 2]
                }),
            }
        )
        .expect("stage first bytes");
        let incomplete = call!(COMMIT_ATTACHMENT_UPLOAD, upload).expect_err("incomplete file");
        assert_eq!(incomplete.code, code::INVALID_ARGUMENT);
        let closed = call!(COMMIT_ATTACHMENT_UPLOAD, upload).expect_err("discarded file");
        assert_eq!(closed.code, code::NOT_FOUND);

        let unrelated = call!(GET, reference("another-connection")).expect_err("wrong scope");
        assert_eq!(unrelated.code, code::NOT_FOUND);

        // A rejected replacement must leave the existing configuration intact.
        let mut invalid = config.clone();
        invalid
            .credentials
            .insert("credential".into(), "synthetic-never-echo".into());
        let refused = call!(CONFIGURE, invalid).expect_err("fixture refuses credential");
        assert_eq!(refused.code, code::INVALID_ARGUMENT);
        assert!(!refused.to_string().contains("synthetic-never-echo"));
        assert_eq!(
            call!(GET, parsed)
                .expect("existing binding survives")
                .ticket,
            Some(parsed)
        );
        call!(CONFIGURE, config).expect("repeat valid configure");
        host.shutdown_all();
    }
}

#[test]
fn hs2_pjq0mq_live_settings_replace_the_binding_without_network_reads() {
    let root = tempfile::tempdir().expect("test directory");
    let host = start_trusted(root.path(), "github", Transport::Json);
    let id = "read-source";
    let config = |locator: &str| v1::TicketSourceConfigureRequest {
        connection_id: id.into(),
        locator: locator.into(),
        settings: [("api_base".into(), "\"https://fixture.invalid\"".into())].into(),
        credentials: [("credential".into(), "synthetic-accountless-token".into())].into(),
    };
    let parse = |input: &str| {
        host.call_ticket_source(
            "github",
            &method::PARSE_NATIVE_ID,
            &v1::TicketSourceParseNativeIdRequest {
                connection_id: id.into(),
                input: input.into(),
            },
            None,
        )
    };
    let configure = |request: &v1::TicketSourceConfigureRequest| {
        host.call_ticket_source("github", &method::CONFIGURE, request, None)
    };
    configure(&config("one/project")).expect("first source");
    assert_eq!(
        parse("one/project#42").expect("parse first").native_id,
        "42"
    );
    configure(&config("two/project")).expect("replace source");
    assert_eq!(
        parse("one/project#42").expect_err("stale locator").code,
        code::INVALID_ARGUMENT
    );
    assert_eq!(
        parse("two/project#7").expect("parse replacement").native_id,
        "7"
    );

    let mut bad = config("three/project");
    bad.settings
        .insert("api_base".into(), "synthetic-malformed-json-marker".into());
    let error = configure(&bad).expect_err("malformed setting");
    assert_eq!(error.code, code::INVALID_ARGUMENT);
    assert!(
        !error
            .to_string()
            .contains("synthetic-malformed-json-marker")
    );
    assert_eq!(
        parse("two/project#7")
            .expect("prior config persisted")
            .native_id,
        "7"
    );

    let mut missing = config("three/project");
    missing.credentials.clear();
    assert_eq!(
        configure(&missing).expect_err("missing credential").code,
        code::AUTHENTICATION
    );
    host.shutdown_all();
}

fn start_trusted(root: &std::path::Path, name: &str, transport: Transport) -> Arc<PluginHost> {
    let dir = root.join("ticket-sources").join(name);
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).expect("plugin directory");
    let executable = workspace_bin::path(&format!("hs-ticket-source-{name}"));
    let file = executable.file_name().expect("binary file name");
    stage_bin::stage(&executable, &bin.join(file)).expect("copy binary");
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("bundled")
        .join(name)
        .join("manifest.toml");
    std::fs::copy(manifest, dir.join("manifest.toml")).expect("copy bundled manifest");

    let mut config = HostConfig::new(root.join("home"), "hotsheet-test", "0.0.0");
    config.transports = vec![transport];
    config.default_deadline = Duration::from_secs(10);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register plugin");
    host.trust_store()
        .approve(name, &dir)
        .expect("approve plugin");
    host
}
