#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;
use assert_cmd::Command;
use hotsheet_model::{AiFeedbackRating, AttachmentActorRole, NoteActor, Timestamp, Ulid};
use hotsheet_ticketing::{
    FsStore, ProviderConfigRegistry, ProviderConnection, StoreMetadata, git_connection_id, ops,
};

#[test]
fn headless_feedback_review_is_private_opt_in_and_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("home");
    let root = temp.path().join("tickets");
    let store = FsStore::init_git(&root, &StoreMetadata::new("HS")).unwrap();
    let id = Ulid::new();
    ops::create(
        &store,
        id,
        "HS",
        Timestamp::new("2026-10-01T00:00:00Z"),
        ops::NewTicket::default(),
    )
    .unwrap();
    ops::rate_ai_content(
        &store,
        &id,
        Timestamp::new("2026-10-02T00:00:00Z"),
        "activity:run-1",
        Some(AiFeedbackRating::NotHelpful),
        Some("Keep status popup anchored beside trigger".into()),
        Some(NoteActor {
            role: AttachmentActorRole::Human,
            id: Some("reviewer-1".into()),
            on_behalf_of: None,
        }),
    )
    .unwrap();
    ops::rate_ai_content(
        &store,
        &id,
        Timestamp::new("2026-10-03T00:00:00Z"),
        "activity:run-1",
        Some(AiFeedbackRating::NotHelpful),
        Some("Status menu should stay anchored next to badge".into()),
        Some(NoteActor {
            role: AttachmentActorRole::Human,
            id: Some("reviewer-2".into()),
            on_behalf_of: None,
        }),
    )
    .unwrap();
    ops::rate_ai_content(
        &store,
        &id,
        Timestamp::new("2026-10-04T00:00:00Z"),
        "activity:run-1",
        Some(AiFeedbackRating::Helpful),
        Some("Explain the reason for contact: Jane Doe using client_secret=shh-123456".into()),
        Some(NoteActor {
            role: AttachmentActorRole::Human,
            id: Some("reviewer-3".into()),
            on_behalf_of: None,
        }),
    )
    .unwrap();
    let connection = git_connection_id(&store);
    let run = |args: &[&str]| {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", &home)
            .args(["-C", root.to_str().unwrap()])
            .args(args)
            .output()
            .unwrap()
    };

    let first = run(&["feedback-synthesis", "prepare", "--connection", &connection]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let output = String::from_utf8(first.stdout).unwrap();
    assert!(output.contains("Review draft:"));
    let path = output.trim().strip_prefix("Review draft: ").unwrap();
    assert!(!std::path::Path::new(path).starts_with(&root));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(std::path::Path::new(path).parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let draft = std::fs::read_to_string(path).unwrap();
    assert!(draft.contains("Explain the reason") || draft.contains("explain the reason"));
    assert!(draft.contains("Related formulations:"));
    assert!(draft.contains("2 distinct notes (0 helpful, 2 not helpful)"));
    assert!(!draft.contains("Jane Doe"));
    assert!(!draft.contains("shh-123456"));
    assert!(draft.contains("below the independent-example threshold"));

    let review_dir = std::path::Path::new(path).parent().unwrap();
    let pending = review_dir.join("pending.json");
    let reviewed = review_dir.join("reviewed.json");
    let pending_before = std::fs::read(&pending).unwrap();
    assert!(!reviewed.exists());

    // HS2-A679CP: a human still needs to acknowledge the draft explicitly.
    let unreviewed = run(&["feedback-synthesis", "accept", "--actor-role", "human"]);
    assert!(!unreviewed.status.success());
    assert!(unreviewed.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&unreviewed.stderr)
            .contains("review the draft, then pass --reviewed to accept its source cursor")
    );
    assert_eq!(std::fs::read(path).unwrap(), draft.as_bytes());
    assert_eq!(std::fs::read(&pending).unwrap(), pending_before);
    assert!(!reviewed.exists());

    assert!(
        run(&[
            "feedback-synthesis",
            "accept",
            "--reviewed",
            "--actor-role",
            "ai"
        ])
        .status
        .code()
            != Some(0)
    );
    let accepted = run(&[
        "feedback-synthesis",
        "accept",
        "--reviewed",
        "--actor-role",
        "human",
    ]);
    assert!(
        accepted.status.success(),
        "{}",
        String::from_utf8_lossy(&accepted.stderr)
    );
    let rerun = run(&["feedback-synthesis", "prepare", "--connection", &connection]);
    assert!(rerun.status.success());
    assert!(String::from_utf8_lossy(&rerun.stdout).contains("No new AI feedback"));
    let unavailable = run(&["feedback-synthesis", "prepare", "--connection", "unknown"]);
    assert!(!unavailable.status.success());
    assert!(
        String::from_utf8_lossy(&unavailable.stderr)
            .contains("no selected provider could supply AI feedback")
    );
    assert!(String::from_utf8_lossy(&unavailable.stderr).contains("unknown"));
    // HS2-1M8E9D: this machine's copy, which the CLI reads.
    ProviderConfigRegistry::for_store_in(&home, &root)
        .unwrap()
        .save(&[ProviderConnection {
            id: "github-test".into(),
            provider: "github".into(),
            locator: "owner/repository".into(),
            name: None,
            default: false,
            settings: serde_json::json!({}),
            disabled: false,
        }])
        .unwrap();
    let unsupported = run(&[
        "feedback-synthesis",
        "prepare",
        "--connection",
        "github-test",
    ]);
    assert!(!unsupported.status.success());
    assert!(
        String::from_utf8_lossy(&unsupported.stderr)
            .contains("does not support AI feedback retrieval")
    );
    assert!(!root.join("draft.md").exists());
}
