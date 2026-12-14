# hotsheet-migrator

Disposable, **read-only** exporter that converts a Hot Sheet 1 project's PGLite
database into a portable `hotsheet-export.json`, which the Rust `hotsheet import`
turns into a git store (Hot Sheet 2). See [`docs/07-migration.md`](../docs/07-migration.md).

It opens a **copy** of the datadir — the source cluster is never modified.

## Usage

```bash
cd migrator && npm install
node src/export.mjs <path-to-a-project/.hotsheet> --out hotsheet-export.json
# then, from the repo root:
target/debug/hotsheet-cli -C ./my-store import hotsheet-export.json
```

Options may come before or after the path; `--out` defaults to
`hotsheet-export.json` in the working directory and `--progress-json` emits NDJSON
progress on stdout. Unknown flags, a missing `--out` value, or a missing path exit 2
with a usage error; export failures exit 1 with a message (HS2-6JNDRY).

`node src/introspect.mjs <path-to-.hotsheet/db>` prints each table's row count and
columns. It copies the datadir and opens it with the exporter's own database probe, so
an old cluster lists its `template1` tables, and it removes the copy on every path
(HS2-Q77A53).

### Dependency install scripts

The migrator records two exact dependency script decisions in its own
`package.json` (HS2-D000KP). On npm 11.20, esbuild 0.28.2 keeps its existing
postinstall validation of the platform binary. The optional Darwin
fsevents 2.3.3 package ships its native addon and declares no install
lifecycle in the tarball, although the lock records an install-script
marker. Its exact-version denial leaves the addon available.

The pinned Node 22.23.2 distribution bundles npm 10.9.8, which keeps its
original lifecycle behavior with these entries. Review the resolved
package and script again when either lock entry changes.
[Node release archive](https://nodejs.org/en/download/archive/v22.23.2/).
[npm 11.20 install-script implementation](https://github.com/npm/cli/blob/v11.20.0/workspaces/arborist/lib/arborist/rebuild.js).

## Supported Hot Sheet versions

Targets the **5 most recent production releases + the current beta**. These use two
PGLite lines (both Postgres 17):

| Hot Sheet                   | PGLite | Working DB  |
| --------------------------- | ------ | ----------- |
| v0.17.2, v0.17.3            | 0.3.x  | `template1` |
| v0.18.0, v0.19.0, v0.20.0   | 0.4.x  | `postgres`  |
| v0.21.0-beta (current beta) | 0.4.x  | `postgres`  |

### Engine strategy — bundle one, fetch only what's newer

A newer PGLite **reads older datadirs** but not the reverse (a 0.4.x engine opens
0.3.x _and_ 0.4.x datadirs; a 0.5.x engine opens neither). So the exporter bundles
**one** engine — the line Hot Sheet ships, `@electric-sql/pglite` **0.4.x** — and
tries it first. It opens every supported HS datadir directly.

Only a datadir written by a PGLite **newer than the bundle** (e.g. **PGLite 0.5.x =
PG18**, a future Hot Sheet) can't be opened; those fall back to
[`pglite-migrate`](https://www.npmjs.com/package/pglite-migrate), which fetches a
pinned, hash-verified matching engine on demand (cached). Bundling the absolute-latest
0.5.x would be _wrong_ — it can't read today's 0.3.x/0.4.x data.

The bundled engine throws the same `PGlite failed to initialize properly` for a
damaged datadir as for one of another Postgres major, so the fetch runs only when that
failure meets a `PG_VERSION` major other than the bundled 17 (`BUNDLED_PG_MAJOR`). A
damaged, same-major, or unstamped datadir fails with a "looks damaged" message and
downloads nothing (HS2-D0V2NB).

- **Old datadirs.** v0.17.x (0.3.x) clusters open directly with the bundled 0.4.x
  engine — no fetch.
- **Working database.** PGLite 0.4.0 moved the default working DB from `template1` to
  `postgres`, so a 0.3.x cluster keeps its tables in `template1`. The opener probes
  both.
- **Column tolerance.** It reads only the ticket columns that exist, so schema
  differences across releases (e.g. `ticket_blocked_by` didn't exist at v0.17.x)
  degrade gracefully instead of erroring.

Offline tests cover real on-disk old, current, and PG18 datadirs. For PG18,
`npm ci` caches the exact test-only 0.5.4 archive and `npm pack --offline` reads the
same bytes. The exporter exercises the original `pglite-migrate` acquisition over
loopback, reuses the acquired engine, and refuses a modified archive before installing
it (HS2-1V0XZB). Keep the same npm cache between dependency installation and testing.
The PG18 fixture alias does not ship with the exporter.

## Trace a migration progress failure

Start with the last phase from `hotsheet-migrate --progress-json`. The
[progress protocol](../docs/07-migration.md#background-ownership-and-progress-protocol)
describes what the app observes. For a stalled or failed migration, follow the
owner of that phase:

1. **Export.** [`src/export.mjs`](src/export.mjs) owns `copy_database`,
   `open_database` and `write_export`. `exportDatadir` opens a temporary
   copy, reads the source rows and stages referenced attachments before writing
   JSON. If the wrapper reports `migrator export failed`, use the exporter’s
   stderr to identify the failed stage. [`test/cli.test.mjs`](test/cli.test.mjs) checks the `failed`
   progress record and stderr when a synthetic source has no database.
2. **Handoff.** [`run_migrate_with_progress`](../crates/hotsheet-cli/src/lib.rs)
   reads the exporter's stdout as it runs. [`parse_migrator_progress`](../crates/hotsheet-cli/src/migration_progress.rs)
   accepts only the current event version. Other lines go to stderr, and a
   nonzero exporter exit stops before import. When changing a progress field or
   version, use `hs2_q77a53_accepts_only_the_current_progress_version` and
   `hs2_q77a53_progress_version_matches_the_migrator` in that module.
3. **Import and completion.** [`import_with_progress`](../crates/hotsheet-cli/src/import.rs)
   validates the export and store before emitting `import_tickets`, so an early
   failure can also come from the Rust import. A successful import goes through
   [`verify_export` and `record`](../crates/hotsheet-cli/src/import_completion.rs)
   for the on-disk verification and committed completion proof. Follow
   [`hotsheet-migrate.rs`](../crates/hotsheet-cli/src/bin/hotsheet-migrate.rs)
   for the resulting `import_complete` or `failed` record. The focused native
   test [`machine_progress_keeps_hook_output_on_stderr_and_returns_typed_results`](../crates/hotsheet-cli/tests/migrate.rs)
   exercises a successful typed result and verifies that a hook's ordinary
   output stays on stderr.

## Tests

```bash
npm test   # vitest
```

Covers: the export shape, field/notes/tag/timestamp mapping, HS1 row and timestamp
shape rejection, engine-fallback selection (`test/engine-fallback.test.mjs`, with
`pglite-migrate` mocked), `blocked_by` edge
resolution, soft-delete, column tolerance, **real on-disk old (0.3.x) and current
(0.4.x) clusters** read by the bundled engine, and a **cross-language conformance** test that
feeds the exporter's JSON to the real Rust `hotsheet import` (skips if the CLI isn't
built — run `cargo build` first).
