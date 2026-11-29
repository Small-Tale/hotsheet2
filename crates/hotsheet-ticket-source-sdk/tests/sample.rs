//! The SDK's real sample child speaks both transports with scoped, typed replies.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::sync::Arc;
use std::time::Duration;

use hotsheet_plugin_host::{HostConfig, PluginHost};
use hotsheet_ticket_source_sdk::{Transport, code, method, v1};

#[test]
fn hs2_0m14ys_sample_scopes_requests_and_resumes_in_both_transports() {
    for transport in [Transport::Json, Transport::Protobuf] {
        let root = tempfile::tempdir().expect("isolated host");
        let package = root.path().join("example-ticket-source");
        std::fs::create_dir(&package).expect("create package");
        std::fs::write(
            package.join("manifest.toml"),
            include_str!("../example/manifest.toml"),
        )
        .expect("write manifest");
        let binary = workspace_bin::path("hs-example-ticket-source");
        std::fs::copy(
            &binary,
            package.join(binary.file_name().expect("binary name")),
        )
        .expect("copy binary");
        let mut config = HostConfig::new(root.path().join("home"), "sdk-test", "1");
        config.transports = vec![transport];
        let host = PluginHost::new(config);
        let id = host.register(&package).expect("registered package");
        assert!(
            host.start(&id).is_err(),
            "a package must be approved before the handshake"
        );
        host.trust_store()
            .approve(&id, &package)
            .expect("approve test fixture");
        assert_eq!(host.start(&id).expect("handshake"), transport);

        let malformed = host
            .call::<_, v1::Empty>(
                &id,
                method::CONFIGURE.name(),
                &v1::CountRequest { count: 4 },
                None,
            )
            .expect_err("wrong request shape");
        assert_eq!(malformed.code, code::INVALID_ARGUMENT);
        let unconfigured = host
            .call_ticket_source(
                &id,
                &method::DESCRIBE,
                &v1::TicketSourceDescribeRequest {
                    connection_id: "another-connection".to_owned(),
                },
                None,
            )
            .expect_err("unknown connection");
        assert_eq!(unconfigured.code, code::NOT_FOUND);
        let configuration = Arc::new(v1::TicketSourceConfigureRequest {
            connection_id: "sample-connection".to_owned(),
            locator: "memory://sample".to_owned(),
            ..Default::default()
        });
        let session = host
            .configure_ticket_source(&id, configuration.clone())
            .expect("configure");
        host.configure_ticket_source(&id, configuration)
            .expect("repeat configuration");
        assert_eq!(
            session
                .call(
                    &method::DESCRIBE,
                    &v1::TicketSourceDescribeRequest {
                        connection_id: session.connection_id().to_owned(),
                    },
                    None
                )
                .expect("describe")
                .features,
            vec![
                "watch",
                hotsheet_plugin_protocol::ticket_source::QUERY_AFTER_FEATURE
            ]
        );
        let tickets = session
            .call(
                &method::QUERY,
                &v1::TicketSourceQueryRequest {
                    connection_id: session.connection_id().to_owned(),
                    ..Default::default()
                },
                None,
            )
            .expect("query")
            .tickets;
        let [ticket] = tickets.as_slice() else {
            panic!("sample should contain one ticket")
        };
        let reference = ticket.ticket.as_ref().expect("scoped ticket");
        assert_eq!(reference.connection_id, session.connection_id());
        assert_eq!(reference.native_id, "SAMPLE-1");
        assert_eq!(
            session.call(&method::GET, reference, None).expect("get"),
            *ticket
        );
        let mut page = v1::TicketSourceQueryAfterRequest {
            connection_id: session.connection_id().to_owned(),
            limit: 1,
            ..Default::default()
        };
        let first = session
            .call(&method::QUERY_AFTER, &page, None)
            .expect("keyset page");
        assert!(first.exhausted);
        assert_eq!(first.items[0].ticket.as_ref(), Some(ticket));
        page.after = Some(v1::TicketSourceMergeKey {
            ticket: Some(reference.clone()),
            ..Default::default()
        });
        let resumed = session
            .call(&method::QUERY_AFTER, &page, None)
            .expect("keyset resume");
        assert!(resumed.exhausted);
        assert!(
            resumed.items.is_empty(),
            "resuming at the only row must not repeat it"
        );
        let summary = session
            .call(
                &method::SUMMARY,
                &v1::TicketSourceSummaryRequest {
                    connection_id: session.connection_id().to_owned(),
                    day_starts: vec!["2026-01-01T00:00:00Z".into(), "2026-01-02T00:00:00Z".into()],
                    ..Default::default()
                },
                None,
            )
            .expect("summary");
        assert_eq!(summary.total, 1);
        assert_eq!(summary.completion_trend, vec![0]);
        let unsupported = session
            .call(
                &method::DELETE_NOTE,
                &v1::TicketSourceNoteRequest {
                    ticket: Some(reference.clone()),
                    ..Default::default()
                },
                None,
            )
            .expect_err("sample is read-only");
        assert_eq!(unsupported.code, code::UNSUPPORTED);

        let mut watch = v1::TicketSourceWatchRequest {
            connection_id: session.connection_id().to_owned(),
            cursor: None,
        };
        let mut stream = session
            .stream(&method::WATCH, &watch, Some(Duration::from_secs(2)))
            .expect("watch start");
        let change = stream.next().expect("fixture event").expect("valid event");
        assert_eq!(change.ticket.as_ref(), Some(reference));
        assert!(stream.next().is_none());
        stream.finish().expect("successful end");
        watch.cursor = Some(change.cursor);
        let mut resumed = session
            .stream(&method::WATCH, &watch, Some(Duration::from_secs(2)))
            .expect("watch resume");
        assert!(
            resumed.next().is_none(),
            "resuming must not repeat the fixture event"
        );
        resumed.finish().expect("successful end");
        host.shutdown_all();
    }
}
