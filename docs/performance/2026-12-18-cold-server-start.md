# Cold server start on a large store (HS2-X4GZT7)

Measured on macOS ARM64 on 2026-12-18 with the release `hotsheet-server` built from main that
day (build revision `source-sha256:62dc7e1a…`). The store was an APFS clone of this project's own
ticket store: 7,492 ticket files and 47 MB of indexed text. The clone's Git remote was removed,
so startup could not sync or push. Each run used a fresh, isolated `HOTSHEET_HOME`, ran with
`HOTSHEET_NATIVE_SECRETS=deny` and `--no-terminal-broker`, and read the server's own
`server startup step finished` log lines. Only timings and counts are recorded here.

## Where the time goes

| Run                                   | `store and state setup` | Listener bound |
| ------------------------------------- | ----------------------: | -------------: |
| Cold index, cold file cache           |                  27.8 s |         27.8 s |
| Cold index, warm file cache           |                  23.7 s |         23.8 s |
| Cold index, warm cache, being sampled |                  29.1 s |         29.1 s |
| Warm restart (index reused)           |                  0.55 s |         0.59 s |

Every other startup step (broker attach, store watcher, notification router and the rest)
took under 50 ms. On a cold index, nothing is served until the index has been built:
`Index::open_reconciled` reconciles every ticket before the listener binds.

A 12-second `sample` of a cold start attributes 93% of the index thread's samples to
`Index::upsert` inside `reconcile_with_details`:

- 54% are statement execution in `upsert_rows`, dominated by FTS5 trigram inserts and segment
  merges (`sqlite3Fts5HashWrite`, `fts5IndexMergeLevel`, `fts5WriteAppendTerm`).
- 37% are `fts5SavepointMethod`, reached from the per-ticket `SAVEPOINT` that
  `Index::atomically` opens (HS2-GSF7AH). Each savepoint syncs FTS5's pending terms to a
  new segment, which the following inserts then merge.
- 5% is Markdown parsing (`parse_ticket`).

Replaying the same 7,492 FTS rows offline with the `sqlite3` 3.54 CLI took 5.5 s as one bulk
`INSERT … SELECT`, and about 9 s as one insert per row, with or without per-row savepoints and
in either rollback or WAL journal mode. The CLI replay therefore does not reproduce the
savepoint cost the server profile shows. The server-side interaction needs an in-process
benchmark before any change.

## When the cold path happens

The index file name carries its schema version (`<store-hash>.v31.sqlite`), so every index
schema bump rebuilds every store's index on the next server start, as does the first start on
a machine or a discarded corrupt index. On this store that is about 24–29 s with no served
list, against 0.55 s for a warm restart. That matches the maintainer's report that restoring a
big project is slow, and it is far above the HS2-WWCTZR baseline of 0.94 s, which used a
smaller synthetic content size.

## Reduction shipped with this note

`Index::reconcile` and `Index::rebuild_from_store` now write every ticket inside their own
transaction without a per-ticket savepoint. Both loops already abort the whole transaction on
any ticket's write error, so a savepoint could not change their outcome. For the duration of the
loop they also raise the SQLite page cache to 64 MiB and then restore the previous size.
Single-ticket writes keep their HS2-GSF7AH savepoint.

The same store, the same release profile and a fresh `HOTSHEET_HOME`, with a warm file cache:

| Build                            | `store and state setup` |
| -------------------------------- | ----------------------: |
| Before (above)                   |             23.7–29.1 s |
| No per-ticket savepoint          |             19.1–20.8 s |
| No savepoint, 64 MiB bulk cache  |             13.7–15.8 s |
| No savepoint, 256 MiB bulk cache |             13.2–15.0 s |

The resulting index had the same 7,492 rows, returned the same 4,039 tickets for a trigram
search and passed `PRAGMA integrity_check`. The 256 MiB cache gained nothing measurable, so the
code uses 64 MiB. A sample after the change attributes the remaining time to FTS5 trigram
tokenizing and segment writes, and to B-tree page reads.

## Remaining candidates (not built)

1. Serve before the full reconcile. Bind the listener and answer list requests from a
   file-scan fallback or a progressively built index, so a schema bump no longer blanks
   startup.
2. Avoid rebuilding unchanged FTS content across schema bumps that do not touch
   `tickets_fts`.
