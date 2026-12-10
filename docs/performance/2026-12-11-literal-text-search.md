# Literal text search measurements (HS2-H5RN1C)

Measured on macOS ARM64 on 2026-12-11 with release builds, synthetic stores,
and an in-memory SQLite index rebuilt from actual Markdown ticket files. The
baseline is main `7e2de61767a1187e38cae65069a2ee1edb258bd7`. Each ticket has a
title, one tag, and about 700 bytes of repeated synthetic description text.
These measurements do not characterize arbitrary customer content or disk-backed
cache startup. No customer content was copied.

The opt-in `crates/hotsheet-index/tests/text_search_benchmark.rs` reports
100 measured queries after five warmups, each requesting up to 50 rows. Run:

```sh
cargo nextest run --release -p hotsheet-index --test text_search_benchmark --run-ignored only --no-capture
```

Set `HS2_SEARCH_BENCH_COUNT=8000` or `10000` to repeat one size. The unchanged
benchmark was added before measuring the baseline, then used against the candidate.

| Tickets | Baseline rebuild | Candidate rebuild | Change |
| ------- | ---------------: | ----------------: | -----: |
| 8,000   |          5.923 s |           6.373 s |  +7.6% |
| 10,000  |          9.193 s |           9.677 s |  +5.3% |

| Query                             | 8k baseline p95 | 8k candidate p95 | 10k baseline p95 | 10k candidate p95 |
| --------------------------------- | --------------: | ---------------: | ---------------: | ----------------: |
| Broad title (`Synthetic`)         |        2.291 ms |         4.253 ms |         2.992 ms |          5.816 ms |
| Inner word (`sheet`)              |       0.055 ms* |         2.560 ms |        0.059 ms* |          3.879 ms |
| Selective reference (`HS-000123`) |        0.188 ms |         0.375 ms |         0.216 ms |          0.466 ms |
| No match (`no-such-needle`)       |        0.092 ms |         0.045 ms |         0.093 ms |          0.049 ms |
| Short substring (`sy`)            |        2.590 ms |         7.544 ms |         3.192 ms |          9.237 ms |

\* The baseline incorrectly returns no rows for the inner-word query; its timing
is not equivalent successful-search work.

The first 10k candidate run overlapped the broader Rust build/test work and
measured 29.671/29.895/39.192 ms p95 for broad/inner-word/short searches, with
a 13.356 s rebuild. It did not meet the ticket's 20 ms target. Only that size
was repeated after the competing work finished; no additional build or test
suite ran during the repeated benchmark. Host load had fallen to 3.50 on the
10-core machine by the end. The table uses that isolated repeat. Loaded-host
latency remains a limitation, not a claimed pass.

The selected implementation keeps the file scan's literal substring semantics.
Rust lowercases indexed values, and a case-sensitive trigram tokenizer matches
quoted ASCII phrases without introducing SQLite's different Unicode folding.
Short, non-ASCII, and control-character needles retain the substring function.
The measured isolated queries remain below 20 ms p95 and the rebuild overhead
is substantially smaller than the earlier 2–3× estimate from a saturated host.
