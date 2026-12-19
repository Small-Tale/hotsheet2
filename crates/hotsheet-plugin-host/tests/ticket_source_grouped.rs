//! HS2-9953F3: grouped and atomic ticket-source mutations through a real plugin process
//! (`hs-plugin-diagnostics --ticket-source-probe`) over both transports. A source that
//! advertises `groups` and `not_working_report` gets its group directory, group
//! rewrites and atomic Not Working reports forwarded with its own native ids; one that
//! does not is refused before the plugin is called.

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hotsheet_model::{AttachmentPurpose, Status, Timestamp, Ulid, group_value_key};
use hotsheet_plugin_host::{HostConfig, PluginHost, PluginStatus, RuntimeTicketProvider};
use hotsheet_plugin_protocol::{Transport, v1};
use hotsheet_ticketing::groups::provider::{self as provider_groups, ProviderGroupError};
use hotsheet_ticketing::groups::{GroupDirectory, GroupError};
use hotsheet_ticketing::{
    NotWorkingReport, ProviderCapabilities, ProviderDescriptor, ProviderError, ProviderEvidence,
    TicketProvider,
};

const ID: &str = "diag";
const GROUPED: &str = "synthetic-grouped-source";
const PLAIN: &str = "synthetic-plain-source";
const GROUP_A: &str = "7K3M9P2QXA";
const GROUP_B: &str = "8R4N0S3TYB";

fn host(root: &Path, transport: Transport) -> Arc<PluginHost> {
    let plugins = root.join("plugins");
    let dir = plugins.join(ID);
    std::fs::create_dir_all(dir.join("bin")).expect("plugin dir");
    let exe = workspace_bin::path("hs-plugin-diagnostics");
    let target = dir.join("bin").join(exe.file_name().expect("exe name"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&exe, &target).expect("link plugin binary");
    #[cfg(not(unix))]
    std::fs::copy(&exe, &target).expect("copy plugin binary");
    std::fs::write(
        dir.join("manifest.toml"),
        format!(
            "id = \"{ID}\"\ndisplay_name = \"Diagnostics\"\nversion = \"1.0.0\"\nprotocol = {{ min = 1, max = 1 }}\ncapabilities = [\"ticket_source\"]\n\n[executable]\nprogram = \"bin/{}\"\nargs = [\"--ticket-source-probe\"]\n",
            target.file_name().expect("name").to_string_lossy()
        ),
    )
    .expect("manifest");
    let home = root.join("home");
    std::fs::create_dir_all(&home).expect("home");
    let mut config = HostConfig::new(home, "hotsheet-test", "0.0.0");
    config.transports = vec![transport];
    config.handshake_timeout = Duration::from_secs(10);
    config.default_deadline = Duration::from_secs(10);
    config.shutdown_grace = Duration::from_secs(2);
    config.backoff_initial = Duration::from_millis(100);
    config.backoff_max = Duration::from_millis(400);
    let host = PluginHost::new(config);
    host.register(&dir).expect("register source");
    host.trust_store()
        .approve(ID, &dir)
        .expect("approve source");
    host
}

fn open(host: &Arc<PluginHost>, connection_id: &str) -> RuntimeTicketProvider {
    RuntimeTicketProvider::open(
        host.clone(),
        ID.to_string(),
        Arc::new(v1::TicketSourceConfigureRequest {
            connection_id: connection_id.into(),
            locator: "synthetic-project".into(),
            ..Default::default()
        }),
        ProviderDescriptor {
            connection_id: connection_id.into(),
            provider: "synthetic".into(),
            display_name: "Synthetic source".into(),
            locator: "synthetic-project".into(),
            default: false,
            color: None,
            unverified_recovery: false,
            identity_review_required: false,
            identity_mismatch: false,
            store_unavailable: false,
            ticket_prefix: None,
            capabilities: ProviderCapabilities::git(),
        },
    )
    .expect("open runtime provider")
}

fn evidence(filename: &str, bytes: Vec<u8>) -> ProviderEvidence {
    ProviderEvidence {
        id: Ulid::new(),
        filename: filename.into(),
        created_at: Timestamp::new("2026-12-19T00:00:00Z"),
        bytes,
    }
}

fn report(note_id: Ulid, evidence: Vec<ProviderEvidence>) -> NotWorkingReport {
    NotWorkingReport {
        expected_token: None,
        note: Some((note_id, "Still fails on the synthetic path".into())),
        evidence,
    }
}

fn unsupported(error: ProviderError, expected: &str) {
    match error {
        ProviderError::Unsupported { capability, .. } => assert_eq!(capability, expected),
        other => panic!("expected unsupported {expected}, got {other:?}"),
    }
}

fn member_ids(directory: &GroupDirectory) -> Vec<(&str, &str, bool)> {
    directory
        .members()
        .iter()
        .map(|member| (member.id.as_str(), member.value.as_str(), member.live))
        .collect()
}

fn snapshot(provider: &RuntimeTicketProvider, native_id: &str) -> serde_json::Value {
    serde_json::to_value(provider.get(native_id).expect("read ticket")).expect("ticket JSON")
}

#[test]
fn hs2_9953f3_unadvertised_grouped_and_atomic_writes_are_refused_before_the_plugin() {
    for transport in [Transport::Json, Transport::Protobuf] {
        let root = tempfile::tempdir().expect("isolated root");
        let host = host(root.path(), transport);
        let plain = open(&host, PLAIN);
        let capabilities = plain.descriptor().capabilities;
        assert!(!capabilities.groups && !capabilities.not_working_report);
        assert!(!capabilities.atomic_batch, "no method batches writes");

        unsupported(plain.group_directory().unwrap_err(), "groups");
        unsupported(
            plain
                .set_group_of_members(&GroupDirectory::default(), "x", None, "Ungroup tickets")
                .unwrap_err(),
            "groups",
        );
        match provider_groups::ungroup(&plain, GROUP_A).unwrap_err() {
            ProviderGroupError::Provider(error) => unsupported(error, "groups"),
            other => panic!("expected the provider refusal, got {other:?}"),
        }
        let before = snapshot(&plain, "42");
        unsupported(
            plain
                .report_not_working(
                    "42",
                    Timestamp::new("2026-12-19T00:00:01Z"),
                    report(Ulid::new(), vec![evidence("trace.txt", vec![1, 2, 3])]),
                )
                .unwrap_err(),
            "not_working_report",
        );
        assert_eq!(snapshot(&plain, "42"), before);
        assert_eq!(
            plain.get("grouped-calls").unwrap().title,
            "calls 0",
            "{transport:?}: no grouped call reached the plugin"
        );
    }
}

#[test]
fn hs2_9953f3_advertised_group_writes_keep_qualified_native_ids() {
    for transport in [Transport::Json, Transport::Protobuf] {
        let root = tempfile::tempdir().expect("isolated root");
        let host = host(root.path(), transport);
        let source = open(&host, GROUPED);
        assert!(source.descriptor().capabilities.groups);

        let directory = source.group_directory().expect("group directory");
        assert_eq!(
            member_ids(&directory),
            vec![
                ("42", GROUP_A, true),
                ("43", GROUP_A, false),
                ("44", GROUP_B, true),
                ("PROJ-7", GROUP_A, true),
            ],
            "{transport:?}: provider native ids survive unchanged"
        );
        let listed = provider_groups::list(&source).expect("list groups");
        assert_eq!(
            listed
                .iter()
                .map(|group| (group.id.as_str(), group.count))
                .collect::<Vec<_>>(),
            vec![(GROUP_A, 2), (GROUP_B, 1)]
        );

        // A reply may only name members of the rewritten group on this connection.
        let key_a = group_value_key(GROUP_A);
        let outside = source
            .set_group_of_members(
                &directory,
                &key_a,
                Some(GROUP_B),
                "synthetic-outside-member",
            )
            .unwrap_err();
        assert!(
            outside.to_string().contains("outside the group"),
            "{outside}"
        );
        let foreign = source
            .set_group_of_members(
                &directory,
                &key_a,
                Some(GROUP_B),
                "synthetic-other-connection",
            )
            .unwrap_err();
        assert!(
            foreign.to_string().contains("connection scope"),
            "{foreign}"
        );
        // A write that fails part-way leaves every member where it was.
        let partial = source
            .set_group_of_members(
                &directory,
                &key_a,
                Some(GROUP_B),
                "synthetic-partial-failure",
            )
            .unwrap_err();
        assert!(
            matches!(partial, ProviderError::Conflict { .. }),
            "{partial:?}"
        );
        assert_eq!(source.group_directory().unwrap(), directory);

        let (into, write) = provider_groups::merge(&source, GROUP_A, GROUP_B).expect("merge");
        assert_eq!(into.summary.id, GROUP_B);
        assert_eq!(write.updated, 2, "two live members moved");
        assert!(
            write.tickets.is_empty(),
            "no Markdown store ticket was written"
        );
        assert_eq!(
            write
                .provider_tickets
                .iter()
                .map(|ticket| (ticket.qualified_id.as_str(), ticket.group.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                ("synthetic-grouped-source:42", Some(GROUP_B)),
                ("synthetic-grouped-source:43", Some(GROUP_B)),
                ("synthetic-grouped-source:PROJ-7", Some(GROUP_B)),
            ]
        );
        assert_eq!(
            source.get("PROJ-7").unwrap().group.as_deref(),
            Some(GROUP_B)
        );
        match provider_groups::merge(&source, GROUP_B, GROUP_B).unwrap_err() {
            ProviderGroupError::Group(GroupError::InvalidMerge(_)) => {}
            other => panic!("expected a self-merge refusal, got {other:?}"),
        }
        match provider_groups::refuse_rename(&source, GROUP_B).unwrap_err() {
            ProviderGroupError::Group(GroupError::RegistryRequired(_)) => {}
            other => panic!("expected a registry refusal, got {other:?}"),
        }

        let ungrouped = provider_groups::ungroup(&source, GROUP_B).expect("ungroup");
        assert_eq!(ungrouped.updated, 3);
        assert!(
            ungrouped
                .provider_tickets
                .iter()
                .all(|ticket| ticket.group.is_none())
        );
        assert!(source.group_directory().unwrap().members().is_empty());
        assert!(provider_groups::list(&source).unwrap().is_empty());
    }
}

#[test]
fn hs2_9953f3_not_working_report_stages_evidence_atomically_across_retry_and_restart() {
    for transport in [Transport::Json, Transport::Protobuf] {
        let root = tempfile::tempdir().expect("isolated root");
        let host = host(root.path(), transport);
        let source = open(&host, GROUPED);
        assert!(source.descriptor().capabilities.not_working_report);
        let now = Timestamp::new("2026-12-19T00:00:02Z");

        // The plugin refuses after every upload was staged: nothing is reopened.
        let before = snapshot(&source, "PROJ-7");
        let rejected = source
            .report_not_working(
                "PROJ-7",
                now.clone(),
                report(
                    Ulid::new(),
                    vec![
                        evidence("ok.txt", vec![5; 10]),
                        evidence("synthetic-rejected.png", vec![6; 10]),
                    ],
                ),
            )
            .unwrap_err();
        assert!(rejected.to_string().contains("rejected"), "{rejected}");
        assert_eq!(snapshot(&source, "PROJ-7"), before);
        // A stale token is refused the same way.
        let stale = source
            .report_not_working(
                "PROJ-7",
                now.clone(),
                NotWorkingReport {
                    expected_token: Some("an-older-token".into()),
                    ..report(Ulid::new(), vec![evidence("ok.txt", vec![5; 10])])
                },
            )
            .unwrap_err();
        assert!(matches!(stale, ProviderError::Conflict { .. }), "{stale:?}");
        assert_eq!(snapshot(&source, "PROJ-7"), before);

        // A complete report crosses the chunk boundary and keeps the qualified id.
        let note_id = Ulid::new();
        let large = vec![7; 1024 * 1024 + 17];
        let items = vec![
            evidence("large.bin", large.clone()),
            evidence("log.txt", vec![1, 2]),
        ];
        let ids: Vec<String> = items.iter().map(|item| item.id.to_string()).collect();
        let reported = source
            .report_not_working("PROJ-7", now.clone(), report(note_id, items))
            .expect("atomic report");
        assert_eq!(reported.qualified_id, "synthetic-grouped-source:PROJ-7");
        assert_eq!(reported.status, Status::NotStarted);
        assert_eq!(reported.notes.len(), 1);
        assert_eq!(reported.notes[0].id, note_id.to_string());
        assert_eq!(
            reported
                .attachments
                .iter()
                .map(|attachment| (attachment.id.clone(), attachment.purpose))
                .collect::<Vec<_>>(),
            ids.iter()
                .map(|id| (id.clone(), Some(AttachmentPurpose::ProblemEvidence)))
                .collect::<Vec<_>>()
        );
        assert_eq!(source.attachment_bytes("PROJ-7", &ids[0]).unwrap(), large);

        // A retried report with the same note id is applied at most once.
        let retried = source
            .report_not_working(
                "PROJ-7",
                now.clone(),
                report(note_id, vec![evidence("log.txt", vec![1, 2])]),
            )
            .expect("idempotent retry");
        assert_eq!(retried.notes.len(), 1);
        assert_eq!(retried.attachments.len(), 2);

        // The process exits while staging: nothing was reported, and a retry restages
        // every item on the replacement process and reports once.
        let note_id = Ulid::new();
        let crashed = source.report_not_working(
            "44",
            now.clone(),
            report(note_id, vec![evidence("synthetic-crash.png", vec![9; 4])]),
        );
        assert!(
            crashed.is_err(),
            "{transport:?}: the staging process exited"
        );
        assert!(
            host.wait_for_status(ID, Duration::from_secs(20), |status| {
                *status == PluginStatus::Stopped
            }),
            "the crash backoff ends"
        );
        let after_restart = snapshot(&source, "44");
        assert_eq!(after_restart["notes"], serde_json::json!([]));
        let restaged = source
            .report_not_working(
                "44",
                now,
                report(note_id, vec![evidence("screen.png", vec![3; 4])]),
            )
            .expect("report after restart");
        assert_eq!(restaged.notes.len(), 1);
        assert_eq!(restaged.attachments.len(), 1);
        assert_eq!(restaged.attachments[0].filename, "screen.png");
    }
}
