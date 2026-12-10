//! HS2-ZXRWEP: provider list text uses literal, per-field substring semantics.

use super::*;
use crate::StoreMetadata;
use crate::search_expression::{SearchExpression, SearchTerm};

fn rows() -> Vec<ApiTicket> {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::init(dir.path(), &StoreMetadata::new("HS")).unwrap();
    let provider = GitProvider::new("synthetic", store);
    [
        (
            "hotsheet 東京 Kelvin İSTANBUL",
            "Exact HS-12; say \"hello\"; two  spaces",
            vec!["alpha", "beta"],
        ),
        (
            "unrelated ſample",
            "HS-5 then 1234; two spaces",
            vec!["other"],
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (title, details, tags))| {
        let mut ticket = provider
            .create(
                MutationContext {
                    now: Timestamp::new("2026-12-11T00:00:00Z"),
                    generated_id: Ulid::new(),
                },
                ProviderDraft {
                    group: None,
                    title: title.into(),
                    category: "bug".into(),
                    priority: Priority::Default,
                    status: Status::NotStarted,
                    details: details.into(),
                    tags: tags.into_iter().map(str::to_owned).collect(),
                    up_next: false,
                    blocked_by: vec![],
                    transfer: None,
                    created_by: None,
                    due_on: None,
                    milestone: None,
                },
            )
            .unwrap();
        ticket.native_id = (index + 1).to_string();
        ticket.slug = format!("SYN-{}", index + 1);
        ticket.notes.push(serde_json::from_value(serde_json::json!({
            "id": "synthetic-note", "kind": "regular", "created_at": "2026-12-11T00:00:00Z",
            "edited_at": "2026-12-11T00:00:00Z", "human_edited": false, "text": "detail-only-secret"
        })).unwrap());
        ticket
    })
    .collect()
}

fn ids(rows: Vec<ApiTicket>) -> Vec<String> {
    let mut ids = rows
        .into_iter()
        .map(|ticket| ticket.native_id)
        .collect::<Vec<_>>();
    ids.sort();
    ids
}

#[test]
fn hs2_zxrwep_literal_text_matches_in_filters_expressions_and_keyset_pages() {
    let rows = rows();
    for (needle, expected) in [
        ("sheet", vec!["1"]),
        ("HS-12", vec!["1"]),
        ("東京", vec!["1"]),
        (";", vec!["1", "2"]),
        ("\"hello\"", vec!["1"]),
        ("two  spaces", vec!["1"]),
        ("ALP", vec!["1"]),
        ("alpha beta", vec![]),
        ("beta Exact", vec![]),
        ("SYN-2", vec!["2"]),
        ("kelvin", vec!["1"]),
        ("i\u{307}stanbul", vec!["1"]),
        ("istanbul", vec![]),
        ("sample", vec![]),
        ("ſample", vec!["2"]),
        ("detail-only-secret", vec![]),
        ("missing", vec![]),
    ] {
        let query = TicketQuery {
            text: Some(needle.into()),
            ..Default::default()
        };
        assert_eq!(
            ids(filter_provider_ticket_page(rows.clone(), &query)),
            expected,
            "filter {needle:?}"
        );
        let query = TicketQuery {
            expression: Some((
                needle.into(),
                SearchExpression::Term(SearchTerm::Text(needle.into())),
            )),
            ..Default::default()
        };
        assert_eq!(
            ids(filter_provider_ticket_page(rows.clone(), &query)),
            expected,
            "expression {needle:?}"
        );
        let page = keyset_page_from_rows(rows.clone(), &query, None, 10);
        assert!(page.exhausted);
        assert_eq!(
            ids(page.items.into_iter().map(|item| item.ticket).collect()),
            expected,
            "keyset {needle:?}"
        );
    }
}

#[test]
fn hs2_zxrwep_clear_then_search_again_preserves_blank_expression_semantics() {
    let rows = rows();
    for text in [
        Some("missing"),
        Some(""),
        Some("sheet"),
        Some(" \t "),
        None,
        Some("東京"),
    ] {
        let query = TicketQuery {
            text: text.map(str::to_owned),
            ..Default::default()
        };
        let expected = match text {
            Some("missing") => vec![],
            Some("sheet" | "東京") => vec!["1"],
            _ => vec!["1", "2"],
        };
        assert_eq!(
            ids(filter_provider_ticket_page(rows.clone(), &query)),
            expected
        );
    }
    for text in ["", " \t "] {
        let query = TicketQuery {
            expression: Some((
                text.into(),
                SearchExpression::Term(SearchTerm::Text(text.into())),
            )),
            ..Default::default()
        };
        assert!(filter_provider_ticket_page(rows.clone(), &query).is_empty());
    }
}
