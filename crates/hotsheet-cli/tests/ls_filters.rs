//! HS2-M0B4W2: the built CLI queries an isolated Git store and its real index.

use assert_cmd::Command;
use hotsheet_model::{
    Attachment, AttachmentActorRole, MediaAnnotation, NoteActor, OnBehalfOf, ReviewKind,
    ReviewRequest, Status, Ticket, Timestamp, Ulid,
};
use hotsheet_ticketing::{FsStore, StoreMetadata};
use predicates::prelude::*;

#[path = "../../test-support/workspace_bin.rs"]
mod workspace_bin;

struct Fixture {
    root: tempfile::TempDir,
    store: FsStore,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let store =
            FsStore::init_git(root.path().join("tickets"), &StoreMetadata::new("LSQ")).unwrap();
        Self { root, store }
    }

    fn ls(&self, args: &[&str]) -> assert_cmd::assert::Assert {
        Command::new(workspace_bin::path("hotsheet-cli"))
            .env("HOTSHEET_HOME", self.root.path().join("machine"))
            .env_remove("HOTSHEET_ACTOR_ROLE")
            .env_remove("HOTSHEET_ACTOR_ID")
            .arg("--test-fixture-credentials")
            .arg("-C")
            .arg(self.store.root())
            .arg("ls")
            .args(args)
            .assert()
    }

    fn slugs(&self, args: &[&str]) -> Vec<String> {
        let output = self.ls(args).success();
        let text = std::str::from_utf8(&output.get_output().stdout).unwrap();
        text.lines()
            .filter_map(|line| {
                line.split_whitespace()
                    .find(|word| word.starts_with("LSQ-"))
            })
            .map(str::to_owned)
            .collect()
    }
}

fn date(month: u8, day: u8) -> Timestamp {
    Timestamp::new(format!("2026-{month:02}-{day:02}T00:00:00Z"))
}

fn dated_ticket(slug: &str, title: &str, day: u8) -> Ticket {
    let mut ticket = Ticket::new(
        Ulid::new(),
        slug,
        title,
        "issue",
        date(1, day),
        date(4, day),
    );
    ticket.status = Status::Verified;
    ticket.completed_at = Some(date(2, day));
    ticket.verified_at = Some(date(3, day));
    ticket
}

fn attachment(filename: &str, annotations: Vec<MediaAnnotation>) -> Attachment {
    Attachment {
        id: Ulid::new(),
        filename: filename.into(),
        created_at: date(1, 1),
        batch_id: None,
        batch_label: None,
        actor: None,
        purpose: None,
        annotations,
        crop: None,
    }
}

#[test]
fn hs2_m0b4w2_ls_filters_lifecycle_dates_review_and_attachment_metadata() {
    let fixture = Fixture::new();
    let mut older = dated_ticket("LSQ-111111", "Earlier", 1);
    let mut matching = dated_ticket("LSQ-222222", "Matched", 2);
    let mut newer = dated_ticket("LSQ-333333", "Later", 3);

    matching.created_by = Some(NoteActor::new(AttachmentActorRole::Ai, None));
    let mut human_request = NoteActor::new(AttachmentActorRole::Ai, None);
    human_request.on_behalf_of = Some(OnBehalfOf::Human);
    newer.created_by = Some(human_request);
    matching.review_requests.push(ReviewRequest {
        who: "reviewer@example.invalid".into(),
        kind: ReviewKind::Review,
        by: Ulid::new(),
        at: date(4, 2),
        requested_by: None,
    });
    matching.attachments = vec![
        attachment(
            "Review.PNG",
            vec![MediaAnnotation {
                id: "region-1".into(),
                x: 10,
                y: 20,
                width: 30,
                height: 40,
                start_ms: None,
                end_ms: None,
                text: "Check this area".into(),
                shape: None,
                intents: Vec::new(),
            }],
        ),
        attachment("Evidence.json", Vec::new()),
    ];
    older.attachments.push(attachment("Other.png", Vec::new()));
    for ticket in [&older, &matching, &newer] {
        fixture.store.write_ticket_committing(ticket).unwrap();
    }

    for (after, before, bound) in [
        (
            "--created-after",
            "--created-before",
            "2026-01-02T00:00:00Z",
        ),
        (
            "--updated-after",
            "--updated-before",
            "2026-04-02T00:00:00Z",
        ),
        (
            "--completed-after",
            "--completed-before",
            "2026-02-02T01:00:00+01:00",
        ),
        (
            "--verified-after",
            "--verified-before",
            "2026-03-02T00:00:00Z",
        ),
    ] {
        assert_eq!(
            fixture.slugs(&[after, bound, before, bound]),
            [matching.slug.as_str()]
        );
    }
    for filter in [
        &["--needs-review"][..],
        &["--is", "needs-review"],
        &["--ai-created"],
        &["--is", "ai-created"],
        &["--has-media-annotation"],
        &["--attachment", "*.png", "--attachment", "evidence.*"],
    ] {
        assert_eq!(
            fixture.slugs(filter),
            [matching.slug.as_str()],
            "{filter:?}"
        );
    }
    assert_eq!(
        fixture.slugs(&["--has-attachment", "--sort", "title"]),
        [older.slug.as_str(), matching.slug.as_str()]
    );
    assert!(fixture.slugs(&["--attachment", "*.svg"]).is_empty());
}

#[test]
fn hs2_m0b4w2_ls_filters_claims_collections_and_pages_in_descending_order() {
    let fixture = Fixture::new();
    let mut archived = dated_ticket("LSQ-111111", "Alpha", 1);
    archived.status = Status::Archive;
    let mut claimed = dated_ticket("LSQ-222222", "Beta", 2);
    claimed.status = Status::Started;
    claimed.completed_at = None;
    claimed.verified_at = None;
    claimed.claimed_by = Some("fixture-worker".into());
    claimed.claim_lease_expires_at = Some(Timestamp::new("2099-01-01T00:00:00Z"));
    let tied = dated_ticket("LSQ-333333", "Beta", 2);
    for ticket in [&archived, &claimed, &tied] {
        fixture.store.write_ticket_committing(ticket).unwrap();
    }

    assert_eq!(fixture.slugs(&["--claimed"]), [claimed.slug.as_str()]);
    assert_eq!(
        fixture.slugs(&["--unclaimed", "--sort", "title"]),
        [archived.slug.as_str(), tied.slug.as_str()]
    );
    fixture.ls(&["--claimed", "--unclaimed"]).failure();
    assert_eq!(
        fixture.slugs(&["--collection", "archive"]),
        [archived.slug.as_str()]
    );
    fixture
        .ls(&["--collection", "other"])
        .failure()
        .stderr(predicate::str::contains("invalid collection 'other'"));

    let sorted = fixture.slugs(&["--sort", "title", "--desc"]);
    assert_eq!(sorted.len(), 3);
    assert!(sorted[..2].contains(&claimed.slug) && sorted[..2].contains(&tied.slug));
    assert_eq!(sorted[2], archived.slug);

    let first = fixture.slugs(&["--sort", "title", "--desc", "--limit", "1"]);
    assert_eq!(first, sorted[..1]);
    assert_eq!(
        fixture.slugs(&["--sort", "title", "--desc", "--page-after", &first[0]]),
        sorted[1..]
    );
}
