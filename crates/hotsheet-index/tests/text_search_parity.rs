use hotsheet_index::Index;
use hotsheet_model::{Ticket, Ulid};
use hotsheet_ticketing::search_expression::{SearchExpression, SearchTerm};
use hotsheet_ticketing::{FsStore, StoreMetadata, TicketQuery, ops};

fn ticket(number: u128, title: &str) -> Ticket {
    Ticket::new(
        Ulid::from(number),
        format!("HS-{number:06}"),
        title,
        "bug",
        "2026-12-01T00:00:00Z",
        "2026-12-01T00:00:00Z",
    )
}

#[test]
fn hs2_h5rn1c_ascii_search_is_literal_on_index_scan_and_expression_paths() {
    let root = tempfile::tempdir().unwrap();
    let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
    let mut first = ticket(1, "hotsheet HS-12 says \"ready\"");
    first.tags = vec!["alpha".into(), "beta".into()];
    first.legacy_number = Some("OLD-8675309".into());
    let mut second = ticket(2, "HS-5 … 1234");
    second.details = "Exact  two spaces, !!! and AbCdEf".into();
    let third = ticket(3, "Kelvin and İSTANBUL and ſample");
    for item in [&first, &second, &third] {
        store.write_ticket(item).unwrap();
    }
    let index = Index::open_in_memory("parity").unwrap();
    index.rebuild_from_store(&store).unwrap();
    for (needle, expected) in [
        ("sheet", vec![first.id]),
        ("HS-12", vec![first.id]),
        ("12 HS", vec![]),
        ("\"ready\"", vec![first.id]),
        ("OLD-8675309", vec![first.id]),
        ("867", vec![first.id]),
        ("al", vec![first.id]),
        ("alpha beta", vec![]),
        ("alpha\u{1f}beta", vec![]),
        ("two spaces", vec![second.id]),
        ("Exact two", vec![]),
        ("Exact  two", vec![second.id]),
        ("!!!", vec![second.id]),
        ("bCd", vec![second.id]),
        ("kelvin", vec![third.id]),
        ("stanbul", vec![third.id]),
        ("sample", vec![]),
        ("missing", vec![]),
    ] {
        for expression in [false, true] {
            let query = if expression {
                TicketQuery {
                    expression: Some((
                        needle.into(),
                        SearchExpression::Term(SearchTerm::Text(needle.into())),
                    )),
                    ..Default::default()
                }
            } else {
                TicketQuery {
                    text: Some(needle.into()),
                    ..Default::default()
                }
            };
            let scanned = ops::query(&store, &query)
                .unwrap()
                .into_iter()
                .map(|row| row.id)
                .collect::<Vec<_>>();
            let indexed = index
                .query(&query)
                .unwrap()
                .into_iter()
                .map(|row| Ulid::from_string(&row.id).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(
                scanned, expected,
                "scan needle={needle:?} expression={expression}"
            );
            assert_eq!(
                indexed, expected,
                "index needle={needle:?} expression={expression}"
            );
        }
    }

    first.title = "Replaced title".into();
    store.write_ticket(&first).unwrap();
    index.upsert(&first, "first.md", "changed").unwrap();
    let query = TicketQuery {
        text: Some("sheet".into()),
        ..Default::default()
    };
    assert!(index.query(&query).unwrap().is_empty());
    first.title = "hotsheet returns".into();
    store.write_ticket(&first).unwrap();
    index.upsert(&first, "first.md", "refilled").unwrap();
    assert_eq!(index.query(&query).unwrap().len(), 1);
    index.rebuild_from_store(&store).unwrap();
    assert_eq!(index.query(&query).unwrap().len(), 1);

    // Clearing a direct text filter returns the collection; a blank expression
    // term is false, consistently with SearchTerm::Text.
    for blank in ["", " ", "   ", "\t"] {
        let query = TicketQuery {
            text: Some(blank.into()),
            ..Default::default()
        };
        assert_eq!(ops::query(&store, &query).unwrap().len(), 3);
        assert_eq!(index.query(&query).unwrap().len(), 3);
        let query = TicketQuery {
            expression: Some((
                blank.into(),
                SearchExpression::Term(SearchTerm::Text(blank.into())),
            )),
            ..Default::default()
        };
        assert!(ops::query(&store, &query).unwrap().is_empty());
        assert!(index.query(&query).unwrap().is_empty());
    }
}
