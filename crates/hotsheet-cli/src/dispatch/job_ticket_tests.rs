use super::*;
use hotsheet_model::{NoteKind, Ticket, Timestamp};
use hotsheet_ticketing::{FsStore, NewTicket, StoreMetadata, ops};

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

struct Fixture {
    root: tempfile::TempDir,
    stores: Vec<FsStore>,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let stores: Vec<_> = (0..2)
            .map(|i| {
                FsStore::init_git(
                    root.path().join(format!("store-{i}")),
                    &StoreMetadata::new("HS"),
                )
                .unwrap()
            })
            .collect();
        CheckoutRegistry::new(root.path().join("checkouts.json"))
            .register(
                &project,
                Some("project"),
                None,
                stores.iter().map(|s| s.root().to_owned()).collect(),
            )
            .unwrap();
        Self { root, stores }
    }

    fn ticket(&self, source: usize, text: &str) -> Ticket {
        let store = &self.stores[source];
        let now = Timestamp::from_datetime(time::OffsetDateTime::now_utc());
        let mut ticket = ops::create(
            store,
            Ulid::new(),
            "HS",
            now.clone(),
            NewTicket {
                title: "Synthetic CI waiter".into(),
                ..NewTicket::default()
            },
        )
        .unwrap();
        ticket.status = Status::Started;
        ticket.started_phase = Some(StartedPhase::FinalTesting);
        store.write_ticket(&ticket).unwrap();
        ops::add_note(
            store,
            &ticket.id,
            Ulid::new(),
            now,
            NoteKind::Regular,
            text.into(),
        )
        .unwrap();
        store.read_ticket(&ticket.id).unwrap()
    }

    fn find(&self) -> Vec<Candidate> {
        candidates(self.root.path(), "project", SHA).unwrap()
    }
}

#[test]
fn hs2_yrgd70_discovers_qualified_matches_across_sources_and_reconciles_edits() {
    let f = Fixture::new();
    assert!(f.find().is_empty());
    let first = f.ticket(0, &format!("CI gate commit: {SHA}"));
    let found = f.find();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].native_id, first.id.to_string());
    assert_eq!(
        found[0].connection_id,
        hotsheet_ticketing::checkouts::TicketSource::git(f.stores[0].root()).connection_id
    );
    let mut second = f.ticket(1, &format!("CI gate commit: {}", SHA.to_uppercase()));
    assert_eq!(f.find().len(), 2);
    second.status = Status::Completed;
    f.stores[1].write_ticket(&second).unwrap();
    assert_eq!(f.find().len(), 1);
    second.status = Status::Started;
    f.stores[1].write_ticket(&second).unwrap();
    assert_eq!(f.find().len(), 2);
}

#[test]
fn hs2_yrgd70_ignores_old_quoted_malformed_and_wrong_phase_markers() {
    let f = Fixture::new();
    for text in [
        format!("CI gate commit: {SHA}\nCI gate commit: {OTHER}"),
        format!("> CI gate commit: {SHA}"),
        format!("CI gate commit: {SHA} extra"),
        format!("A reference to {SHA}"),
    ] {
        f.ticket(0, &text);
    }
    let mut ticket = f.ticket(0, &format!("CI gate commit: {SHA}"));
    ticket.started_phase = Some(StartedPhase::Working);
    f.stores[0].write_ticket(&ticket).unwrap();
    assert!(f.find().is_empty());
    ticket.started_phase = Some(StartedPhase::FinalTesting);
    f.stores[0].write_ticket(&ticket).unwrap();
    assert_eq!(f.find()[0].native_id, ticket.id.to_string());
}

#[test]
fn hs2_yrgd70_unregistered_checkout_is_empty_but_invalid_registry_is_an_error() {
    let root = tempfile::tempdir().unwrap();
    assert!(candidates(root.path(), "missing", SHA).unwrap().is_empty());
    std::fs::write(root.path().join("checkouts.json"), "invalid").unwrap();
    assert!(candidates(root.path(), "missing", SHA).is_err());
}

#[test]
fn hs2_yrgd70_missing_linked_source_is_not_silently_treated_as_no_match() {
    let f = Fixture::new();
    std::fs::rename(f.stores[0].root(), f.root.path().join("moved")).unwrap();
    assert!(candidates(f.root.path(), "project", SHA).is_err());
}
