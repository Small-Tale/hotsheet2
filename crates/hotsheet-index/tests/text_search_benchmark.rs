//! Reproducible synthetic search measurements for HS2-H5RN1C.
use std::time::{Duration, Instant};

use hotsheet_index::Index;
use hotsheet_model::{Ticket, Ulid};
use hotsheet_ticketing::{FsStore, StoreMetadata, TicketQuery};

#[test]
#[ignore = "HS2-H5RN1C: opt-in release benchmark; run on an idle machine"]
fn hs2_h5rn1c_text_search_benchmark() {
    let counts = match std::env::var("HS2_SEARCH_BENCH_COUNT").as_deref() {
        Ok("8000") => vec![8_000_u128],
        Ok("10000") => vec![10_000_u128],
        Err(_) => vec![8_000_u128, 10_000],
        Ok(_) => panic!("HS2_SEARCH_BENCH_COUNT must be 8000 or 10000"),
    };
    for count in counts {
        let root = tempfile::tempdir().unwrap();
        let store = FsStore::init(root.path(), &StoreMetadata::new("HS")).unwrap();
        for number in 0..count {
            let mut ticket = Ticket::new(
                Ulid::from(number + 1),
                format!("HS-{number:06}"),
                format!("Synthetic hotsheet search record {number}"),
                "bug",
                "2026-12-01T00:00:00Z",
                "2026-12-01T00:00:00Z",
            );
            ticket.details = format!(
                "Synthetic fixture {}. {}",
                number % 100,
                "An ordinary record with searchable text and punctuation. ".repeat(12)
            );
            ticket.tags = vec![format!("group-{}", number % 20)];
            store.write_ticket(&ticket).unwrap();
        }
        let index = Index::open_in_memory("benchmark").unwrap();
        let start = Instant::now();
        index.rebuild_from_store(&store).unwrap();
        eprintln!(
            "HS2-H5RN1C count={count} rebuild_ms={}",
            start.elapsed().as_millis()
        );
        for needle in ["Synthetic", "sheet", "HS-000123", "no-such-needle", "sy"] {
            let query = TicketQuery {
                text: Some(needle.into()),
                limit: Some(50),
                ..Default::default()
            };
            let mut samples = Vec::<Duration>::new();
            for iteration in 0..105 {
                let start = Instant::now();
                std::hint::black_box(index.query(&query).unwrap());
                if iteration >= 5 {
                    samples.push(start.elapsed());
                }
            }
            samples.sort();
            eprintln!(
                "HS2-H5RN1C count={count} needle={needle:?} p50_us={} p95_us={}",
                samples[49].as_micros(),
                samples[94].as_micros()
            );
        }
    }
}
