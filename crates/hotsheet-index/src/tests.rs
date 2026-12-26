use std::collections::HashSet;

use hotsheet_model::{Priority, StartedPhase, Status, Timestamp, Ulid};
use hotsheet_ticketing::{
    FsStore, NewTicket, StoreMetadata, TicketCollection, TicketPatch, TicketQuery, ops,
};

use super::*;

fn ulid(s: &str) -> Ulid {
    Ulid::from_string(s).unwrap()
}

/// A store with three tickets + a rebuilt index over it.
fn seeded() -> (tempfile::TempDir, FsStore, Index) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");

    ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        "HS",
        now.clone(),
        NewTicket {
            title: "Dashboard flicker".into(),
            category: "bug".into(),
            priority: Priority::High,
            tags: vec!["ui".into()],
            up_next: true,
            ..Default::default()
        },
    )
    .unwrap();
    ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
        "HS",
        now.clone(),
        NewTicket {
            title: "API pagination".into(),
            category: "feature".into(),
            tags: vec!["api".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let c = ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
        "HS",
        now.clone(),
        NewTicket {
            title: "Old thing".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();
    ops::update(
        &store,
        &c.id,
        now,
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();

    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    (dir, store, index)
}

fn index_ids(rows: &[TicketRow]) -> HashSet<String> {
    rows.iter().map(|r| r.id.clone()).collect()
}
fn ops_ids(store: &FsStore, q: &TicketQuery) -> HashSet<String> {
    ops::query(store, q)
        .unwrap()
        .into_iter()
        .map(|t| t.id.to_string())
        .collect()
}

#[test]
fn rebuild_indexes_every_ticket() {
    let (_d, _s, ix) = seeded();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 3);
}

#[test]
fn started_phase_survives_index_rebuild_and_matches_file_scan() {
    let (_dir, store, index) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    ops::update(
        &store,
        &id,
        Timestamp::new("2026-08-19T00:01:00Z"),
        TicketPatch {
            status: Some(Status::Started),
            started_phase: Some(Some(StartedPhase::FinalTesting)),
            ..Default::default()
        },
    )
    .unwrap();
    index.rebuild_from_store(&store).unwrap();
    let indexed = index.query(&TicketQuery::default()).unwrap();
    let scan: Vec<_> = ops::query(&store, &TicketQuery::default())
        .unwrap()
        .iter()
        .map(TicketRow::from)
        .collect();
    let indexed_phase = indexed.iter().find(|row| row.id == id.to_string()).unwrap();
    let scanned_phase = scan.iter().find(|row| row.id == id.to_string()).unwrap();
    assert_eq!(
        indexed_phase.started_phase.as_deref(),
        Some("final_testing")
    );
    assert_eq!(indexed_phase.started_phase, scanned_phase.started_phase);
}

fn phase_step(store: &FsStore, index: &Index, id: &str, at: &str, patch: TicketPatch) {
    let ticket = ops::update(store, &ulid(id), Timestamp::new(at), patch).unwrap();
    index.upsert(&ticket, "unused", at).unwrap();
}

fn phase(phase: StartedPhase) -> TicketPatch {
    TicketPatch {
        status: Some(Status::Started),
        started_phase: Some(Some(phase)),
        ..Default::default()
    }
}

#[test]
fn typical_testing_durations_follow_upserts_deletes_and_rebuilds() {
    let (_dir, store, index) = seeded();
    let typical = || {
        index
            .typical_phase_durations(hotsheet_ticketing::phase_report::PHASES)
            .unwrap()
    };
    let ids = ["01ARZ3NDEKTSV4RRFFQ69G5FB0", "01ARZ3NDEKTSV4RRFFQ69G5FB1"];
    // Two closed final-testing spans (4m, 8m): below the three-span threshold.
    for (id, end) in ids
        .iter()
        .zip(["2026-08-19T01:04:00Z", "2026-08-19T01:08:00Z"])
    {
        phase_step(
            &store,
            &index,
            id,
            "2026-08-19T01:00:00Z",
            phase(StartedPhase::FinalTesting),
        );
        phase_step(&store, &index, id, end, phase(StartedPhase::Working));
    }
    assert!(typical().is_empty());
    // A third span (6m) re-entering on the first ticket reaches the threshold: median 6m.
    phase_step(
        &store,
        &index,
        ids[0],
        "2026-08-19T02:00:00Z",
        phase(StartedPhase::FinalTesting),
    );
    let open = index.query(&TicketQuery::default()).unwrap();
    let row = open.iter().find(|row| row.id == ids[0]).unwrap();
    assert_eq!(
        row.started_phase_since.as_deref(),
        Some("2026-08-19T02:00:00Z")
    );
    assert!(typical().is_empty(), "open span excluded");
    phase_step(
        &store,
        &index,
        ids[0],
        "2026-08-19T02:06:00Z",
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    );
    let before_rebuild = typical();
    assert_eq!(
        before_rebuild.get(&StartedPhase::FinalTesting),
        Some(&360_000)
    );
    assert_eq!(before_rebuild.get(&StartedPhase::InitialTesting), None);
    // Rebuild derives the same spans from the files.
    index.rebuild_from_store(&store).unwrap();
    assert_eq!(typical(), before_rebuild);
    // Removing a ticket drops its spans below the threshold again.
    index.delete(&ulid(ids[1])).unwrap();
    assert!(typical().is_empty());
}

#[test]
fn completed_phase_totals_exclude_unhealthy_sources_and_restore_with_repair() {
    let (_dir, store, index) = seeded();
    let id = "01ARZ3NDEKTSV4RRFFQ69G5FB0";
    for (at, current_phase) in [
        ("2026-08-19T01:00:00Z", StartedPhase::Working),
        ("2026-08-19T01:03:00Z", StartedPhase::Planning),
        ("2026-08-19T01:04:00Z", StartedPhase::Working),
        ("2026-08-19T01:06:00Z", StartedPhase::FinalTesting),
    ] {
        phase_step(&store, &index, id, at, phase(current_phase));
    }
    let sample = || {
        index
            .completed_phase_durations(StartedPhase::Working)
            .unwrap()
    };
    assert!(
        sample().is_empty(),
        "open ticket with closed spans is ineligible"
    );
    phase_step(
        &store,
        &index,
        id,
        "2026-08-19T01:07:00Z",
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    );
    assert_eq!(sample(), vec![300_000], "repeat spans form one sample");
    let mut ticket = store.read_ticket(&ulid(id)).unwrap();
    let completed = ticket.completed_at.clone();
    ticket.status = Status::Verified;
    store.write_ticket(&ticket).unwrap();
    index.reconcile(&store).unwrap();
    assert_eq!(sample(), vec![300_000]);
    ticket.status = Status::Archive;
    ticket.completed_at = Some(Timestamp::new("legacy missing completion"));
    store.write_ticket(&ticket).unwrap();
    index.reconcile(&store).unwrap();
    assert!(sample().is_empty());
    ticket.completed_at = completed;
    let path = store.write_ticket(&ticket).unwrap();
    index.rebuild_from_store(&store).unwrap();
    assert_eq!(sample(), vec![300_000]);

    let healthy_bytes = std::fs::read(&path).unwrap();
    std::fs::write(&path, "unparseable synthetic ticket").unwrap();
    index.reconcile(&store).unwrap();
    assert!(sample().is_empty());
    assert!(
        index
            .query(&TicketQuery::default())
            .unwrap()
            .iter()
            .any(|row| row.id == id)
    );
    std::fs::write(&path, healthy_bytes).unwrap();
    index.reconcile(&store).unwrap();
    assert_eq!(sample(), vec![300_000]);
}

#[test]
fn ticket_count_tracks_every_indexed_row_through_upsert_delete_and_rebuild() {
    let (_d, store, ix) = seeded();
    // Completed tickets count too: the count mirrors the full store walk.
    assert_eq!(ix.ticket_count().unwrap(), 3);
    let first = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    ix.delete(&first).unwrap();
    assert_eq!(ix.ticket_count().unwrap(), 2);
    // Deleting an absent row is a no-op; a rebuild restores the file-backed population.
    ix.delete(&first).unwrap();
    assert_eq!(ix.ticket_count().unwrap(), 2);
    ix.rebuild_from_store(&store).unwrap();
    assert_eq!(ix.ticket_count().unwrap(), 3);
    // An empty index counts zero.
    let other = Index::open_in_memory("s2").unwrap();
    assert_eq!(other.ticket_count().unwrap(), 0);
}

#[test]
fn reopened_ticket_projects_cleared_lifecycle_timestamps() {
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2");
    let reopened = ops::update(
        &store,
        &id,
        Timestamp::new("2026-08-19T02:00:00Z"),
        TicketPatch {
            status: Some(Status::NotStarted),
            ..Default::default()
        },
    )
    .unwrap();
    ix.upsert(&reopened, "reopened.md", "reopened").unwrap();

    let rows = ix
        .query(&TicketQuery {
            status: Some(Status::NotStarted),
            ..Default::default()
        })
        .unwrap();
    let row = rows.iter().find(|row| row.id == id.to_string()).unwrap();
    assert_eq!(row.completed_at, None);
    assert_eq!(row.verified_at, None);
}

#[test]
fn summary_aggregates_navigation_counts_without_loading_rows() {
    let (_d, _s, ix) = seeded();
    let summary = ix
        .summary(
            "2026-08-19T12:00:00Z",
            &[
                "2026-08-18T00:00:00Z".into(),
                "2026-08-19T00:00:00Z".into(),
                "2026-08-20T00:00:00Z".into(),
            ],
        )
        .unwrap();
    assert_eq!(summary.total, 3);
    assert_eq!(summary.queued, 3);
    assert_eq!(summary.backlog, 0);
    assert_eq!(summary.archive, 0);
    assert_eq!(summary.open, 2);
    assert_eq!(summary.up_next, 1);
    assert_eq!(summary.active, 0);
    assert_eq!(summary.started, 0);
    assert_eq!(summary.verified, 0);
    assert_eq!(summary.completed_today, 1);
    assert_eq!(summary.completion_trend, vec![0, 1]);
}

#[test]
fn duplicate_backlinks_follow_retarget_reopen_delete_and_refill() {
    let (_dir, store, ix) = seeded();
    let target = "01ARZ3NDEKTSV4RRFFQ69G5FB1";
    let qualified = format!("@project/source:{target}");
    let other = format!("@other/source:{target}");
    let mut ticket = store
        .read_ticket(&ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"))
        .unwrap();
    let save = |ticket: &Ticket| ix.upsert(ticket, "ticket.md", "hash").unwrap();
    assert!(
        ix.duplicate_backlinks(&qualified, target)
            .unwrap()
            .is_empty()
    );
    ticket.close_reason = Some(hotsheet_model::CloseReason::Duplicate);
    ticket.duplicate_of = Some(qualified.clone());
    save(&ticket);
    save(&ticket);
    assert_eq!(ix.duplicate_backlinks(&qualified, target).unwrap().len(), 1);
    assert!(ix.duplicate_backlinks(&other, target).unwrap().is_empty());
    ticket.duplicate_of = Some(other.clone());
    ticket.title = "Retargeted and renamed".into();
    save(&ticket);
    assert!(
        ix.duplicate_backlinks(&qualified, target)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        ix.duplicate_backlinks(&other, target).unwrap()[0].title,
        ticket.title
    );
    ticket.duplicate_of = Some(target.into());
    save(&ticket);
    assert_eq!(ix.duplicate_backlinks(&qualified, target).unwrap().len(), 1);
    assert_eq!(ix.duplicate_backlinks(&other, target).unwrap().len(), 1);
    ticket.close_reason = None;
    save(&ticket);
    assert!(
        ix.duplicate_backlinks(&qualified, target)
            .unwrap()
            .is_empty()
    );
    ticket.close_reason = Some(hotsheet_model::CloseReason::Duplicate);
    save(&ticket);
    ix.delete(&ticket.id).unwrap();
    assert!(
        ix.duplicate_backlinks(&qualified, target)
            .unwrap()
            .is_empty()
    );
    save(&ticket);
    assert_eq!(
        ix.duplicate_backlinks(&qualified, target).unwrap()[0].id,
        ticket.id.to_string()
    );

    let plan: String = ix.conn.query_row(
        "EXPLAIN QUERY PLAN SELECT id, slug, title FROM tickets WHERE store_id=?1 AND close_reason='duplicate' AND duplicate_of IN (?2,?3)",
        params![ix.store_id, qualified, target], |row| row.get(3),
    ).unwrap();
    assert!(plan.contains("idx_tickets_duplicate_target"), "{plan}");
}

#[test]
fn duplicate_backlinks_reconcile_external_changes_and_restore_after_schema_upgrade() {
    let (_dir, store, _) = seeded();
    let db_dir = tempfile::tempdir().unwrap();
    let db = db_dir.path().join("backlinks.sqlite");
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let target = "01ARZ3NDEKTSV4RRFFQ69G5FB1";
    let qualified = format!("@project/source:{target}");
    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert!(
        ix.duplicate_backlinks(&qualified, target)
            .unwrap()
            .is_empty()
    );
    ops::close(
        &store,
        &id,
        Timestamp::new("2026-09-22T00:00:00Z"),
        hotsheet_model::CloseReason::Duplicate,
        Some(qualified.clone()),
    )
    .unwrap();
    ix.reconcile(&store).unwrap();
    assert_eq!(ix.duplicate_backlinks(&qualified, target).unwrap().len(), 1);
    ix.conn
        .execute(
            "UPDATE index_meta SET value='14' WHERE key='schema_version'",
            [],
        )
        .unwrap();
    drop(ix);
    let restored = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(
        restored
            .duplicate_backlinks(&qualified, target)
            .unwrap()
            .len(),
        1
    );
    std::fs::remove_file(store.ticket_path(&id)).unwrap();
    restored.reconcile(&store).unwrap();
    assert!(
        restored
            .duplicate_backlinks(&qualified, target)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn trash_is_counted_and_queried_separately_from_archive() {
    let (_d, store, _) = seeded();
    let now = Timestamp::new("2026-08-20T00:00:00Z");
    for (id, status) in [
        ("01ARZ3NDEKTSV4RRFFQ69G5FB0", Status::Archive),
        ("01ARZ3NDEKTSV4RRFFQ69G5FB1", Status::Deleted),
        ("01ARZ3NDEKTSV4RRFFQ69G5FB2", Status::Moved),
    ] {
        ops::update(
            &store,
            &ulid(id),
            now.clone(),
            TicketPatch {
                status: Some(status),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let ix = Index::open_in_memory("s1").unwrap();
    ix.rebuild_from_store(&store).unwrap();

    let summary = ix.summary(now.as_str(), &[]).unwrap();
    assert_eq!(
        (
            summary.total,
            summary.queued,
            summary.archive,
            summary.trash
        ),
        (2, 0, 2, 1)
    );
    for (collection, expected) in [
        (
            TicketCollection::Archive,
            HashSet::from([
                "01ARZ3NDEKTSV4RRFFQ69G5FB0".to_string(),
                "01ARZ3NDEKTSV4RRFFQ69G5FB2".to_string(),
            ]),
        ),
        (
            TicketCollection::Trash,
            HashSet::from(["01ARZ3NDEKTSV4RRFFQ69G5FB1".to_string()]),
        ),
        // All Tickets search: every collection except Trash, moved tombstones included (HS2-4J6764).
        (
            TicketCollection::All,
            HashSet::from([
                "01ARZ3NDEKTSV4RRFFQ69G5FB0".to_string(),
                "01ARZ3NDEKTSV4RRFFQ69G5FB2".to_string(),
            ]),
        ),
    ] {
        let q = TicketQuery {
            collection: Some(collection),
            ..Default::default()
        };
        assert_eq!(
            index_ids(&ix.query(&q).unwrap()),
            expected,
            "{collection:?}"
        );
        assert_eq!(ops_ids(&store, &q), expected, "{collection:?}");
    }
}

#[test]
fn structured_filters_match_the_file_scan() {
    let (_d, store, ix) = seeded();
    for q in [
        TicketQuery {
            status: Some(Status::Completed),
            ..Default::default()
        },
        TicketQuery {
            priority: Some(Priority::High),
            ..Default::default()
        },
        TicketQuery {
            category: Some("feature".into()),
            ..Default::default()
        },
        TicketQuery {
            tags: vec!["ui".into()],
            ..Default::default()
        },
        TicketQuery {
            up_next_only: true,
            ..Default::default()
        },
        TicketQuery {
            open_only: true,
            ..Default::default()
        },
        TicketQuery {
            collection: Some(TicketCollection::Queue),
            ..Default::default()
        },
        TicketQuery {
            collection: Some(TicketCollection::Archive),
            ..Default::default()
        },
        TicketQuery {
            collection: Some(TicketCollection::Trash),
            ..Default::default()
        },
        TicketQuery {
            collection: Some(TicketCollection::All),
            ..Default::default()
        },
        // A cap must pick the same rows on both paths (both order by id, then cap).
        TicketQuery {
            limit: Some(2),
            ..Default::default()
        },
    ] {
        assert_eq!(
            index_ids(&ix.query(&q).unwrap()),
            ops_ids(&store, &q),
            "index diverged from ops::query for {q:?}"
        );
    }
}

/// HS2-HT20XB: a hand-edited file can carry `up_next: true` on a closed ticket (the
/// writer clears it, a person or an older build may not). The index's Up Next filter
/// excludes it, exactly as the file scan does, for every non-active status.
#[test]
fn hs2_ht20xb_up_next_excludes_closed_tickets_like_the_file_scan() {
    let (_d, store, ix) = seeded();
    let statuses = [
        Status::Backlog,
        Status::Completed,
        Status::Verified,
        Status::Archive,
        Status::Deleted,
    ];
    for (index, status) in statuses.into_iter().enumerate() {
        let id = Ulid::from_string(&format!("01ARZ3NDEKTSV4RRFFQ69G5FC{index}")).unwrap();
        let mut ticket = hotsheet_model::Ticket::new(
            id,
            hotsheet_model::derive_slug(&id, "HS"),
            "Hand-edited closed ticket",
            "bug",
            "2026-08-19T00:00:00Z",
            "2026-08-19T00:00:00Z",
        );
        ticket.status = status;
        ticket.up_next = true;
        let path = store.ticket_path(&id);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Written raw: the store's writer would clear the flag on a closed ticket.
        std::fs::write(&path, hotsheet_model::to_file_string(&ticket)).unwrap();
    }
    ix.rebuild_from_store(&store).unwrap();
    for collection in [
        None,
        Some(TicketCollection::All),
        Some(TicketCollection::Archive),
        Some(TicketCollection::Trash),
    ] {
        let q = TicketQuery {
            up_next_only: true,
            collection,
            ..Default::default()
        };
        let expected = ops_ids(&store, &q);
        assert_eq!(index_ids(&ix.query(&q).unwrap()), expected, "{q:?}");
        if collection.is_none() {
            assert_eq!(
                expected,
                HashSet::from(["01ARZ3NDEKTSV4RRFFQ69G5FB0".to_string()]),
                "only the active Up Next ticket"
            );
        }
    }
}

/// HS2-QZCX05: `attachment:` globs (the filter and the expression term) match the same
/// tickets in the index and the file scan. Synthetic file names only.
#[test]
fn hs2_qzcx05_attachment_globs_match_like_the_file_scan() {
    use hotsheet_ticketing::saved_views::search_expression;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");
    let named = |id: &str, files: &[&str]| {
        let created = ops::create(
            &store,
            ulid(id),
            "HS",
            now.clone(),
            NewTicket {
                title: format!("files {id}"),
                ..Default::default()
            },
        )
        .unwrap();
        let mut ticket = store.read_ticket(&created.id).unwrap();
        for file in files {
            ticket.attachments.push(
                serde_json::from_value(serde_json::json!({
                    "id": Ulid::new().to_string(),
                    "filename": file,
                    "created_at": "2026-08-19T00:00:00Z",
                }))
                .unwrap(),
            );
        }
        store.write_ticket(&ticket).unwrap();
    };
    named("01ARZ3NDEKTSV4RRFFQ69G5FF0", &["photo"]);
    named("01ARZ3NDEKTSV4RRFFQ69G5FF1", &["shot.png.png"]);
    named("01ARZ3NDEKTSV4RRFFQ69G5FF2", &["Äpfel.txt", "a_c.md"]);
    named("01ARZ3NDEKTSV4RRFFQ69G5FF3", &["abc.md"]);
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    let at = now.instant().unwrap();
    let ids = |list: &[&str]| {
        list.iter()
            .map(|id| (*id).to_string())
            .collect::<HashSet<_>>()
    };

    for (pattern, expected) in [
        ("*o", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF0"])),
        ("*.png", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF1"])),
        ("ph*", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF0"])),
        ("äpfel*", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF2"])),
        ("a_c*", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF2"])),
        (
            "*.md",
            ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF2", "01ARZ3NDEKTSV4RRFFQ69G5FF3"]),
        ),
        ("png", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FF1"])),
        ("*x", ids(&[])),
    ] {
        let filter = TicketQuery {
            attachment_patterns: vec![pattern.to_owned()],
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&filter).unwrap());
        assert_eq!(indexed, ops_ids(&store, &filter), "filter {pattern}");
        assert_eq!(indexed, expected, "filter {pattern}");

        let text = format!("attachment:\"{pattern}\"");
        let term = TicketQuery {
            expression: Some((
                text.clone(),
                search_expression(&text, at).unwrap_or_else(|error| panic!("{text}: {error}")),
            )),
            lifecycle_now: Some(at),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&term).unwrap());
        assert_eq!(indexed, ops_ids(&store, &term), "expr {text}");
        assert_eq!(indexed, expected, "expr {text}");
    }
}

/// HS2-NYJBAZ: docs/03 §3.5 points choices among statuses or tags to `expr` disjunctions
/// because the `status`/`tags` filters take no sets. The documented examples parse, and the
/// index and the file scan agree on them. Synthetic data.
#[test]
fn hs2_nyjbaz_documented_disjunctions_match_on_both_paths() {
    use hotsheet_ticketing::saved_views::search_expression;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");
    let create = |id: &str, tags: &[&str], status: Option<Status>| {
        let created = ops::create(
            &store,
            ulid(id),
            "HS",
            now.clone(),
            NewTicket {
                title: format!("Synthetic {id}"),
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                ..Default::default()
            },
        )
        .unwrap();
        if let Some(status) = status {
            ops::update(
                &store,
                &created.id,
                now.clone(),
                TicketPatch {
                    status: Some(status),
                    ..Default::default()
                },
            )
            .unwrap();
        }
    };
    create("01ARZ3NDEKTSV4RRFFQ69G5FN0", &["a"], None);
    create("01ARZ3NDEKTSV4RRFFQ69G5FN1", &["b"], Some(Status::Started));
    create(
        "01ARZ3NDEKTSV4RRFFQ69G5FN2",
        &["a", "b"],
        Some(Status::Completed),
    );
    create("01ARZ3NDEKTSV4RRFFQ69G5FN3", &["c"], Some(Status::Backlog));
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();

    let ids = |list: &[&str]| {
        list.iter()
            .map(|id| (*id).to_string())
            .collect::<HashSet<_>>()
    };
    let at = now.instant().unwrap();
    for (text, expected) in [
        (
            "is:started OR is:not-started",
            ids(&["01ARZ3NDEKTSV4RRFFQ69G5FN0", "01ARZ3NDEKTSV4RRFFQ69G5FN1"]),
        ),
        (
            "tag:a OR tag:b",
            ids(&[
                "01ARZ3NDEKTSV4RRFFQ69G5FN0",
                "01ARZ3NDEKTSV4RRFFQ69G5FN1",
                "01ARZ3NDEKTSV4RRFFQ69G5FN2",
            ]),
        ),
    ] {
        let q = TicketQuery {
            expression: Some((
                text.to_owned(),
                search_expression(text, at).unwrap_or_else(|error| panic!("{text}: {error}")),
            )),
            lifecycle_now: Some(at),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&q).unwrap());
        assert_eq!(indexed, ops_ids(&store, &q), "expr={text}");
        assert_eq!(indexed, expected, "expr={text}");
    }
    // The `tags` filter itself stays all-of.
    let all_of = TicketQuery {
        tags: vec!["a".into(), "b".into()],
        ..Default::default()
    };
    let indexed = index_ids(&index.query(&all_of).unwrap());
    assert_eq!(indexed, ops_ids(&store, &all_of));
    assert_eq!(indexed, ids(&["01ARZ3NDEKTSV4RRFFQ69G5FN2"]));
}

/// HS2-CC8MBX: the index and the file scan follow one documented rule for title order
/// (ASCII case folding only), a blocked reason (any whitespace trimmed), `type:` (Unicode
/// lowercase, runs of spaces or hyphens become one underscore) and lifecycle date bounds (by
/// instant, else by text for a date-only or malformed stored value). Synthetic data.
#[test]
fn hs2_cc8mbx_index_and_file_scan_agree_on_sort_blocked_type_and_dates() {
    use hotsheet_ticketing::saved_views::search_expression;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");
    let create = |id: &str, title: &str, category: &str| {
        let created = ops::create(
            &store,
            ulid(id),
            "HS",
            now.clone(),
            NewTicket {
                title: title.into(),
                category: category.into(),
                ..Default::default()
            },
        )
        .unwrap();
        store.read_ticket(&created.id).unwrap()
    };
    let mut a = create("01ARZ3NDEKTSV4RRFFQ69G5FE0", "Élan", "Requirement - change");
    a.blocked_reason = Some("\n".into());
    a.status = Status::Completed;
    a.completed_at = Some(Timestamp::new("2026-05-01"));
    store.write_ticket(&a).unwrap();
    let mut b = create("01ARZ3NDEKTSV4RRFFQ69G5FE1", "àla", "requirement_change");
    b.blocked_reason = Some("\t ".into());
    store.write_ticket(&b).unwrap();
    let mut c = create("01ARZ3NDEKTSV4RRFFQ69G5FE2", "Zebra", "Bug");
    c.blocked_reason = Some(" waits on a release ".into());
    c.status = Status::Completed;
    c.completed_at = Some(Timestamp::new("not a date"));
    store.write_ticket(&c).unwrap();
    let mut d = create("01ARZ3NDEKTSV4RRFFQ69G5FE3", "apple", "REQUIREMENT  CHANGE");
    d.status = Status::Completed;
    d.completed_at = Some(Timestamp::new("2026-03-01T00:00:00Z"));
    store.write_ticket(&d).unwrap();
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();

    // Title order, both directions: the same sequence row for row.
    for descending in [false, true] {
        let q = TicketQuery {
            sort: SortKey::Title,
            descending,
            ..Default::default()
        };
        let indexed: Vec<String> = index
            .query(&q)
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        let scanned: Vec<String> = ops::query(&store, &q)
            .unwrap()
            .into_iter()
            .map(|t| t.id.to_string())
            .collect();
        assert_eq!(indexed, scanned, "title order, descending={descending}");
    }

    let ids = |list: &[&str]| {
        list.iter()
            .map(|id| (*id).to_string())
            .collect::<HashSet<_>>()
    };
    // Blocked: whitespace-only reasons are not blocked on either path.
    for (blocked, expected) in [
        (true, ids(&["01ARZ3NDEKTSV4RRFFQ69G5FE2"])),
        (
            false,
            ids(&[
                "01ARZ3NDEKTSV4RRFFQ69G5FE0",
                "01ARZ3NDEKTSV4RRFFQ69G5FE1",
                "01ARZ3NDEKTSV4RRFFQ69G5FE3",
            ]),
        ),
    ] {
        let q = TicketQuery {
            blocked: Some(blocked),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&q).unwrap());
        assert_eq!(indexed, ops_ids(&store, &q), "blocked={blocked}");
        assert_eq!(indexed, expected, "blocked={blocked}");
    }

    // Expression terms: `type:`, `is:blocked` and date bounds against odd stored values.
    let at = now.instant().unwrap();
    for (text, expected) in [
        (
            "type:requirement-change",
            ids(&[
                "01ARZ3NDEKTSV4RRFFQ69G5FE0",
                "01ARZ3NDEKTSV4RRFFQ69G5FE1",
                "01ARZ3NDEKTSV4RRFFQ69G5FE3",
            ]),
        ),
        (
            "type:\"Requirement change\"",
            ids(&[
                "01ARZ3NDEKTSV4RRFFQ69G5FE0",
                "01ARZ3NDEKTSV4RRFFQ69G5FE1",
                "01ARZ3NDEKTSV4RRFFQ69G5FE3",
            ]),
        ),
        ("type:bug", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FE2"])),
        ("is:blocked", ids(&["01ARZ3NDEKTSV4RRFFQ69G5FE2"])),
        // A date-only stored value compares as text: "2026-05-01" >= "2026-04-01T…".
        (
            "completed-after:2026-04-01",
            ids(&["01ARZ3NDEKTSV4RRFFQ69G5FE0", "01ARZ3NDEKTSV4RRFFQ69G5FE2"]),
        ),
        (
            "completed-before:2026-04-01",
            ids(&["01ARZ3NDEKTSV4RRFFQ69G5FE3"]),
        ),
    ] {
        let q = TicketQuery {
            expression: Some((
                text.to_owned(),
                search_expression(text, at).unwrap_or_else(|error| panic!("{text}: {error}")),
            )),
            lifecycle_now: Some(at),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&q).unwrap());
        assert_eq!(indexed, ops_ids(&store, &q), "expr={text}");
        assert_eq!(indexed, expected, "expr={text}");
    }
}

/// HS2-7TYHES: text FTS tokens cannot express (Japanese, mixed-script, accented, or
/// punctuation-only) finds exactly what the file scan finds, through both the `text`
/// filter and an `expr` text term, and never widens to the whole store. Synthetic text.
#[test]
fn hs2_7tyhes_non_ascii_and_punctuation_text_matches_the_file_scan() {
    use hotsheet_ticketing::saved_views::search_expression;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");
    let create = |id: &str, title: &str, details: &str, tags: &[&str]| {
        ops::create(
            &store,
            ulid(id),
            "HS",
            now.clone(),
            NewTicket {
                title: title.into(),
                details: details.into(),
                tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    create("01ARZ3NDEKTSV4RRFFQ69G5FD0", "日本語のテスト", "", &[]);
    create(
        "01ARZ3NDEKTSV4RRFFQ69G5FD1",
        "Mixed",
        "the API 日本 bridge",
        &[],
    );
    create(
        "01ARZ3NDEKTSV4RRFFQ69G5FD2",
        "Ärger im Büro",
        "",
        &["αλφα", "βήτα"],
    );
    create(
        "01ARZ3NDEKTSV4RRFFQ69G5FD3",
        "Plain ascii",
        "wow!!! loud",
        &[],
    );
    let noted = create("01ARZ3NDEKTSV4RRFFQ69G5FD4", "Dash note", "", &[]);
    ops::add_note(
        &store,
        &noted.id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FD5"),
        now.clone(),
        hotsheet_model::NoteKind::Regular,
        "waiting — on review".into(),
    )
    .unwrap();
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    let total = index.query(&TicketQuery::default()).unwrap().len();
    let expression_now = now.instant().unwrap();

    for (text, expected) in [
        ("日本語", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD0"]),
        ("テスト", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD0"]),
        (
            "日本",
            vec!["01ARZ3NDEKTSV4RRFFQ69G5FD0", "01ARZ3NDEKTSV4RRFFQ69G5FD1"],
        ),
        ("api 日本", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD1"]),
        ("ÄRGER", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD2"]),
        ("βήτα", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD2"]),
        // Values of one multi-valued field never join into a match.
        ("αλφα βήτα", vec![]),
        ("—", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD4"]),
        ("!!!", vec!["01ARZ3NDEKTSV4RRFFQ69G5FD3"]),
        ("…", vec![]),
        ("漢字", vec![]),
    ] {
        let expected = expected
            .into_iter()
            .map(str::to_string)
            .collect::<HashSet<_>>();
        let filter = TicketQuery {
            text: Some(text.into()),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&filter).unwrap());
        assert_eq!(indexed, ops_ids(&store, &filter), "text={text}");
        assert_eq!(indexed, expected, "text={text}");
        assert!(
            indexed.len() < total,
            "text={text} must not match the whole store"
        );

        let quoted = format!("\"{text}\"");
        let term = TicketQuery {
            expression: Some((
                quoted.clone(),
                search_expression(&quoted, expression_now)
                    .unwrap_or_else(|error| panic!("{quoted}: {error}")),
            )),
            lifecycle_now: Some(expression_now),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&term).unwrap());
        assert_eq!(indexed, ops_ids(&store, &term), "expr={quoted}");
        assert_eq!(indexed, expected, "expr={quoted}");
    }

    // ASCII text also matches within words (HS2-H5RN1C).
    let ascii = TicketQuery {
        text: Some("brid".into()),
        ..Default::default()
    };
    assert_eq!(
        index_ids(&index.query(&ascii).unwrap()),
        HashSet::from(["01ARZ3NDEKTSV4RRFFQ69G5FD1".to_string()])
    );
}

#[test]
fn limit_caps_the_sql_result() {
    let (_d, _s, ix) = seeded();
    assert_eq!(
        ix.query(&TicketQuery {
            limit: Some(2),
            ..Default::default()
        })
        .unwrap()
        .len(),
        2
    );
    // A limit over the row count is a no-op.
    assert_eq!(
        ix.query(&TicketQuery {
            limit: Some(50),
            ..Default::default()
        })
        .unwrap()
        .len(),
        3
    );
}

#[test]
fn keyset_paging_matches_the_file_scan_and_is_exclusive() {
    let (_d, store, ix) = seeded();
    // Ids FB0 < FB1 < FB2 (default sort = id). Paging after FB0 yields FB1, FB2 — in order.
    let after_first = TicketQuery {
        page_after: Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0")),
        ..Default::default()
    };
    let ordered = |rows: &[TicketRow]| rows.iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    let idx_rows = ix.query(&after_first).unwrap();
    assert_eq!(
        ordered(&idx_rows),
        vec![
            "01ARZ3NDEKTSV4RRFFQ69G5FB1".to_string(),
            "01ARZ3NDEKTSV4RRFFQ69G5FB2".to_string(),
        ]
    );
    // Same ordered result on the file-scan path (keyset parity, not just filter parity).
    let ops_rows: Vec<String> = ops::query(&store, &after_first)
        .unwrap()
        .into_iter()
        .map(|t| t.id.to_string())
        .collect();
    assert_eq!(ordered(&idx_rows), ops_rows);

    // Exclusive: after the last id → empty on both paths.
    let after_last = TicketQuery {
        page_after: Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2")),
        ..Default::default()
    };
    assert!(ix.query(&after_last).unwrap().is_empty());
    assert!(ops::query(&store, &after_last).unwrap().is_empty());

    // A stale cursor (not in the store) → empty page, never the whole list, on both paths.
    let stale = TicketQuery {
        page_after: Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FBZ")),
        ..Default::default()
    };
    assert!(ix.query(&stale).unwrap().is_empty());
    assert!(ops::query(&store, &stale).unwrap().is_empty());

    // Descending pages use the inverse keyset comparison and remain index/file-scan equivalent.
    let descending_after_first = TicketQuery {
        descending: true,
        page_after: Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2")),
        ..Default::default()
    };
    let idx_rows = ix.query(&descending_after_first).unwrap();
    assert_eq!(
        ordered(&idx_rows),
        vec![
            "01ARZ3NDEKTSV4RRFFQ69G5FB1".to_string(),
            "01ARZ3NDEKTSV4RRFFQ69G5FB0".to_string(),
        ]
    );
    assert_eq!(
        ordered(&idx_rows),
        ops::query(&store, &descending_after_first)
            .unwrap()
            .into_iter()
            .map(|ticket| ticket.id.to_string())
            .collect::<Vec<_>>()
    );

    // Workspace sorts use a mixed total order: directed primary key, recent-first
    // secondary key, then ascending id. Its descending keyset must walk that same order.
    let priority_descending = TicketQuery {
        sort: SortKey::Priority,
        descending: true,
        ..Default::default()
    };
    let full = ix.query(&priority_descending).unwrap();
    assert_eq!(
        ordered(&full),
        ops::query(&store, &priority_descending)
            .unwrap()
            .into_iter()
            .map(|ticket| ticket.id.to_string())
            .collect::<Vec<_>>()
    );
    let after_priority_first = TicketQuery {
        page_after: Some(ulid(&full[0].id)),
        ..priority_descending
    };
    assert_eq!(
        ordered(&ix.query(&after_priority_first).unwrap()),
        ordered(&full[1..])
    );

    // The mixed-order cursor predicate remains grouped with structured filters; its OR
    // branches must not leak rows from another status into later pages.
    let open_after_priority_first = TicketQuery {
        status: Some(Status::NotStarted),
        sort: SortKey::Priority,
        descending: true,
        page_after: Some(ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1")),
        ..Default::default()
    };
    let filtered = ix.query(&open_after_priority_first).unwrap();
    assert_eq!(
        ordered(&filtered),
        vec!["01ARZ3NDEKTSV4RRFFQ69G5FB0".to_string()]
    );
    assert_eq!(
        ordered(&filtered),
        ops::query(&store, &open_after_priority_first)
            .unwrap()
            .into_iter()
            .map(|ticket| ticket.id.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn hs2_cm8tp8_legacy_open_filters_close_outcomes_before_paging() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");
    let (closed, ordinary, completed, active) = (Ulid(1), Ulid(2), Ulid(3), Ulid(4));
    for (id, status) in [
        (closed, Status::Backlog),
        (ordinary, Status::Backlog),
        (completed, Status::NotStarted),
        (active, Status::NotStarted),
    ] {
        ops::create(
            &store,
            id,
            "HS",
            now.clone(),
            NewTicket {
                title: format!("Synthetic {id}"),
                status,
                ..Default::default()
            },
        )
        .unwrap();
    }
    let duplicate = ops::close(
        &store,
        &closed,
        now.clone(),
        hotsheet_model::CloseReason::Duplicate,
        Some(ordinary.to_string()),
    )
    .unwrap();
    assert_eq!(duplicate.status, Status::Backlog);
    ops::update(
        &store,
        &completed,
        now,
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    let open = TicketQuery {
        open_only: true,
        ..Default::default()
    };
    for (query, expected) in [
        (open.clone(), vec![ordinary, active]),
        (
            TicketQuery {
                limit: Some(1),
                ..open.clone()
            },
            vec![ordinary],
        ),
        (
            TicketQuery {
                page_after: Some(ordinary),
                limit: Some(1),
                ..open.clone()
            },
            vec![active],
        ),
        (
            TicketQuery {
                closed: Some(true),
                ..open
            },
            vec![],
        ),
    ] {
        let scan: Vec<_> = ops::query(&store, &query)
            .unwrap()
            .into_iter()
            .map(|ticket| ticket.id)
            .collect();
        let indexed: Vec<_> = index
            .query(&query)
            .unwrap()
            .into_iter()
            .map(|row| ulid(&row.id))
            .collect();
        assert_eq!(scan, expected, "Git scan {query:?}");
        assert_eq!(indexed, expected, "SQLite {query:?}");
    }
}

/// A fixture exercising blocked/review/moved/date filters, + the index-vs-file-scan parity.
#[test]
fn blocked_review_moved_and_date_filters_match_the_file_scan() {
    use hotsheet_model::{ReviewKind, ReviewRequest};

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let early = Timestamp::new("2026-08-10T00:00:00Z");
    let late = Timestamp::new("2026-08-20T00:00:00Z");
    let mk = |id: &str, ts: &Timestamp, blockers: Vec<Ulid>| {
        ops::create(
            &store,
            ulid(id),
            "HS",
            ts.clone(),
            NewTicket {
                title: format!("t-{id}"),
                blocked_by: blockers,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let a = mk("01ARZ3NDEKTSV4RRFFQ69G5FB0", &early, vec![]); // open blocker
    let b = mk("01ARZ3NDEKTSV4RRFFQ69G5FB1", &early, vec![a.id]);
    let c = mk("01ARZ3NDEKTSV4RRFFQ69G5FB2", &late, vec![]);
    let _d = mk("01ARZ3NDEKTSV4RRFFQ69G5FB3", &late, vec![c.id]);
    let m = mk("01ARZ3NDEKTSV4RRFFQ69G5FB4", &late, vec![]);
    let r = mk("01ARZ3NDEKTSV4RRFFQ69G5FB5", &late, vec![]);

    // B has an explanatory reason and is blocked. D has only a dependency edge and is not.
    ops::update(
        &store,
        &b.id,
        early.clone(),
        TicketPatch {
            blocked_reason: Some(Some("Waiting for A".into())),
            ..Default::default()
        },
    )
    .unwrap();
    // C is done; M is a moved tombstone.
    ops::update(
        &store,
        &c.id,
        late.clone(),
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    ops::update(
        &store,
        &m.id,
        late.clone(),
        TicketPatch {
            status: Some(Status::Moved),
            ..Default::default()
        },
    )
    .unwrap();
    // R carries a review request for alice.
    ops::assign(
        &store,
        &r.id,
        late.clone(),
        None,
        vec![ReviewRequest {
            who: "alice@example.com".into(),
            kind: ReviewKind::Review,
            by: ulid("01ARZ3NDEKTSV4RRFFQ69G5FB9"),
            at: late.clone(),
            requested_by: Some("requester@example.com".into()),
        }],
    )
    .unwrap();

    let ix = Index::open_in_memory("s1").unwrap();
    ix.rebuild_from_store(&store).unwrap();

    for q in [
        TicketQuery {
            blocked: Some(true),
            ..Default::default()
        },
        TicketQuery {
            blocked: Some(false),
            ..Default::default()
        },
        TicketQuery {
            review_requested: Some("alice@example.com".into()),
            ..Default::default()
        },
        TicketQuery {
            review_by: Some("requester@example.com".into()),
            ..Default::default()
        },
        // Default list excludes the moved tombstone …
        TicketQuery::default(),
        // … but an explicit status=moved surfaces it.
        TicketQuery {
            status: Some(Status::Moved),
            ..Default::default()
        },
        TicketQuery {
            created_after: Some("2026-08-15T00:00:00Z".into()),
            ..Default::default()
        },
        TicketQuery {
            created_before: Some("2026-08-15T00:00:00Z".into()),
            ..Default::default()
        },
    ] {
        assert_eq!(
            index_ids(&ix.query(&q).unwrap()),
            ops_ids(&store, &q),
            "index diverged from ops::query for {q:?}"
        );
    }

    // Spot-check the semantics (not just parity): B's reason blocks, D's bare edge does not.
    let blocked = ops_ids(
        &store,
        &TicketQuery {
            blocked: Some(true),
            ..Default::default()
        },
    );
    assert!(
        blocked.contains("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
        "B blocked by its visible reason"
    );
    assert!(
        !blocked.contains("01ARZ3NDEKTSV4RRFFQ69G5FB3"),
        "D's dependency edge alone does not create a hidden block"
    );
    let all = index_ids(&ix.query(&TicketQuery::default()).unwrap());
    assert!(
        !all.contains("01ARZ3NDEKTSV4RRFFQ69G5FB4"),
        "moved tombstone hidden by default"
    );
}

#[test]
fn fts_matches_prefixes_across_identity_and_content() {
    let (_d, store, ix) = seeded();
    let first = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let updated = ops::add_note(
        &store,
        &first,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC0"),
        Timestamp::new("2026-08-19T00:01:00Z"),
        hotsheet_model::NoteKind::Regular,
        "Mentions HS2-QQRY00 in a note".into(),
    )
    .unwrap();
    ix.upsert(&updated, "first.md", "updated").unwrap();

    for (text, expected_title) in [
        ("flick", "Dashboard flicker"),
        (&updated.slug, "Dashboard flicker"),
        ("ui", "Dashboard flicker"),
        ("QQRY00", "Dashboard flicker"),
    ] {
        let rows = ix
            .query(&TicketQuery {
                text: Some(text.into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(rows.len(), 1, "query {text}");
        assert_eq!(rows[0].title, expected_title);
    }
}

#[test]
fn hs2_9fphwy_list_rows_carry_the_recorded_creator() {
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let mut ticket = store.read_ticket(&id).unwrap();
    // Unknown creator: the row omits it, matching the serverless projection.
    ix.upsert(&ticket, "first.md", "no-creator").unwrap();
    let row = |ix: &Index| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    assert_eq!(row(&ix).created_by, None);

    ticket.created_by = Some(hotsheet_model::NoteActor {
        role: hotsheet_model::AttachmentActorRole::Ai,
        id: Some("claude-1".into()),
        on_behalf_of: None,
    });
    ix.upsert(&ticket, "first.md", "with-creator").unwrap();
    let indexed = row(&ix);
    assert_eq!(indexed.created_by, ticket.created_by);
    assert_eq!(
        serde_json::to_value(&indexed).unwrap()["created_by"],
        serde_json::to_value(hotsheet_ticketing::wire::TicketRow::from(&ticket)).unwrap()["created_by"]
    );
}

#[test]
fn hs2_18qfj5_index_filters_creator_before_bounded_page() {
    let (_dir, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2");
    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.created_by = Some(hotsheet_model::NoteActor {
        role: hotsheet_model::AttachmentActorRole::Ai,
        id: Some("fixture-ai".into()),
        on_behalf_of: None,
    });
    ix.upsert(&ticket, "ai.md", "ai-creator").unwrap();
    let query = TicketQuery {
        ai_created: Some(true),
        limit: Some(1),
        ..Default::default()
    };
    let rows = ix.query(&query).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id.to_string());
    assert_eq!(
        ix.query(&TicketQuery {
            ai_created: Some(false),
            ..Default::default()
        })
        .unwrap()
        .len(),
        2
    );
}

#[test]
fn fts_and_resolution_find_a_retained_legacy_number() {
    // HS2-4H2ZR1: an imported ticket keeps its HS1 number so old references (in text or a
    // navigate-to-ref) resolve/search against the new ticket.
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.legacy_number = Some("HS-8675309".into());
    ix.upsert(&ticket, "first.md", "with-legacy").unwrap();

    // Full-text search surfaces the ticket by its old number.
    let rows = ix
        .query(&TicketQuery {
            text: Some("8675309".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, id.to_string());
    // The queried row carries the legacy number on the wire so clients can link legacy
    // references from already-loaded rows without an extra lookup (HS2-XB5R3Y).
    assert_eq!(rows[0].legacy_number.as_deref(), Some("HS-8675309"));

    // Exact reference resolution maps the legacy number (case-insensitive) to the new id.
    assert_eq!(ix.resolve_id("HS-8675309").unwrap(), Some(id));
    assert_eq!(ix.resolve_id("hs-8675309").unwrap(), Some(id));
    // A number no ticket carries does not resolve.
    assert_eq!(ix.resolve_id("HS-0000000").unwrap(), None);
}

#[test]
fn fts_matches_attachment_filenames() {
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.attachments.push(hotsheet_model::Attachment {
        id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC1"),
        filename: "server-details-narrow.png".into(),
        created_at: Timestamp::new("2026-08-19T00:02:00Z"),
        batch_id: None,
        batch_label: None,
        actor: None,
        purpose: None,
        crop: None,
        annotations: vec![hotsheet_model::MediaAnnotation {
            id: "region-1".into(),
            x: 10,
            y: 20,
            width: 30,
            height: 40,
            start_ms: None,
            end_ms: None,
            text: "Inspect this edge".into(),
            shape: None,
            intents: Vec::new(),
        }],
    });
    ticket.completed_at = Some(Timestamp::new("2026-09-01T03:00:00Z"));
    ticket.verified_at = Some(Timestamp::new("2026-09-01T04:00:00Z"));
    ix.upsert(&ticket, "first.md", "with-attachment").unwrap();

    let rows = ix
        .query(&TicketQuery {
            text: Some("server-details".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].slug, ticket.slug);
    for query in [
        TicketQuery {
            has_attachment: Some(true),
            ..Default::default()
        },
        TicketQuery {
            has_media_annotation: Some(true),
            ..Default::default()
        },
        TicketQuery {
            attachment_patterns: vec!["*.png".into()],
            ..Default::default()
        },
        TicketQuery {
            attachment_patterns: vec!["details-narrow".into()],
            ..Default::default()
        },
        TicketQuery {
            completed_after: Some("2026-09-01T02:59:00Z".into()),
            completed_before: Some("2026-09-01T03:01:00Z".into()),
            ..Default::default()
        },
        TicketQuery {
            verified_after: Some("2026-09-01T03:59:00Z".into()),
            verified_before: Some("2026-09-01T04:01:00Z".into()),
            ..Default::default()
        },
    ] {
        assert_eq!(
            ix.query(&query).unwrap().len(),
            1,
            "structured attachment query: {query:?}"
        );
    }
    assert!(
        ix.query(&TicketQuery {
            attachment_patterns: vec!["*.svg".into()],
            ..Default::default()
        })
        .unwrap()
        .is_empty()
    );
}

#[test]
fn hs2_7t5yt7_all_date_ranges_keep_precision_and_legacy_text_bounds() {
    let directory = tempfile::tempdir().unwrap();
    let store = FsStore::init(directory.path(), &StoreMetadata::new("HS")).unwrap();
    let stamps = [
        "2026-11-30T20:35:53.788Z",
        "2026-11-30T12:35:53.788058-08:00",
        "2026-11-30T20:35:53.7880581Z",
        "zz-legacy",
    ];
    let tickets: Vec<_> = stamps
        .into_iter()
        .enumerate()
        .map(|(index, stamp)| {
            let date = Timestamp::new(stamp);
            let mut ticket = ops::create(
                &store,
                Ulid::new(),
                "HS",
                date.clone(),
                NewTicket {
                    title: format!("Synthetic date {index}"),
                    ..Default::default()
                },
            )
            .unwrap();
            if date.is_valid() {
                ticket.completed_at = Some(date.clone());
                ticket.verified_at = Some(date);
                store.write_ticket(&ticket).unwrap();
            }
            ticket
        })
        .collect();
    let database = directory.path().join("dates.sqlite");
    let index = Index::open(&database, "s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    drop(index);
    let index = Index::open(&database, "s1").unwrap();
    let bound = || Some("2026-11-30T20:35:53.788058Z".into());

    for query in [
        TicketQuery {
            created_after: bound(),
            created_before: bound(),
            ..Default::default()
        },
        TicketQuery {
            updated_after: bound(),
            updated_before: bound(),
            ..Default::default()
        },
        TicketQuery {
            completed_after: bound(),
            completed_before: bound(),
            ..Default::default()
        },
        TicketQuery {
            verified_after: bound(),
            verified_before: bound(),
            ..Default::default()
        },
    ] {
        let expected = HashSet::from([tickets[1].id.to_string()]);
        assert_eq!(index_ids(&index.query(&query).unwrap()), expected);
        assert_eq!(ops_ids(&store, &query), expected);
    }

    let older_than_legacy = TicketQuery {
        updated_after: Some("2026-11-30".into()),
        updated_before: Some("not-a-date".into()),
        ..Default::default()
    };
    let expected = tickets[..3]
        .iter()
        .map(|ticket| ticket.id.to_string())
        .collect();
    assert_eq!(
        index_ids(&index.query(&older_than_legacy).unwrap()),
        expected
    );
    assert_eq!(ops_ids(&store, &older_than_legacy), expected);
}

#[test]
fn content_hashes_lists_every_indexed_hash_in_one_read() {
    let (_d, store, ix) = seeded();
    let hashes = ix.content_hashes().unwrap();
    assert_eq!(hashes.len(), 3);
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    assert_eq!(
        hashes.get(&id).map(String::as_str),
        ix.content_hash(&id).unwrap().as_deref()
    );
    ix.upsert(&store.read_ticket(&id).unwrap(), "p.md", "newhash")
        .unwrap();
    ix.delete(&ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1")).unwrap();
    let hashes = ix.content_hashes().unwrap();
    assert_eq!(hashes.len(), 2);
    assert_eq!(hashes.get(&id).map(String::as_str), Some("newhash"));
}

#[test]
fn upsert_updates_the_hash_and_delete_removes() {
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    assert!(ix.content_hash(&id).unwrap().is_some());

    ix.upsert(&store.read_ticket(&id).unwrap(), "p.md", "newhash")
        .unwrap();
    assert_eq!(ix.content_hash(&id).unwrap().as_deref(), Some("newhash"));

    ix.delete(&id).unwrap();
    assert!(ix.content_hash(&id).unwrap().is_none());
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 2);
}

#[test]
fn recording_a_source_hash_preserves_the_last_healthy_projection() {
    let (_d, _store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let title = ix
        .query(&TicketQuery::default())
        .unwrap()
        .into_iter()
        .find(|row| row.id == id.to_string())
        .unwrap()
        .title;

    ix.record_source_hash(&id, "corrupt-bytes").unwrap();

    assert_eq!(
        ix.content_hash(&id).unwrap().as_deref(),
        Some("corrupt-bytes")
    );
    assert_eq!(
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
            .title,
        title
    );
}

#[test]
fn feedback_needed_flag_round_trips_and_reconciles_both_ways() {
    use hotsheet_model::NoteKind;
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let now = Timestamp::new("2026-08-19T01:00:00Z");

    let row = |ix: &Index| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|r| r.id == id.to_string())
            .unwrap()
    };

    // No feedback_needed note yet.
    assert!(!row(&ix).feedback_needed);

    // Add a feedback_needed note and reconcile: the flag flips on.
    ops::add_note(
        &store,
        &id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC0"),
        now.clone(),
        NoteKind::FeedbackNeeded,
        "please confirm".into(),
    )
    .unwrap();
    ix.reconcile(&store).unwrap();
    assert!(
        row(&ix).feedback_needed,
        "flag on after a feedback_needed note"
    );

    // A linked regular note answers this independently tracked request.
    ops::add_note_with_metadata(
        &store,
        &id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC1"),
        Timestamp::new("2026-08-19T02:00:00Z"),
        NoteKind::Regular,
        ops::NoteMetadataInput {
            response_to: Some("01ARZ3NDEKTSV4RRFFQ69G5FC0".into()),
            ..Default::default()
        },
        "confirmed".into(),
    )
    .unwrap();
    ix.reconcile(&store).unwrap();
    assert!(
        !row(&ix).feedback_needed,
        "flag clears after a linked response"
    );
}

#[test]
fn needs_review_query_tracks_feedback_marker_and_explicit_request_before_pagination() {
    use hotsheet_model::{NoteKind, ReviewKind, ReviewRequest};
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let matching = |ix: &Index| {
        ix.query(&TicketQuery {
            needs_review: Some(true),
            limit: Some(1),
            ..Default::default()
        })
        .unwrap()
        .into_iter()
        .map(|row| row.id)
        .collect::<Vec<_>>()
    };
    assert!(matching(&ix).is_empty());

    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.details = "FEEDBACK NEEDED: choose one".into();
    store.write_ticket(&ticket).unwrap();
    ix.reconcile(&store).unwrap();
    assert_eq!(matching(&ix), vec![id.to_string()]);

    ops::add_note(
        &store,
        &id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC0"),
        Timestamp::new("2026-08-19T01:00:00Z"),
        NoteKind::Regular,
        "Answered".into(),
    )
    .unwrap();
    ix.reconcile(&store).unwrap();
    assert!(matching(&ix).is_empty());

    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.review_requests.push(ReviewRequest {
        who: "reviewer@example.com".into(),
        kind: ReviewKind::Review,
        by: id,
        at: Timestamp::new("2026-08-19T02:00:00Z"),
        requested_by: None,
    });
    store.write_ticket(&ticket).unwrap();
    ix.reconcile(&store).unwrap();
    assert_eq!(matching(&ix), vec![id.to_string()]);
    assert!(
        ix.query(&TicketQuery {
            needs_review: Some(false),
            ..Default::default()
        })
        .unwrap()
        .iter()
        .all(|row| row.id != id.to_string())
    );
}

#[test]
fn hs1_style_feedback_marker_sets_the_indexed_flag() {
    use hotsheet_model::{Note, NoteKind};
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");

    // An early HS2 regular note with an omitted kind: introductory context is allowed on
    // earlier lines, HS1's urgent prefix is accepted and the colon is optional. A mid-line
    // mention no longer counts (HS2-RG6Z9H).
    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.notes.push(Note {
        id: ulid("01ARZ3NDEKTSV4RRFFQ69G5FC0"),
        created_at: Timestamp::new("2026-08-19T01:00:00Z"),
        edited_at: Timestamp::new("2026-08-19T01:00:00Z"),
        kind: NoteKind::Regular,
        summary: None,
        confidence: None,
        feedback_for: None,
        kind_explicit: false,
        feedback_request: false,
        response_to: None,
        ai_feedback: None,
        human_edited: false,
        actor: None,
        text: "Context first. FEEDBACK NEEDED choose one".into(),
    });
    store.write_ticket(&ticket).unwrap();
    ix.reconcile(&store).unwrap();

    let indexed = |ix: &Index| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    assert!(!indexed(&ix).feedback_needed, "mid-line mention");

    ticket.notes.last_mut().unwrap().text =
        "Context first.\n\nIMMEDIATE FEEDBACK NEEDED choose one".into();
    store.write_ticket(&ticket).unwrap();
    ix.reconcile(&store).unwrap();
    assert!(indexed(&ix).feedback_needed, "line-start urgent marker");
}

#[test]
fn marked_description_sets_the_indexed_flag_until_a_regular_response() {
    use hotsheet_model::NoteKind;
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let mut ticket = store.read_ticket(&id).unwrap();
    ticket.details = "FEEDBACK NEEDED: choose one\n\nCHOICE:\n- A\n- B".into();
    store.write_ticket(&ticket).unwrap();
    ix.reconcile(&store).unwrap();
    let row = |ix: &Index| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    assert!(row(&ix).feedback_needed);
    ops::add_note(
        &store,
        &id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC0"),
        Timestamp::new("2026-08-19T01:00:00Z"),
        NoteKind::Regular,
        "Use B".into(),
    )
    .unwrap();
    ix.reconcile(&store).unwrap();
    assert!(!row(&ix).feedback_needed);
}

#[test]
fn a_stale_schema_version_triggers_a_rebuild() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("i.sqlite");
    drop(Index::open(&db, "s1").unwrap());

    // Simulate an older/newer schema.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute(
        "UPDATE index_meta SET value='999' WHERE key='schema_version'",
        [],
    )
    .unwrap();
    drop(conn);

    // Reopening rebuilds cleanly (empty, no crash).
    let ix = Index::open(&db, "s1").unwrap();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 0);
}

#[test]
fn open_reconciled_restores_then_picks_up_offline_edits() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let now = Timestamp::new("2026-08-19T00:00:00Z");
    let a = ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        "HS",
        now.clone(),
        NewTicket {
            title: "one".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();

    let db = dir.path().join("index.sqlite");
    // First open builds from the store.
    {
        let ix = Index::open_reconciled(&db, &store).unwrap();
        assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 1);
    }

    // Offline (no index running): add a ticket + edit the first.
    ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
        "HS",
        now.clone(),
        NewTicket {
            title: "two".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();
    ops::update(
        &store,
        &a.id,
        now,
        TicketPatch {
            up_next: Some(true),
            ..Default::default()
        },
    )
    .unwrap();

    // Reopen: restores the kept rows + reconciles the delta.
    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(
        ix.query(&TicketQuery::default()).unwrap().len(),
        2,
        "the new ticket was reconciled in"
    );
    assert_eq!(
        ix.query(&TicketQuery {
            up_next_only: true,
            ..Default::default()
        })
        .unwrap()
        .len(),
        1,
        "the edit was reconciled in"
    );
}

#[test]
fn reconcile_deletes_rows_whose_file_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let a = ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        "HS",
        Timestamp::new("2026-08-19T00:00:00Z"),
        NewTicket {
            title: "gone soon".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let db = dir.path().join("i.sqlite");
    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 1);

    std::fs::remove_file(store.ticket_path(&a.id)).unwrap();
    assert_eq!(ix.reconcile(&store).unwrap(), (0, 1));
    assert!(ix.query(&TicketQuery::default()).unwrap().is_empty());
}

#[test]
fn hs2_pt0y8a_full_walk_skips_a_ticket_removed_after_enumeration() {
    let (_dir, store, index) = seeded();
    let vanished = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
    let path = store.ticket_path(&vanished);
    let bytes = std::fs::read(&path).unwrap();
    let enumerated = ticket_files(&store).unwrap();
    assert!(enumerated.contains(&path));

    // The checkout changes after the directory walk, before the index reads this path.
    std::fs::remove_file(&path).unwrap();
    let mut details = super::ReconcileDetails::default();
    assert_eq!(
        index
            .reconcile_full_paths(enumerated.clone(), &mut details)
            .unwrap(),
        (0, 1)
    );
    assert!(!details.corrupt_source_changed);
    assert_eq!(index.ticket_count().unwrap(), 2);
    assert!(
        index
            .query(&TicketQuery::default())
            .unwrap()
            .iter()
            .all(|row| row.id != vanished.to_string())
    );
    assert_eq!(index.rebuild_from_paths(&store, enumerated).unwrap(), 2);
    assert_eq!(index.ticket_count().unwrap(), 2);

    std::fs::write(&path, bytes).unwrap();
    assert_eq!(index.reconcile_full(&store, &mut details).unwrap(), (1, 0));
    assert_eq!(index.reconcile_full(&store, &mut details).unwrap(), (0, 0));
    assert_eq!(index.ticket_count().unwrap(), 3);
}

#[test]
fn hs2_pt0y8a_delta_removes_only_not_found_and_preserves_other_io_errors() {
    let (_dir, store, index) = seeded();
    let mut details = super::ReconcileDetails::default();
    let vanished = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
    let path = store.ticket_path(&vanished);
    let bytes = std::fs::read(&path).unwrap();

    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        index
            .reconcile_ids(&store, [vanished], &mut details)
            .unwrap(),
        (0, 1)
    );
    assert_eq!(index.ticket_count().unwrap(), 2);
    std::fs::write(&path, bytes).unwrap();
    assert_eq!(
        index
            .reconcile_ids(&store, [vanished], &mut details)
            .unwrap(),
        (1, 0)
    );
    assert_eq!(
        index
            .reconcile_ids(&store, [vanished], &mut details)
            .unwrap(),
        (0, 0)
    );

    // A directory at the ticket path is a real read error, not a missing ticket.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(matches!(
        index.reconcile_ids(&store, [vanished], &mut details),
        Err(IndexError::Io(_))
    ));
    assert_eq!(index.ticket_count().unwrap(), 3);
}

#[test]
fn a_corrupt_index_file_is_deleted_and_rebuilt() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        "HS",
        Timestamp::new("2026-08-19T00:00:00Z"),
        NewTicket {
            title: "survivor".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();
    let db = dir.path().join("corrupt.sqlite");
    std::fs::write(&db, b"definitely not a sqlite database").unwrap();

    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 1);
}

#[test]
fn a_corrupt_ticket_file_is_skipped_not_fatal_on_rebuild_and_reconcile() {
    // Resilience (HS2-PRVPCQ): the server's project-open path builds the index over the
    // store. A single unparseable ticket file (here: a `notes:begin` with no `notes:end`)
    // must not abort the whole index build — the healthy tickets still index and the bad
    // one is skipped, so the web app can still open the project.
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    ops::create(
        &store,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        "HS",
        Timestamp::new("2026-08-19T00:00:00Z"),
        NewTicket {
            title: "survivor".into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();

    // Plant a corrupt ticket file straight to disk (the writer would never produce it).
    let bad_id = ulid("3ZARZ3NDEKTSV4RRFFQ69G5FAV");
    let bad_path = store.ticket_path(&bad_id);
    std::fs::create_dir_all(bad_path.parent().unwrap()).unwrap();
    std::fs::write(
        &bad_path,
        format!(
            "---\nid: {bad_id}\nslug: HS-BROKEN\ntitle: broken\ncategory: bug\n\
             created_at: 2026-08-19T00:00:00Z\nupdated_at: 2026-08-19T00:00:00Z\nschema: 1\n---\n\n\
             <!-- hotsheet:body:begin -->\nbody\n<!-- hotsheet:body:end -->\n\n\
             <!-- hotsheet:notes:begin -->\n## Notes\n\nunterminated\n"
        ),
    )
    .unwrap();

    // Full rebuild indexes only the healthy ticket, and does not error.
    let ix = Index::open_in_memory("s1").unwrap();
    assert_eq!(ix.rebuild_from_store(&store).unwrap(), 1);
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 1);

    // The full "open the project" path (open + reconcile) also survives the bad file.
    let db = dir.path().join("index.sqlite");
    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 1);

    // Healing the file makes it index on the next reconcile — no restart needed.
    ops::create(
        &store,
        bad_id,
        "HS",
        Timestamp::new("2026-08-19T00:00:00Z"),
        NewTicket {
            title: "healed".into(),
            category: "bug".into(),
            ..Default::default()
        },
    )
    .unwrap();
    ix.reconcile(&store).unwrap();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 2);
}

#[test]
fn hs2_r6fz54_reconcile_reports_a_corrupt_source_change_without_an_upsert() {
    for git in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = if git {
            FsStore::init_git(dir.path(), &StoreMetadata::new("HS")).unwrap()
        } else {
            FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap()
        };
        let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
        let ticket = ops::create(
            &store,
            id,
            "HS",
            Timestamp::new("2026-08-19T00:00:00Z"),
            NewTicket {
                title: "synthetic ticket".into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let ix = Index::open_in_memory(store.root().display().to_string()).unwrap();
        assert_eq!(ix.reconcile(&store).unwrap(), (1, 0));
        let corrupt = format!(
            "{}unexpected trailing content\n",
            hotsheet_model::to_file_string(&ticket)
        );
        std::fs::write(store.ticket_path(&id), corrupt).unwrap();
        assert_eq!(
            ix.reconcile_with_invalidations(&store).unwrap(),
            (0, 0, true),
            "corrupt source transition must wake clients (git={git})"
        );
        assert_eq!(
            ix.reconcile_with_invalidations(&store).unwrap(),
            (0, 0, false)
        );
        assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 1);
        store.write_ticket(&ticket).unwrap();
        assert_eq!(
            ix.reconcile_with_invalidations(&store).unwrap(),
            (1, 0, false)
        );
    }
}

// ---- git-diff fast path (docs/03 §3.4, HS2-90) ------------------------------------

/// A store that is a real git repo (as `hotsheet init` makes it), so autocommit + HEAD
/// tracking work.
fn git_store() -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let ok = hotsheet_ticketing::git::command()
        .args(["-C"])
        .arg(dir.path())
        .args(["init", "-q", "-b", "main"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    assert!(ok, "git init");
    (dir, store)
}

/// A committing create → the store has a HEAD and a clean tree.
fn commit_ticket(store: &FsStore, id: &str, title: &str) {
    ops::create(
        store,
        ulid(id),
        "HS",
        Timestamp::new("2026-08-19T00:00:00Z"),
        NewTicket {
            title: title.into(),
            category: "task".into(),
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn reconcile_uses_the_git_diff_fast_path_on_a_clean_head_move() {
    let (_dir, store) = git_store();
    commit_ticket(&store, "01ARZ3NDEKTSV4RRFFQ69G5FB0", "first");

    // Baseline reconcile records HEAD + indexes the first ticket.
    let ix = Index::open_in_memory(store.root().display().to_string()).unwrap();
    assert_eq!(ix.reconcile(&store).unwrap(), (1, 0));

    // No change since last reconcile → HEAD unchanged + clean tree → zero-work fast path.
    assert!(store.is_working_tree_clean());
    assert_eq!(
        ix.reconcile(&store).unwrap(),
        (0, 0),
        "unchanged HEAD is a no-op"
    );

    // A committed add moves HEAD; the fast path reconciles only the one new ticket.
    commit_ticket(&store, "01ARZ3NDEKTSV4RRFFQ69G5FB1", "second");
    assert_eq!(ix.reconcile(&store).unwrap(), (1, 0), "only the delta");
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 2);
}

#[test]
fn changed_ticket_ids_between_two_commits_lists_the_delta() {
    let (_dir, store) = git_store();
    commit_ticket(&store, "01ARZ3NDEKTSV4RRFFQ69G5FB0", "first");
    let base = store.head_commit().unwrap();
    commit_ticket(&store, "01ARZ3NDEKTSV4RRFFQ69G5FB1", "second");
    let head = store.head_commit().unwrap();

    let changed = store.changed_ticket_ids_between(&base, &head).unwrap();
    assert_eq!(
        changed,
        vec![ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1")],
        "only the new ticket"
    );
}

#[test]
fn dirty_tree_reconciles_only_changed_ticket_ids() {
    let (_dir, store) = git_store();
    commit_ticket(&store, "01ARZ3NDEKTSV4RRFFQ69G5FB0", "committed");
    let ix = Index::open_in_memory(store.root().display().to_string()).unwrap();
    assert_eq!(ix.reconcile(&store).unwrap(), (1, 0));

    // Write a ticket WITHOUT committing. Git identifies the new file, so reconciliation
    // picks it up without walking every ticket in the store.
    let mut t = store
        .read_ticket(&ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"))
        .unwrap();
    t.id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2");
    t.slug = "HS-UNCOMMD".into();
    t.title = "uncommitted".into();
    store.write_ticket(&t).unwrap();
    assert!(
        !store.is_working_tree_clean(),
        "uncommitted write dirties the tree"
    );

    assert_eq!(
        ix.reconcile(&store).unwrap(),
        (1, 0),
        "dirty delta indexes the uncommitted add"
    );
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 2);
}

#[test]
fn reverting_a_dirty_ticket_refreshes_its_index_row() {
    let (_dir, store) = git_store();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    commit_ticket(&store, "01ARZ3NDEKTSV4RRFFQ69G5FB0", "committed");
    let ix = Index::open_in_memory(store.root().display().to_string()).unwrap();
    assert_eq!(ix.reconcile(&store).unwrap(), (1, 0));

    let path = store.ticket_path(&id);
    let committed = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, committed.replace("title: committed", "title: dirty")).unwrap();
    assert_eq!(ix.reconcile(&store).unwrap(), (1, 0));
    assert_eq!(ix.query(&TicketQuery::default()).unwrap()[0].title, "dirty");

    // The current status is clean after restoring the committed bytes. The remembered
    // previous dirty set still forces this ticket to refresh instead of leaving stale data.
    std::fs::write(&path, committed).unwrap();
    assert!(store.is_working_tree_clean());
    assert_eq!(ix.reconcile(&store).unwrap(), (1, 0));
    assert_eq!(
        ix.query(&TicketQuery::default()).unwrap()[0].title,
        "committed"
    );
}

// ---- facet filters (HS2-89) -------------------------------------------------------

#[test]
fn assignee_facet_and_claimed_filters() {
    let (_d, store, ix) = seeded();
    let now = Timestamp::new("2026-08-22T00:00:00Z");
    let fb0 = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let _fb1 = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");

    // Assign one ticket to Dana, claim another; reindex so the facets + columns update.
    ops::assign(
        &store,
        &fb0,
        now.clone(),
        Some(vec!["dana@x.co".into()]),
        vec![],
    )
    .unwrap();
    ops::claim_next_with_eta(
        &store,
        &now,
        Timestamp::new("2026-08-22T01:00:00Z"),
        "worker-a",
        None,
        Some(Timestamp::new("2026-08-22T00:45:00Z")),
    )
    .unwrap();
    ix.reconcile(&store).unwrap();

    // Assignee filter now resolves index-side (via the assignees facet), not silently ignored.
    let dana = ix
        .query(&TicketQuery {
            assignee: Some("dana@x.co".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(dana.len(), 1);
    assert_eq!(dana[0].id, fb0.to_string());
    // A non-assignee matches nothing.
    assert!(
        ix.query(&TicketQuery {
            assignee: Some("nobody@x.co".into()),
            ..Default::default()
        })
        .unwrap()
        .is_empty()
    );

    // claimed=true → exactly the claimed one; claimed=false → the rest.
    let claimed = ix
        .query(&TicketQuery {
            claimed: Some(true),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(
        claimed[0].id,
        fb0.to_string(),
        "claim_next took the Up Next ticket (FB0)"
    );
    assert_eq!(claimed[0].claimed_by.as_deref(), Some("worker-a"));
    assert_eq!(
        claimed[0].claim_lease_expires_at.as_deref(),
        Some("2026-08-22T01:00:00Z")
    );
    // The index carries the live claim's ETA to list rows (HS2-DQQ0AX).
    assert_eq!(
        claimed[0].claim_eta_at.as_deref(),
        Some("2026-08-22T00:45:00Z")
    );
    // ... and when the live claim began, for progress toward that ETA (HS2-XQMDQB).
    assert_eq!(
        claimed[0].claim_started_at.as_deref(),
        Some("2026-08-22T00:00:00Z")
    );
    let unclaimed = ix
        .query(&TicketQuery {
            claimed: Some(false),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(unclaimed.len(), 2);
}

/// Value-keyset reads (HS2-74H84S) must select exactly the rows that
/// `checkout_order::compare` places strictly after an arbitrary key — including keys whose
/// row was edited or purged, and keys from another source that tie on every sort value —
/// so the checkout merge can resume every source from one global key.
#[test]
fn value_keyset_matches_the_checkout_order_for_every_sort_and_arbitrary_keys() {
    use hotsheet_ticketing::checkout_order::{AfterKey, MergeKey, compare};

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    // Deliberate ties: shared timestamps, priorities, case-folded titles, and statuses.
    let seeds = [
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB0",
            "2026-08-19T00:00:00Z",
            "beta",
            Priority::High,
            Status::NotStarted,
        ),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB1",
            "2026-08-19T00:00:00Z",
            "Beta",
            Priority::High,
            Status::Started,
        ),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB2",
            "2026-08-18T00:00:00Z",
            "alpha",
            Priority::Low,
            Status::NotStarted,
        ),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB3",
            "2026-08-20T00:00:00Z",
            "Élan",
            Priority::High,
            Status::Backlog,
        ),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB4",
            "2026-08-19T00:00:00Z",
            "zeta",
            Priority::Default,
            Status::NotStarted,
        ),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB5",
            "2026-08-18T00:00:00Z",
            "BETA",
            Priority::Default,
            Status::Started,
        ),
    ];
    for (id, now, title, priority, status) in seeds {
        ops::create(
            &store,
            ulid(id),
            "HS",
            Timestamp::new(now),
            NewTicket {
                title: title.into(),
                category: "task".into(),
                priority,
                status,
                ..Default::default()
            },
        )
        .unwrap();
    }
    // HS2-RD4M29: completed tickets with tied, distinct, and missing confidence scores.
    for (id, now, score) in [
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB3",
            "2026-08-20T00:00:00Z",
            Some(40),
        ),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB4",
            "2026-08-19T00:00:00Z",
            Some(40),
        ),
        ("01ARZ3NDEKTSV4RRFFQ69G5FB5", "2026-08-18T00:00:00Z", None),
        (
            "01ARZ3NDEKTSV4RRFFQ69G5FB2",
            "2026-08-18T00:00:00Z",
            Some(95),
        ),
    ] {
        complete_with_score(&store, id, now, score);
    }
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();

    let keyed = |rows: Vec<TicketRow>| {
        rows.into_iter()
            .map(|mut row| {
                row.set_connection("store-m");
                MergeKey::from_row(&row)
            })
            .collect::<Vec<_>>()
    };
    for sort in [
        SortKey::Id,
        SortKey::Created,
        SortKey::Updated,
        SortKey::Priority,
        SortKey::Status,
        SortKey::Title,
        SortKey::Confidence,
    ] {
        for descending in [false, true] {
            let base = TicketQuery {
                sort,
                descending,
                ..Default::default()
            };
            let full = keyed(index.query(&base).unwrap());
            let mut expected_order = full.clone();
            expected_order.sort_by(|left, right| compare(left, right, sort, descending));
            assert_eq!(
                full, expected_order,
                "index order is checkout order: {sort:?} {descending}"
            );

            // Probe with every row's own key, the same values under a lower and a higher
            // foreign connection (cross-source ties), and edited copies (the boundary row's
            // sort values changed since it was emitted).
            let mut probes = Vec::new();
            for key in &full {
                probes.push(key.clone());
                for connection in ["a-store", "z-store"] {
                    probes.push(MergeKey {
                        qualified_id: format!("{connection}:{}", key.native_id),
                        ..key.clone()
                    });
                }
                probes.push(MergeKey {
                    updated_at: "2026-08-19T00:00:00.5Z".into(),
                    created_at: "2026-08-19T00:00:00.5Z".into(),
                    native_id: format!("{}X", key.native_id),
                    qualified_id: format!("store-m:{}X", key.native_id),
                    ..key.clone()
                });
            }
            for probe in probes {
                let query = TicketQuery {
                    after_key: Some(AfterKey {
                        key: probe.clone(),
                        connection_id: "store-m".into(),
                    }),
                    ..base.clone()
                };
                let expected = full
                    .iter()
                    .filter(|key| compare(key, &probe, sort, descending).is_gt())
                    .cloned()
                    .collect::<Vec<_>>();
                assert_eq!(
                    keyed(index.query(&query).unwrap()),
                    expected,
                    "index {sort:?} descending={descending} after {probe:?}"
                );
                let scanned = ops::query(&store, &query)
                    .unwrap()
                    .into_iter()
                    .map(|ticket| ticket.id.to_string())
                    .collect::<HashSet<_>>();
                assert_eq!(
                    scanned,
                    expected
                        .iter()
                        .map(|key| key.native_id.clone())
                        .collect::<HashSet<_>>(),
                    "file scan {sort:?} descending={descending} after {probe:?}"
                );
            }
        }
    }
}

#[test]
fn hs2_n9jzeb_default_index_uses_the_canonical_store_path_and_schema() {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().join("machine-home");
    let store = temp.path().join("store");
    std::fs::create_dir(&store).unwrap();
    let canonical = hotsheet_sync::paths::canonicalize(&store).unwrap();
    let key = hash_bytes(canonical.to_string_lossy().as_bytes());
    let expected = home.join("index").join(index_file_name(&key[..16]));

    assert_eq!(default_index_path(&home, &store).unwrap(), expected);
    let alias = store.join("..").join("store");
    assert_eq!(default_index_path(&home, &alias).unwrap(), expected);
    assert!(home.join("index").is_dir());
}

#[test]
fn hs2_6g4m4d_timestamp_order_and_both_keysets_match_the_file_scan() {
    use hotsheet_ticketing::checkout_order::{AfterKey, MergeKey};

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let seeds = [
        "2026-08-19T12:35:53.788058-08:00",
        "2026-08-19T20:35:53.7880581Z",
        "z-legacy",
        "2026-08-19T20:35:53.788058Z",
        "2026-08-19T20:35:53.788Z",
        "a-legacy",
        "1969-12-31T23:59:59.999999999Z",
    ];
    let ids = (0..seeds.len())
        .map(|index| ulid(&format!("01ARZ3NDEKTSV4RRFFQ69G5FB{index}")))
        .collect::<Vec<_>>();
    for (&id, timestamp) in ids.iter().zip(seeds) {
        ops::create(
            &store,
            id,
            "HS",
            Timestamp::new(timestamp),
            NewTicket {
                title: "Same title".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();

    for sort in [
        SortKey::Created,
        SortKey::Updated,
        SortKey::Priority,
        SortKey::Status,
        SortKey::Title,
        SortKey::Confidence,
    ] {
        for descending in [false, true] {
            let date_sort = matches!(sort, SortKey::Created | SortKey::Updated);
            let mut order = if date_sort {
                [5, 2, 6, 4, 0, 3, 1]
            } else {
                [1, 0, 3, 4, 6, 2, 5]
            };
            if date_sort && descending {
                order.reverse();
            }
            let expected = order.map(|index| ids[index].to_string());
            let base = TicketQuery {
                sort,
                descending,
                ..Default::default()
            };
            let indexed = |query: &TicketQuery| index.query(query).unwrap();
            let scanned = |query: &TicketQuery| {
                ops::query(&store, query)
                    .unwrap()
                    .iter()
                    .map(|row| row.id.to_string())
                    .collect::<Vec<_>>()
            };
            let row_ids =
                |rows: &[TicketRow]| rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
            let all = indexed(&base);
            assert_eq!(row_ids(&all), expected, "{sort:?} {descending}");
            assert_eq!(scanned(&base), expected, "{sort:?} {descending}");

            for (position, mut boundary) in all.into_iter().enumerate() {
                boundary.set_connection("local");
                let value_query = TicketQuery {
                    after_key: Some(AfterKey {
                        key: MergeKey::from_row(&boundary),
                        connection_id: "local".into(),
                    }),
                    limit: Some(1),
                    ..base.clone()
                };
                let anchor_query = TicketQuery {
                    page_after: Some(ulid(&boundary.id)),
                    after_key: None,
                    ..value_query.clone()
                };
                let next = &expected[(position + 1)..(position + 2).min(expected.len())];
                for query in [&value_query, &anchor_query] {
                    assert_eq!(row_ids(&indexed(query)), next, "{sort:?} {descending}");
                    assert_eq!(scanned(query), next, "{sort:?} {descending}");
                }
            }
        }
    }
}

#[test]
fn hs2_6g4m4d_timestamp_keys_survive_reopen_and_follow_a_reconciled_edit() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let edited_id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let other_id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
    for (id, timestamp) in [
        (edited_id, "2026-08-19T20:35:53.788Z"),
        (other_id, "2026-08-19T20:35:53.788058Z"),
    ] {
        ops::create(
            &store,
            id,
            "HS",
            Timestamp::new(timestamp),
            NewTicket {
                title: id.to_string(),
                ..Default::default()
            },
        )
        .unwrap();
    }

    let db = dir.path().join(index_file_name("timestamp-order"));
    let index = Index::open_reconciled(&db, &store).unwrap();
    let rows = |index: &Index, sort| {
        index
            .query(&TicketQuery {
                sort,
                ..Default::default()
            })
            .unwrap()
    };
    for sort in [SortKey::Created, SortKey::Updated] {
        assert_eq!(rows(&index, sort)[0].id, edited_id.to_string());
    }

    let changed = "2026-08-19T12:35:53.7880581-0800";
    let mut ticket = store.read_ticket(&edited_id).unwrap();
    ticket.created_at = Timestamp::new(changed);
    ticket.updated_at = Timestamp::new(changed);
    store.write_ticket(&ticket).unwrap();
    index.reconcile(&store).unwrap();
    for sort in [SortKey::Created, SortKey::Updated] {
        assert_eq!(rows(&index, sort)[0].id, other_id.to_string());
    }
    drop(index);

    let reopened = Index::open_reconciled(&db, &store).unwrap();
    for sort in [SortKey::Created, SortKey::Updated] {
        let rows = rows(&reopened, sort);
        assert_eq!(rows[0].id, other_id.to_string());
        assert_eq!(rows[1].id, edited_id.to_string());
        assert_eq!(rows[1].created_at.as_deref(), Some(changed));
        assert_eq!(rows[1].updated_at.as_deref(), Some(changed));
    }
}

#[test]
fn index_file_name_is_scoped_by_schema_version_so_builds_never_share_a_file() {
    // HS2-8ZM4PT: an older build rebuilding the shared file at its own schema dropped
    // columns under a newer running process. Each schema generation owns its own file.
    let name = index_file_name("0123456789abcdef");
    assert_eq!(name, format!("0123456789abcdef.v{SCHEMA_VERSION}.sqlite"));
    assert_ne!(
        name, "0123456789abcdef.sqlite",
        "must not collide with the unversioned legacy file"
    );

    // A file another (older) generation rebuilt at its schema is left alone: this build's
    // file keeps its schema and rows.
    let (dir, store, _) = seeded();
    let ours = dir.path().join(index_file_name("k"));
    let older = dir.path().join(format!("k.v{}.sqlite", SCHEMA_VERSION - 1));
    let ix = Index::open_reconciled(&ours, &store).unwrap();
    let before = ix.ticket_count().unwrap();
    {
        let conn = Connection::open(&older).unwrap();
        conn.execute_batch(
            "CREATE TABLE index_meta(key TEXT PRIMARY KEY, value TEXT); \
             INSERT INTO index_meta VALUES('schema_version','0'); CREATE TABLE tickets(id TEXT);",
        )
        .unwrap();
    }
    let reopened = Index::open_reconciled(&ours, &store).unwrap();
    assert_eq!(reopened.ticket_count().unwrap(), before);
    assert_eq!(ix.ticket_count().unwrap(), before);
}

#[test]
fn concurrent_opens_of_a_fresh_index_file_all_succeed_and_keep_one_file() {
    // HS2-SY8T90: the server and the app's setup refresh opened the same brand-new index
    // at once. Unserialized schema creation raced (`PRIMARY KEY constraint failed` on
    // `schema_version`), and the loser then deleted the winner's live file.
    let (dir, store, _) = seeded();
    let expected = Index::open_in_memory("x")
        .unwrap()
        .rebuild_from_store(&store)
        .unwrap();
    for round in 0..8 {
        let path = dir.path().join(format!("race-{round}.sqlite"));
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(6));
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let (path, root, barrier) =
                    (path.clone(), store.root().to_path_buf(), barrier.clone());
                std::thread::spawn(move || {
                    let store = FsStore::open(&root).unwrap();
                    barrier.wait();
                    let index = Index::open_reconciled(&path, &store).expect("concurrent open");
                    index.ticket_count().unwrap()
                })
            })
            .collect();
        for handle in handles {
            assert_eq!(handle.join().unwrap(), expected, "round {round}");
        }
        // One shared file survives with the full schema and rows.
        let reopened = Index::open_reconciled(&path, &store).unwrap();
        assert_eq!(reopened.ticket_count().unwrap(), expected);
    }
}

#[test]
fn an_unreadable_index_file_is_still_rebuilt_but_a_busy_one_is_not_deleted() {
    let (dir, store, _) = seeded();
    let expected = Index::open_in_memory("x")
        .unwrap()
        .rebuild_from_store(&store)
        .unwrap();

    // Garbage bytes are genuine corruption: discard and rebuild.
    let garbage = dir.path().join("garbage.sqlite");
    std::fs::write(&garbage, vec![0x5a; 8192]).unwrap();
    assert_eq!(
        Index::open_reconciled(&garbage, &store)
            .unwrap()
            .ticket_count()
            .unwrap(),
        expected
    );

    // A writer holding the lock makes a second opener wait (busy timeout), not delete it.
    let held = dir.path().join("held.sqlite");
    let first = Index::open_reconciled(&held, &store).unwrap();
    first.conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let opener = {
        let (held, root) = (held.clone(), store.root().to_path_buf());
        std::thread::spawn(move || {
            let store = FsStore::open(&root).unwrap();
            Index::open_reconciled(&held, &store).map(|index| index.ticket_count().unwrap())
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    first.conn.execute_batch("COMMIT").unwrap();
    assert_eq!(opener.join().unwrap().unwrap(), expected);
    assert_eq!(
        first.ticket_count().unwrap(),
        expected,
        "the first process's file was not deleted"
    );
}

/// HS2-Y0PAEM: index files from older schema generations (and unversioned pre-HS2-8ZM4PT
/// files) are pruned with their sidecars; the current generation, newer generations, and
/// unrelated files are kept.
#[test]
fn prune_removes_only_idle_older_generation_index_files() {
    let (_store_dir, store, _) = seeded();
    let dir = tempfile::tempdir().unwrap();
    let older = dir
        .path()
        .join(format!("aaaa.v{}.sqlite", SCHEMA_VERSION - 1));
    let legacy = dir.path().join("bbbb.sqlite");
    let current = dir.path().join(index_file_name("aaaa"));
    let newer = dir
        .path()
        .join(format!("aaaa.v{}.sqlite", SCHEMA_VERSION + 1));
    let unrelated = dir.path().join("notes.txt");
    for path in [&older, &legacy, &current, &newer] {
        // Real WAL-mode index files, closed again (like a crashed or exited older build).
        drop(Index::open_reconciled(path, &store).unwrap());
    }
    std::fs::write(&unrelated, "keep me").unwrap();
    std::fs::write(sidecar(&legacy, "-wal"), b"").unwrap();
    std::fs::write(sidecar(&legacy, "-shm"), b"").unwrap();

    let report = prune_stale_index_files(dir.path()).unwrap();
    let mut removed = report.removed.clone();
    removed.sort();
    let mut expected = vec![older.clone(), legacy.clone()];
    expected.sort();
    assert_eq!(removed, expected);
    assert!(report.in_use.is_empty());
    for gone in [&older, &legacy] {
        assert!(!gone.exists(), "{} pruned", gone.display());
        for suffix in ["-wal", "-shm", "-journal"] {
            assert!(!sidecar(gone, suffix).exists(), "{suffix} sidecar pruned");
        }
    }
    for kept in [&current, &newer, &unrelated] {
        assert!(kept.exists(), "{} kept", kept.display());
    }
    // The current generation is still a working index.
    let reopened = Index::open_reconciled(&current, &store).unwrap();
    assert!(reopened.ticket_count().unwrap() > 0);

    // Idempotent: a second prune has nothing left to do.
    assert_eq!(
        prune_stale_index_files(dir.path()).unwrap(),
        PruneReport::default()
    );
}

/// HS2-Y0PAEM: a stale file a live connection holds open (an older build still running)
/// is never deleted; it is reported in use and pruned once that connection goes away.
/// Walks open → prune (kept) → write while held → prune (kept) → second opener → close →
/// prune (removed).
#[test]
fn prune_never_deletes_a_stale_index_a_live_connection_holds() {
    let (_store_dir, store, _) = seeded();
    let dir = tempfile::tempdir().unwrap();
    let held_path = dir
        .path()
        .join(format!("cccc.v{}.sqlite", SCHEMA_VERSION - 1));
    let held = Index::open_reconciled(&held_path, &store).unwrap();
    let count = held.ticket_count().unwrap();

    let report = prune_stale_index_files(dir.path()).unwrap();
    assert_eq!(report.in_use, vec![held_path.clone()]);
    assert!(report.removed.is_empty());
    assert!(held_path.exists());

    // The holder keeps working normally after the failed probe (its locks are intact).
    held.rebuild_from_store(&store).unwrap();
    assert_eq!(held.ticket_count().unwrap(), count);
    let again = prune_stale_index_files(dir.path()).unwrap();
    assert_eq!(again.in_use, vec![held_path.clone()]);

    // Another opener still reads the same live file (not a recreated empty one).
    let second = Index::open_reconciled(&held_path, &store).unwrap();
    assert_eq!(second.ticket_count().unwrap(), count);
    drop(second);
    assert_eq!(
        prune_stale_index_files(dir.path()).unwrap().in_use,
        vec![held_path.clone()],
        "still held by the first connection"
    );

    drop(held);
    let report = prune_stale_index_files(dir.path()).unwrap();
    assert_eq!(report.removed, vec![held_path.clone()]);
    assert!(!held_path.exists());
    assert!(!sidecar(&held_path, "-wal").exists());
}

const PRUNE_HOLDER_ENV: &str = "HS2_PRUNE_TEST_HOLD_INDEX";

/// Child-process half of [`prune_never_deletes_a_stale_index_another_process_holds`]:
/// a no-op unless that test re-executes this binary with [`PRUNE_HOLDER_ENV`] set. It then
/// opens the given index (as an older build's server would), reports `ready`, and holds
/// the file open until its stdin closes.
#[test]
fn prune_holder_child_process() {
    let Ok(path) = std::env::var(PRUNE_HOLDER_ENV) else {
        return;
    };
    let index = Index::open(std::path::Path::new(&path), "holder").unwrap();
    assert!(index.ticket_count().is_ok());
    println!("ready");
    use std::io::Write as _;
    std::io::stdout().flush().unwrap();
    let mut sink = String::new();
    let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut sink);
    drop(index);
}

/// HS2-Y0PAEM: the real hazard is another *process* (an older build's server) using a
/// stale generation's file. SQLite's file locks are the evidence: while that process holds
/// the file the prune keeps it; once the process exits, the prune removes it.
#[test]
fn prune_never_deletes_a_stale_index_another_process_holds() {
    use std::io::BufRead as _;
    let dir = tempfile::tempdir().unwrap();
    let held_path = dir
        .path()
        .join(format!("eeee.v{}.sqlite", SCHEMA_VERSION - 1));
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "tests::prune_holder_child_process",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(PRUNE_HOLDER_ENV, &held_path)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while stdout.read_line(&mut line).unwrap() > 0 && !line.contains("ready") {
        line.clear();
    }
    assert!(line.contains("ready"), "holder process opened the index");

    let report = prune_stale_index_files(dir.path()).unwrap();
    assert_eq!(report.in_use, vec![held_path.clone()]);
    assert!(held_path.exists(), "a file another process holds is kept");

    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    let report = prune_stale_index_files(dir.path()).unwrap();
    assert_eq!(report.removed, vec![held_path.clone()]);
    assert!(!held_path.exists());
}

/// HS2-Y0PAEM: a stale file that is not a database at all is removed; a missing index
/// directory is an empty report, not an error.
#[test]
fn prune_removes_corrupt_stale_files_and_tolerates_a_missing_dir() {
    let dir = tempfile::tempdir().unwrap();
    let garbage = dir.path().join("dddd.v1.sqlite");
    std::fs::write(&garbage, vec![0x5a; 8192]).unwrap();
    let report = prune_stale_index_files(dir.path()).unwrap();
    assert_eq!(report.removed, vec![garbage.clone()]);
    assert!(!garbage.exists());

    assert_eq!(
        prune_stale_index_files(&dir.path().join("missing")).unwrap(),
        PruneReport::default()
    );
}

/// Complete a ticket at `now` with an optional scored completing note (HS2-RD4M29).
fn complete_with_score(store: &FsStore, id: &str, now: &str, score: Option<u64>) {
    let id = ulid(id);
    ops::update(
        store,
        &id,
        Timestamp::new(now),
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    ops::add_note_with_metadata(
        store,
        &id,
        Ulid::new(),
        Timestamp::new(now),
        hotsheet_model::NoteKind::Regular,
        ops::NoteMetadataInput {
            kind_explicit: false,
            human_edited: false,
            summary: None,
            confidence: score.map(|value| hotsheet_model::Confidence::new(value).unwrap()),
            actor: None,
            ai_feedback: None,
            response_to: None,
        },
        "done".into(),
    )
    .unwrap();
}

#[test]
fn confidence_column_filters_and_sorts_like_the_file_scan() {
    let (_d, store, index) = seeded();
    // FB2 is already completed: give it a score, then complete FB1 with a low one.
    complete_with_score(
        &store,
        "01ARZ3NDEKTSV4RRFFQ69G5FB2",
        "2026-08-19T00:00:00Z",
        Some(88),
    );
    complete_with_score(
        &store,
        "01ARZ3NDEKTSV4RRFFQ69G5FB1",
        "2026-08-19T00:00:00Z",
        Some(35),
    );
    for id in ["01ARZ3NDEKTSV4RRFFQ69G5FB1", "01ARZ3NDEKTSV4RRFFQ69G5FB2"] {
        let ticket = store.read_ticket(&ulid(id)).unwrap();
        index.upsert(&ticket, "x", &format!("hash-{id}")).unwrap();
    }
    let rows = index.query(&TicketQuery::default()).unwrap();
    let score = |id: &str| {
        rows.iter()
            .find(|row| row.id == id)
            .unwrap()
            .latest_confidence
    };
    assert_eq!(score("01ARZ3NDEKTSV4RRFFQ69G5FB2"), Some(88));
    assert_eq!(score("01ARZ3NDEKTSV4RRFFQ69G5FB1"), Some(35));
    assert_eq!(score("01ARZ3NDEKTSV4RRFFQ69G5FB0"), None);
    for (min, max, expected) in [
        (Some(50), None, vec!["01ARZ3NDEKTSV4RRFFQ69G5FB2"]),
        (None, Some(50), vec!["01ARZ3NDEKTSV4RRFFQ69G5FB1"]),
        (
            Some(35),
            Some(88),
            vec!["01ARZ3NDEKTSV4RRFFQ69G5FB1", "01ARZ3NDEKTSV4RRFFQ69G5FB2"],
        ),
        (
            Some(0),
            Some(100),
            vec!["01ARZ3NDEKTSV4RRFFQ69G5FB1", "01ARZ3NDEKTSV4RRFFQ69G5FB2"],
        ),
        (Some(89), Some(100), vec![]),
    ] {
        let q = TicketQuery {
            min_confidence: min,
            max_confidence: max,
            ..Default::default()
        };
        let expected = expected
            .into_iter()
            .map(String::from)
            .collect::<HashSet<_>>();
        assert_eq!(
            index_ids(&index.query(&q).unwrap()),
            expected,
            "{min:?}..{max:?}"
        );
        assert_eq!(ops_ids(&store, &q), expected, "file scan {min:?}..{max:?}");
    }
    // Least confident first, unscored last; reopening drops the derived score.
    let sorted = index
        .query(&TicketQuery {
            sort: SortKey::Confidence,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(sorted[0].id, "01ARZ3NDEKTSV4RRFFQ69G5FB1");
    assert_eq!(sorted[1].id, "01ARZ3NDEKTSV4RRFFQ69G5FB2");
    assert!(sorted[2].latest_confidence.is_none());
    let reopened = ops::update(
        &store,
        &ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
        Timestamp::new("2026-08-20T00:00:00Z"),
        TicketPatch {
            status: Some(Status::Started),
            ..Default::default()
        },
    )
    .unwrap();
    index.upsert(&reopened, "x", "hash-reopened").unwrap();
    let low = TicketQuery {
        max_confidence: Some(50),
        ..Default::default()
    };
    assert!(index.query(&low).unwrap().is_empty());
    assert!(ops_ids(&store, &low).is_empty());
}

fn marker_note(
    id: &str,
    at: &str,
    kind: hotsheet_model::NoteKind,
    explicit: bool,
) -> hotsheet_model::Note {
    hotsheet_model::Note {
        id: ulid(id),
        created_at: Timestamp::new(at),
        edited_at: Timestamp::new(at),
        kind,
        summary: None,
        confidence: None,
        feedback_for: None,
        kind_explicit: explicit,
        feedback_request: false,
        response_to: None,
        ai_feedback: None,
        human_edited: false,
        actor: None,
        text: "FEEDBACK NEEDED: acting on a line from an earlier exchange".into(),
    }
}

#[test]
fn explicit_regular_marker_note_is_not_indexed_as_needing_review_hs2_4zfb8k() {
    use hotsheet_model::NoteKind;
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let note_id = "01ARZ3NDEKTSV4RRFFQ69G5FC0";
    let row = |ix: &Index| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    let set_kind = |kind: NoteKind, explicit: bool| {
        let mut ticket = store.read_ticket(&id).unwrap();
        ticket.notes.retain(|note| note.id != ulid(note_id));
        ticket
            .notes
            .push(marker_note(note_id, "2026-08-19T01:00:00Z", kind, explicit));
        store.write_ticket(&ticket).unwrap();
    };

    // A legacy implicit regular note with the marker still opens an exchange.
    set_kind(NoteKind::Regular, false);
    ix.reconcile(&store).unwrap();
    assert!(row(&ix).feedback_needed && row(&ix).needs_review);

    // Correcting it to an explicit Regular note clears the list marker, matching details.
    set_kind(NoteKind::Regular, true);
    ix.reconcile(&store).unwrap();
    let corrected = row(&ix);
    assert!(!corrected.feedback_needed && !corrected.needs_review);
    assert_eq!(
        corrected.feedback_needed,
        store.read_ticket(&id).unwrap().feedback_needed(),
        "index row agrees with the live ticket derivation the details panel uses"
    );

    // Resetting it to an explicit feedback request reopens it; a fresh rebuild agrees.
    set_kind(NoteKind::FeedbackNeeded, true);
    ix.reconcile(&store).unwrap();
    assert!(row(&ix).needs_review);
    set_kind(NoteKind::Regular, true);
    ix.rebuild_from_store(&store).unwrap();
    assert!(!row(&ix).needs_review);
}

/// Conventions-as-code guard (HS2-4ZFB8K): the index caches `feedback_needed` per
/// content hash, so changing how it is derived without bumping `SCHEMA_VERSION` leaves
/// stale rows and lets older processes keep writing the old projection into the shared
/// file. When this projection changes, bump `SCHEMA_VERSION` and update both values.
#[test]
fn derived_feedback_projection_is_pinned_to_index_schema_version_hs2_4zfb8k() {
    use hotsheet_model::{NoteKind, Ticket};
    let ticket = |details: &str, notes: Vec<hotsheet_model::Note>| {
        let mut t = Ticket::new(
            ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
            "HS2-PIN000",
            "Pinned projection",
            "task",
            "2026-08-19T00:00:00Z",
            "2026-08-19T00:00:00Z",
        );
        t.details = details.into();
        t.notes = notes;
        t
    };
    let at = "2026-08-19T01:00:00Z";
    let id = "01ARZ3NDEKTSV4RRFFQ69G5FC0";
    let quoted = {
        let mut n = marker_note(id, at, NoteKind::Regular, false);
        n.text = "> FEEDBACK NEEDED: earlier".into();
        n
    };
    let mid_line = {
        let mut n = marker_note(id, at, NoteKind::Regular, false);
        n.text = "Discussing the FEEDBACK NEEDED marker mid-line".into();
        n
    };
    let corpus = [
        ticket("FEEDBACK NEEDED: details only", vec![]),
        ticket("", vec![mid_line]),
        ticket("", vec![marker_note(id, at, NoteKind::Regular, false)]),
        ticket("", vec![marker_note(id, at, NoteKind::Regular, true)]),
        ticket(
            "",
            vec![marker_note(id, at, NoteKind::FeedbackNeeded, true)],
        ),
        ticket("FEEDBACK NEEDED: superseded", vec![quoted]),
    ];
    let projection = corpus
        .iter()
        .map(Ticket::feedback_needed)
        .collect::<Vec<_>>();
    assert_eq!(
        (SCHEMA_VERSION, projection),
        // 23: the group columns (HS2-PDSHNN); 24: group ids (HS2-9KZSD4); 25: the claim host
        // column (HS2-DQJPW0); 26: notes infer feedback only from a line-start marker, so the
        // mid-line note no longer needs feedback (HS2-RG6Z9H); 27: the milestone and due
        // date columns (HS2-A820C1); 28: cached timestamp sort keys (HS2-6G4M4D); 29: FTS
        // multi-valued columns separate values with U+001F for the substring match (HS2-7TYHES).
        // 30: literal trigram text search (HS2-H5RN1C); 31: all Started-phase spans
        // and phase-report eligibility (HS2-9AP3M3).
        (31, vec![true, false, true, false, true, false]),
        "feedback_needed derivation changed: bump the index SCHEMA_VERSION (HS2-4ZFB8K)"
    );
}

/// HS2-DQJPW0: indexed rows report a claim's origin relative to the reading host, matching the
/// file-backed conversion, through claim, a synced remote claim, a legacy claim, and release.
#[test]
fn hs2_dqjpw0_indexed_rows_report_claim_origin() {
    use hotsheet_ticketing::claim_host::ClaimOrigin;
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let row = |ix: &Index| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    ix.rebuild_from_store(&store).unwrap();
    assert_eq!(row(&ix).claim_origin, None, "no claim");
    ops::claim(
        &store,
        &id,
        &Timestamp::new("2026-11-01T00:00:00Z"),
        Timestamp::new("2099-11-01T00:30:00Z"),
        "w1",
        None,
    )
    .unwrap();
    ix.rebuild_from_store(&store).unwrap();
    assert_eq!(row(&ix).claim_origin, Some(ClaimOrigin::Local));
    let mut synced = store.read_ticket(&id).unwrap();
    synced.claim_host = Some("01ARZ3NDEKTSV4RRFFQ69G5FZZ".into());
    store.write_ticket(&synced).unwrap();
    ix.rebuild_from_store(&store).unwrap();
    assert_eq!(row(&ix).claim_origin, Some(ClaimOrigin::Remote));
    assert_eq!(
        serde_json::to_value(row(&ix)).unwrap()["claim_origin"],
        "remote"
    );
    // Older tickets recorded neither a projected host nor a host on the claim event.
    synced.claim_host = None;
    for event in &mut synced.claim_history {
        event.host = None;
    }
    store.write_ticket(&synced).unwrap();
    ix.rebuild_from_store(&store).unwrap();
    assert_eq!(row(&ix).claim_origin, None, "legacy claim: unknown origin");
    ops::release(
        &store,
        &id,
        Timestamp::new("2026-11-01T00:01:00Z"),
        "w1",
        false,
    )
    .unwrap();
    ix.rebuild_from_store(&store).unwrap();
    assert_eq!(row(&ix).claim_origin, None);
}

/// HS2-PDSHNN / HS2-44W3TP: the group column is populated by a rebuild, follows upserts,
/// and answers the exact-group and has-group filters identically to the file scan.
#[test]
fn hs2_pdshnn_group_column_filters_and_directory_follow_the_files() {
    let (_d, store, ix) = seeded();
    let (a, b, c) = (
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
    );
    let regroup = |id: &Ulid, group: Option<&str>| {
        ops::update(
            &store,
            id,
            Timestamp::new("2026-11-01T00:00:00Z"),
            TicketPatch {
                group: Some(group.map(str::to_string)),
                ..Default::default()
            },
        )
        .unwrap()
    };
    regroup(&a, Some("Board Drag & Drop"));
    regroup(&b, Some("Überarbeitung"));
    assert!(ix.group_members().unwrap().is_empty(), "not indexed yet");
    ix.rebuild_from_store(&store).unwrap();

    let by_id = |id: &Ulid| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
            .unwrap()
    };
    assert_eq!(by_id(&a).group.as_deref(), Some("Board Drag & Drop"));
    assert_eq!(by_id(&c).group, None);
    assert!(
        !serde_json::to_value(by_id(&c))
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("group"),
        "an ungrouped row omits the field, like blocked_reason"
    );
    assert_eq!(
        serde_json::to_value(by_id(&a)).unwrap()["group"],
        "Board Drag & Drop"
    );

    let queries = [
        TicketQuery {
            group: Some("  board   DRAG & drop ".into()),
            ..Default::default()
        },
        TicketQuery {
            group: Some("ÜBERARBEITUNG".into()),
            ..Default::default()
        },
        TicketQuery {
            group: Some("board".into()),
            ..Default::default()
        },
        TicketQuery {
            group: Some("  ".into()),
            ..Default::default()
        },
        TicketQuery {
            has_group: Some(true),
            ..Default::default()
        },
        TicketQuery {
            has_group: Some(false),
            ..Default::default()
        },
        TicketQuery {
            has_group: Some(true),
            group: Some("überarbeitung".into()),
            open_only: true,
            ..Default::default()
        },
    ];
    let expected: [&[Ulid]; 7] = [&[a], &[b], &[], &[], &[a, b], &[c], &[b]];
    for (query, expected) in queries.iter().zip(expected) {
        let want: HashSet<String> = expected.iter().map(Ulid::to_string).collect();
        assert_eq!(index_ids(&ix.query(query).unwrap()), want, "{query:?}");
        assert_eq!(ops_ids(&store, query), want, "scan parity for {query:?}");
    }

    let directory = hotsheet_ticketing::groups::GroupDirectory::new(ix.group_members().unwrap());
    assert_eq!(
        directory,
        hotsheet_ticketing::groups::GroupDirectory::scan(&store).unwrap()
    );
    assert_eq!(directory.summaries(None).len(), 2);

    // An upsert follows a regroup, a clear, and a move to Trash.
    let reindex = |id: &Ulid| {
        let ticket = store.read_ticket(id).unwrap();
        ix.upsert(&ticket, "p", "h").unwrap();
    };
    regroup(&c, Some("board drag & drop"));
    reindex(&c);
    regroup(&a, None);
    reindex(&a);
    ops::update(
        &store,
        &b,
        Timestamp::new("2026-11-02T00:00:00Z"),
        TicketPatch {
            status: Some(Status::Deleted),
            ..Default::default()
        },
    )
    .unwrap();
    reindex(&b);
    let directory = hotsheet_ticketing::groups::GroupDirectory::new(ix.group_members().unwrap());
    assert_eq!(
        directory,
        hotsheet_ticketing::groups::GroupDirectory::scan(&store).unwrap()
    );
    let summaries = directory.summaries(None);
    assert_eq!(summaries.len(), 1);
    assert_eq!(
        (summaries[0].name.as_str(), summaries[0].count),
        ("board drag & drop", 1)
    );
    assert_eq!(directory.member_ids("überarbeitung"), vec![b]);

    // HS2-9KZSD4: an id is indexed as itself; a name finds it only through the ids the
    // caller resolved from the registry, with the same answer as the file scan.
    regroup(&a, Some("7K3M9P2QXA"));
    reindex(&a);
    for (query, expected) in [
        (
            TicketQuery {
                group: Some(" 7K3M9P2QXA".into()),
                ..Default::default()
            },
            vec![a],
        ),
        (
            TicketQuery {
                group: Some("Board".into()),
                ..Default::default()
            },
            vec![],
        ),
        (
            TicketQuery {
                group: Some("Board drag & drop".into()),
                group_ids: vec!["7K3M9P2QXA".into()],
                ..Default::default()
            },
            vec![a, c],
        ),
    ] {
        let want: HashSet<String> = expected.iter().map(Ulid::to_string).collect();
        assert_eq!(index_ids(&ix.query(&query).unwrap()), want, "{query:?}");
        assert_eq!(ops_ids(&store, &query), want, "scan parity for {query:?}");
    }
    let directory = hotsheet_ticketing::groups::GroupDirectory::new(ix.group_members().unwrap());
    assert_eq!(directory.member_ids("7K3M9P2QXA"), vec![a]);
}

/// HS2-PDSHNN: an index file written before the group columns existed is rebuilt, so
/// the group filter works without any manual step.
#[test]
fn hs2_pdshnn_an_index_from_before_groups_is_rebuilt_with_the_column() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    ops::create(
        &store,
        id,
        "HS",
        Timestamp::new("2026-11-01T00:00:00Z"),
        NewTicket {
            title: "grouped".into(),
            group: Some("Sprint".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let db = dir.path().join("i.sqlite");
    drop(Index::open_reconciled(&db, &store).unwrap());

    // Recreate the previous generation's shape: no group columns, the prior version.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP INDEX idx_tickets_group; ALTER TABLE tickets DROP COLUMN group_key; \
         ALTER TABLE tickets DROP COLUMN group_name; \
         UPDATE index_meta SET value='22' WHERE key='schema_version';",
    )
    .unwrap();
    drop(conn);

    let reopened = Index::open_reconciled(&db, &store).unwrap();
    let rows = reopened
        .query(&TicketQuery {
            group: Some("sprint".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(index_ids(&rows), HashSet::from([id.to_string()]));
    assert_eq!(rows[0].group.as_deref(), Some("Sprint"));
    assert_eq!(reopened.group_members().unwrap().len(), 1);
}

/// HS2-A820C1: the milestone link and own due date are indexed, filtered like the file
/// scan, and listed by `milestone_members` in every status, through link, relink, clear,
/// trash, restore, and a move tombstone.
#[test]
fn hs2_a820c1_milestone_columns_filters_and_members_follow_the_files() {
    let (_d, store, ix) = seeded();
    let (a, b, c) = (
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1"),
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2"),
    );
    let patch = |id: &Ulid, patch: TicketPatch| {
        let t = ops::update(&store, id, Timestamp::new("2026-11-01T00:00:00Z"), patch).unwrap();
        ix.upsert(&t, "p", &format!("h-{}", t.updated_at.as_str()))
            .unwrap();
        // Reindex from the file too, so the projection is the one a rebuild produces.
        t
    };
    let link = |id: &Ulid, milestone: Option<&str>, due: Option<&str>| {
        patch(
            id,
            TicketPatch {
                milestone: Some(milestone.map(str::to_string)),
                due_on: Some(due.map(str::to_string)),
                ..Default::default()
            },
        )
    };
    assert!(ix.milestone_members().unwrap().is_empty(), "empty first");
    link(&a, Some("7K3M9P2QXA"), Some("2026-12-04"));
    link(&b, Some("4N8R2T6VWX"), None);
    // c is completed and linked: still a member (finished).
    link(&c, Some("7K3M9P2QXA"), Some("2026-11-20"));
    ix.rebuild_from_store(&store).unwrap();

    let rows = |q: TicketQuery| index_ids(&ix.query(&q).unwrap());
    let check = |q: TicketQuery, expected: &[&Ulid]| {
        let expected: HashSet<String> = expected.iter().map(|id| id.to_string()).collect();
        assert_eq!(rows(q.clone()), expected, "{q:?}");
        assert_eq!(ops_ids(&store, &q), expected, "file scan agrees: {q:?}");
    };
    check(
        TicketQuery {
            milestone_ids: Some(vec!["7K3M9P2QXA".into()]),
            ..Default::default()
        },
        &[&a, &c],
    );
    check(
        TicketQuery {
            milestone_ids: Some(vec![]),
            ..Default::default()
        },
        &[],
    );
    check(
        TicketQuery {
            has_milestone: Some(false),
            ..Default::default()
        },
        &[],
    );
    check(
        TicketQuery {
            has_milestone: Some(true),
            ..Default::default()
        },
        &[&a, &b, &c],
    );
    // Effective due on or before a date: own dates, plus an open milestone's date.
    check(
        TicketQuery {
            due_before: Some("2026-11-30".into()),
            ..Default::default()
        },
        &[&c],
    );
    check(
        TicketQuery {
            due_before: Some("2026-12-04".into()),
            ..Default::default()
        },
        &[&a, &c],
    );
    check(
        TicketQuery {
            due_before: Some("2026-11-30".into()),
            due_milestone_ids: vec!["4N8R2T6VWX".into()],
            ..Default::default()
        },
        &[&b, &c],
    );

    let by_id = |id: &Ulid| {
        ix.query(&TicketQuery::default())
            .unwrap()
            .into_iter()
            .find(|row| row.id == id.to_string())
    };
    let row = by_id(&a).unwrap();
    assert_eq!(
        (row.milestone.as_deref(), row.due_on.as_deref()),
        (Some("7K3M9P2QXA"), Some("2026-12-04"))
    );

    // Relink, then clear: the column follows; a cleared row omits both keys.
    link(&a, Some("4N8R2T6VWX"), None);
    link(&a, None, None);
    let row = serde_json::to_value(by_id(&a).unwrap()).unwrap();
    assert!(row.get("milestone").is_none() && row.get("due_on").is_none());

    // Trash and restore: a trashed member is still listed (counted as dropped).
    patch(
        &b,
        TicketPatch {
            status: Some(Status::Deleted),
            ..Default::default()
        },
    );
    let members = |ix: &Index| {
        let mut ids: Vec<(String, Option<String>)> = ix
            .milestone_members()
            .unwrap()
            .into_iter()
            .map(|row| (row.id, row.status))
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(
        members(&ix),
        vec![
            (b.to_string(), Some("deleted".into())),
            (c.to_string(), Some("completed".into())),
        ]
    );
    patch(
        &b,
        TicketPatch {
            status: Some(Status::NotStarted),
            ..Default::default()
        },
    );
    assert_eq!(members(&ix)[0], (b.to_string(), Some("not_started".into())));

    // A hand-edited due date that is not a date never matches a due filter.
    let mut odd = store.read_ticket(&a).unwrap();
    odd.due_on = Some("2026-02-30".into());
    store.write_ticket(&odd).unwrap();
    ix.rebuild_from_store(&store).unwrap();
    check(
        TicketQuery {
            due_before: Some("2099-01-01".into()),
            ..Default::default()
        },
        &[&c],
    );
}

/// HS2-A820C1: an index file from before the milestone columns (schema 26) is rebuilt, so
/// the milestone filter and members work without a manual step, and no ticket file is
/// rewritten.
#[test]
fn hs2_a820c1_an_index_from_before_milestones_is_rebuilt_with_the_columns() {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    ops::create(
        &store,
        id,
        "HS",
        Timestamp::new("2026-11-01T00:00:00Z"),
        NewTicket {
            title: "linked".into(),
            milestone: Some("7K3M9P2QXA".into()),
            due_on: Some("2026-12-04".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let file = store.ticket_path(&id);
    let before = std::fs::read(&file).unwrap();
    let db = dir.path().join("i.sqlite");
    drop(Index::open_reconciled(&db, &store).unwrap());

    // Recreate the previous generation's shape: no milestone columns, version 26.
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "DROP INDEX idx_tickets_milestone; ALTER TABLE tickets DROP COLUMN milestone_id; \
         ALTER TABLE tickets DROP COLUMN due_on; \
         UPDATE index_meta SET value='26' WHERE key='schema_version';",
    )
    .unwrap();
    drop(conn);

    let reopened = Index::open_reconciled(&db, &store).unwrap();
    let rows = reopened
        .query(&TicketQuery {
            milestone_ids: Some(vec!["7K3M9P2QXA".into()]),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(index_ids(&rows), HashSet::from([id.to_string()]));
    assert_eq!(rows[0].due_on.as_deref(), Some("2026-12-04"));
    assert_eq!(reopened.milestone_members().unwrap().len(), 1);
    assert_eq!(
        std::fs::read(&file).unwrap(),
        before,
        "no ticket file rewritten"
    );
}

/// HS2-VGPV7R: every store-evaluable `is:` state filters in SQL exactly as the file scan
/// and the saved-view evaluator do, alone and combined, before a bounded page.
#[test]
fn hs2_vgpv7r_lifecycle_states_match_the_file_scan_and_saved_views() {
    use hotsheet_model::{CloseReason, ReviewKind, ReviewRequest};
    use hotsheet_ticketing::TicketLifecycle;
    use hotsheet_ticketing::saved_views::ViewQuery;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let at = Timestamp::new("2026-08-19T00:00:00Z");
    // (status, up_next, close_reason, review requested, AI creator, blocked reason)
    type Shape = (
        Status,
        bool,
        Option<CloseReason>,
        bool,
        bool,
        Option<&'static str>,
    );
    let shapes: [Shape; 12] = [
        (Status::NotStarted, true, None, false, false, None),
        (Status::Started, true, None, true, false, None),
        (
            Status::Started,
            false,
            None,
            false,
            true,
            Some("waits on a release"),
        ),
        (Status::Started, false, None, false, false, Some("   ")),
        (Status::Completed, true, None, false, false, None),
        (
            Status::Completed,
            false,
            Some(CloseReason::Duplicate),
            false,
            true,
            None,
        ),
        (Status::Verified, false, None, true, false, None),
        (Status::Backlog, false, None, false, false, None),
        (
            Status::Backlog,
            false,
            Some(CloseReason::NotPlanned),
            false,
            false,
            None,
        ),
        (
            Status::Archive,
            false,
            Some(CloseReason::Obsolete),
            false,
            false,
            None,
        ),
        (Status::Deleted, false, None, false, false, None),
        (
            Status::NotStarted,
            false,
            None,
            false,
            true,
            Some("blocked"),
        ),
    ];
    for (n, (status, up_next, close_reason, review, ai, blocked)) in shapes.into_iter().enumerate()
    {
        let created = ops::create(
            &store,
            ulid(&format!("01ARZ3NDEKTSV4RRFFQ69G5F{n:02}")),
            "HS",
            at.clone(),
            NewTicket {
                title: format!("shape {n}"),
                ..Default::default()
            },
        )
        .unwrap();
        let mut ticket = store.read_ticket(&created.id).unwrap();
        ticket.status = status;
        ticket.up_next = up_next;
        ticket.close_reason = close_reason;
        ticket.blocked_reason = blocked.map(str::to_owned);
        if review {
            ticket.review_requests.push(ReviewRequest {
                who: "reviewer@example.com".into(),
                kind: ReviewKind::Review,
                by: created.id,
                at: at.clone(),
                requested_by: None,
            });
        }
        if ai {
            ticket.created_by = Some(hotsheet_model::NoteActor {
                role: hotsheet_model::AttachmentActorRole::Ai,
                id: Some("fixture-ai".into()),
                on_behalf_of: None,
            });
        }
        // HS2-M9F08J: leases around the evaluation time; only shape 1 is live.
        let lease = match n {
            1 | 4 => Some("2026-08-19T00:00:01Z"),
            2 => Some("2026-08-18T23:59:59Z"),
            0 => Some("not a time"),
            _ => None,
        };
        if let Some(lease) = lease {
            ticket.claimed_by = Some("fixture-worker".into());
            ticket.claim_lease_expires_at = Some(Timestamp::new(lease));
        }
        store.write_ticket(&ticket).unwrap();
    }
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    let tickets = store.list_tickets().unwrap();
    let now = at.instant().unwrap();

    let mut sets: Vec<Vec<(&str, TicketLifecycle)>> = TicketLifecycle::ALL
        .iter()
        .map(|state| vec![*state])
        .collect();
    sets.push(vec![
        ("open", TicketLifecycle::Open),
        ("needs-review", TicketLifecycle::NeedsReview),
    ]);
    sets.push(vec![
        ("closed", TicketLifecycle::Closed),
        ("ai-created", TicketLifecycle::AiCreated),
    ]);
    sets.push(vec![
        ("started", TicketLifecycle::Started),
        ("completed", TicketLifecycle::Completed),
    ]);
    for set in sets {
        let query = TicketQuery {
            lifecycles: set.iter().map(|(_, state)| *state).collect(),
            lifecycle_now: Some(now),
            ..Default::default()
        };
        let indexed = index_ids(&index.query(&query).unwrap());
        let names = set.iter().map(|(name, _)| *name).collect::<Vec<_>>();
        assert_eq!(indexed, ops_ids(&store, &query), "{names:?}");
        let view = ViewQuery::parse(
            &names
                .iter()
                .map(|name| format!("is:{name}"))
                .collect::<Vec<_>>()
                .join(" "),
        );
        let viewed = tickets
            .iter()
            .filter(|t| t.status != Status::Deleted && view.matches(t, now))
            .map(|t| t.id.to_string())
            .collect::<HashSet<_>>();
        assert_eq!(indexed, viewed, "{names:?}");
    }
    let sample = |states: Vec<TicketLifecycle>| {
        index_ids(
            &index
                .query(&TicketQuery {
                    lifecycles: states,
                    lifecycle_now: Some(now),
                    ..Default::default()
                })
                .unwrap(),
        )
        .len()
    };
    assert_eq!(sample(vec![TicketLifecycle::Closed]), 5);
    assert_eq!(sample(vec![TicketLifecycle::Blocked]), 2);
    assert_eq!(sample(vec![TicketLifecycle::Active]), 1);
    assert_eq!(
        sample(vec![TicketLifecycle::Started, TicketLifecycle::Completed]),
        0
    );
    let page = index
        .query(&TicketQuery {
            lifecycles: vec![TicketLifecycle::Open],
            limit: Some(2),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(page.len(), 2, "the state filters before the bounded page");
}

/// HS2-27QCGC: a Boolean search compiled to SQL matches the file scan's evaluation of the
/// same expression, before a bounded page; client-only terms refuse to compile.
#[test]
fn hs2_27qcgc_boolean_expressions_match_the_file_scan() {
    use hotsheet_ticketing::saved_views::search_expression;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let at = Timestamp::new("2026-08-19T00:00:00Z");
    // (title, status, tags, category, group)
    type Shape<'a> = (&'a str, Status, &'a [&'a str], &'a str, Option<&'a str>);
    let shapes: [Shape; 6] = [
        (
            "Login bug",
            Status::Started,
            &["ui", "Auth"],
            "bug",
            Some("7K3M9P2QXA"),
        ),
        (
            "Search feature",
            Status::NotStarted,
            &["ui"],
            "feature",
            None,
        ),
        (
            "Old cleanup",
            Status::Completed,
            &[],
            "task",
            Some("legacy board"),
        ),
        (
            "Backlog idea",
            Status::Backlog,
            &["later"],
            "requirement_change",
            None,
        ),
        ("Blocked fix", Status::Started, &["auth"], "bug", None),
        ("Archived note", Status::Archive, &[], "issue", None),
    ];
    for (n, (title, status, tags, category, group)) in shapes.into_iter().enumerate() {
        let created = ops::create(
            &store,
            ulid(&format!("01ARZ3NDEKTSV4RRFFQ69G5F{n:02}")),
            "HS",
            at.clone(),
            NewTicket {
                title: title.into(),
                category: category.into(),
                tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
                ..Default::default()
            },
        )
        .unwrap();
        let mut ticket = store.read_ticket(&created.id).unwrap();
        ticket.status = status;
        ticket.group = group.map(str::to_owned);
        if title == "Blocked fix" {
            ticket.blocked_reason = Some("waits on a release".into());
        }
        // HS2-958JQ1: two tickets in one milestone.
        if matches!(title, "Login bug" | "Backlog idea") {
            ticket.milestone = Some("01MILESTONE0000000000000001".into());
        }
        if title == "Archived note" {
            ticket.milestone = Some("01MILESTONE0000000000000002".into());
        }
        // HS2-F3WJ5Z: two human intakes, one AI ticket, and the rest with no recorded creator.
        ticket.created_by = match title {
            "Login bug" | "Backlog idea" => Some(hotsheet_model::NoteActor::new(
                hotsheet_model::AttachmentActorRole::Human,
                Some("UX-Review".into()),
            )),
            "Blocked fix" => Some(hotsheet_model::NoteActor::new(
                hotsheet_model::AttachmentActorRole::Ai,
                Some("claude-split".into()),
            )),
            _ => None,
        };
        // HS2-QZQQAD: one urgent, one high and one lowest ticket; the rest keep the default.
        ticket.priority = match title {
            "Login bug" => hotsheet_model::Priority::Highest,
            "Blocked fix" => hotsheet_model::Priority::High,
            "Archived note" => hotsheet_model::Priority::Lowest,
            _ => hotsheet_model::Priority::Default,
        };
        store.write_ticket(&ticket).unwrap();
    }
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    let now = at.instant().unwrap();
    let query = |text: &str| TicketQuery {
        expression: Some((
            text.to_owned(),
            search_expression(text, now).unwrap_or_else(|error| panic!("{text}: {error}")),
        )),
        lifecycle_now: Some(now),
        ..Default::default()
    };
    for (text, expected) in [
        ("tag:ui AND NOT is:started", 1),
        ("tag:auth OR type:feature", 3),
        ("(is:open OR is:backlog) AND NOT tag:ui", 2),
        ("NOT (is:closed OR is:backlog)", 3),
        ("group:\"Legacy   Board\" OR type:requirement-change", 2),
        ("is:blocked OR has:group", 3),
        ("tag:AUTH is:started", 2),
        ("login OR cleanup", 2),
        ("created-after:2026-08-18 AND NOT is:archived", 5),
        ("created-before:2026-08-18 OR is:verified", 0),
        (
            "milestone:01MILESTONE0000000000000001 AND NOT is:backlog",
            1,
        ),
        ("NOT has:milestone AND tag:ui", 1),
        ("has:milestone OR is:archived", 3),
        // HS2-54PCWK: unassigned rows and rows linked elsewhere both satisfy NOT.
        ("NOT milestone:01MILESTONE0000000000000001", 4),
        (
            "NOT (milestone:01MILESTONE0000000000000001 OR is:archived) AND (tag:ui OR tag:auth)",
            2,
        ),
        ("created-by:ux-review", 2),
        ("created-by:\"UX-REVIEW\" AND tag:ui", 1),
        ("created-by:ai OR created-by:human", 3),
        // Rows with no recorded creator satisfy NOT, as the evaluator reads them.
        ("NOT created-by:ux-review", 4),
        ("tag:auth AND NOT created-by:ai", 1),
        ("priority:default", 3),
        ("PRIORITY:urgent OR priority:\"High\"", 2),
        ("tag:auth AND NOT priority:highest", 1),
        ("NOT priority:default AND NOT is:archived", 2),
        ("priority:lowest OR priority:low", 1),
    ] {
        let indexed = index_ids(&index.query(&query(text)).unwrap());
        assert_eq!(indexed, ops_ids(&store, &query(text)), "{text}");
        assert_eq!(indexed.len(), expected, "{text}");
    }
    let page = index
        .query(&TicketQuery {
            limit: Some(1),
            ..query("tag:ui OR tag:auth")
        })
        .unwrap();
    assert_eq!(
        page.len(),
        1,
        "the expression filters before the bounded page"
    );
    for client_only in ["has:commit OR tag:ui", "NOT is:overdue", "due:<7d"] {
        assert!(
            search_expression(client_only, now).is_err(),
            "{client_only}"
        );
    }
}

#[test]
fn hs2_95heeq_checkout_due_and_commit_expressions_match_file_queries() {
    use hotsheet_ticketing::project_time_zone::{ProjectTimeZone, resolve_time_zone};
    use hotsheet_ticketing::saved_views::checkout_search_expression;
    use hotsheet_ticketing::search_expression::{CheckoutSearchContext, CommitReferences};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    // March 7 ended in UTC, but has four hours left in Los Angeles.
    let at = Timestamp::new("2026-03-08T04:00:00Z");
    let mut mentioned = String::new();
    for (n, (status, milestone, due_on)) in [
        (Status::Started, Some("open"), None),
        (Status::Backlog, Some("open"), Some("2026-03-06")),
        (Status::NotStarted, Some("closed"), None),
        (Status::Completed, None, Some("2026-03-06")),
        (Status::NotStarted, Some("open"), Some("2026-03-10")),
        (Status::NotStarted, None, Some("2026-03-20")),
    ]
    .into_iter()
    .enumerate()
    {
        let created = ops::create(
            &store,
            ulid(&format!("01ARZ3NDEKTSV4RRFFQ69G5F{n:02}")),
            "HS",
            at.clone(),
            NewTicket {
                title: format!("Synthetic ticket {n}"),
                ..Default::default()
            },
        )
        .unwrap();
        let mut ticket = store.read_ticket(&created.id).unwrap();
        ticket.status = status;
        ticket.milestone = milestone.map(str::to_owned);
        ticket.due_on = due_on.map(str::to_owned);
        if n == 0 {
            mentioned.clone_from(&ticket.slug);
        }
        store.write_ticket(&ticket).unwrap();
    }
    let index = Index::open_in_memory("s1").unwrap();
    index.rebuild_from_store(&store).unwrap();
    let now = at.instant().unwrap();
    let query = |query: &str, zone: &str| {
        let (name, zone) = resolve_time_zone(zone).unwrap();
        TicketQuery {
            expression: Some((
                query.to_owned(),
                checkout_search_expression(query, now).unwrap(),
            )),
            expression_context: Some(Arc::new(CheckoutSearchContext {
                milestone_dates: [("open".into(), "2026-03-07".into())].into(),
                time_zone: ProjectTimeZone {
                    name,
                    zone,
                    invalid_value: None,
                },
                commit_references: CommitReferences::new(vec![format!("Fix ({mentioned})")]),
                branch_references: Default::default(),
            })),
            ..Default::default()
        }
    };
    for (text, zone, expected) in [
        ("has:commit", "UTC", 1),
        ("due:<=2026-03-07 AND NOT has:commit", "UTC", 3),
        ("NOT due:<2026-03-07", "UTC", 4),
        ("due:>=2026-03-08", "UTC", 1),
        ("due:>2d OR has:commit", "UTC", 2),
        ("is:overdue", "UTC", 3),
        ("is:overdue", "America/Los_Angeles", 1),
        (
            "is:overdue OR NOT due:<=2026-03-07",
            "America/Los_Angeles",
            3,
        ),
    ] {
        let q = query(text, zone);
        let indexed = index_ids(&index.query(&q).unwrap());
        assert_eq!(indexed, ops_ids(&store, &q), "{text} in {zone}");
        assert_eq!(indexed.len(), expected, "{text} in {zone}");
    }
}

#[test]
fn hs2_j5hh6j_summary_counts_remote_claims_without_changing_total_activity() {
    let (_d, store, ix) = seeded();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let now = "2026-11-01T00:00:00Z";
    ops::claim(
        &store,
        &id,
        &Timestamp::new(now),
        Timestamp::new("2099-11-01T00:30:00Z"),
        "w1",
        None,
    )
    .unwrap();
    let local = hotsheet_ticketing::claim_host::local_host_id();
    let mut ticket = store.read_ticket(&id).unwrap();
    for (host, expected) in [
        (local.clone(), 0),
        (Some("OTHERHOST".into()), 1),
        (None, 0),
        (local, 0),
    ] {
        ticket.claim_host = host;
        store.write_ticket(&ticket).unwrap();
        ix.rebuild_from_store(&store).unwrap();
        let indexed = ix.summary(now, &[]).unwrap();
        let mut scanned = hotsheet_ticketing::ProviderTicketSummary::default();
        scanned.add_ticket(&hotsheet_ticketing::ApiTicket::from(&ticket), now, &[]);
        assert_eq!((indexed.active, indexed.remote_active), (1, expected));
        assert_eq!((scanned.active, scanned.remote_active), (1, expected));
    }
    ticket.claim_host = Some("OTHERHOST".into());
    ticket.claim_lease_expires_at = Some(Timestamp::new(now));
    store.write_ticket(&ticket).unwrap();
    ix.rebuild_from_store(&store).unwrap();
    let expired = ix.summary(now, &[]).unwrap();
    assert_eq!((expired.active, expired.remote_active), (0, 0));
    ticket.claimed_by = None;
    store.write_ticket(&ticket).unwrap();
    ix.rebuild_from_store(&store).unwrap();
    let released = ix.summary(now, &[]).unwrap();
    assert_eq!((released.active, released.remote_active), (0, 0));
}

#[test]
fn hs2_bzq5v6_index_keeps_ai_for_human_creators_out_of_ai_created() {
    let (_dir, store, ix) = seeded();
    let for_human = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    let agent = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB2");
    for (id, on_behalf_of, file) in [
        (
            for_human,
            Some(hotsheet_model::OnBehalfOf::Human),
            "first.md",
        ),
        (agent, None, "ai.md"),
    ] {
        let mut ticket = store.read_ticket(&id).unwrap();
        ticket.created_by = Some(hotsheet_model::NoteActor {
            role: hotsheet_model::AttachmentActorRole::Ai,
            id: Some("fixture-ai".into()),
            on_behalf_of,
        });
        ix.upsert(&ticket, file, "creator").unwrap();
    }
    let ids = |query: TicketQuery| {
        let mut ids = ix
            .query(&query)
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>();
        ids.sort();
        ids
    };
    assert_eq!(
        ids(TicketQuery {
            ai_created: Some(true),
            ..Default::default()
        }),
        vec![agent.to_string()]
    );
    assert!(
        ids(TicketQuery {
            ai_created: Some(false),
            ..Default::default()
        })
        .contains(&for_human.to_string())
    );
    assert_eq!(
        ids(TicketQuery {
            lifecycles: vec![hotsheet_ticketing::TicketLifecycle::AiCreated],
            ..Default::default()
        }),
        vec![agent.to_string()]
    );
    let row = ix
        .query(&TicketQuery::default())
        .unwrap()
        .into_iter()
        .find(|row| row.id == for_human.to_string())
        .unwrap();
    assert!(row.created_by.unwrap().ai_for_human());
}

#[test]
fn hs2_aysfz1_open_ticket_ids_match_the_open_query_and_read_skips_missing_files() {
    let (_dir, store, index) = seeded();
    let open = index.open_ticket_ids().unwrap();
    let expected = ops_ids(
        &store,
        &TicketQuery {
            open_only: true,
            ..Default::default()
        },
    );
    assert_eq!(
        open.iter().map(ToString::to_string).collect::<HashSet<_>>(),
        expected
    );
    assert_eq!(open.len(), 2, "the completed ticket is not listed");
    let mut sorted = open.clone();
    sorted.sort();
    assert_eq!(open, sorted, "lowest ULID first");
    // A listed id whose file is gone (removed after the query) is skipped, not an error.
    let mut listed = open.clone();
    listed.insert(1, ulid("01ARZ3NDEKTSV4RRFFQ69G5FZZ"));
    let tickets = crate::read_listed_tickets(&store, &listed).unwrap();
    assert_eq!(
        tickets.iter().map(|ticket| ticket.id).collect::<Vec<_>>(),
        open
    );
}

/// HS2-GSF7AH: a store with one ticket and a file-backed index over it, so a test can
/// drop the index and open it again as a restarted process would.
fn file_backed() -> (tempfile::TempDir, FsStore, std::path::PathBuf, Ulid) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    ops::create(
        &store,
        id,
        "HS",
        Timestamp::new("2026-12-01T00:00:00Z"),
        NewTicket {
            title: "Alpha original".into(),
            tags: vec!["old-tag".into()],
            ..Default::default()
        },
    )
    .unwrap();
    let db = dir.path().join("index.sqlite");
    Index::open(&db, "s1")
        .unwrap()
        .rebuild_from_store(&store)
        .unwrap();
    (dir, store, db, id)
}

fn finds(index: &Index, query: TicketQuery) -> bool {
    !index.query(&query).unwrap().is_empty()
}

fn by_text(text: &str) -> TicketQuery {
    TicketQuery {
        text: Some(text.into()),
        ..Default::default()
    }
}

fn by_tag(tag: &str) -> TicketQuery {
    TicketQuery {
        tags: vec![tag.into()],
        ..Default::default()
    }
}

/// HS2-GSF7AH: an upsert that fails after its full-text delete leaves the previous
/// projection whole and the previous content hash, so the next reconcile (here after a
/// restart) re-indexes the ticket: text search and tags then match the file.
#[test]
fn hs2_gsf7ah_a_failed_upsert_is_rolled_back_and_reindexed_by_reconcile() {
    let (_dir, store, db, id) = file_backed();
    let edited = ops::update(
        &store,
        &id,
        Timestamp::new("2026-12-01T00:01:00Z"),
        TicketPatch {
            title: Some("Zebra quartz".into()),
            tags: Some(vec!["fresh-tag".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    let path = store.ticket_path(&id);
    let hash = hash_bytes(&std::fs::read(&path).unwrap());
    {
        let index = Index::open(&db, "s1").unwrap();
        let before = index.content_hash(&id).unwrap();
        assert_ne!(before.as_deref(), Some(hash.as_str()));
        write_fault::arm(write_fault::Point::AfterFtsDelete);
        let failed = index.upsert(&edited, &path.display().to_string(), &hash);
        assert!(failed.is_err(), "the injected fault fails the write");
        // Nothing of the failed write is visible: the old row, facets and FTS stand.
        assert_eq!(index.content_hash(&id).unwrap(), before);
        assert!(finds(&index, by_text("Alpha")));
        assert!(finds(&index, by_tag("old-tag")));
        assert!(!finds(&index, by_tag("fresh-tag")));
        // The connection is usable again: no transaction was left open.
        assert!(index.conn.is_autocommit());
    }
    // A restart: the stale hash makes reconcile re-index the ticket.
    let index = Index::open(&db, "s1").unwrap();
    let (changed, _) = index.reconcile(&store).unwrap();
    assert_eq!(changed, 1, "the ticket is re-indexed");
    assert_eq!(
        index.content_hash(&id).unwrap().as_deref(),
        Some(hash.as_str())
    );
    assert!(
        finds(&index, by_text("quartz")),
        "text search matches the file"
    );
    assert!(!finds(&index, by_text("Alpha")));
    assert!(finds(&index, by_tag("fresh-tag")));
    assert!(!finds(&index, by_tag("old-tag")));
}

/// HS2-GSF7AH: a delete that fails part-way leaves the row, its facets and its search
/// entry; a delete that completes removes them all.
#[test]
fn hs2_gsf7ah_a_failed_delete_keeps_the_whole_projection() {
    let (_dir, _store, db, id) = file_backed();
    let index = Index::open(&db, "s1").unwrap();
    write_fault::arm(write_fault::Point::AfterFtsDelete);
    assert!(index.delete(&id).is_err());
    assert!(index.content_hash(&id).unwrap().is_some());
    assert!(finds(&index, by_text("Alpha")));
    assert!(finds(&index, by_tag("old-tag")));
    assert!(index.conn.is_autocommit());
    index.delete(&id).unwrap();
    assert!(index.content_hash(&id).unwrap().is_none());
    assert!(!finds(&index, by_text("Alpha")));
    assert!(!finds(&index, by_tag("old-tag")));
}

/// HS2-GSF7AH: inside a caller's transaction the write is a savepoint: a failed upsert
/// rolls back only its own statements and the outer transaction still commits the rest.
#[test]
fn hs2_gsf7ah_a_failed_upsert_inside_an_outer_transaction_rolls_back_only_itself() {
    let (_dir, store, db, id) = file_backed();
    let index = Index::open(&db, "s1").unwrap();
    let mut ticket = store.read_ticket(&id).unwrap();
    let path = store.ticket_path(&id).display().to_string();
    let outer = index.conn.unchecked_transaction().unwrap();
    ticket.title = "Inside the outer transaction".into();
    write_fault::arm(write_fault::Point::AfterFtsDelete);
    assert!(index.upsert(&ticket, &path, "first").is_err());
    assert!(
        !index.conn.is_autocommit(),
        "the outer transaction is still open"
    );
    index.upsert(&ticket, &path, "second").unwrap();
    outer.commit().unwrap();
    assert_eq!(index.content_hash(&id).unwrap().as_deref(), Some("second"));
    assert!(finds(&index, by_text("outer")));
}

/// HS2-GSF7AH: even with no transaction around it (each statement committing on its own,
/// the state a crash between statements leaves), a partial upsert never records the new
/// content hash, because the hash is written last; reconcile then repairs the ticket.
#[test]
fn hs2_gsf7ah_a_partial_write_never_records_the_matching_hash() {
    let (_dir, store, db, id) = file_backed();
    let edited = ops::update(
        &store,
        &id,
        Timestamp::new("2026-12-01T00:01:00Z"),
        TicketPatch {
            title: Some("Zebra quartz".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let path = store.ticket_path(&id);
    let hash = hash_bytes(&std::fs::read(&path).unwrap());
    let index = Index::open(&db, "s1").unwrap();
    let before = index.content_hash(&id).unwrap();
    write_fault::arm(write_fault::Point::AfterFtsDelete);
    // The bare statements, as a crash after the full-text delete would leave them.
    assert!(
        index
            .upsert_rows(&edited, &path.display().to_string(), &hash)
            .is_err()
    );
    assert_eq!(
        index.content_hash(&id).unwrap(),
        before,
        "no partial write carries the new hash"
    );
    let (changed, _) = index.reconcile(&store).unwrap();
    assert_eq!(changed, 1);
    assert!(finds(&index, by_text("quartz")));
}

/// HS2-X4GZT7: the store from `file_backed` plus a second ticket, both edited after the
/// index was built, so a reconcile has two tickets to write.
fn two_edited() -> (tempfile::TempDir, FsStore, std::path::PathBuf, [Ulid; 2]) {
    let (dir, store, db, first) = file_backed();
    let second = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB1");
    ops::create(
        &store,
        second,
        "HS",
        Timestamp::new("2026-12-01T00:00:00Z"),
        NewTicket {
            title: "Beta original".into(),
            ..Default::default()
        },
    )
    .unwrap();
    Index::open(&db, "s1")
        .unwrap()
        .rebuild_from_store(&store)
        .unwrap();
    for (id, title) in [(first, "Zebra quartz"), (second, "Yak quartz")] {
        ops::update(
            &store,
            &id,
            Timestamp::new("2026-12-01T00:01:00Z"),
            TicketPatch {
                title: Some(title.into()),
                ..Default::default()
            },
        )
        .unwrap();
    }
    (dir, store, db, [first, second])
}

fn cache_size(index: &Index) -> i64 {
    index
        .conn
        .pragma_query_value(None, "cache_size", |row| row.get(0))
        .unwrap()
}

/// HS2-X4GZT7: a reconcile writes its tickets without per-ticket savepoints, so a write
/// that fails after an earlier ticket was written must still discard the whole
/// reconcile: no ticket carries its new hash, and the bulk page cache and savepoint
/// mode end with the call. The next reconcile then indexes both tickets.
#[test]
fn hs2_x4gzt7_a_failed_reconcile_write_discards_every_ticket_of_that_reconcile() {
    let (_dir, store, db, ids) = two_edited();
    let index = Index::open(&db, "s1").unwrap();
    let before = ids.map(|id| index.content_hash(&id).unwrap());
    let cache = cache_size(&index);
    write_fault::arm_after(write_fault::Point::AfterFtsDelete, 1);
    assert!(index.reconcile(&store).is_err(), "the second write fails");
    assert_eq!(ids.map(|id| index.content_hash(&id).unwrap()), before);
    assert!(
        !finds(&index, by_text("quartz")),
        "no new title is searchable"
    );
    assert!(finds(&index, by_text("Alpha")) && finds(&index, by_text("Beta")));
    assert!(index.conn.is_autocommit(), "no transaction is left open");
    assert!(
        !index.bulk_write.get(),
        "single writes use savepoints again"
    );
    assert_eq!(cache_size(&index), cache, "the page cache is restored");

    let (changed, _) = index.reconcile(&store).unwrap();
    assert_eq!(changed, 2);
    assert!(finds(&index, by_text("Zebra")) && finds(&index, by_text("Yak")));
    assert_eq!(cache_size(&index), cache);
}

/// HS2-X4GZT7: a rebuild clears the tables and writes every ticket in one transaction;
/// a write that fails part-way keeps the previous index whole.
#[test]
fn hs2_x4gzt7_a_failed_rebuild_write_keeps_the_previous_index() {
    let (_dir, store, db, ids) = two_edited();
    let index = Index::open(&db, "s1").unwrap();
    let before = ids.map(|id| index.content_hash(&id).unwrap());
    let cache = cache_size(&index);
    write_fault::arm_after(write_fault::Point::AfterFtsDelete, 1);
    assert!(index.rebuild_from_store(&store).is_err());
    assert_eq!(ids.map(|id| index.content_hash(&id).unwrap()), before);
    assert!(finds(&index, by_text("Alpha")) && finds(&index, by_text("Beta")));
    assert!(finds(&index, by_tag("old-tag")));
    assert!(index.conn.is_autocommit() && !index.bulk_write.get());
    assert_eq!(cache_size(&index), cache);

    assert_eq!(index.rebuild_from_store(&store).unwrap(), 2);
    assert!(finds(&index, by_text("Zebra")) && finds(&index, by_text("Yak")));
}

/// HS2-X4GZT7: after a bulk reconcile a single write inside a caller's transaction is a
/// savepoint again, so its failure rolls back only itself (the HS2-GSF7AH contract).
#[test]
fn hs2_x4gzt7_single_writes_keep_their_savepoint_after_a_bulk_reconcile() {
    let (_dir, store, db, ids) = two_edited();
    let index = Index::open(&db, "s1").unwrap();
    index.reconcile(&store).unwrap();
    let mut ticket = store.read_ticket(&ids[0]).unwrap();
    let path = store.ticket_path(&ids[0]).display().to_string();
    let outer = index.conn.unchecked_transaction().unwrap();
    ticket.title = "Inside the outer transaction".into();
    write_fault::arm(write_fault::Point::AfterFtsDelete);
    assert!(index.upsert(&ticket, &path, "first").is_err());
    assert!(!index.conn.is_autocommit());
    index.upsert(&ticket, &path, "second").unwrap();
    outer.commit().unwrap();
    assert_eq!(
        index.content_hash(&ids[0]).unwrap().as_deref(),
        Some("second")
    );
}

/// HS2-WBSZKQ: a store with two synthetic tickets and a checkpointed index file of it.
fn corruptible() -> (tempfile::TempDir, FsStore, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path().join("store"), &StoreMetadata::new("HS")).unwrap();
    for (id, title) in [
        ("01ARZ3NDEKTSV4RRFFQ69G5FB0", "first survivor"),
        ("01ARZ3NDEKTSV4RRFFQ69G5FB1", "second survivor"),
    ] {
        ops::create(
            &store,
            ulid(id),
            "HS",
            Timestamp::new("2026-08-19T00:00:00Z"),
            NewTicket {
                title: title.into(),
                category: "task".into(),
                ..Default::default()
            },
        )
        .unwrap();
    }
    let db = dir.path().join("index.sqlite");
    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(ix.query(&TicketQuery::default()).unwrap().len(), 2);
    drop(ix);
    (dir, store, db)
}

/// Overwrite the root page of the `tickets` table with garbage, leaving the header and the
/// schema page intact, so opening the file succeeds and only reading tickets fails.
fn damage_tickets_page(db: &Path) {
    let (page_size, root): (u64, u64) = {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.pragma_update(None, "wal_checkpoint", "TRUNCATE")
            .unwrap();
        let page_size = conn
            .query_row("PRAGMA page_size", [], |row| row.get(0))
            .unwrap();
        let root = conn
            .query_row(
                "SELECT rootpage FROM sqlite_master WHERE type = 'table' AND name = 'tickets'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        (page_size, root)
    };
    assert!(root > 1, "the tickets table is not on the schema page");
    use std::io::{Seek, SeekFrom, Write as _};
    let mut file = std::fs::OpenOptions::new().write(true).open(db).unwrap();
    file.seek(SeekFrom::Start((root - 1) * page_size)).unwrap();
    file.write_all(&vec![0xA5; usize::try_from(page_size).unwrap()])
        .unwrap();
    file.sync_all().unwrap();
}

fn titles(ix: &Index) -> Vec<String> {
    let mut titles: Vec<String> = ix
        .query(&TicketQuery::default())
        .unwrap()
        .into_iter()
        .map(|row| row.title)
        .collect();
    titles.sort();
    titles
}

/// HS2-WBSZKQ: a damaged `tickets` page that opening never reads is found by the reconcile,
/// and `open_reconciled` deletes and rebuilds the file instead of failing every caller.
#[test]
fn hs2_wbszkq_corruption_found_by_reconcile_is_rebuilt() {
    let (_dir, store, db) = corruptible();
    damage_tickets_page(&db);
    // The damage is past the open: a plain open succeeds and the reconcile meets it.
    let plain = Index::open(&db, "probe").unwrap();
    let error = plain.reconcile(&store).unwrap_err();
    assert!(Index::is_corruption(&error), "{error}");
    drop(plain);
    let ix = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(titles(&ix), ["first survivor", "second survivor"]);
    assert_eq!(ix.ticket_count().unwrap(), 2);
}

/// HS2-WBSZKQ: an open index (the server's) whose file is damaged recovers in place:
/// `rebuild_after_corruption` replaces the file and later reconciles and queries work.
#[test]
fn hs2_wbszkq_an_open_index_rebuilds_after_corruption() {
    let (_dir, store, db) = corruptible();
    damage_tickets_page(&db);
    let store_id = hotsheet_sync::paths::canonicalize(store.root())
        .unwrap()
        .display()
        .to_string();
    let mut ix = Index::open(&db, store_id).unwrap();
    let error = ix
        .reconcile_for_watcher(&store)
        .err()
        .expect("corrupt page");
    assert!(Index::is_corruption(&error), "{error}");
    assert_eq!(ix.rebuild_after_corruption(&store).unwrap(), 2);
    assert!(!ix.reconcile_for_watcher(&store).unwrap().index_changed);
    assert_eq!(titles(&ix), ["first survivor", "second survivor"]);
    // The rebuilt file is the one the next opener reads.
    drop(ix);
    let reopened = Index::open_reconciled(&db, &store).unwrap();
    assert_eq!(reopened.ticket_count().unwrap(), 2);
}

/// HS2-WBSZKQ: `reindex` (the documented manual recovery) rebuilds a file that is not a
/// database at all, and one whose `tickets` page is damaged, instead of failing.
#[test]
fn hs2_wbszkq_reindex_recovers_a_corrupt_index() {
    let (_dir, store, db) = corruptible();
    std::fs::write(&db, vec![0x5a; 8192]).unwrap();
    let _ = std::fs::remove_file(sidecar(&db, "-wal")); // best-effort: none after a clean close
    let (ix, count) = Index::reindex(&db, &store).unwrap();
    assert_eq!(count, 2);
    assert_eq!(titles(&ix), ["first survivor", "second survivor"]);
    drop(ix);

    damage_tickets_page(&db);
    let (ix, count) = Index::reindex(&db, &store).unwrap();
    assert_eq!(count, 2);
    assert_eq!(titles(&ix), ["first survivor", "second survivor"]);
    // A healthy file is rebuilt in place, not deleted.
    drop(ix);
    let (ix, count) = Index::reindex(&db, &store).unwrap();
    assert_eq!(count, 2);
    assert_eq!(ix.ticket_count().unwrap(), 2);
}

/// HS2-TRY0RD: a store that is its own Git repository with everything committed, its
/// file-backed index reconciled once (so it holds a Git baseline), and one ticket.
fn git_backed() -> (tempfile::TempDir, FsStore, std::path::PathBuf, Ulid) {
    let git = |dir: &std::path::Path, args: &[&str]| {
        let out = hotsheet_ticketing::git::command()
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("store");
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.email", "synthetic@example.test"]);
    git(&root, &["config", "user.name", "Synthetic"]);
    let store = FsStore::init(&root, &StoreMetadata::new("HS")).unwrap();
    let id = ulid("01ARZ3NDEKTSV4RRFFQ69G5FB0");
    ops::create(
        &store,
        id,
        "HS",
        Timestamp::new("2026-12-01T00:00:00Z"),
        NewTicket {
            title: "Original title".into(),
            ..Default::default()
        },
    )
    .unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "baseline", "--allow-empty"]);
    let db = dir.path().join("index.sqlite");
    let index = Index::open(&db, "s1").unwrap();
    index.reconcile(&store).unwrap();
    assert!(
        index.get_meta("head").unwrap().is_some(),
        "a Git baseline is recorded"
    );
    (dir, store, db, id)
}

fn git_in(store: &FsStore, args: &[&str]) -> String {
    let out = hotsheet_ticketing::git::command()
        .arg("-C")
        .arg(store.root())
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// The index row agrees with the ticket file on disk.
fn matches_file(index: &Index, store: &FsStore, id: &Ulid) {
    let bytes = std::fs::read(store.ticket_path(id)).unwrap();
    assert_eq!(
        index.content_hash(id).unwrap().as_deref(),
        Some(hash_bytes(&bytes).as_str()),
        "the row's hash is the file's"
    );
    assert!(
        finds(index, by_text("Original")),
        "the file's title is searchable"
    );
    assert!(
        !finds(index, by_text("Discarded")),
        "the reverted edit is gone"
    );
}

/// HS2-TRY0RD: an edit the watcher indexed and that was then reverted with
/// `git checkout --` while the server was down is re-read on the next open: the fast-path
/// reconcile re-checks every ticket the index wrote since the Git state was recorded.
#[test]
fn hs2_try0rd_an_indexed_edit_reverted_while_down_is_refreshed() {
    let (_dir, store, db, id) = git_backed();
    {
        // An editor changes the file; the watcher indexes it (outside reconcile).
        let mut edited = store.read_ticket(&id).unwrap();
        edited.title = "Discarded edit".into();
        let path = store.ticket_path(&id);
        let text = hotsheet_model::to_file_string(&edited);
        std::fs::write(&path, &text).unwrap();
        let index = Index::open(&db, "s1").unwrap();
        index
            .upsert(
                &edited,
                &path.display().to_string(),
                &hash_bytes(text.as_bytes()),
            )
            .unwrap();
        assert!(finds(&index, by_text("Discarded")));
    }
    // The server is down: the edit is discarded with Git.
    let relative = store
        .ticket_path(&id)
        .strip_prefix(store.root())
        .unwrap()
        .display()
        .to_string();
    git_in(&store, &["checkout", "--", &relative]);
    assert_eq!(git_in(&store, &["status", "--porcelain"]), "");
    // Restart.
    let index = Index::open(&db, "s1").unwrap();
    let (changed, _) = index.reconcile(&store).unwrap();
    assert_eq!(changed, 1, "the reverted ticket is re-indexed");
    matches_file(&index, &store, &id);
    // Nothing is left to re-check: the next open stays on the fast path with no work.
    assert_eq!(index.reconcile(&store).unwrap(), (0, 0));
}

/// HS2-TRY0RD: a server write that autocommitted and was then reset away while the
/// server was down is re-read on the next open, although `head` is back where the index
/// recorded it.
#[test]
fn hs2_try0rd_an_autocommitted_write_reset_away_while_down_is_refreshed() {
    let (_dir, store, db, id) = git_backed();
    let before = git_in(&store, &["rev-parse", "HEAD"]);
    {
        let index = Index::open(&db, "s1").unwrap();
        let written = ops::update(
            &store,
            &id,
            Timestamp::new("2026-12-01T00:01:00Z"),
            TicketPatch {
                title: Some("Discarded server write".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_ne!(
            git_in(&store, &["rev-parse", "HEAD"]),
            before,
            "the write autocommitted"
        );
        let path = store.ticket_path(&id);
        let bytes = std::fs::read(&path).unwrap();
        index
            .upsert(&written, &path.display().to_string(), &hash_bytes(&bytes))
            .unwrap();
    }
    git_in(&store, &["reset", "-q", "--hard", &before]);
    let index = Index::open(&db, "s1").unwrap();
    index.reconcile(&store).unwrap();
    matches_file(&index, &store, &id);
}

/// HS2-D33WPH: the digest reads each section from the index and the window's notes, keeps
/// events outside `[since, until)` out, and an empty window reads as empty.
#[test]
fn hs2_d33wph_digest_sections_follow_the_window() {
    use hotsheet_model::NoteKind;
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let before = Timestamp::new("2026-08-18T12:00:00Z");
    let at = |hour: u8| Timestamp::new(format!("2026-08-19T{hour:02}:00:00Z"));
    let create = |id: &str, title: &str, category: &str, when: Timestamp| {
        ops::create(
            &store,
            ulid(id),
            "HS",
            when,
            NewTicket {
                title: title.into(),
                category: category.into(),
                ..Default::default()
            },
        )
        .unwrap()
    };
    // Before the window: an old task that completes inside it, and one that stays quiet.
    let old = create(
        "01ARZ3NDEKTSV4RRFFQ69G5FB0",
        "Synthetic old task",
        "task",
        before.clone(),
    );
    create(
        "01ARZ3NDEKTSV4RRFFQ69G5FB1",
        "Synthetic quiet task",
        "task",
        before.clone(),
    );
    // Inside the window: a new bug, a ticket waiting on feedback, and overdue claimed work.
    create(
        "01ARZ3NDEKTSV4RRFFQ69G5FB2",
        "Synthetic new bug",
        "bug",
        at(2),
    );
    let waiting = create(
        "01ARZ3NDEKTSV4RRFFQ69G5FB3",
        "Synthetic question",
        "feature",
        at(3),
    );
    let overdue = create(
        "01ARZ3NDEKTSV4RRFFQ69G5FB4",
        "Synthetic late work",
        "task",
        at(4),
    );
    ops::update(
        &store,
        &old.id,
        at(5),
        TicketPatch {
            status: Some(Status::Completed),
            ..Default::default()
        },
    )
    .unwrap();
    ops::add_note(
        &store,
        &waiting.id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC0"),
        at(6),
        NoteKind::FeedbackNeeded,
        "FEEDBACK NEEDED: Synthetic question?\n\nCHOICE: Which?\n- A\n- B".into(),
    )
    .unwrap();
    ops::add_note(
        &store,
        &waiting.id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC1"),
        at(7),
        NoteKind::Regular,
        "Selected choice:\n- **A (recommended).**".into(),
    )
    .unwrap();
    // HS2-JK134R: a multi-question reply lists every question and every chosen option.
    ops::add_note_with_metadata(
        &store,
        &waiting.id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC3"),
        at(8),
        NoteKind::Regular,
        ops::NoteMetadataInput {
            response_to: Some("01ARZ3NDEKTSV4RRFFQ69G5FC0".into()),
            ..Default::default()
        },
        "**Synthetic first?**\n- **Yes.** Because.\n\n**Synthetic second?**\n- X\n- Y".into(),
    )
    .unwrap();
    // A decision recorded before the window is not repeated.
    ops::add_note(
        &store,
        &old.id,
        ulid("01ARZ3NDEKTSV4RRFFQ69G5FC2"),
        before.clone(),
        NoteKind::Regular,
        "Selected choice:\n- Earlier".into(),
    )
    .unwrap();
    ops::claim_with_eta(
        &store,
        &overdue.id,
        &at(4),
        Timestamp::new("2026-08-20T00:00:00Z"),
        "synthetic-worker",
        None,
        Some(at(6)),
    )
    .unwrap();

    let index = Index::open_reconciled(&dir.path().join("index.sqlite"), &store).unwrap();
    let instant = |raw: &str| {
        time::OffsetDateTime::parse(raw, &time::format_description::well_known::Rfc3339).unwrap()
    };
    let mut digest = digest::build(
        &index,
        &store,
        instant("2026-08-19T00:00:00Z"),
        instant("2026-08-19T12:00:00Z"),
    )
    .unwrap();
    let slugs =
        |items: &[digest::DigestItem]| items.iter().map(|i| i.title.clone()).collect::<Vec<_>>();
    assert_eq!(digest.created_count, 3);
    assert_eq!(slugs(&digest.new_bugs), ["Synthetic new bug"]);
    assert_eq!(slugs(&digest.completed), ["Synthetic old task"]);
    assert!(digest.verified.is_empty());
    assert_eq!(slugs(&digest.overdue), ["Synthetic late work"]);
    assert_eq!(digest.decisions.len(), 2);
    assert_eq!(digest.decisions[0].title, "Synthetic question");
    assert_eq!(digest.decisions[0].choice, "A (recommended).");
    let multi = &digest.decisions[1];
    assert_eq!(multi.choice, "Yes.");
    let answers = multi
        .answers
        .iter()
        .map(|answer| (answer.question.as_deref(), answer.options.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        answers,
        [
            (Some("Synthetic first?"), vec!["Yes.".to_owned()]),
            (
                Some("Synthetic second?"),
                vec!["X".to_owned(), "Y".to_owned()]
            ),
        ]
    );
    assert!(digest.main_ci.is_empty());
    assert!(!digest.is_empty());
    // HS2-JK134R: main CI runs from the cache join the digest built for the same window.
    let mut cache = digest::CachedCiRuns::new();
    cache.insert(
        "checkout-a".into(),
        vec![digest::CachedCiRun {
            status: "failure".into(),
            branch: Some("main".into()),
            sha: Some("0123456789abcdef".into()),
            run_url: None,
            workflow: Some("CI".into()),
            finished_at_ms: Some(
                (instant("2026-08-19T09:00:00Z").unix_timestamp_nanos() / 1_000_000) as i64,
            ),
            reported_at_ms: 0,
        }],
    );
    digest.main_ci = digest::main_ci_runs(
        &cache,
        &["checkout-a".to_owned()],
        instant("2026-08-19T00:00:00Z"),
        instant("2026-08-19T12:00:00Z"),
    );
    assert_eq!(digest.main_ci.len(), 1);
    let text = digest::render_text(&digest, "synthetic");
    assert!(
        text.contains("Completed (1)") && text.contains("Decisions (2)"),
        "{text}"
    );
    assert!(
        text.contains("  Synthetic second? X; Y\n")
            && text.contains(
                "Main CI (1)\n- CI on main failed for 0123456789 at 2026-08-19T09:00:00Z"
            ),
        "{text}"
    );

    // A later window with no activity is empty apart from live state.
    let mut quiet = digest::build(
        &index,
        &store,
        instant("2026-08-19T12:00:00Z"),
        instant("2026-08-19T18:00:00Z"),
    )
    .unwrap();
    // HS2-JK134R: a main CI run alone never makes a digest worth sending.
    quiet.main_ci = digest.main_ci.clone();
    assert!(quiet.is_empty());
    quiet.main_ci.clear();
    assert_eq!(quiet.created_count, 0);
    assert!(quiet.completed.is_empty() && quiet.decisions.is_empty() && quiet.new_bugs.is_empty());
    // Live state still reads, but alone it never makes a digest worth sending.
    assert_eq!(slugs(&quiet.overdue), ["Synthetic late work"]);
    assert!(quiet.is_empty());
    let quiet_text = digest::render_text(&quiet, "synthetic");
    assert!(
        quiet_text.contains("Nothing happened in this window."),
        "{quiet_text}"
    );
    assert!(quiet_text.contains("Overdue (1)"), "{quiet_text}");
    // Once the claim's lease has expired by the window's end, the work is no longer overdue.
    let after_lease = digest::build(
        &index,
        &store,
        instant("2026-08-20T00:00:00Z"),
        instant("2026-08-21T00:00:00Z"),
    )
    .unwrap();
    assert!(after_lease.overdue.is_empty());
}
