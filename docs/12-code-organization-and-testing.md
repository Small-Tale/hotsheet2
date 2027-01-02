# 12. Code Organization & Testing

> **Status: Decided** (maintainer, 2026-08-19, interactive session). This is the
> plan for how Hot Sheet 2's code is structured and tested, agreed before any
> implementation. Build/setup tracked in **HS2-16**.

## 12.1 Guiding principles

1. **Ports & adapters (hexagonal).** The core is pure domain logic that reaches the
   outside world only through **injected trait objects** (`Clock`, `FileSystem`,
   `ProcessSpawner`, …). Git is the exception: see §12.4. Applications compose real
   implementations from shared adapter libraries. Fakes live in tests. This is how the docs' "policy-free, I/O via
   injected adapters" ([04](04-core-server-cli.md) §4.1) becomes concrete, and it is
   the backbone of testability.
2. **One simplification we earned:** because clients don't embed the core
   ([09](09-technology-decisions.md) §9.1e), the core has **no client-safety
   constraint** — it may use `tokio`/`fs`/`git` freely. HS1's constant "keep it
   browser-safe" fight (its docs/132) simply doesn't exist here.
3. **Correctness-critical surfaces get more than line coverage.** The merge driver
   and the claim primitive can lose data or double-claim, so they get property tests
   and adversarial sequences, not just examples.

## 12.2 Workspace layout (full monorepo)

The CLI constructs and parses its full Clap command tree on one explicitly sized
8 MiB thread, then dispatches the parsed command on the original thread
(HS2-H0MF53). The debug generated builder alone measured about 1.66 MiB; real
startup failed with 1 and 2 MiB entry stacks and succeeded with 4 MiB on macOS.
The chosen parser budget provides headroom without changing help/error exit codes,
panic propagation, dispatch, or test timeouts. Portable real-process coverage checks
help, invalid arguments and coordination setup/status with a 1 MiB entry-stack cap
on Unix and the native default entry stack on Windows. Native Windows verification
requires an actual Windows target run of the daily `Platforms` workflow (HS2-WSE3FJ).

The primary Cargo workspace is at the repository root. The Tauri shell has
its own workspace at `clients/web/src-tauri`. The clients share the versioned API
contract at `docs/contracts/v1/openapi.yaml`. Wire changes update the contract
and affected clients in the same change.

```
hotsheet2/
  Cargo.toml                      # Core Cargo workspace
  crates/
    hotsheet-model/               # Ticket types, Markdown/YAML and semantic merge
    hotsheet-ticketing/           # Synchronous ticket store, query and coordination
    hotsheet-sync/                # Shared filesystem, lock and synchronization primitives
    hotsheet-index/               # SQLite/FTS index
    hotsheet-plugins/             # Plugin discovery, installation and setup
    hotsheet-plugin-protocol/     # Shared messages and stdio transports
    hotsheet-plugin-host/         # Plugin supervision, trust and capability adapters
    hotsheet-ticket-source-sdk/   # Ticket-source author SDK and example
    hotsheet-aitools/             # AI-tool setup, drive and permission integration
    hotsheet-extsync/             # External provider adapters and first-party binaries
    hotsheet-notify/              # Notification routing and delivery
    hotsheet-terminals/           # PTY manager, hotsheet-terminal-broker and hs-fake-agent
    hotsheet-process-journal/     # Process identity, liveness and journals
    hotsheet-resource-claims/     # Resource claim backends
    hotsheet-jobs/                # Background job execution
    hotsheet-http/                # Outbound HTTP baseline
    hotsheet-tls/                 # Host identity, TLS and trust
    hotsheet-remotes/             # Remote transport and read-only local host discovery
    hotsheet-launch/              # Host bootstrap, setup and shared owned-Job process/feed adapter (HS2-YT619Z)
    hotsheet-coordination/        # Assignment, integration and provisional claims
    hotsheet-orchestration/       # Hosted plan, scheduler and execution runtime
    hotsheet-server/              # HTTP, WebSocket and terminal host
    hotsheet-mcp/                 # MCP server and adapters
    hotsheet-cli/                 # Headless application and migration binaries
    test-support/                 # Shared test sources included by individual crates
  clients/
    web/                          # Kerf SPA for desktop and browser
      src-tauri/                  # hotsheet-desktop package, Tauri shell
    macos-screensaver/            # Standby screen saver bundle
  migrator/                       # Standalone Node PGlite migrator
  docs/  spikes/                  # Requirements, contracts and experiments
```

### 12.2.1 Dependency rules (what may depend on what)

- **`hotsheet-model`** depends on nothing Hot-Sheet-specific and does **no I/O** — so
  it links into the migrator's conformance test and any surface cheaply.
- **`hotsheet-ticketing`** owns the provider-neutral ticketing contract and built-in
  Markdown/Git store. Its workspace dependencies are `hotsheet-model` and
  `hotsheet-sync`. The Cargo metadata policy keeps its dependency chain free of
  plugin, AI-tool and terminal crates (HS2-FR0PAE).
- **`hotsheet-cli`** is the headless application. It composes ticketing, provider
  and plugin hosting, AI-tool setup, remote operations, jobs and terminal
  services as needed for parity (HS2-FR0PAE).
- **Plugin hosts** provide shared loading, trust, supervision and capability
  handling. Tool- and provider-specific behavior belongs in executables loaded
  at runtime over the shared protocol ([38](38-plugin-protocol.md)). First-party
  ticket-source packages are built from `hotsheet-extsync` and discovered through
  the runtime loader. Formal acceptance of the provider migration is tracked by
  HS2-5P32MR. The AI-tool drive and notifier extractions and the host policy gate
  are tracked by HS2-8Q4K4S, HS2-MSZSQ8 and HS2-WXBD02. Capability-specific
  conformance suites exercise the common loader and host contracts.
- **`hotsheet-remotes`** depends directly on ticketing, HTTP, sync, TLS, and the
  process journal within the workspace (HS2-NSA1V8, HS2-87W8D6). It owns the live
  remote adapter and the read-only local host finder. The latter uses the existing
  process journal liveness probe. Keep request routing in CLI, HTTP and MCP, and
  the remote registry and transport contracts in ticketing. The Cargo metadata policy checks
  every declared dependency kind and prevents dependencies on CLI, server, or MCP,
  including through another workspace crate.
- **Shared workflow libraries** own the common coordination, orchestration, and
  launch implementations (HS2-JK8Z75). Orchestration depends on coordination.
  Both use the launch library. The CLI, server, and MCP are consumers of these
  libraries. The workspace Cargo metadata test refuses a dependency on the
  headless application in any dependency kind or target.
- **`hotsheet-terminals`** is nearly standalone (project cwd/config, not the ticket
  index) — which is what keeps the future **process split** (a separate durable
  terminal server) cheap. See §12.5.

> **§12.3–§12.5 are implementation-choice _decisions_.** They shape the crate APIs and
> boundaries, so they're summarized here, but the **decision + rationale of record
> lives in the ADR log** ([09-technology-decisions.md](09-technology-decisions.md)) —
> the intuitive home for "what we chose and why."

## 12.3 Async model — sync core, async at the edges

`model`/`ticketing` are **synchronous**; the server wraps them in one async facade
that centralizes `spawn_blocking`; SQLite = WAL + read-pool + single writer; async
only at inherent edges (server, watcher bridge, terminal streams, git-remote via
`tokio::process`). So the domain crates carry **no `async fn` in their public APIs** —
a fact you rely on when laying out `hotsheet-ticketing`. Decision + rationale:
[09](09-technology-decisions.md) §9.12.

## 12.4 Git access — gix local, git CLI network

Hot Sheet shells out to the `git` binary, which uses the user's real
config/credentials/SSH. `hotsheet-ticketing/src/git.rs` owns every Git subprocess:
`command()`/`command_in()` build it with the repository-locating environment removed,
and `run()` (with `run_with_stdin`, `run_at`, `succeeds_at`, `stdout_at`) executes it,
always capturing output and returning `GitError` with the exit status, stdout, stderr
or spawn io error intact. Tests run real Git in temporary repositories rather than
faking it.

**Amended (maintainer, 2026-11-26, HS2-BZD7Q4):** the injected `GitLocal`/`GitRemote`
port split planned here was never built and is dropped in favour of the one runner
above; local operations did not move to `gix`. Original decision:
[09](09-technology-decisions.md) §9.13.

## 12.5 Terminal process topology — separable crate, split deferred

`hotsheet-terminals` is its **own crate**; v1 runs one ticket+terminal server + the
detached PTY broker; a fully separate terminal _process_ is a later, cheap change the
crate boundary preserves. Decision + rationale: [09](09-technology-decisions.md) §9.14.

## 12.6 Conventions

- Errors: `thiserror` in libraries, `anyhow` at binary edges; `Result` throughout.
- Logging: `tracing` structured logs. Library crates never print: diagnostics use
  `tracing::warn!` (or another level) with identifying fields and never secrets, and
  every binary installs a stderr subscriber whose default `warn` level `RUST_LOG`
  overrides. `crates/hotsheet-ticketing/tests/library_print_policy.rs` rejects print
  macros in library `src/` outside binary entry files, test code and a shrinking,
  reasoned allowlist of command-output and process-entrypoint files (HS2-74JG7Z).
- Rust toolchain: `rust-toolchain.toml` pins an exact stable release, bumped
  deliberately. The workspace `rust-version` (and the desktop shell's) is that pin's
  major.minor, raised in the same commit, so the resolver never holds dependencies back
  for an older compiler that nothing builds with. `scripts/instruction-policy.test.mjs`
  enforces the match (HS2-EGKPBP).
- Workspace-level dependency versions; `rustfmt` + the repository `cargo lint` Clippy
  alias are enforced in CI. Every code package also exposes a zero-warning lint command;
  TypeScript clients use the shared Glassbox-derived ESLint baseline. The web application
  root has no per-file rule override: Promise rejection values are typed `unknown`, and
  defensive checks that intentionally exceed a total static type use explained,
  single-next-line exceptions so new code remains subject to the full baseline
  (HS2-W3RDCB). A keyed `Record<string, V>` read whose key may be absent goes through
  `entryOf()` (`clients/web/src/record-entry.ts`), which returns `V | undefined`, instead
  of such an exception (HS2-CPM8A5). A delegated handler reads a required `data-*`
  attribute through `requireData()` (`clients/web/src/required-data.ts`), which throws a
  named `MissingDataAttributeError` for an absent or empty value, instead of a
  `dataset.x!` assertion; reads whose absence is normal stay optional (HS2-YASXJT). Childless JSX elements, native and custom alike, use the self-closing form
  (`<wa-input … />`, not `<wa-input …></wa-input>`); `@stylistic/jsx-self-closing-comp`
  enforces it in `clients/web` and `spikes/kerf-webawesome`, and `--fix` rewrites violations
  (HS2-G5WBZ5, HS2-AHS3BV). Prettier owns web source layout: `// prettier-ignore` is a lint
  error (`no-warning-comments`), and `@stylistic/max-len` rejects code lines over 200
  characters outside strings, templates, regexes, URLs, and comments, so minified one-line
  blocks cannot return (HS2-PR1BST).
- Web `scripts/*.mjs`, `scripts/*.mts`, and `eslint.config.mjs` run through the normal
  warning-free ESLint command with an explicit untyped Node configuration. Browser
  globals are limited to the scripts that execute Playwright page callbacks. The
  `HS2-HK6KMT` policy test checks real script inclusion and rejection of an invalid
  synthetic script through the same configuration. Shared asynchronous configuration
  loading belongs to the scoped setup hook (HS2-RY22P6). The ESLint policy runs in an
  ordered Vitest project before the parallel unit and binary projects so cold plugin
  loading keeps its default hook budget under CI load (HS2-7KXGMC). Every real input
  and invalid source still runs its complete proof under the default per-test budget
  (HS2-2SPPTQ); the fast unit command includes that policy project.
- `lint:web` runs ESLint as `node --max-old-space-size=4096 node_modules/eslint/bin/eslint.js`
  (HS2-3TWWWD). Type-aware linting of the client peaks near 3.3 GB resident and needs
  between 2 and 2.5 GB of heap, while Node derives its default heap limit from RAM: the
  7 GB macOS runner aborted with `JavaScript heap out of memory`. The explicit bound makes
  the result independent of machine memory without narrowing any rule; the `HS2-3TWWWD`
  policy test pins it.
- Repository formatting uses Prettier for supported JavaScript, TypeScript, JSON, CSS,
  HTML, Markdown, and YAML plus `cargo fmt` for Rust. `clients/web` owns the pinned
  Prettier toolchain and exposes `npm run format` / `npm run format:check`; its lint command
  runs the repository-wide format check first, so CI rejects drift in all supported
  source and structured-content areas (HS2-F0BC6Q).
  Both commands require the tracked web, migrator, compatibility-spike, docs, and
  workflow paths. The setup-generated root `opencode.json` is optional in a clean
  checkout; when present, it receives the same formatting and syntax checks. Missing
  tracked paths and unreadable or malformed local config remain errors. Rust formatting
  continues through `cargo fmt` after Prettier succeeds (HS2-G9K0NY).
  The HS2-3ZJBRM local gate runs Prettier and `cargo fmt` as separate mandatory
  stages and selects the web-only ESLint, catalog, and doctor stage from its
  declared web and catalog-documentation inputs. `npm run lint` still runs both
  formatting and web lint for direct package use and CI.
- Browser code never reaches Node-only imports (HS2-Y9QYFC). `clients/web/tsconfig.json`
  gives every module both the `node` and `vite/client` types, so the compiler cannot
  enforce the split. `clients/web/src/browser-node-imports.test.ts` walks value imports,
  lazy `import()` and `new URL(…, import.meta.url)` worker modules from `src/main.tsx`,
  `src/ux-demo/main.tsx` and `src/standby-saver/main.tsx`, and fails on any `node:`
  specifier, unprefixed Node built-in, or Node-only package (`ws`, `@hono/node-server`,
  Vite, Vitest, Playwright and other tooling), naming the import chain. Type-only imports
  are ignored. There is no allowlist: browser code that needs Node work calls the bridge.
  A synthetic fixture proves each edge kind is followed.
- `clients/web/package.json` overrides `@hono/vite-dev-server`'s `@hono/node-server` with the app's
  own pinned version (`$@hono/node-server`, 2.x) (HS2-20DCV8). The dev server's 0.26.1 asks for
  `^1.19.11`, whose `serveStatic` double-decodes paths (GHSA-rmxm-3fg6-px4f, fixed in 2.1.3). The dev
  server uses only `getRequestListener` and `conninfo`, which 2.x keeps. Every Playwright run and
  `scripts/stable-dev.e2e.test.mjs` go through it. Drop the override when a `@hono/vite-dev-server`
  release accepts node-server 2.x.
- Git checkouts keep text files LF on every platform through the root
  `.gitattributes` (`* text=auto eol=lf`, HS2-AHE5SV). This makes the same tracked
  Markdown, workflow, and source bytes pass Prettier on Windows when Git's
  `core.autocrlf` is enabled, and preserves the migrator executable's shebang.
  Git still detects binary files as binary. The synthetic checkout regression in
  `scripts/windows-line-endings.test.mjs` verifies both text and binary behavior.
- Tracked files carry no machine-local paths (HS2-FXF07C). A root policy test in
  `scripts/instruction-policy.test.mjs` scans every tracked text file for `/Users/<name>`,
  `/home/<name>`, `C:\Users\<name>` (any separator spelling), the `-Users-<name>-`
  scratch-directory spelling and `/Volumes/<disk>`. Only names in its reasoned synthetic
  lists pass, and an unused name fails, so the lists shrink with the fixtures. New fixtures
  use `/Users/synthetic/...`; Playwright captures use `test.info().outputPath(...)`.
- Rust lint suppressions (`#[allow(..)]`, `#[expect(..)]`, the inner `#![..]` forms and
  `#[cfg_attr(.., allow(..))]`) carry a reason with an HS2 slug, either as
  `reason = "HS2-XXXXXX: why"` (preferred for new code) or a same-line
  `// HS2-XXXXXX: why` comment. The same policy test enforces this and caps suppressions at
  10 per file, the current maximum; the cap only decreases (HS2-FXF07C).
- ESLint disables (`eslint-disable`, `eslint-disable-line`, `eslint-disable-next-line`, in
  line, block and JSX comment forms) end with `-- why (HS2-XXXXXX)` on the same comment; the
  slug names the ticket that justifies the exception. The same root policy test enforces this
  for every tracked `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs` and `.cjs` file and
  caps disables at 21 per file, the current maximum (`clients/web/src/app/runtime.tsx`); the
  cap only decreases. Unused directives fail web lint through `reportUnusedDisableDirectives`.
  The test also rejects a `prettier-ignore` directive in any tracked text file, in every
  comment syntax, extending the web-only `no-warning-comments` rule (HS2-DJ4BX5).
- Production TypeScript uses `@typescript-eslint/no-non-null-assertion`. Existing assertions
  have exact per-file counts in `clients/web/eslint-suppressions.json` (HS2-BMENC8).
  Replace assertions with typed guards in small groups and reduce their saved counts in
  the same change. Remove a file's entry when its final assertion goes away. Web lint
  rejects additional assertions and unused counts. The web policy test also catches
  entries whose source file was deleted.
- The web lint command ends with `npm run ui:doctor` (`kerf-ui-doctor --full`, run through `node --max-old-space-size=4096` since HS2-TY5JHN), which enforces
  component CSS ownership between the app's own components. A stylesheet may style only the class
  blocks its component renders, plus the native and raw Web Awesome elements it authors, and a
  module renders only its own class blocks (HS2-TM6K9V). The doctor runs strict component
  ownership: `source` on every catalog entry, `implicitComponentOwnership`, shell-stylesheet
  `ownershipGroups`, and `ownershipContext: "any-package"`, with no suppressions. Kerf
  5.0.0-beta.73 closed the last gaps (`KF-D5EY24`, `KF-303MPV`), so HS2-R9GQJE deleted the former
  app check (`scripts/check-css-ownership.mjs`, HS2-EWYDH7) and its allowlist. See
  [ux-components.md](ux-components.md) for the rule set.
- Wire types in `hotsheet-types` derive serde + `ts-rs` (→ TypeScript for the Kerf client;
  Swift generation added for the native client).
- Kerf component props that represent CSS lengths, flex shorthands, or colors use the
  typed builders from `@kerfjs/ui/css-values`; raw CSS strings are not passed through
  component APIs. Product colors are application-owned custom properties referenced with
  `colorVar()`. Components without a raw `style` escape hatch, such as `ListItem`, use
  finite `data-*` states and public component tokens in static CSS (HS2-KAWND3).

### 12.6.1 Optional local Rust compiler cache

Rust contributors can use [`sccache`](https://github.com/mozilla/sccache) as an
optional local compiler cache. Its benefit depends on the command and checkout paths;
the worktree measurement in §12.7.9 did not show Rust cache reuse across checkouts.
Install it with `brew install sccache` on macOS or
`cargo install sccache --locked`, then enable it in the shell that runs Cargo:

```sh
export RUSTC_WRAPPER=sccache
sccache --start-server
```

Add the export to your shell profile if you want it enabled for every checkout. The
repository deliberately does not set `build.rustc-wrapper` in `.cargo/config.toml`:
that would make Cargo fail for contributors and automation without `sccache`
installed. `RUSTC_WRAPPER` applies unchanged to the `cargo lint` alias,
`cargo nextest run`, and `cargo llvm-cov`; inspect effectiveness with
`sccache --show-stats`. Some sandboxed agent sessions cannot start or contact the
local sccache server (`Operation not permitted`); leave `RUSTC_WRAPPER` unset in those
sessions instead of making the wrapper a repository requirement. CI continues to use
its existing Cargo cache and does not enable sccache.

**Apple Silicon unwind tables (HS2-TCJ1RE).** `.cargo/config.toml` sets
`[target.aarch64-apple-darwin] rustflags = ["-C", "force-unwind-tables=no"]`. Rust's default
asynchronous unwind tables make LLVM emit epilogue CFI that the AArch64 compact-unwind
encoder cannot represent, so every framed function fell back to DWARF unwind. Debug and
test binaries reached 21 MB of `__eh_frame`, and ld warned that the section was too large
(max 16MB) to encode DWARF offsets in the compact unwind table. With synchronous tables,
the largest workspace test binary carries about 6.4 MB. Functions that may unwind keep their
CFI, so panics, `catch_unwind` and backtraces are unchanged. CI's `RUSTFLAGS` environment
replaces config rustflags, so CI and release builds keep rustc's default. Do not silence the
message with `-Wl,-w`, `-no_compact_unwind` or a `linker_messages` allow;
`scripts/instruction-policy.test.mjs` rejects those options.

Give each Git worktree its own Cargo target directory. Sharing a `CARGO_TARGET_DIR`
can reuse another worktree's `hotsheet-server` or test binary even after the
other writer exits. A new route can return 404, or Nextest can run the wrong
suite with a foreign `HOT_SHEET_LOCAL_SOURCE_ROOT` (HS2-2PVW3W, HS2-XTEMXF).
The default `target/` lives inside each worktree.
`sccache` can reuse compiler outputs where its cache keys match; it does not make
separate worktrees share Cargo artifacts.

The exact local gate checks Cargo's effective target and intermediate build paths
for HS2-XTEMXF. A separate empty custom path can be assigned to one worktree and
reused there. A path inside a different registered worktree, a different owner's
path, or populated unattributed custom output fails before cached evidence can
count. Ordinary existing worktree-local paths are accepted when there is no
foreign binding. The gate cannot retrospectively attest their pre-policy history.
Use a fresh linked checkout with its ordinary default paths if earlier reuse makes
that history uncertain. The gate checks its own commands and receipts. Other Cargo
invocations must still respect the worktree's output ownership.

`SCCACHE_BASEDIRS` is not a Rust worktree fix with the measured sccache 0.17.0:
[upstream issue #2652](https://github.com/mozilla/sccache/issues/2652) says its path
normalization covers C compilation but not the Rust hash key. Do not normalize Rust
keys alone or copy a whole target tree between worktrees without checking embedded
paths. Hot Sheet's server and CLI build scripts deliberately embed the worktree's
`HOT_SHEET_LOCAL_SOURCE_ROOT`; a reused artifact carrying another checkout's root
would defeat the source-revision safeguards. See the HS2-ZJXAXY findings in §12.7.9.

On 2026-12-14 UTC, the sccache 0.21.0 Darwin arm64 release shared Rust cache
entries between two same-commit synthetic worktrees. The opt-in
`SCCACHE_BASEDIRS_VERBATIM_ENV_DEPS` preserved checkout-specific cache keys for the
listed Rust environment literals. With those protections enabled, an absolute
`file!()` and a host procedural-macro consumer still returned the first worktree’s
path in the second worktree’s executable. The second worktree’s dependency file
correctly named its own source. HS2-29RAR3 tracks an artifact-safe release and a
paired Hot Sheet worktree check. [sccache 0.21.0](https://github.com/mozilla/sccache/releases/tag/v0.21.0) ·
[Upstream artifact safeguards](https://github.com/mozilla/sccache/pull/2794)

Three other local environment effects look like regressions but are not:

- A shell that inherits the local host's `HOT_SHEET_BUILD_REVISION` pin builds an
  explicitly revisioned binary that monitors no source root. The server compatibility and
  `--revision-status` tests accept that shape; unset the variable to exercise the
  source-root comparison.
- `terminal_ws` drives the workspace `hs-fake-agent` binary, which `-p hotsheet-server`
  alone does not build; run nextest with `--workspace` or first run
  `cargo build -p hotsheet-terminals --bin hs-fake-agent`.
- macOS assesses a newly linked executable on its first launch, one queue for the whole
  host: 40 fresh copies launched together waited 0.2 to 0.8 s each on an idle machine, and a
  700-launch flood held a freshly relinked `hs-fake-agent` past the 5 s windows of the
  `hotsheet-terminals` `fake_agent` tests, which then saw no output and no exit. Those tests
  launch the binary once to completion before timing anything, so a busy host only slows
  them (HS2-W00050). A test that times a freshly built or freshly copied binary's first
  output, readiness, or exit must do the same through the shared helper (HS2-04D6DW):
  Rust integration tests include `crates/test-support/first_launch.rs` with
  `#[path = "../../test-support/first_launch.rs"] mod first_launch;` and spawn
  `first_launch::launched(exe, &["--version"])`; Node fixtures use `launchOnce` from
  `clients/web/scripts/first-launch.mjs`, which `assertFixtureServer` and
  `assertFixtureCli` already call before their 5 s capability probe. A copy is a new
  executable to macOS, so launch each copy once after copying it. Do not raise the window
  instead.
- Every Cargo command replaces each uplifted binary in the profile directory
  (`target/debug/hotsheet-cli` and its siblings), even when nothing needs rebuilding. It
  removes the file and clones it again from `deps/`. A command that selects other packages
  also resolves other features, so it rebuilds and replaces the binary. Five no-op
  `cargo nextest run --workspace --no-run` commands left `target/debug/hotsheet-cli` missing
  on 77 of about one million `stat` calls. As a result, a test that spawns the uplifted path
  while another Cargo command shares the target directory fails with
  `No such file or directory` (HS2-4TCTEW). Rust integration tests therefore spawn workspace
  binaries only through `crates/test-support/workspace_bin.rs`
  (`#[path = "../../test-support/workspace_bin.rs"] mod workspace_bin;`, then
  `workspace_bin::path("hotsheet-cli")`). For each build, it copies every profile executable
  into `target/<profile>/test-bin-snapshots/<build identity>/` and publishes the directory
  with one rename. On APFS each copy is a clone that shares blocks, so it costs no extra disk
  space. Exactly one process builds each snapshot, under the `test-bin-snapshots/.lock` file
  lock. The others wait on that lock and reuse the published directory, so a filesystem
  without reflinks (Linux CI) pays for one copy per build, not one per test process. The
  snapshot holds every profile executable, not a fixed list, so a binary that another binary
  starts as its sibling is never missing. The siblings stay together, and a replaced uplift
  cannot remove them. The snapshot
  must hold private copies, not hard links. On macOS, unlinking another name of an inode
  while a process makes its first exec of that inode can SIGKILL the process: a hard-linked
  snapshot lost 6 of 180 parallel first execs in an isolated repro, and 9 of 40
  `checkout_remove` runs. Snapshots unused for two hours are pruned. The policy test `hotsheet-cli::workspace_bin_policy` rejects `Command::cargo_bin`
  and `env!("CARGO_BIN_EXE_…")` anywhere else. Compose the two helpers as
  `first_launch::launched(workspace_bin::path(name), args)`.
- When Cargo places intermediate and final outputs in separate directories, the snapshot
  belongs to the final artifact profile (HS2-NX2BAB). The helper uses Cargo or Nextest's
  package binary path when present, then the absolute `CARGO_TARGET_DIR` and
  `CARGO_BUILD_BUILD_DIR` set by the local gate. For direct Nextest runs without either
  hint, it accepts a unique adjacent artifact profile and running test's `deps` directory
  on Nextest's dynamic library path (HS2-J1FN6D). If that pair is unavailable or
  ambiguous, pass both resolved roots for a direct split run. The ordinary co-located
  default remains the test executable's profile. The server's owned
  provider and webhook admission children and its remote fake agents also resolve
  binaries through this helper. The migrator’s Node fixtures use the shared debug
  binary resolver to launch the standalone migrator and CLI from the artifact profile.

The `hotsheet-cli::unix_program_policy` checks hard-coded Unix program paths
in tests (HS2-6EW369, HS2-CRYZFF). Use the portable fixture program for a test
process and a synthetic path for pure basename checks. Gate the actual
platform subprocess and keep the pure assertions portable. The group-sync
hook fixtures share one documented shebang because Git for Windows resolves
it using its bundled shell.

Run `node scripts/test-quiet.mjs rust-remote-scratch` to report scratch
residue for the fixed `hotsheet-server` `remote_servers` Nextest target
(HS2-AVAHQ2). The ordinary Rust prebuild stages fixture siblings, including
`hs-fake-agent`, before the tests get a fresh private temporary directory.
Nextest uses all features and zero retries. The wrapper reports the initial
and final number of real `.tmp*` directories and other top-level entries
inside that directory. It retains failed or nonempty scratch for diagnosis.
Test failures keep their original exit code. Enable `--require-zero`
explicitly to fail a passing child run that leaves entries. Reporting is the
default, and the tier takes no runner filters or additional targets. Nextest's
own leak markers report open process output pipes separately from this
scratch measurement.

Session fixture teardown captures pending in-process AI and shell terminal
launches owned by the fixture, including launches whose terminal has already
left the drawer. It closes the listed terminals and waits for the captured
journal records to finish using change notifications and a bounded read
fallback before removing scratch (HS2-SSFK5Y). The refill case holds the real
journal lock through a bounded HTTP close, then releases it and checks that
the exact launch records a killed exit. Teardown preserves scratch on interruption. A removal
failure reports the first OS error and entry counts for fixed path classes.

### 12.6.2 Isolated Clippy artifacts

The repository's `cargo lint` alias supplies the scoped Cargo config
`build.target-dir="target/clippy"`. `cargo nextest run`, ordinary builds, and coverage
retain the default `target` layout, so alternating lint and test runs no longer
invalidate one another's incremental artifacts. Cargo's normal environment precedence
still lets an explicit caller/CI `CARGO_TARGET_DIR` win.

This intentionally spends additional local disk space and duplicates the first cold
compile. The common edit → lint → nextest loop recovers that cost by keeping both warm;
optional sccache remains complementary because it can reuse compiler outputs across the
two target directories. `cargo clean` removes the nested Clippy directory along with the
rest of `target`.

Keep the ordinary development build unoptimized, including its dependencies
(HS2-DRW277). On a 1,961-ticket store, a 500-row list in that build spent about
4 ms in the index query and 50 ms encoding JSON (27 ms for compact output).
The maintainer accepted this development-only cost rather than adding dependency
optimization or changing the local server's build profile, both of which would
change build time and disk use across worktrees.

### 12.6.2.1 Build artifact retention and disk headroom

Keep a separate Cargo `target/` for each active checkout, as described above. Before
starting concurrent cold Rust builds, check free space with `df -h .` and measure the
existing targets with `du -sh target` in each checkout. Reserve the greater of 100 GiB
or 50 GiB plus twice the most recently observed growth of one cold worker target. If
there is no useful growth measurement, run only one cold build at a time and measure
its target before scheduling another. Recheck free space after each build. These are
local scheduling limits, not reasons to remove source or diagnostic evidence.

Retain an active checkout's artifacts while its tests, lint, server, or browser checks
need those binaries. For a finished isolated worktree, first confirm its ticket commit
is reachable from the shipping branch and pushed, required CI is green, and any logs or
captures needed for the ticket are attached or stored outside `target/`. In that exact
worktree, inspect `cargo clean --dry-run`, then run `cargo clean` to discard generated
artifacts. Remove the finished worktree with `git worktree remove <path>`; its branch
remains available. Apply the same integration and evidence checks before removing a
separate scratch clone. Never leave a scratch clone as the only copy of an unintegrated
commit.

In the main checkout, keep warm binaries while space permits. If headroom falls below
the reserve, measure `target/clippy` and `target/debug` separately. When no lint is
running, inspect `cargo clean --target-dir target/clippy --dry-run` and then run the
same command without `--dry-run` to reclaim the isolated Clippy artifacts. If that is
insufficient and no development build is running, inspect and run `cargo clean
--profile dev` in the same way; the next build will be cold. Recheck `df -h .` and
update the cold-build growth estimate. Do not use broad `git clean` or delete an
unscoped `target/`: ignored captures and other evidence may live there.

The dev and test profiles compile `sha2` at `opt-level = 3` (root `Cargo.toml`,
HS2-2X49JK). Debug binaries hash installed provider packages of about 50 MB and the
workspace source tree. Unoptimized, one 51.8 MB digest took 2.44 s and dominated an
installed attachment-copy request; optimized, it takes 0.16 s with the same result.
Every other crate keeps the fast-compiling debug profile.

---

### 12.6.3 Web interaction ownership

The web client keeps `clients/web/src/main.tsx` as a bounded browser entry that imports
global styles and explicitly starts the application runtime. Runtime composition lives
under `clients/web/src/app/`; `wire-interactions.ts` owns the behavior-sensitive ordering
of the twelve registration groups, while feature modules own their state and workflows.
Twelve modules under `src/interactions/` own the existing
project lifecycle, repository, navigation/tabs, terminals, ticket selection, saved
views, commands/AI, notifications/links, search/composer, attachments/gallery,
inspector/editor, and shell/global handler groups (HS2-YWF98M).

Each module exports a wiring function and an explicit dependency interface. Importing
it does not register listeners. Main invokes the functions once in their original
order; each retains its original delegation root, capture/bubble phase, event name,
selector, cancellation behavior, and shared Kerf adapter. Modules import pure helpers
directly and never import main or create replacement application signals.

Every wiring function returns one teardown built from a Kerf `DisposerScope`
(`createScope()` from `kerfjs/scope`, adopted in HS2-PNFYCV): Kerf `delegate()`/`delegateCapture()`
disposers and Kerf UI wiring handles are retained through `lifetime.add(...)`, and native
`addEventListener` registrations pass `lifetime.signal`. Teardown runs the disposers newest
first and best-effort (a throwing disposer cannot strand the rest), then aborts the signal;
repeating it is a no-op, and the scope is refillable with a fresh signal. Groups return
`() => { lifetime.dispose(); }` because Kerf types `dispose` as an unbound method (KF-9AH3G8).
The UX demo catalog uses the same scope for its delegated listeners (HS2-J26QXQ). `wireHotSheetInteractions` composes the twelve
group teardowns into one page-lifetime teardown that the runtime returns as
`disposeInteractions`, so no delegate disposer is discarded (HS2-NZT3MT).

Every module-scope signal has a reset (HS2-K40115). A `signal(...)` declared at the top
level of a web module is created at import and outlives every mount and test, so the module
exports `reset*` functions that, together, assign each such signal its import state (storage-backed
preferences are read again). `clients/web/src/signal-reset-policy.test.ts` enforces this structurally.
Signals created inside the application runtime or a feature controller factory are reset by
construction, and project switches restore them through `activateOpenProject` and
`createProjectTeardown`. Entry modules (`main.tsx`) and the `/ux-demo` route are exempt, each with a
pinned reason.

Delegated selectors are Kerf `attr()`/`action()` specs, never literal `[name="value"]`
strings. Each interaction domain owns one module under `src/interaction-attrs/`
(for example `PROJECT_LIFECYCLE_ACTIONS` for `data-action` values and
`PROJECT_LIFECYCLE_TARGETS` for components, named fields, and flags); handlers register
`SPEC.selector` and the components that render a literal attribute spread `SPEC.attrs`,
so markup and handler share one definition. `interaction-wiring.test.ts` resolves each
spec back to its selector string and checks it against `registration-inventory.txt`.

Signal objects and functions can be passed directly. Shared mutable plain bindings
such as selection anchors, long-press flags, drag state, gesture state, and editor
draft bases cross the boundary as typed getters/setters; handlers read them through
the dependency object rather than destructuring a stale primitive snapshot. Small
shared DOM/domain types live in `interactions/types.ts`, and dataset adaptation lives
in `interactions/dom.ts`.

`interaction-wiring.test.ts` compares the ordered registration inventory with the
pre-extraction baseline. Callback tests exercise external state replacement, repeated
native dismissal, range anchors, and long-press suppression; production browser
flows remain the end-to-end behavior contract. Changing registrations intentionally
requires reviewing the inventory alongside those behavior tests.

`project-startup.ts` owns transport preparation and the remembered-open coordinator
(HS2-V9ZVW0). Each initial/retry pass fetches concurrently without owning application
signals; `main.tsx` registers successful projects serially, then activates/restores one
selected project. Explicit project opens reuse the same fetch and registration boundaries.
The startup unit matrix controls completion ordering and retry transitions, and the
production-browser suite checks request overlap, active-only loading, saved drafts,
onboarding, failure identities, and empty/refilled sessions. A mixed-source startup
scenario holds the full provider page while the local page renders, then releases it
and checks that both sources appear and a user's intervening view choice survives.
The server HTTP suite checks that `source=git`
pages and cursors never call an external provider.

### 12.6.4 Web feature state and presentation owners

Fifteen factories under `clients/web/src/features/` own cohesive state/controllers and
render projections extracted from the root (HS2-DHYGXJ):

- `commands.tsx`: project command drafts, selection anchors, autosave, icon search,
  and command-dialog composition.
- `repository.tsx`: repository status, detail pagination/generation, file selection,
  observer lifetime, review state, and repository/evidence surfaces.
- `permissions.tsx`: the permission inbox, history, decision rollback, polling,
  countdown, and popup projection.
- `gallery.tsx`: media selection, gestures, playback, measurement, annotation sessions,
  and gallery/menu composition.
- `conversation-archive.tsx`: message-range selection, copy, export, and saved-chat opening.
- `saved-views.ts`: shared-view dialog/query state, validation, persistence, rename, and deletion.
- `project-lifecycle.ts`: project restoration/opening, migration and ticket-source setup,
  provider authentication, stale-response guards, and lifecycle-owned dialog state.
- `ticket-workflows.ts`: ticket mutations, autosave, selection, bulk and clipboard operations,
  linked readers, attachments, creation, close, and Not Working workflows.
- `ai-configuration.tsx`: project AI configuration, tool/model/effort selection,
  provider changes, and manual-model lifecycle.
- `terminal-viewports.ts`: DOM mount identity, intersection observation, progressive
  setup/teardown, and focus-request consumption.
- `terminal-presentation.tsx`: live workspace, drawer, and conversation surface props.

HS2-K7SYHQ continued the split with four more owners lifted verbatim out of
`app/runtime.tsx`:

- `drive-conversations.ts`: per-project tool connections, persisted transcripts, drafts,
  the start generation guard, and drive / sidebar-chat start, send, stop, and refresh.
- `claim-clock.ts`: the local ETA countdown tick and lease-expiry wake-up timers.
- `corrupt-ticket-recovery.ts`: per-file recovery state and reveal / queue-repair actions.
- `terminal-names.ts`: browser-local in-flight names, serialized server writes, resets,
  reconciliation, and live `terminal_renamed` events.

HS2-3JGWTV lifted three more behavior-preserving owners out of `app/runtime.tsx`:

- `workspace-search.ts`: Kerf's token search model projection, the debounced server search,
  boolean-expression paging, sidebar per-view match counts, and the partial-source warning.
- `project-close.ts`: the project-close confirmation queue, live-resource inventory,
  confirm / close-everything / cancel, and the borrowed drawer terminal hand-back.
  Runtime teardown of a closed project (`closeProjectIds`) stays in the runtime as a callback.
- `project-change-streams.ts`: one WebSocket/long-poll change stream per open project, its
  event fan-out, and the debounced repository refresh; the runtime's background-refresh flag
  crosses the port through a setter. Its `dispose()` (called from the runtime's
  `disposeInteractions`) stops every stream and pending repository refresh and ignores later
  syncs (HS2-A9E7QB).

HS2-ZJ67VE lifted the terminal dashboard snapshot owner:

- `terminal-dashboard.ts`: per-project terminal fetches merged by snapshot version, AI
  connection grace states and their local re-derive timer, terminal visibility scopes and
  persistence, and the remembered drawer tab order. It reads the later-built
  `workspaceTerminalGroups` lazily, and its `dispose()` runs from `disposeInteractions`.
  Drawer visibility, focus, and terminal creation stay in the runtime for now.

HS2-T1DX2V lifted the terminal drawer geometry and phone viewport owner:

- `terminal-drawer-geometry.ts`: the drawer's measured minimum/maximum height, maximize
  toggle, and settle pass (which dispatches the drawer resize-end event), plus the phone
  terminal viewport: focus-mode enter/viewport-change/exit transitions, visual-viewport and
  keyboard geometry (published only on change), and the magnified column count. It is
  created right after the drawer signals and reads the later-built `viewportMobile` signal
  lazily; `currentMobileViewportGeometry()` is module-level so the geometry signal's initial
  value needs no owner. The remaining runtime split (drawer visibility/selection/focus,
  terminal and AI-chat creation, `closeDrawerTabIds`, surface-prop builders and
  `HotSheetShell`, `refreshProject` and board paging, `closeProjectIds`) was tracked as
  `HS2-H2R2JB`.

HS2-H2R2JB lifted the per-column board paging owner:

- `board-column-paging.ts`: the per-column board refresh spec (which keeps each paged
  column's loaded length), the bulk status-change refill begin/finish pair, and one
  column's Load more (status-stream cursors, deduped row append, partial-source warning).
  The column page/loading signals, their visible-limit merge, reset, and per-project cache
  stay in the runtime; it is created after the workspace search owner and reads the
  later-declared `refreshProject`, `loadNextTicketPage`, and `visibleTickets` through
  callbacks. The remaining split (drawer visibility/selection/focus, terminal and AI-chat
  creation, `closeDrawerTabIds`, surface-prop builders and `HotSheetShell`,
  `refreshProject`, `closeProjectIds`) is tracked as `HS2-DCTS07`.

HS2-DCTS07 lifted the pure project-teardown helpers:

- `project-teardown.ts`: `pruneProjectRecords` drops the closing ids from each per-project
  record signal (in the runtime's original order, before and after the selection change),
  and `nextProjectAfterClose` picks the surviving tab that takes the selection (nearest to
  the right, then the left, then the first). `closeProjectIds` keeps the orchestration:
  closing server sessions, cancelling refreshes, activating the next project, and
  refreshing. The remaining split (drawer visibility/selection/focus, terminal and AI-chat
  creation, `closeDrawerTabIds`, surface-prop builders and `HotSheetShell`,
  `refreshProject`, the `closeProjectIds` orchestration) is tracked as `HS2-BSSWGV`.

HS2-BSSWGV lifted five more behavior-preserving owners:

- `terminal-drawer.ts`: drawer visibility (mount, close transition, remembered open state),
  item selection, tab and input focus requests (`pendingTerminalFocus`,
  `drawerInputFocusGeneration`), the serialized `queueTerminalCreate` chain behind
  terminal, shell-command, and drawer AI-chat creation, opening a terminal or grid chat
  in its project, and `closeDrawerTabIds`. The drawer signals and size observers stay in
  the runtime. Earlier-built owners (drive conversations, AI configuration, terminal
  dashboard) reach the drawer through lazy wrappers, and the terminal viewport owner reads
  `pendingTerminalFocus` through the controller.
- `project-refresh.ts`: `refreshProject` and its stale-response generation (local writes
  invalidate it through `invalidate()`), the git-only first paint, and the authoritative
  merge into rows, counts, board pages, selection, corrupt tickets, repository status,
  and the warm projection (`CachedProjectProjection`).
- `project-teardown.ts` (`createProjectTeardown`): the `closeProjectIds` orchestration and
  ticket-reader disposal, next to the pure DCTS07 helpers.
- `settings-surface.tsx` and `sidebar-surface.ts`: the Settings workspace and left-sidebar
  projections.

`refreshProject` and `closeProjectIds` stay hoisted runtime functions that delegate to their
owners, so the owners built earlier keep calling them.

HS2-K0VC2C moved the remaining surface-prop builders and both root components into
`features/` factories with the same `createSidebarSurface` shape: a typed
`*Dependencies` port, and a returned object holding the original function names, so
call sites are unchanged.

- `ticket-view-surface.tsx`: view titles, the view action spec, and the ticket context menu.
- `terminal-operations-surface.ts`: the terminal operations dashboard summary.
- `inspector-surface.ts`: the selected-ticket inspector, the not-working dialog props,
  and attachment items.
- `reader-layers-surface.tsx`: reader layers, gallery source lookup, and the reader stack.
- `workspace-surface.tsx`: the main workspace pane and its empty states.
- `terminal-rail-surface.tsx`: the terminal rail, including its docked inspector.
- `hot-sheet-shell.tsx` (`HotSheetShell`) and `hot-sheet-app.tsx` (`HotSheetApp`).

The ports list exactly the runtime bindings each builder reads; their types come from the
checker-inferred runtime declarations. The runtime calls each factory where the original
declaration stood (builders just before `HotSheetShell`), so no dependency is read before
its declaration. Mutable runtime `let` state crosses into `HotSheetApp` through getters
(`backgroundProjectRefresh`, `initialProjectRestoreComplete`, `ticketRenderScheduled`)
and `consumeSkipNextTicketMotion`. The render-only `renderedTicketCollectionKey` now lives
in the app factory. `app/runtime.tsx` keeps the state, owners, actions, and the factory
wiring.

Owners created before these read them through lazy accessors (saved views read
`availableSearchTags`, the project lifecycle reads `syncProjectChangeStreams`).

Owners created before the AI configuration owner read it through a lazy accessor so no
binding is touched before its declaration.

Factories have explicit typed ports and no import-time listeners, observers, polling,
or imports of `main.tsx`. The runtime creates each owner before mount or startup can use it,
passes signals rather than value snapshots, and retains cross-feature actions as
callbacks. Mutable plain state crosses ports through getters/setters; each timer,
generation, observer, or gesture binding has one owner. Presentation functions run
inside the root render so their original `.value` dependencies and `.peek()` reads
retain their behavior. The twelve interaction registrations remain in the same order.

The refactor does not change the feature contracts. Controller unit tests cover
project replacement with delayed old responses, optimistic failure rollback,
selection/reset/refill, model/effort propagation, export cancellation, gallery reset,
and stale viewport candidates. The full production browser suite remains the parity
gate; an additional wide/narrow command workflow crosses edit, autosave, run, cancel,
navigation, and a second edit. The pre-existing export cancel/reopen async-identity
gap is tracked separately in HS2-1S33A9.

### 12.6.5 Web search reachability audit (HS2-GT58KA)

Trace production entry points before treating a tested export as a shipped feature.
The former global search overlay was removed in HS2-0094CQ; its old unit assertions
did not establish reachability after that change. The HS2-GT58KA inventory is:

- Removed `searchScopeChoices`, `searchFilters`, `addSearchFilter`, and the
  scope/filter branches of `filterAdvancedSearchResults`. No production caller used
  the overlay controls; the three callers passed `all` and an empty filter list.
  Local Boolean and lifecycle expression filtering remains for inline search.
- Removed `searchMatchLabel`, `isExactTicketSlug`, and the hidden-status fallback
  branch. Only the removed overlay's result-label flow or tests reached them. Exact
  ticket-reference navigation remains in the compact link chooser.
- Retained `SearchScopeToolbar`, `ticketSearchScope`, and inline token parsing.
  The workspace and ticket rail render and wire these current controls; their
  view-versus-all scope is separate from the deleted overlay scope choices.
- HS2-YQF129 traced and removed seven test-only helpers:
  `fromTokenSearchTokens`, `endAttachmentLabelEdit`, `duplicateOutcomeLabel`,
  `reconcileRememberedProjectRoots`, `discardProjectSettings`,
  `formatTicketLinkReference`, and `isAppRegionId`. Their surrounding production
  modules and live behavior remain.
- HS2-BVA3RQ removed the test-only `startProjectChangePoll` wrapper after moving
  its long-poll transition tests to the shipped `startProjectChangeStream` fallback.
  `runProjectChangePollTransport` remains the shared transport for the main
  thread and worker paths.

The earlier global-overlay promise in [06-clients.md](06-clients.md) now agrees with
the later single-surface decision. The search feature row in
[TEST-COVERAGE.md](TEST-COVERAGE.md) no longer claims overlay-only match labels.

## 12.7 Testing strategy

Follows the project's philosophy (double coverage; transition-matrix testing for
stateful modules; adversarial pass; a manual test plan) — adapted to Rust +
distributed + git. **Coverage is a floor, not a ceiling:** the behavior / property /
transition-matrix tests are the real assurance.

**Risk tiers (HS2-GC3D2X, HS2-EJ8JTG).** Per-ticket testing effort scales with one
authoritative `tier:T0`, `tier:T1`, or `tier:T2` ticket tag. Set it when declaring
risk; explain the reason in `## Preliminary thoughts`, or the claim note for
trivial work. A reviewer raises the tier by changing the tag:

- **T0** (trivial): lint, typecheck, and directly related tests.
- **T1** (normal): affected tests only, plus one regression test per fix and double coverage
  for new features.
- **T2** (high-risk): analyze the state and failure paths, record the relevant
  checks and reasons, then run that analyzed selection without a time cap.

The T2 surfaces are the merge driver, claims and leases, index reconcile, the sync engine,
the file-format parser, the terminal-sizing arbiter, auth/credentials/TLS, data migration,
shared components, and the shared guidance templates. The list is kept in `AGENTS.md`.
This HS2-specific tier-tag and analyzed-selection policy supersedes the shared
Testing Philosophy rule's note-only tier and full-affected T2 wording. T0/T1 use
the checked-in five-minute planning budget; deeper tags add checks. CI covers
locally deferred checks for every tier. A missed defect becomes a prioritized
follow-up bug that identifies the local selection that missed it. The bundled
testing guidance (`plugins/shared/testing-philosophy.md` v6) otherwise carries the same
tiers for every project; each project names its own T2 surfaces.
The completion `## Confidence` verification factor is judged against the tier.

**Targeted reruns (HS2-AEE51Y).** After a failure, agents rerun only the failing tests, for
example `nextest -E 'test(<name>)'`, `vitest <file> -t '<name>'`, or `playwright -g '<title>'`,
until they pass. They then run the ticket's affected set once. A rebase onto commits that do
not touch the ticket's area needs no manual test rerun; an overlapping rebase reruns only the
affected tests of the overlap. In either case, `scripts/check.sh --plan` must be reviewed
for the new commit/tree, and the exact-input gate receipt must pass before pushing. Matching
stage receipts may be reused; a prior tree's receipt never authorizes a different tree. Before
any stage runs, every selected Node package's installed tree (`node_modules/.package-lock.json`)
must match its committed `package.json` and `package-lock.json`; a missing, stale, or extraneous
install stops the gate with the `npm ci` fix, and the installed-tree digest is part of every
receipt key, so evidence never carries over to a different install (HS2-PNBH4X). A
passing suite is never rerun just to double-check. The bundled instructions (v61) carry the
same targeted rerun rule.

### 12.7.1 Tiers

- **Unit** (`cargo test` via **`cargo-nextest`**): pure logic against injected fakes
  (in-memory fs, temp git repos, in-memory SQLite). The adapter traits make this fast
  and mock-light.
- **Integration** (per crate): real temp git store + real SQLite, no mocks — e.g.
  "write ticket → file committed → index upserted → query returns it."
- **Server E2E:** boot the real server on an ephemeral port against a temp store;
  drive it over HTTP/WS with a test client; assert full flows with minimal mocks.
- **Client E2E:** the Kerf web UI via **Playwright** against a real running server;
  the Tauri app via its harness; SwiftUI via XCUITest (later).
  Keep independent startup and reload contracts in focused scenarios with positive
  application/component readiness before absence assertions. Responsive layout tests
  resize the same adversarial content and assert it remains present at each size;
  a second navigation must not silently reset the content under test. Test structure
  should absorb parallel-suite startup costs without weakening the shared timeout
  or replacing a required reload with an in-page update (HS2-9TZ9AF).
- **CLI + MCP E2E:** drive the CLI against a temp store (assert disk state +
  idempotence); drive the `hotsheet_*` MCP tools via a test MCP client.

For a local macOS `LEAK` marker, record `cargo nextest --version` and repeat the
affected test with retries off. `scripts/check.sh` logs the runner version and
records it in the receipt's `nextest` field whenever it runs a nextest stage
(HS2-9RG6X7). Versions before 0.9.145 can let a concurrently
spawned sibling inherit the target test's capture pipe. Nextest then attributes
the still-open pipe to the exiting test, even when that test starts no child.
Recheck with 0.9.145 or newer and inspect any remaining marker for a process
holding the test's stdout or stderr. The configured 500 ms wait starts after
the test process exits. Use the same wait when comparing versions (HS2-9NYMFS).
[Nextest 0.9.145 capture-pipe fix](https://github.com/nextest-rs/nextest/pull/3553)

### 12.7.2 High-risk surfaces get more than examples

- **Merge driver** → **`proptest`** (random two-branch edits: never lose a note,
  deterministic, frontmatter field-merge invariants) + **`insta`** snapshots for
  specific 3-way scenarios. Highest data-loss risk → most scrutiny.
- **File-format parser** → **`cargo-fuzz`**: malformed frontmatter must degrade,
  never panic.
- **Git-native claim** → the HS2-63 spike harness **productized as deterministic
  bare-repo integration tests** (concurrent "workers" → assert mutual exclusion,
  renew, steal, sweep). GitHub-specific behavior stays an **opt-in live test**
  (needs a real remote + creds), gated like HS1's `test:fast` exclusions.

### 12.7.3 Stateful modules → transition-matrix + adversarial sequences

Per the AGENTS.md mandate, enumerate states **and** transitions and walk realistic
multi-step sequences across boundaries for: the **claim/lease** machine, the **index
reconcile** (create/edit/delete/move/rename, git-HEAD-moves), the **terminal-sizing
arbiter** (viewport focus/blur/join/leave/disconnect → size decisions —
[06](06-clients.md) §6.7), and the **sync engine** (offline→online, conflict→resolve).
Every stateful bug found → a permanent regression test walking the exact bad sequence.

Client controls add a second state boundary: the Kerf signal/resource and the live DOM
property held by a native or Web Awesome element. Component contracts must therefore
test both directions. For each exposed setting, drive the control and verify application
state plus rendered output; then reset or externally replace the application state and
verify the live control properties plus output. Make one more edit after reset to prove
the binding remains usable. Playwright assertions for custom elements inspect properties
such as `value` and `checked`, not attributes alone, and exercise every visible action
(including Reset, Save, Cancel, Apply, Remove, and Undo). Shared binding helpers receive
their own exhaustive contract tests; each consuming component retains a focused flow test.

### 12.7.4 Cross-language conformance (the migrator's guard)

A CI test where the real `hotsheet-model` **parses and round-trips what the Node
migrator wrote**. That single test removes the drift risk and lets the migrator stay
a simple, disposable standalone tool ([07](07-migration.md) §7.2.1).

### 12.7.5 Coverage — per-language gates + an aggregate

A single literal merged report across Rust + TS + (later) Swift is impractical, so:

- **Line-coverage gates in CI:** `cargo-llvm-cov` (Rust) and Vitest (migrator)
  each enforce their configured thresholds. Full main `CI` also collects web
  V8 line, branch, and function coverage in its existing Vitest run (HS2-YW8E2F).
  Its `web-unit-coverage-lcov` artifact uses paths relative to `clients/web` and
  includes production TypeScript modules that the tests never import. The report
  excludes demo, test and test-apparatus sources. Quick CI, pull requests, the
  integration branch, local runs and Platforms keep their existing behavior.
  The initial hosted report establishes a baseline. Its threshold remains unselected.
- **Opt-in browser coverage (HS2-FPXSD0).** `npm run coverage:browser -- <playwright
args>` in `clients/web` runs Playwright with `HOTSHEET_BROWSER_COVERAGE=1`.
  That setting points Playwright's `tsconfig` option at
  `tsconfig.browser-coverage.json`. The file maps `@playwright/test` to
  `scripts/browser-coverage-fixture.mjs`, so every spec and helper shares one
  collecting `test` without import edits. Ordinary runs load the real package. Each
  Chromium page in the default context and in `browser.newContext` contexts collects
  precise V8 coverage (`resetOnNavigation: false`) of the Vite dev server's `/src/`
  modules. Collection happens before `page.close`/`context.close` and at test end.
  Workers merge raw V8 in memory and write `target/browser-coverage/worker-*.json`
  plus one copy of each served module version. `npm run coverage:browser:report --
--dir <shard dir>... --out <dir>` merges shards, converts each module version once
  through Vite's inline source maps, and adds unloaded inventory files at zero. It
  writes package-relative `lcov.info` (`/`-separated `SF:` paths on every platform,
  HS2-CZX826) and `coverage-summary.json`. The inventory is
  the same list the unit report uses (`WEB_COVERAGE_INCLUDE`/`WEB_COVERAGE_EXCLUDE` in
  `scripts/browser-coverage.mjs`). Not counted: WebKit and Firefox, which have no
  precise coverage API (HS2-CAZVWA); Web Workers; persistent contexts; built bundles
  that fixture hosts serve; and pages that crash or close outside Playwright's API.
  The report's stats count the lost pages. Native SwiftUI/XCUITest coverage waits on
  the native client (HS2-21VNE8).
- **Nightly browser coverage gate (HS2-FPXSD0).** The maintainer chose (2026-12-31) a
  nightly or dispatched run, not per-commit CI, that fails when coverage drops more than
  two points below a measured baseline. `.github/workflows/browser-coverage.yml`
  (`Browser coverage`) runs at 03:41 UTC and by `workflow_dispatch`, never on push or pull
  request, so `ci.yml` keeps its per-commit cost. It mirrors the six `browser-full`
  shards (setup, duration plan, two workers, two retries) with
  `HOTSHEET_BROWSER_COVERAGE=1`. Collection slows a 23.5-minute planned shard to 26-35+
  minutes, and a timed-out shard writes no coverage, so the shard step allows 55 minutes
  (the job 75) against `browser-full`'s 35. `max-parallel: 3` leaves runners for main CI. A
  scheduled run skips when the newest successful run already measured the same commit.
  The measuring run [53111306588](https://github.com/Small-Tale/hotsheet2/actions/runs/53111306588)
  took 219 runner-minutes and 77 minutes of wall time, with shards taking 27-34 minutes. It
  recorded lines 82.28%, branches 73.70% and functions 83.18% over the 1,009-file inventory,
  collecting 2,061 of 2,074 pages with no modules failing conversion. The report job merges every shard's raw
  coverage. It then runs `scripts/browser-coverage-gate.mjs`, which compares lines,
  branches and functions with `clients/web/scripts/browser-coverage-baseline.json`. Any
  metric more than the baseline's `slack` (2) points below its recorded percentage fails
  the run. A missing or malformed baseline also fails. A missing shard lowers the totals,
  so it fails as a drop too. The job summary shows a table per metric. The run uploads
  `browser-coverage-report` (LCOV, summary, stats) and `browser-coverage-baseline`, this
  run's totals as a candidate baseline. **Refreshing the baseline:** after a deliberate
  change (coverage climbed, or a suite moved), dispatch `gh workflow run
browser-coverage.yml --ref main -f record_baseline=true`. That run measures without
  enforcing the gate. Download its `browser-coverage-baseline` artifact, copy it over the
  checked-in file, and commit it under the ticket that explains the change. Locally,
  `node scripts/browser-coverage-gate.mjs --summary <report>/coverage-summary.json
--propose <file> --record` writes the same file from a local report. Raise the
  baseline as coverage climbs, as with the Rust floor. It is never a ticket's CI gate:
  `scripts/ci-gate.mjs` counts only `CI`.
- **A feature-layer report** in [`TEST-COVERAGE.md`](TEST-COVERAGE.md) records unit,
  E2E, and manual evidence for each shipped surface; CI validates its statuses and
  evidence paths with `scripts/check-test-coverage.mjs`. There is **no fake merged lcov**.
- The property / transition-matrix / behavior tests are the real bar — a green
  coverage number is necessary, not sufficient.

### 12.7.6 Fixtures & CI

- **Hosted action runtime (HS2-7EWP5G):** first-party checkout, cache, Node setup,
  and artifact actions in CI, Platforms, and Live use Node 24 action versions.
  The application and tooling version still comes from `.nvmrc`. Node setup uses
  the existing explicit npm cache configuration, and the Windows cfg job leaves
  npm caching disabled.
- **Provider clipboard fixtures (HS2-Z6E5VS):** the shared browser test helper grants
  read and write permissions in Chromium and the supported read permission in
  WebKit. Keep writes in WebKit on real application clicks and keyboard gestures.
  The native text witness copies the synthetic ticket ID from the search control,
  pastes it back into search, then proves a paste in the focused workspace makes
  a ticket copy. Chromium and WebKit verify the automatic GitHub device-code write
  while the popup is open. A separate refusal case exercises the native Copy code
  retry and cancels the device session (HS2-8ECJ8W).
- **ACP permission fixtures (HS2-AW2PE0):** the synthetic peer's guard sends
  EOF and waits for its reader to exit at fixture teardown. The peer can still
  send requests after the session ends when a scenario needs that sequence.
- **Interrupted local-host fixtures (HS2-NDAWVQ):** the two Vitest
  cases share a detached cleanup owner and keep their machine homes separate.
  The owner learns exact fixture child identities and treats worker IPC closure
  as interruption. It waits for attributable descendants to exit before retiring
  generated output from the private run roots. The final interrupted-summary
  filename signals a complete record, published by renaming a staged file in
  the same private directory (HS2-CKS05J). A failed cleanup preserves its evidence.
  Production host snapshots follow their own lifetime policy.
- **CLI launch fixture artifact (HS2-B14HYW):** before package-scoped CLI tests,
  build once with `cargo build -p hotsheet-server -p hotsheet-cli --bins --features
hotsheet-aitools/test-permission-vault`, then run `cargo nextest run -p hotsheet-cli`.
  A temporary home does not isolate the OS credential store. The actual sibling
  server must report `isolated_permission_vault: true` through the hidden read-only
  `--test-fixture-capabilities` probe; CLI launch fixtures refuse a default or stale
  artifact before starting it. Fixture-owned server startup also fails before opening
  stores or native credentials when the compiled isolation capability is absent.
  The feature is debug-only; a test-owner environment value never enables a backend
  or changes normal release/native credential behavior. A later default-feature build
  can replace the sibling server, so repeat the matching fixture build before tests.
- **Desktop fixture AI inventory (HS2-T9TGKQ):** attachment/session fixtures use the
  actual empty-inventory contracts (`GET /ai-tools` → `200 []`, `GET /ai-settings` →
  `404` with the server's error shape). Held/faulted API responses remain available;
  ticket, storage and attachment operations still use the isolated real server. This
  includes an HTTP-only isolation probe: stop the owned synthetic upstream before any
  page launch or project open, then verify canonical responses and idempotent cleanup.
  The actual-parent recovery/byte flow remains a separate test. This avoids installed-tool
  discovery consuming the browser's origin connections during rapid project changes. Production discovery/restore blocking remains HS2-XZ3TTH;
  fixture isolation does not fix that product risk.
- **Desktop fixture byte transport (HS2-ZMVQR4):** the desktop draft fixture's owned
  Hono listener forwards project API requests to its isolated real ticket server with the
  original raw body, metadata and explicit fixture authentication. Keep its held-response
  gates, injected failures and bodyless HTTP statuses intact. Playwright's WebKit routed
  request exposed no File post data in the measured flow, so `route.fetch` forwarded zero
  bytes despite the browser File and recovery bridge both holding the expected bytes.
  Do not reconstruct fixture upload bytes from expected test data. Direct Create and
  recovery-relaunch regressions assert exact real stored binary/Unicode-name bytes;
  the shared fixture's full parent suites run in Chromium and WebKit. This is a fixture
  transport correction, not evidence of a production browser File or recovery defect.
- **Unattended credential fixtures (HS2-SFVWN5):** automated tests never require an
  interactive OS credential prompt. The explicit debug-only
  `hotsheet-aitools/test-permission-vault` artifact includes both the permission vault
  and a synthetic native credential port. Its server fixture hook activates both;
  feature-enabled CLI fixtures additionally require `--test-fixture-credentials`.
  Ordinary default debug builds and all release builds retain native credentials;
  environment values cannot activate fixture mode in production. Never install or
  run a feature-enabled fixture server as a personal host. Synthetic native items
  live privately under the fixture's explicit `HOTSHEET_HOME/test-native-credentials`,
  retaining real machine-envelope encryption and cross-process recovery behavior.
  Server probes must report both `isolated_permission_vault: true` and
  `isolated_native_credentials: true`; CLI probes report the latter. The read-only
  probe opens no store or credential backend. Old permission-only artifacts fail
  preflight before fixture state is created. Browser commands, quiet Rust/browser
  tiers, CI, and Vitest's build-once setup request the matching feature; freshness or
  `HOTSHEET_VITEST_BUILD=skip` never substitutes for the actual capability check.
  Default `desktop:test` exercises the staged bridge/runtime with synthetic debug
  backends. `desktop:test:native` explicitly opts into staged release backends and
  may require native credential access; it is excluded from unattended suites.
  The portable CLI permission-discard flow now runs on macOS too. Linux's mocked
  `secret-tool` adapter remains default coverage. The real Windows Credential
  Manager roundtrip is ignored by default and runs only through explicit
  `cargo test -p hotsheet-ticketing windows_credential_manager_round_trip -- --ignored`
  on the disposable hosted Windows runners of the daily `Platforms` workflow (HS2-WSE3FJ).
- **Native CRT directive evidence (HS2-1R2RGQ):** after every native step, each
  Windows target of the daily `Platforms` workflow (HS2-WSE3FJ) runs `node scripts/windows-crt-directives.mjs`, even when
  an earlier step failed. It runs `dumpbin /ARCHIVEMEMBERS /DIRECTIVES` over bounded cached candidates:
  build-script `.lib` outputs under `target/debug/build/*/out`, the selected vcpkg
  `x64-windows-static-md` or `arm64-windows-static-md` dav1d archives (release and debug), and native `-sys` crate rlibs.
  It reports candidate archive members requesting `MSVCRT`, `MSVCRTD`, `LIBCMT` or `LIBCMTD`,
  plus its `RuntimeLibrary` mismatch tag, using relative artifact identities, counts and
  timing. Cached outputs can include obsolete build hashes: this is not the current linked
  Cargo graph. Current-link membership must be confirmed with native link evidence before
  naming the active warning owner. The report explicitly records that link confirmation is
  absent, and includes validated GitHub source SHA/run id/attempt when available; unavailable
  provenance is listed explicitly. Only the intended report file is cleared before probing,
  then a fresh started/completed/failed report replaces it, including missing-tool/no-input
  failures, so a cached earlier report cannot be uploaded as this run. The JSON report is uploaded as the `windows-crt-directives-<target>` artifact. A
  missing `dumpbin`, an empty artifact set, or every artifact being unreadable fails the
  step explicitly. This step diagnoses the LNK4098 `MSVCRTD` warnings for HS2-PN8D9F; it
  changes no CRT, linker or warning setting. Whether candidates request `MSVCRTD` or not, the
  next native step is `LINK /VERBOSE:LIB` on one affected link.
- **Current-link CRT correlation (HS2-9E879K):** after the directive report, the same job runs
  `node scripts/windows-crt-link-correlation.mjs`. It relinks only one affected target,
  `cargo rustc -p hotsheet-ticketing --test file_lock_process -- -C link-arg=/VERBOSE -W linker_messages`.
  Only that unit's fingerprint changes, so no dependency or cache entry is rebuilt or deleted.
  Plain `/VERBOSE` is used because `/VERBOSE:LIB` lists only the libraries searched, not the
  `Loaded <archive>(<member>)` selections. The script reads the linker output from rustc's
  `linker_messages` diagnostics in Cargo's JSON stream and records:
  - the libraries searched, the members loaded per archive, the `/DEFAULTLIB` libraries processed,
    and the LNK4098 emissions;
  - the join of the loaded members with the HS2-1R2RGQ candidates, matched `exact`,
    `unique_member`, `basename` or `ambiguous`. A bare archive name is attributed to the
    `Searching` block that loaded it; two cached archives sharing a file name remain
    ambiguous unless the selected archive's qualified path is known.

  `currentLinkConfirmed` requires complete validated source SHA, run id and attempt matching the
  directive report, plus that same link emitting an `MSVCRTD` LNK4098 and loading a proven
  archive/member match for an `MSVCRTD` requester. A full member digest match is `exact`.
  When LINK reports only a basename, HS2-K2NSCE also accepts `unique_member` if the
  selected qualified archive equals the scanned archive and the basename occurs exactly
  once among **all** members in that archive, including members without CRT directives.
  The scan records only the multiplicity, never private member paths; missing, malformed,
  duplicate or contradictory member evidence stays advisory. Archive identity must retain a recognized
  `target/`, `vcpkg/` or `repo/` root; outside-root basename sanitization cannot establish identity.
  Case, separators and dot segments are normalized. Unqualified basename and ambiguous matches remain
  advisory, never positive confirmation. Stale, missing, malformed or explicitly unavailable
  provenance fails before cargo runs, replacing any earlier positive report. Both local and CI
  root Node gates run the ticket-named regression suite and its registration guard.
  Cargo package ids are opaque: an offline `cargo metadata --no-deps --format-version=1 --offline`
  lookup resolves the exact requested package and test target before the one relink. Missing or
  nonunique metadata produces a fresh explicit failure. Confirmation requires a matching
  `compiler-artifact` with `fresh: false` in that invocation and one attributed linker diagnostic
  containing both the warning and selected member. Diagnostics from other packages, targets or
  sources, cached artifacts, missing attribution and multiple possible confirming diagnostics cannot
  establish a current link. Separate compiler diagnostics are never pooled for confirmation.
  `candidateMatches` summarizes all captured Cargo linker output as advisory. Only the bounded
  `currentLinkMatches` list identifies members supporting a positive fresh same-diagnostic result;
  it is empty when that authority is unavailable. A cached target is explicitly unconfirmed; the
  verbose rustc arguments alone do not guarantee a fresh relink on every repeated invocation.
  The directive producer retains the existing sanitized member display and adds
  `memberIdentity: {version: 1, sha256: "<64 lowercase hex digits>"}` to each scanned request and
  summarized requester. The digest uses the complete member spelling before privacy reduction,
  removing the archive offset prefix and normalizing separators, dot segments and case. The consumer
  hashes the full selected member before sanitizing its display. An exact match requires both digests;
  exact match records also retain the allowlisted digest so the two reports can be audited without a raw path;
  distinct directories with the same member basename stay distinct. Legacy, absent or malformed
  identities remain advisory. No raw member path, Cargo package id or target source path is persisted.
  HS2-6W1S76 adds an identifier-only `memberSpelling` shape (absolute drive, absolute UNC,
  absolute POSIX, relative path or basename, plus segment count) to directive requesters. The
  bounded advisory match entries carry that producer shape alongside the selected member's
  spelling shape and digest, even when the match is only by basename. This distinguishes a
  producer/consumer spelling mismatch from an exact identity without promoting weak evidence
  to confirmation; no path component or raw selected name is retained.
  The report is identifier and metric only,
  with relative identities, bounded lists with totals and validated run provenance, and no raw
  linker log. It follows the same fresh lifecycle: an explicit failure for a missing, unreadable or
  incomplete directive report, an unstartable `cargo`, or no verbose linker output. It is uploaded
  as the `windows-crt-link-correlation-<target>` artifact. It names candidates for HS2-PN8D9F; it is not a
  CRT fix or a warning-free result.

- **Native Windows coordination (HS2-9TD8Q5):** the Windows targets of the daily
  `Platforms` workflow run the whole workspace under nextest (HS2-WSE3FJ), including
  `hotsheet-ticketing --test file_lock_process` and `hotsheet-cli --test coordination
--test coordination_portable`.
  These synthetic process tests exercise busy/nonblocking locks, release on abrupt
  process exit, duplicate wait refusal, filesystem wake/reconnect, retained handoff,
  and refill while earlier CI is pending. Pipe/channel readiness and native child
  process handles avoid Unix signal assumptions and fixed readiness delays. Each
  synthetic repository sets `core.autocrlf=false` locally so worktree and cherry-pick
  byte assertions retain LF regardless of the developer or Windows runner defaults.
  Native
  Windows evidence requires an actual Windows platform target to pass; a macOS run or the
  credential-adapter tests alone do not establish it.
- **Shared fixtures ("helpers to always use"):** a `TempStore` builder (temp git repo
  - seeded tickets), a `TestServer` harness (real server + temp store on an ephemeral
    port), and an in-memory adapter set for pure unit tests.
- **Keychain kill switch (HS2-XTQHPK):** fixture activation is opt-in per process, so a
  test that spawns `hotsheet-cli` or `hotsheet-server` without it used to reach the
  maintainer's real keychain. The keychain is per user, not per `HOTSHEET_HOME`, and every
  rebuilt binary prompts again. `HOTSHEET_NATIVE_SECRETS=deny` makes the native credential
  port refuse every set, get and delete with an error naming HS2-XTQHPK, without calling
  the OS. `.cargo/config.toml` forces it for every process cargo or nextest launches, and
  the Playwright and Vitest configs set it before workers and servers start, and `scripts/check.sh` sets it for every gate stage. The switch
  only refuses; it never activates fixture credentials, so tests that need credentials
  still opt into synthetic ones.
- **Machine-home isolation (HS2-T9VXEP):** tests and repros must never write the real
  `~/.hotsheet2` (`checkouts.json`, `settings.json`, `settings-locks`). Hot Sheet-launched
  agent shells export `HOTSHEET_HOME` as that real home, so inheriting the environment is
  not isolation. `.cargo/config.toml` forces `HOTSHEET_HOME=<repo>/target/test-hotsheet-home`
  for every process cargo or nextest starts (a test needing a fresh home still passes its
  own temp directory), and
  `hotsheet-plugins`'s `test_processes_use_the_repository_test_home_not_the_real_machine_home`
  fails if that guard is removed. The same config forces
  `HOTSHEET_CACHE_DIR=<repo>/target/test-hotsheet-cache`, so a server test that keeps the
  default cache root never writes posters into the real platform cache (HS2-SDPD95). The
  forced home is **shared by every test binary running in parallel**, so tests that write
  or depend on machine-home state inject their own: setup tests pass an explicit plugin
  search path (`run_setup_in` / `refresh_setup_in` / `find_in`, or
  `AppState::with_plugin_dirs`) instead of the `<HOTSHEET_HOME>/plugins` default, and
  `crates/hotsheet-plugins/tests/setup_isolation_guard.rs` fails when test code calls a
  default-path setup wrapper, sets `HOTSHEET_HOME` with `set_var`, or posts `/setup/<tool>`
  without an injected plugin path (HS2-SDPD95). The migrator suite's `globalSetup`
  (`migrator/test/isolated-home.mjs`) gives its spawned binaries a throwaway home, guarded
  by `migrator/test/isolated-home.test.mjs`; the web real-server fixtures already pass
  temp homes. `clients/web/vitest.config.ts` also forces, for every project's workers, a
  per-run `hotsheet-vitest-home-*` temporary root for `HOTSHEET_HOME`,
  `HOTSHEET_LEGACY_HOME`, `HOTSHEET_CACHE_DIR`, `HOTSHEET_CLAUDE_USER_CONFIG` and
  `HOTSHEET_LAUNCH_AGENTS_DIR` (`isolateMachineHome` in
  `clients/web/scripts/test-ai-tool-isolation.mjs`), so a unit test that misses an injected
  seam cannot start or write the real server and stores; the unit guard in
  `scripts/test-ai-tool-isolation.test.mjs` and the jsdom guard
  `src/machine-home-isolation.dom.test.ts` fail without it (HS2-34QFBQ). Manual repros that run `target/debug/hotsheet-cli` or the server must export a
  temporary `HOTSHEET_HOME` first; running from a temp directory alone still registers the
  checkout in the real registry.
- **Launched-session isolation (HS2-KDVHN5):** a Hot Sheet-launched agent shell exports
  the route to its live server and its terminal and actor identity: `HOTSHEET_SERVER`,
  `HOTSHEET_SECRET`, `HOTSHEET_TERMINAL_ID`, `HOTSHEET_PROJECT`,
  `HOTSHEET_PERMISSION_PROJECT`, `HOTSHEET_WORKER_ID`, `HOTSHEET_ACTOR_ROLE`,
  `HOTSHEET_ACTOR_ID` and `HOTSHEET_AGENT`. No test run passes them on to what it
  starts, so a spawned shim or hook cannot reach the maintainer's real server.
  - `.cargo/config.toml` forces each to the empty string, because `[env]` cannot unset a
    variable. Every reader treats an empty value as unset (`hotsheet_aitools::launched_env`).
  - `vitest.config.ts` and `playwright.config.ts` delete them before any worker, browser
    or web server starts (`isolateLaunchedSession`).
  - `scripts/check.sh` unsets them before the gate starts.
  - A test that needs one sets it on the command it spawns.
  - The policy tests are
    `crates/hotsheet-plugins/src/tests.rs # hs2_kdvhn5`,
    `crates/hotsheet-aitools/src/launched_env.rs # hs2_kdvhn5` and
    `clients/web/scripts/test-ai-tool-isolation.test.mjs # HS2-KDVHN5`.
- **Global Git config isolation (HS2-M269HC):** `.cargo/config.toml` forces
  `GIT_CONFIG_GLOBAL=<repo>/.cargo/test-gitconfig` for every process cargo or nextest
  starts. That file gives tests a synthetic identity like CI's, and sets
  `maintenance.auto=false` and `gc.auto=0`. Without it, Git starts detached
  `git maintenance run --auto` children after fetch, push, commit and receive-pack (788 in
  one full suite), which can outlive a test and surface as a nextest `LEAK`, and tests read
  each developer's global settings (signing, hooks, credential helpers).
  `GIT_CONFIG_GLOBAL` survives `git::command`'s repository-environment scrub and Git's local
  transports, unlike `GIT_CONFIG_COUNT`. `hotsheet-ticketing`'s
  `hs2_m269hc_tests_use_the_repository_global_git_config` fails if the guard is removed.
- **Installed AI-tool isolation (HS2-7W3D7V):** a test that starts a server or CLI with
  the inherited `PATH` would otherwise let AI-tool discovery execute the developer's real
  tools (`codex --version` and the app-server `model/list`, `opencode models`,
  `agy models`) with their real credentials and network access. `.cargo/config.toml`
  forces `HOTSHEET_AI_TOOL_PROBES=off`, so discovery still detects installed tools on
  `PATH` but keeps their bundled offline catalogs and executes nothing.
  `crates/hotsheet-ai-drive/tests/probe_isolation.rs` fails if the guard is removed. Tests
  that probe their own fixture tools (`antigravity_discovery.rs`, the `graceful_shutdown`
  slow-discovery fixtures) remove the variable explicitly. A spawned process with probes
  back on also gets a fixture `HOME` and `CODEX_HOME`. Otherwise its provider-usage
  observer attaches to the developer's running Codex app-server and reads the real account
  (HS2-W6WTSE). `crates/hotsheet-server/tests/ai_probe_home_policy.rs` enforces this. Browser and Node fixtures do not
  receive cargo's `[env]`, so `clients/web/vitest.config.ts`, `clients/web/playwright.config.ts`
  and the migrator's `globalSetup` (`migrator/test/isolated-home.mjs`) set it before any
  worker starts, through `clients/web/scripts/test-ai-tool-isolation.mjs` on the web side.
  `clients/web/scripts/test-ai-tool-isolation.test.mjs`, the real-server browser fixture
  (`tests/real-ticket-server.ts`) and `migrator/test/isolated-home.test.mjs` fail without
  it (HS2-F6R2HQ).
- **Session-identity isolation (HS2-ZWBSH1):** the same launched shells also export their
  session identity (`HOTSHEET_PERMISSION_PROJECT`, `HOTSHEET_PROJECT`, `HOTSHEET_SERVER`,
  `HOTSHEET_SECRET`, `HOTSHEET_TERMINAL_ID`, `HOTSHEET_AGENT`) and the agent harness exports
  its own (`CLAUDE_CODE_MESSAGING_*`, `CLAUDE_CODE_EXECPATH`, `AI_AGENT`). `.cargo/config.toml`
  cannot remove a variable, and forcing an empty value would change the hook's fallbacks,
  so permission-hook fixtures in `crates/hotsheet-cli/tests/cli.rs` build their child with
  `hook_cli()`, which removes those variables before the fixture sets its own.
  `hs2_zwbsh1_hook_fixtures_ignore_a_poisoned_hot_sheet_session` reruns every hook fixture in
  a child test process with synthetic poisoned values (the parent environment never
  changes), and `hs2_zwbsh1_every_hook_fixture_uses_the_isolated_child` fails when a new
  hook fixture bypasses the helper or the rerun list. Toolchain and home settings stay
  inherited.
- **Local push gate (HS2-CD3D2T, HS2-BND42N, HS2-Q390N2):** Run `scripts/install-git-hooks.sh` once per
  checkout. The push accepts a `core.hooksPath` that resolves to this repository's own
  `.githooks`, relative or absolute, from the main checkout or any linked worktree; worktree
  creation can leave the absolute form behind. Any other location is refused (HS2-Z333GJ).
  At the ticket or integration boundary, inspect `scripts/check.sh --plan` and run the
  selected gate on the committed tree. Then use `scripts/push.sh origin main`. An
  ordinary push never runs the gate (HS2-CV0JC8): it verifies the exact-input receipt
  for the same `--gate-arg` selection, and without one it stops at once, before
  reserving main, and prints the `scripts/check.sh` command to run (with
  `--test-plan <reviewed.json>`, which a plan already recorded for that tree makes
  optional). The wrapper then reserves the Git common directory's main integration ref
  before reading remote main, verifies the receipt again for the reserved HEAD, makes a
  fast-forward push of the frozen commit, and confirms remote main contains it. Batch
  smoke and staged pushes below still run their gate inside the reservation; a
  promotion runs none. A live coordination integrator must supply
  `--integrator-id <id> --integrator-session <generation>` and the active code handoff's
  `--assignment <id>` when one holds the integration fence. An inactive retained pool
  requires explicit `--standalone`. The wrapper reads the checkout's
  `.hotsheet2/store` link as its default source; use `--source-store <path>` to
  select a different source. Forward ticket and T2 selections as repeated
  `--gate-arg <argument>` pairs (for example `--gate-arg --ticket --gate-arg HS2-BND42N`).
  When a ticket is supplied, the wrapper changes its phase to `integrating` before push
  and `final_testing` after remote confirmation; set `initial_testing` before the wrapper.
  The reservation renews every 20 s against a 120 s lease. If renewal or the coordination
  authority check fails, the wrapper stops the gate and reports the named reason (missing
  ref, replaced owner, expired lease, gone process, or changed phase) instead of only the
  gate's exit (HS2-RXYJ6G). A transient Git read is retried once, while a persistent
  read error reports Git's diagnostic and stops the gate (HS2-822EVF). A Git process
  that cannot start or does not finish within 10 s is a host stall, not a reservation
  failure: the heartbeat skips that renewal with a warning while the last renewal still
  outlasts one more interval, and the error names the stall (on macOS, syspolicyd
  assessing new executables) when it finally stops the push (HS2-QP2AM2). Because the
  gate runs before the wrapper, the reservation lasts only for verification, the push,
  and confirmation. An explicit `scripts/push.sh --standalone --skip-tests` skips local
  tests and receipt verification when the maintainer explicitly accepts CI-based verification. It
  still requires a clean checkout, reservation, fast-forward push, remote confirmation,
  and covering main CI; record the reason in the ticket. Integrator and staged pushes
  cannot use this override.

**Saturated `fseventsd` pre-flight (HS2-9GGNQQ).** On a long-running development Mac
`fseventsd` can degrade for reasons outside Hot Sheet (HS2-HKT77F): single deliveries took over
100 s, and a fresh stream sometimes received nothing for 300 s. The real-stream watcher tests then
failed at their bound in a way that read like a product regression. Each macOS real-stream test
(`hotsheet-jobs` `watch.rs` `Bound::new`; `hotsheet-server` `code_ref_watch.rs` and `watcher.rs`
smoke tests, the `watcher.rs` native-rearm waits and platform-stream starts, and the
`target_store_watch.rs` real-stream test; `hotsheet-aitools` `claude_transcript_usage.rs`
`Smoke::new`, HS2-JP9ZBH) therefore first calls `crates/test-support/fsevents_preflight.rs`. It starts a raw
`notify` stream on a fresh temporary directory, not Hot Sheet's `PathWatcher`, so a regression of
ours is never blamed on the host. It writes a marker at once and every second, and times the first
delivery. A healthy round trip takes 0.3-1.3 s. Over the 30 s cap, or with no delivery or no
stream, the test fails at once with `fseventsd saturated: first delivery took N s (cap 30 s);
real-stream watcher results on this host are not product evidence`. We chose to fail rather than
skip: a skip would let the gate pass without evidence, and the message keeps the failure from
reading as a regression. The test's own bound (300 s; 150 s for the server's push smoke test and
the transcript smoke test) is
unchanged and starts after the probe. Off macOS the probe returns at once, so Linux CI is
unaffected. The probe is measured once per test process and removes its temporary directory.
`fseventsd` can also stall after the probe passed. HS2-QGGGTQ: a loaded host whose
`hotsheet-cli doctor host` reported `fsevents: timed_out` failed a `watcher.rs` root-scope smoke
stage at 300 s, while hosted macOS passes the same test in about 6 s. So when a stage of
`watcher.rs`'s `SmokeBound` reaches its bound, `stalled_stage` times one more round trip on a
fresh raw stream. If the host is saturated, the failure starts with `fseventsd saturated:` and
ends with the stalled stage. If the host is healthy, the failure says the stall is product
evidence. Either way the test fails.

**macOS file watching under load (HS2-P0EHD4, HS2-T1M4VA).** Each FSEvents stream start is a
blocking registration RPC to `fseventsd`. When `syspolicyd` is busy assessing newly written
executables, that RPC can wait seconds in a freshly started process (sampled stack:
`FSEventStreamStart → register_with_server → f2d_register_rpc`), while FSEvents itself stays
fast for an idle client. Two rules follow:

- Register all of a wait's paths with one stream start: `notify` 8's `paths_mut()` adds every
  path and commits once (`hotsheet-cli` `coordination::watch_paths::watch_all`, the Codex rollout
  watch's target swap, and the Claude transcript watch). Calling `watch()` per path stops and
  restarts the stream each time, multiplying the stall.
- Do not rewrite an unchanged executable. The local host keeps the stable hook CLI
  (`~/.hotsheet2/bin/hotsheet-cli`, launched by every AI tool call's hook) when its recorded
  source digest (`hotsheet-cli.source-sha256`) matches, so macOS does not assess a fresh copy at
  every host start.
  Every signalled gate names who stopped it (HS2-RY0ZMX). One message covers each source:
  - the heartbeat: `… was stopped by SIGTERM from this window because the heartbeat failed: …`;
  - a SIGINT or SIGTERM sent to the push itself: `Main integration push received SIGTERM and stopped its gate`;
  - a deadline or output limit;
  - a signal from outside the window: `… was stopped by SIGKILL from outside this window`.

  Each one is followed by the other local gates and integration windows still running, from
  any worktree, and the load average. Before HS2-RY0ZMX, all of these printed the same
  `bash scripts/check.sh failed (null):`. That is exactly what the two 2026-11-04 stops
  reported, and a SIGTERM to the push reproduces it. An agent tool that ends a long
  foreground command at its timeout sends such a signal. Run long gates before push so
  they are outside the reservation window.
  The pre-push hook checks the live reservation before and after exact receipt
  verification, except for the explicit reserved override. Direct main pushes without the
  reservation fail; other branch pushes retain their existing gate. A dirty tree cannot
  produce an exact-input receipt or use the override.

- **Batch push (HS2-9G0M3V):** A batch integrator, allowed by the project's recorded
  strategy policy, pushes several integrated handoffs once. Its command is
  `scripts/push.sh origin main --integrator-id <id> --integrator-session <generation>
--assignment <id>... --phase-ticket <slug>... --gate-arg --smoke`.
  - The pool must show exactly those assignments integrating under a `batch` session.
  - The gate is the declared smoke profile (`scripts/check.sh --smoke`,
    `scripts/gate-smoke.json`), not the affected gate, and the batch CI run tests
    everything else.
  - Each `--phase-ticket` moves to `integrating` before the push and `final_testing`
    after it.
  - The wrapper reads coordination pool schemas 3 through 9 (HS2-JBAD2Z).

  The policy and its deviation from `push-per-ticket` are in
  [05 §5.9.1](05-ai-tool-plugins.md#batch-integration-hs2-9g0m3v) and
  [29](29-affected-local-verification.md#batch-smoke-profile-hs2-9g0m3v).

- **Staged push and promotion (HS2-GT57BQ):** A ci-staged integrator uses the same
  local window for two more pushes.
  - `scripts/push.sh --staged [--staging-branch <b>] --integrator-id <id>
--integrator-session <generation> --assignment <id>... --phase-ticket <slug>...
--gate-arg --smoke` pushes HEAD to the integration branch, never to `main`. Remote
    `main` must be an ancestor of HEAD. A rebuilt tip uses `--force-with-lease` over
    the exact old tip, only when `main` does not contain that tip.
  - `scripts/push.sh --promote <sha> --integrator-id <id> --integrator-session
<generation>` fast-forwards remote `main` to exactly a green staged SHA. It runs no
    local gate and never forces. It needs a green staged ledger batch with that SHA,
    and it refuses when `main` moved and no longer fast-forwards.
  - A ci-staged integrator's plain `main` push is refused unless its circuit breaker
    is tripped (serial fallback).
  - The pre-push hook verifies a window-token push to a non-main ref against its
    reservation and smoke receipt instead of running the root gate. Other branch
    pushes keep their behavior.

  See [05 §5.9.1](05-ai-tool-plugins.md#ci-staged-integration-hs2-gt57bq).
  Git's fast-forward check remains the cross-machine guard. The root gate requires
  `cargo-nextest`, `git-filter-repo`, and installed npm packages.
  Permission integration tests use an in-memory vault under the test-only dependency
  feature, so the same full Rust suite runs on macOS and Linux (`HS2-R8S894`).

- **Commit drafting (HS2-VA97HW):** the root `package.json` pins `gitgist` exactly
  (install with `npm ci` at the repository root). `npm run commit:msg` drafts from the
  staged diff with the signed-in `claude` CLI and retries the signed-in `codex` CLI, with
  no API key; `npm run commit:msg:offline` lists the staged files deterministically
  without any provider, because gitgist refuses `--commit-message` with `--no-ai`. The
  author rewrites either draft to the slug-first subject. `gitgist.config.json` holds the
  provider, fallback, commit links, and generated-file exclusions, whose reasons live in
  the local Rulesync rule. `scripts/gitgist-tooling.test.mjs` pins the version, lock,
  entry points, and config keys, checks the exclusion table against the config, and runs
  the real entry points in an independently initialized synthetic repository with fake
  provider CLIs that record every call. Release notes stay with `HS2-7MGYJQ`.
- **Instruction regeneration (HS2-VA97HW):** `AGENTS.md` is Rulesync output, never hand-edited.
  `guidance/rulesync/project-selection.json` names the selected rules at the pinned ai-playbook
  commit, which is the same commit as `guidance/ai-playbook.lock.json`. The root `package.json`
  pins Rulesync 38.0.0. `node scripts/check-rulesync-generation.mjs --fetch`, or `--source <checkout>`:
  - lays out the same `.rulesync/rules/.curated/`, local rule and `agentsmd` config that
    `hotsheet-cli guidance apply` writes, in a temporary project, including a generated
    `hotsheet-bundled-<section>.md` input for each bundled Hot Sheet section in
    `plugins/shared/` that no selected rule carries (HS2-6FSJCV);
  - runs the pinned generator there;
  - requires byte equality with the committed file, and otherwise names the first differing line.

  CI runs it. `scripts/check-rulesync-generation.test.mjs` runs the real generator offline over
  synthetic rules and proves that an unrelated hand edit, a dropped rule and a changed local rule
  all fail. Temporary Git, generator and fake-provider fixture children clear repository-local
  Git hook variables through the shared `withoutGitRepositoryEnv` helper. The real child-flow
  regression preserves an owned caller repository's index, configuration and HEAD.
  `guidance_sources::tests::hs2_6fsjcv_apply_materializes_the_same_inputs_as_the_rulesync_check`
  runs apply's materialization on a Rulesync fixture and the script's `materialize` through
  node, and requires byte-identical inputs (HS2-6FSJCV).

- **CI (GitHub Actions) — built:** the `check` job runs `fmt --check`, `cargo lint`,
  `nextest`, web client lint/typecheck/unit/build, spike lint/typecheck/build, the plugin
  **conformance test** (HS2-64), the CLI
  build, and the **migrator vitest + coverage** (now `test:coverage`, gated on the
  per-language thresholds in `migrator/vitest.config.mjs`) + lint + the cross-language
  conformance. Ubuntu AVIF build dependencies are installed using Ubuntu package
  sources only, so unrelated runner-image apt mirrors cannot block these jobs
  (HS2-EFZZE8). Every ci.yml apt install (the AVIF build dependencies, Zsh, the
  Secret Service packages, which the `check` job now installs with its native step,
  and `fonts-liberation`) runs through `.github/scripts/apt-install-retry.sh` under a
  30-minute step bound, so a mid-publish mirror 404 is retried with a fresh
  `apt-get update` instead of failing the gate. Each attempt downloads first
  (`install --download-only`, no dpkg) and then installs from the cache, and apt
  retries a stalled connection itself. A command that outlasts its 480 s bound is
  recovered once: the helper reaps the leftover apt processes (never dpkg), waits
  up to 120 s for the apt and dpkg locks to clear, runs `dpkg --configure -a`
  after an install-phase timeout, and retries, resuming from the downloaded
  packages. A second timeout or locks that stay held end the step (HS2-QXX81G,
  Platforms run 48403717260's slow Azure mirror). `scripts/platform-matrix.test.mjs`
  rejects any direct `apt-get install` or `update` in ci.yml and platforms.yml
  (HS2-RHH42B, following HS2-G172SG). A separate **`coverage` job** collects Rust coverage once
  (`cargo llvm-cov nextest --no-report`), uploads an lcov artifact (a _separate_
  per-language summary, not one merged lcov), and **gates** on a conservative line
  floor (`report --fail-under-lines`). The coverage job builds with debug line
  tables, excludes workspace build outputs from its dependency cache, and reports
  filesystem capacity around collection. The cache uses a fresh key so it cannot
  restore earlier target archives (HS2-3SF6DQ). The `check` job's Rust tests build with the
  same debug line tables and log filesystem and `target/` size before and after Nextest, after
  a full-debug build exhausted the runner's disk mid-run (HS2-TRGXPQ).
  Fixtures that clear the environment of an instrumented native child pass only the
  runner's `LLVM_PROFILE_FILE` through the fixture's allowlist. Resolve a relative
  pattern from the test runner's directory before setting the child's working directory
  so the collector can find the profile after fixture cleanup. With an absent or empty
  setting, use the fixture's own temporary destination (HS2-7Y771Q).
  The creds-gated **live tier** is local-only (HS2-JMPW92, the maintainer's choice for
  the beta): no CI workflow runs it and the repository holds no live-tier Actions secrets;
  HS2-7Z1TX1 tracks re-enabling a credentialed CI live tier after the beta.
  Its `#[ignore]` tests (codex/claude turns behind `HOTSHEET_CODEX_LIVE`/`HOTSHEET_CLAUDE_LIVE`,
  and the GitHub/GitLab/Jira provider tests) run only when an operator passes
  `--run-ignored` with their variables set, as in the local live-provider settings below,
  keeping the default tier fast. GitHub attachment
  live tests (`crates/hotsheet-extsync/src/github_live_tests.rs`: upload round trip and
  crop-manifest CAS) run when `HOTSHEET_GITHUB_LIVE_REPO` and
  `HOTSHEET_GITHUB_LIVE_ASSETS_REPO` name approved non-production repositories, and skip
  otherwise; the 1/10/100 batched-manifest measurement also needs
  `HOTSHEET_GITHUB_LIVE_MANIFEST_SCALE=1`. Locally the token comes from the keychain key
  `github-live`. Opt-in live mutation-latency benchmarks
  (`crates/hotsheet-extsync/tests/provider_latency.rs`, `HOTSHEET_REAL_PROVIDER_BENCH=1`)
  may only edit designated throwaway issues: the Jira ones are `HS2T-1`..`HS2T-3`
  (summary prefix `[HS2 benchmark]`, label `hs2-benchmark`), named in the local `.env` as
  `HOTSHEET_BENCH_JIRA_ISSUES` / `HOTSHEET_BENCH_JIRA_ISSUE`.
- **Per-commit CI is Linux x86_64 only (HS2-WSE3FJ):** each push and pull request runs only
  the `CI` workflow's Linux x86_64 jobs, per the maintainer policy of 2026-11-03. The former
  per-commit `windows-credential-store` job moved to the Windows targets below, so a
  Windows-only regression surfaces in the next daily run, up to a day later; HS2-C6P32J files
  its ticket. The `windows-cfg` job is the exception that still runs on Linux: it
  type-checks and lints the Windows `cfg` branches with `scripts/windows-cfg-check.mjs`
  (HS2-V3R4JR), so a Windows compile error fails per commit; Windows behavior still waits for
  Platforms.
- **Per-commit runner storage (HS2-V1EKWV).** After Nextest and its profile,
  the compiler job reclaims the retired Clippy, incremental, and Rust test
  executable paths using the same script as Linux Platforms. JUnit, the named
  binaries, and the dependency and build-script artifacts remain available.
  The conformance CLI build and isolated Vitest fixture build still run.
  The job reports available bytes and inodes for the workspace and temporary
  filesystems before and after the web unit step, including when it fails.
  The local-host checks still make independent copies of their binary snapshots.
- **Full-platform workflow (HS2-31RGRK) — built:** `.github/workflows/platforms.yml`
  (workflow name `Platforms`) runs the full suite daily, on manual dispatch and through
  `workflow_call` for the release flow (HS2-5PEWKJ). It never runs per commit, and
  `scripts/ci-gate.mjs` counts only full runs of the `CI` workflow, so a platform run never
  covers a ticket's per-commit gate. Targets come from `scripts/platform-matrix.mjs`:
  `linux-x86_64` (`ubuntu-latest`), `linux-arm64` (`ubuntu-24.04-arm`), `windows-x86_64`
  (`windows-latest`), `windows-arm64` (`windows-11-arm`) and `macos-arm64` (`macos-latest`).
  Each target runs fmt, `cargo lint`, `cargo nextest run --all-features --no-fail-fast`, web
  lint/typecheck/unit/build, migrator lint and coverage, and the isolated fixture build.
  The whole Playwright suite then runs in `<target> browsers (shard n/N)` jobs on the same
  runner type (HS2-6CVSWX): at two workers it outgrew a 180-minute step on macos-arm64 and
  linux-arm64. The core job hands its five fixture binaries over as a tar artifact
  (`platform-browser-fixtures-<target>`). Each shard runs its share of the HS2-ZZ17V8
  duration plan (`BROWSER_SHARDS` in `scripts/platform-matrix.mjs`) and uploads a blob report.
  The macOS shards run the same steps in their own `browsers-macos` job, at most
  `MACOS_BROWSER_MAX_PARALLEL` (two) at a time, because four simultaneous macOS arm64 requests
  lost shards to "not acquired by Runner" cancellations (HS2-1G56ZD); Linux and Windows shards
  stay fully parallel.
  A `<target> browsers (merged report)` job requires every shard's report (a missing report is
  named as a shard whose tests never ran, not a test failure, and still fails), merges them, and runs the
  retry, engine and slowest-test reports on the merged JSON (`platform-browser-report-<target>`).
  That suite runs in Chromium; WebKit runs only in the specs that
  launch it (see the browser engine matrix, HS2-HW6VED). Every suite runs even when an
  earlier one fails, the Rust suite runs every test after its first failure (HS2-D4HJZC), and each target uploads its JUnit and JSON reports
  as `platform-reports-<target>`; each failed shard uploads its Playwright failure output. The Linux targets free unused preinstalled toolchains before the cache restore (`.github/scripts/free-runner-disk.sh`) and, after the Rust suite and its profile, reclaim clippy output, incremental caches and test executables with `.github/scripts/free-rust-test-output.sh`, logging `df -h /` before and after, because one runner disk holds every Rust and web suite (HS2-P9S2VT). The Windows targets run the same reclaim, which also removes the hashed `.exe` test executables and their `.pdb` debug files, and log the checkout's own drive (`df -h .`), because the x64 runner otherwise ran out of disk relinking the browser fixtures (HS2-M784BD). Linux and Windows core targets build Rust with `CARGO_PROFILE_DEV_DEBUG`/`CARGO_PROFILE_TEST_DEBUG=line-tables-only` and `CARGO_INCREMENTAL=0` from before Clippy, and print `df -h / .` with the largest `target` entries when a step fails, because full debug info filled linux-arm64's root filesystem (HS2-CY9WM2) and windows-x86_64's 150 GB D: drive, where `target` reached 139 GB and link.exe failed on oversized PDBs (HS2-6HVBN1). The Linux core and Tauri jobs install their native apt dependencies, and the core job its `fonts-liberation` UI font (HS2-RHH42B), with `.github/scripts/apt-install-retry.sh`: up to three attempts, each running `apt-get update` again before `install`, because a mid-publish Ubuntu mirror can answer 404 for packages its fresh index lists (Platforms run `48130136854`). Each apt command is bounded at 8 minutes and the step at 30; a timeout ends the step instead of retrying, as for the Playwright installs, and the last failed attempt reports a `::error::` (HS2-G172SG). Windows targets install dav1d from vcpkg
  with the `x64-windows-static-md` or `arm64-windows-static-md` triplet. The Windows
  arm64 core and Tauri jobs install a commit-pinned, SHA-256-verified
  `gas-preprocessor.pl` for dav1d's MSVC ARM assembly (HS2-BCCF8J), retrying a transient
  download failure (HTTP 5xx, 408, 429 or no response) up to five attempts with exponential
  backoff before the SHA-256 checks (HS2-J2NV0Y). Windows targets
  keep the HS2-1R2RGQ/HS2-9E879K CRT directive and link-correlation reports
  (`windows-crt-directives-<target>`, `windows-crt-link-correlation-<target>`). The Tauri desktop shell is its own `tauri-<target>` job
  per desktop OS and architecture: `npm run desktop:prepare`, the shell's own fmt check
  and `cargo lint-desktop` clippy (its separate Cargo workspace is outside `cargo fmt --all`
  and `cargo lint`, HS2-H37V5P), the `clients/web/src-tauri` tests under nextest, and an
  unsigned `tauri build` (an `.app` bundle on macOS, no
  installer elsewhere; signed installers belong to HS2-BYXA4V). `fail-fast` is off and no
  step uses `continue-on-error`: a target that does not pass yet reports red under its
  stable job name for HS2-C6P32J, and the per-platform tickets HS2-F2ZVT3, HS2-V9NQ3Y,
  HS2-QW8GWJ, HS2-J9795K and HS2-D11EBT own making it pass. Dispatch a subset with
  `gh workflow run platforms.yml --ref main -f targets=<all|core|tauri|id,id>`.
  The final job files and updates Hot Sheet failure tickets when the scoped
  ticket-store credential is configured (HS2-C6P32J). Its report retains
  identifier-only evidence and deduplicates repeated attempts of the same run.
  See [Platforms failure reporting](29-affected-local-verification.md#reporting-platforms-failures-to-hot-sheet-hs2-c6p32j).
- **Local live-provider settings (HS2-5PC0WA):** live-provider tests read their settings
  from a gitignored `.env` at the repo root whose secret values are 1Password references
  (`op://…`), resolved only at run time with
  `op run --env-file=.env -- cargo nextest run -p hotsheet-extsync --all-features --run-ignored only -E '<filter>'`.
  Never commit resolved values. The variables are: Jira `HOTSHEET_JIRA_LIVE_BASE_URL`,
  `HOTSHEET_JIRA_LIVE_EMAIL`,
  `HOTSHEET_JIRA_LIVE_PROJECT` (the `HS2T` test project), `HOTSHEET_JIRA_LIVE_TOKEN`
  (classic API token, Basic auth), and the operator-prepared reopen pair
  `HOTSHEET_JIRA_LIVE_REOPENED_ISSUE` / `HOTSHEET_JIRA_LIVE_REOPENED_EXPECTED` (a score or
  `none`), and the attachment pair `HOTSHEET_JIRA_LIVE_WRITE=1` /
  `HOTSHEET_JIRA_LIVE_ATTACHMENT_ISSUE` (an operator-prepared issue that receives test
  attachments, HS2-KE18XX); GitLab `HOTSHEET_GITLAB_LIVE_TOKEN`, `HOTSHEET_GITLAB_LIVE_PROJECT`,
  `HOTSHEET_GITLAB_LIVE_WRITE`; benchmark targets `HOTSHEET_BENCH_JIRA_ISSUES`,
  `HOTSHEET_BENCH_JIRA_ISSUE`, `HOTSHEET_BENCH_GITLAB_ISSUE`. No CI workflow sets them
  (HS2-JMPW92); a test whose variables are unset skips.
  The reopen pair is prepared once by the opt-in helper `jira_live_prepare_reopened_issue`
  (HS2-JNM42S), which needs `HOTSHEET_JIRA_LIVE_WRITE=1` and refuses any issue outside
  `HOTSHEET_JIRA_LIVE_PROJECT`. It creates an `[HS2 benchmark] reopened-history` issue
  (label `hs2-benchmark`; optional `HOTSHEET_JIRA_LIVE_ISSUE_TYPE`, default `Task`), posts a
  Hot Sheet scored comment, takes the issue's own workflow transitions to Done, back to a
  not-done status, and to Done again, optionally posts a later scored comment
  (`HOTSHEET_JIRA_LIVE_REOPENED_LATER_SCORE`), and prints the two `.env` lines. Without a
  later score the expectation is `none`, because the pre-reopen score must not survive:
  `op run --env-file=.env -- cargo nextest run -p hotsheet-extsync --all-features --run-ignored only -E 'test(jira_live_prepare_reopened_issue)'`.
  The normal `check` job
  runs a bounded Chromium Playwright smoke group covering deep links, gallery save retry,
  image/video freehand strokes, feedback replies, popup anchoring, concurrent autosave,
  bulk provider projection, and ticket context menus (HS2-28MBS9, HS2-ZHN7XS). Locally, agents run
  only the specs a ticket affects; the full browser suite runs in CI (below, HS2-D95TXJ).
- **Native macOS testing (HS2-31RGRK):** the separate
  [Platforms workflow](../.github/workflows/platforms.yml) runs Apple Silicon
  core and Playwright jobs. Its Tauri job runs desktop shell Rust tests and
  builds an unsigned `.app`. Covering main CI remains the ticket completion gate.
- The web gate installs Playwright Chromium and its Linux dependencies after `npm ci`
  with `npx playwright install --with-deps chromium`. The smoke job bounds an
  attempt at 10 minutes, and the full-suite shards bound one at 12 minutes;
  ordinary failures retry, while a timeout stops the job before an orphan apt
  child can lock subsequent attempts (HS2-47BAAC, HS2-EN9D1C). Ubuntu jobs prefer
  Canonical's archive for these dependency downloads, with the runner's Azure
  archive as fallback (HS2-M983JG). On GitHub-hosted Ubuntu 26.04, archive
  preparation excludes the known standalone Microsoft prod list from APT for
  the job. Playwright's Ubuntu packages still use the configured distribution
  sources and signature checks (HS2-F2WBD7). The Vitest suite includes real-browser
  local-host and stable-dev tests, so browser setup is required before `test:unit` as well
  as before the Playwright smoke group. The `binaries` Vitest project's `globalSetup`
  (`clients/web/scripts/vitest-build-binaries.mjs`) runs
  `cargo build -p hotsheet-cli -p hotsheet-server --bins` once before any worker starts,
  unless the binaries are already fresh (§12.7.9).
  Test files never build these binaries themselves: a build inside one file relinked them
  while parallel files were spawning them, causing intermittent `ENOENT`/"not built"
  failures (HS2-A0M8CM). A cargo build run outside the suite against the same `target/`
  can still swap binaries mid-run, so do not build concurrently with a full
  `test:unit`. `npm run test:ci:browser` starts its own local
  Vite server, selects tests marked `@ci-smoke`, and uses two browser workers with a
  12-minute CI timeout. The video scrub smoke case uses the checked-in four-second,
  30-fps H.264 fixture at `clients/web/tests/fixtures/video-scrub.mp4` to check decoded
  frames across paused seeks and held-pointer movement (HS2-DE781D). It waits for the
  final requested frame because a multi-step drag also decodes intermediate positions.
  `npm run test:e2e` still runs the full browser suite locally when a change warrants it.
- **CI as the shared full-suite batch gate (HS2-QCBEQF).** Each ticket runs the local
  tests its own diff affects at its declared risk tier, then commits and pushes to
  `main`. A ticket waiting for remote verification stays Started in `final_testing`;
  its note names the run and includes `CI gate commit: <full 40-character SHA>`.
  `node scripts/ci-gate.mjs status --covers <full-sha>` reads the latest successful
  `main` run of the `CI` workflow, a full run from `workflow_dispatch` or (before
  HS2-WKEN4X) a push; a `CI quick` run never counts. It reports whether that run contains the given
  commit and lists waiting tickets with explicit markers. It also reports the newest run of
  that branch to a running local Hot Sheet server, best effort (HS2-W4BC5Q,
  [32](32-notifier-plugins.md) §32.8.5). The helper is otherwise read-only:
  GitHub Actions is the shared source of truth, and a missing local commit yields
  `unknown` until the checkout has that commit. A green run covers all ancestor
  ticket commits, even when it followed several pushes. A red run triggers targeted
  attribution across commits since the last green run; repair the ticket responsible
  for its own failure or file a prioritized bug for an independent failure. No local
  last-green file or repeated per-ticket full-suite run is needed.
- **Full browser suite in CI (HS2-D95TXJ).** The `browser-full` job runs all Playwright
  specs in Chromium, plus WebKit inside the specs that launch it, in six parallel shards
  (browser engine matrix, HS2-HW6VED). Shards are balanced by measured test duration
  (HS2-ZZ17V8). Playwright's own `--shard` cuts the file-ordered list into runs of equal
  test count. On 2026-12-09 that gave five shards of 362-363 tests whose first-attempt work
  differed by up to 1.5x, and the shard holding the orchestration and project specs
  reached its 35-minute step limit with no failed attempt. Each shard now lists the suite
  (`--list --reporter=json`). `scripts/playwright-shard-plan.mjs` weights every test from
  `.github/playwright-shard-timings.json`, using the median first-attempt milliseconds per
  Playwright test ID. A test without a measurement uses its file's median, or else the
  suite median. Longest-first greedy assignment with fixed tie breaks gives every runner
  the same plan. Shards 1-5 run `--test-list`, and shard 6 runs `--test-list-invert`
  of the other five lists. A test the plan cannot name therefore runs exactly once, in
  shard 6. Unnameable tests include titles containing Playwright's `›` delimiter and tests
  added after the list. Tests that one test-list entry would select together, by title-path
  prefix, share a shard.
  Before writing a list, the planner proves with Playwright's matching rule that every
  listed test runs exactly once. Each shard
  runs its selection with `--fully-parallel --workers=2` and writes a blob report
  (`PLAYWRIGHT_BLOB_OUTPUT_NAME=report-<i>.zip`) and
  a separate incremental progress log. Failed or timed-out attempts include a
  test-root-relative failure file and line when Playwright supplies one
  (HS2-H9TT1R). The artifact excludes exception details, stacks and snippets.
  The step limit stays 35 minutes (HS2-BQ86NN). From the five measured runs, six balanced
  shards plan about 24 minutes each, and a leave-one-out replay put the slowest shard at
  21.5-25.6 minutes. Test-level sharding keeps the large `providers.spec.ts` from
  serializing one shard; the suite has no serial or `beforeAll`-coupled tests.
  `browser-full-report` merges the shard blobs into one HTML
  report (artifact `playwright-report-full`) and prints the slowest browser tests via
  `scripts/test-profile.mjs`. It then lists the suite again and requires every listed test
  exactly once in the merged report (`playwright-shard-plan.mjs verify`), then warns when the
  measured shard totals drift apart (`playwright-shard-plan.mjs drift`, HS2-TZ98BM). Refresh the
  timings with `scripts/playwright-shard-timings-refresh.mjs` as
  [29](29-affected-local-verification.md) describes. The shards install only Chromium and WebKit, cached under
  `~/.cache/ms-playwright` per Playwright version, with three bounded install attempts.
  An attempt that times out ends the job because a privileged `apt-get` child can survive
  `npx` and hold the dpkg lock; ordinary failures still retry. The full-shard timeout is
  12 minutes to cover the slow Ubuntu mirror observed in CI run `39745789604`, and the
  Chromium-only check uses a 10-minute bound (HS2-EN9D1C).
  An opt-in profiler that needs another browser (Firefox, `profile:pty:firefox`) skips at
  file level so the default suite never launches it. The shards share one Vite dev server per
  shard; its project WebSocket bridge owns every upgraded socket's errors, so a browser
  reset mid-handshake cannot crash the server and fail the rest of the shard with
  `ERR_CONNECTION_REFUSED`. The shards pin the browsers' UI font: the runner's default
  `system-ui` is DejaVu Sans, about 15% wider than the macOS and Windows UI fonts the layout
  specs are calibrated against, so `.github/fontconfig/fonts.conf` maps `system-ui`,
  `ui-sans-serif`, and `sans-serif` to the metric-compatible Liberation Sans (HS2-6H4M85).
  The client's body stack also names Liberation Sans ahead of `system-ui` after the Linux
  desktop fonts the runner lacks, so CI and an unpinned Linux host measure the same face
  (HS2-85H820). Specs stay platform-neutral: a label the
  client derives from the platform comes from `tests/platform-labels.ts`, and shortcuts use
  `ControlOrMeta` in Chromium-only specs. Playwright's WebKit reports a Macintosh user agent on
  every host, so a spec WebKit runs (`test:ci:webkit`, `@ci-webkit`, or its own WebKit launch)
  presses app chords and modified clicks with `appCommandModifier(page)` from
  `tests/engine-input.ts`. That helper is the specs' only copy of the app's platform check. The one
  exception is a native text-editing chord in a text field, such as select-all, which follows the
  host OS. It keeps `ControlOrMeta` under a `// Native text editing (HS2-5YZBPA): <reason>`
  comment. `src/playwright-config.test.ts` enforces both rules (HS2-5YZBPA). To reproduce a shard locally, run it in
  `mcr.microsoft.com/playwright:v<version>-noble` with that `fonts.conf` mounted at
  `/root/.config/fontconfig/fonts.conf` and `--cpus=2`. The job verifies the full suite during a ticket's
  `final_testing` handoff, so the local requirement is the affected specs only. The
  `@ci-smoke` group stays as the fast early signal. The job is required (HS2-6H4M85): a
  failing shard fails the CI run, so a ticket in `final_testing` completes only after it
  passes.
- **Bounded, visible retries in `browser-full` only (HS2-8YHY6V).** The shards set
  `HOTSHEET_PLAYWRIGHT_RETRIES=2`, which `playwright.config.ts` reads through
  `playwrightRetries()` in `clients/web/src/test-quarantine.ts` (clamped to at most 2; unset or
  unparsable means none). Local runs and the required `@ci-smoke` and `@ci-webkit` groups never
  retry, so a flake still fails them. A test that fails and then passes on a retry is
  reported `flaky`: it does not fail the job, but it is never silent. The merged HTML report
  marks it flaky, and `browser-full-report` runs `scripts/playwright-retries.mjs`, which writes
  a "Browser tests that needed a retry" table to the job summary and one warning annotation per
  test. Every test that needs a retry gets a follow-up bug ticket for its root cause; a test
  that keeps flaking is quarantined ([test-quarantine.md](test-quarantine.md)). Retries never
  replace a fix.
  A separate bounded WebKit job runs the tests marked `@ci-webkit` in WebKit as the default
  engine: the inspector popup-anchor regression (HS2-HASXWP), the native prompt
  replacements, the chat message menu (HS2-FZ4RQN), and the cross-column ticket drags whose
  crossing move WebKit accepts only on `dragenter` (HS2-SSD28G, HS2-KXDYT0), and the in-page
  attachment-group and command-list drags released right after that crossing move
  (`tests/in-page-drags.spec.ts`, HS2-1CW64N, HS2-21YB1W). On 2026-12-08 that was 22 tests
  in 8 files, not a WebKit run of the suite.
  Setup and fixture compilation have separate deadlines: native dependencies 30 minutes,
  WebKit dependencies 20 minutes, and the one fixture build 20 minutes. The browser tests
  retain their 10-minute deadline. The 90-minute job envelope includes those phase budgets
  and 10 minutes for other steps, so slow successful setup cannot consume the browser
  allowance (HS2-4DWH0H). These are maximum bounds, not expected run times.
- **Live-server vitest suites (HS2-2ZE24K).** The four Vitest files gated by
  `HOTSHEET_LIVE_SERVER=1` (`remote-auth-server-integration`, `remote-auth-lifecycle-integration`,
  `checkouts-server-integration` and `migration-server-integration`) skip in the `check` job. The
  bounded `live-server-suites` job runs them, off the `check` job's critical path, against the
  debug binaries and the built web client, with Chromium and WebKit installed. It is
  non-gating (`continue-on-error`) until a main run shows it green on Linux.
- The `check` job also validates the feature double-coverage matrix. Its validator accepts
  formatter-padded Markdown cells, ignores table separators, and checks every feature row
  and evidence reference, including rejecting rows outside the matrix markers. Repository guidance
  requires the matrix to change with feature/requirement status or test-layer changes,
  making missing unit/E2E evidence visible even when line coverage remains green.
- **Manual test plan** (`docs/manual-test-plan.md`, created with the first code):
  real multi-device terminal-sizing focus handoff (iOS↔macOS), mTLS enrollment / QR
  pairing across devices, native-client UX, long-term GitHub custom-ref behavior —
  migrated to automation as we can.

#### Browser engine matrix (HS2-HW6VED)

`clients/web/playwright.config.ts` declares no `projects` and no `browserName`, so every
Playwright command without `--browser` runs its tests in Chromium. WebKit runs only where a
command passes `--browser=webkit`, or where a spec launches WebKit itself with
`webkit.launch()`. Those specs open WebKit for some of their tests and still run in Chromium as
their default. A Chromium full suite is not a WebKit full suite, and the `@ci-webkit` group is
not a WebKit matrix. `scripts/browser-engines.mjs` derives the matrix below from the checked-in
workflows, Playwright config, `package.json` scripts and spec sources.
`scripts/browser-engines.test.mjs` fails when this table and the workflows disagree.
Environment opt-in profilers (`firefox-pty-profile`, `real-pty-profile`,
`terminal-replay-profile` and `webkit-memory`) skip in every row.

<!-- browser-engine-matrix:begin -->

| Workflow        | Job            | Default engine | Selection                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | Spec-launched engines                                                                                   |
| --------------- | -------------- | -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| `ci.yml`        | `webkit-popup` | webkit         | ai-backup-providers-selection, command-settings-selection, drawer-tab-reveal, in-page-drags, keyboard-context-menus, milestone-lane-focus, milestone-settings-selection, native-prompt-replacements, note-click-reflow, notification-settings-selection, orchestration-template-editor, permission-rules-selection, project-live-section, providers, remote-devices-selection, settings-row-menu-keyboard, shell-composition, terminal-drawer, ticket-groups, ticket-row-keyboard-menu, ticket-sources-selection; grep @ci-webkit | none                                                                                                    |
| `ci.yml`        | `check`        | chromium       | providers; grep @ci-smoke                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | none                                                                                                    |
| `ci.yml`        | `browser-full` | chromium       | all specs                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | webkit: browser-draft-files, browser-draft-ownership, browser-ids-lan, terminal-replay, terminal-safari |
| `platforms.yml` | `browsers`     | chromium       | all specs                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | webkit: browser-draft-files, browser-draft-ownership, browser-ids-lan, terminal-replay, terminal-safari |

<!-- browser-engine-matrix:end -->

`browser-coverage.yml` (HS2-FPXSD0, §12.7.5) is also outside this matrix: a nightly and
dispatched Chromium coverage run of the six `browser-full` shards, never per commit and never a
ticket gate.

`webkit-measure.yml` (HS2-9V2Q6P) is outside this matrix: a manual `workflow_dispatch`-only
measurement that runs the six `browser-full` shards with `--browser=webkit`. It never runs on
push, pull request or schedule and is never a gate. Each dispatch costs about three
runner-hours and needs the maintainer's approval.

Gate evidence reports the same facts. `scripts/check.sh --plan` and each receipt carry
`browserCoverage`: the engines, files and grep of every selected and deferred Playwright stage,
plus this CI matrix. A passing gate prints `Browser engines run locally: …` and, when browser
stages are deferred, `Browser engines deferred to CI: …`. `browser-full-report` and each
Platforms core target append "Browser engines in this run" to the job summary from the merged
Playwright JSON report. It lists the tests run and skipped per default engine and the run tests
in WebKit-launching files. A handoff or completion note quotes these lines. It does not write
"full WebKit coverage" unless a row above runs WebKit as the default engine over all specs.

Measured on 2026-11-06 at `1e1aa8b50`, with `npx playwright test --list` and CI run
`42186865719`:

- The default suite lists 1152 tests in 92 files.
- WebKit reaches at most 20 of them: 15 tests in the four WebKit-launching files and the 5
  `@ci-webkit` tests. That is about 1.7% of the suite.
- Each `browser-full` shard took 17 to 22 minutes, including setup, and the `webkit-popup`
  job took about 5 minutes.

Running the full suite with WebKit as its default engine would add a second set of roughly
1150 tests. It would cost about another four 20-minute shard jobs, before any WebKit-only
failures are fixed. That proposal is measured separately before CI changes.

**Machine-wide WebKit slots (HS2-M6TZB5).** Playwright's macOS WebKit draws in real offscreen
windows and screenshots through WindowServer. Several local WebKit browsers at once, across agent
sessions and repositories, have exhausted the system IOSurface limit; WindowServer then aborted and
logged out the session. Every local WebKit browser therefore holds one slot of a machine-scoped
resource-claim pool ([36](36-resource-claims.md)): `browser-engines/webkit-1` to `webkit-N`, shared
by every project and worktree on the machine (`clients/web/scripts/browser-slots.mjs`).

- N is 2, or `HOTSHEET_WEBKIT_SLOTS` (1 to 16). Every process that shares the pool should use the
  same value.
- A taker waits on every slot at once through the claim service's push-signalled wait, takes the
  first one freed, and stops the other waits. A stopped wait's waiter registration lasts until its
  own deadline, so waits run in 5-minute rounds, each blocking on the claim service. The wait is 30 minutes
  (`HOTSHEET_BROWSER_SLOT_WAIT_MS`); a timeout names each holder's claim, process id, and expiry.
- A held slot has a 2-minute lease that the holder renews every 40 seconds and releases when its
  browser closes. A crashed holder stops renewing, so its slot frees itself within the lease.
- A spec that always starts its own WebKit uses `manualWebKitTest` from
  `tests/browser-slot.ts` and calls its `manualWebKit.launch()` fixture. The worker
  fixture keeps it in a separate Playwright worker group from default browser
  fixtures (HS2-FBHPYH). Each test still closes its own browser and contexts. The
  slot wait extends the active test's timeout by the time waited.
  `scripts/browser-slots.test.mjs` checks fixture use and rejects a direct launch
  in any spec that imports `webkit`.
- The standalone `npm run desktop:storage:test` command starts Chromium, then WebKit outside the
  Playwright runner. Its smoke uses the same slot pool for its own WebKit browser, holding the claim
  through close and releasing it on launch or teardown failure (HS2-Q69PC8).
- `--browser webkit|all` starts one WebKit per worker, so the runner holds one slot per worker
  before any worker starts. It waits for the first, takes any others that are free, and runs that
  many workers. The runner refuses an explicit request above its acquired slots. It resolves
  `--workers`, `-j`, and percentage values the same way as Playwright, using the final option and
  the machine's logical CPU count for percentages (HS2-BTHP7J). Its workers inherit
  `HOTSHEET_BROWSER_SLOTS_HELD=webkit` and do not take a second slot for their own launches.
  A spec that already receives a WebKit page reuses it for the WebKit case, as in the phone
  terminal replay check (HS2-QATC88).
- CI and `HOTSHEET_BROWSER_SLOTS=off` take no slots. The token passes through
  `HOTSHEET_RESOURCE_CLAIM_TOKEN`, never on a command line. `hotsheet-cli resource list
browser-engines` shows the holders.

When the pool is unavailable (no `hotsheet-cli`, or the pool is off), the interim guard of
HS2-CKHSM5 in `scripts/playwright-webkit-guard.mjs` applies once in the runner:

- a local run that combines `--repeat-each` above 1 with WebKit stops before Vite or any browser
  starts. WebKit means `--browser webkit|all`, or a selected spec that launches WebKit itself; opt-in
  specs count only when their flag is set.
- `HOTSHEET_ALLOW_LOCAL_WEBKIT_REPEAT=1` overrides it, when no other session runs WebKit.
- any local WebKit run prints that no machine-wide pool limits WebKit.
- CI, worker processes and `--list` are unaffected, and a Chromium-only repeat (the usual flake
  check) proceeds.

With the pool, a repeated WebKit run is not refused: its browsers wait for slots.

**WindowServer incident recording (HS2-WQSFQ0).** The opt-in macOS recorder
samples aggregate IOSurfaces, system memory, WindowServer PID and browser
process identities independently. Use it during local browser work to
compare the retained timeline with test runs and WebKit slot holders. See the
[manual procedure](manual-test-plan.md#windowserver-incident-recording-hs2-wqsfq0).
For suspected unmount stalls, the recorder can also retain a boot-session
identifier and changes to cached, redacted mount inventory (HS2-X9FFCB).
For display power transitions, the optional CoreGraphics helper records numeric
online and asleep display counts (HS2-HTSFNF).
For GPU allocation correlation, the optional AGX helper records the driver’s
aggregate allocated system-memory bytes beside the IOSurface count (HS2-93325Y).
Calibration covers one Apple silicon Mac. GPU memory capacity and process
ownership require separate evidence.
The offline reporter aligns recorder alerts, PID changes, and IOSurface drops
between samples with Playwright attempt timings when progress files are
available (HS2-V5AJV9, HS2-GFRQ7B). Its default release threshold is 2,500 objects.
Pass `--min-release` with a positive integer to select a different threshold
while inspecting a recording (HS2-N8XBY7).
When process samples are missing, a confirmed PID change keeps both
observation bounds and the missing sample count (HS2-Z1R5GP). Attempts are
matched across those bounds. The precise restart time remains unknown.
It also lists WebKit exits observed between adjacent samples, with the role
for known GPU, networking and web-content helpers (HS2-XSYJAC).

The local Playwright config adds one private progress file per run when
`HOTSHEET_PLAYWRIGHT_PROGRESS_DIR` is set. Local gate and quiet browser wrappers
preserve this opt-in when they execute a Playwright stage with their own
reporters (HS2-SZ9NE2, HS2-JJ0V2F).

**Platform `cfg` branches (HS2-A7X8F5).** The local gate compiles Rust only for its host. On
macOS a `#[cfg(target_os = "linux")]` or `#[cfg(windows)]` branch is never type-checked, and code
that only a macOS branch uses can become `dead_code` on Linux (CI run 42115994261). A local
`cargo check --target x86_64-unknown-linux-gnu` cannot replace CI here. The target is installed,
but the `ring`, `aws-lc-sys` and `libwebp-sys2` build scripts need a Linux C sysroot. Apple clang
with `CC_x86_64_unknown_linux_gnu=clang` stops on missing `assert.h`, `stdlib.h` and
`linux/random.h`. The gate therefore reports such changes instead of building them.

`scripts/platform-cfg.mjs` scans the diff against the base. A changed Rust file is reported when a
changed (or removed) line lies inside an item gated by a platform predicate:

- the predicates are `target_os`, `target_family`, `target_env`, `target_vendor`, `windows` and
  `unix`, in `#[cfg]`, `#[cfg_attr]` or `cfg!`;
- an inner `#![cfg]` gates the whole file;
- so does a parent's `#[cfg(..)] mod name;`.

Gating to the host also counts, because the other platforms then compile without that code.
`scripts/check.sh --plan` and each receipt carry `platformCfg`. A passing or reused gate prints
`Platform cfg code deferred to CI: …`, naming each file and its first changed line. A handoff
quotes that line, and the Linux `cargo lint` of the covering `main` CI run (or the Platforms
workflow for Windows and macOS) is the evidence. The scan reads text only; it errs toward
reporting. Measured on 2026-11-06 against `466793655` (the escaped change), `43afaf86f` and
`3f1384fc5`, it took 55-65 ms per gate preparation, with one batched `git cat-file` and one
`git diff`. It flagged both platform changes and nothing in the third commit.

**Windows `cfg` clippy without a Windows C toolchain (HS2-V3R4JR).** Test code gated
`#[cfg(unix)]` twice left imports unused on Windows, where the build denies warnings
(HS2-QNZ60H, HS2-AZ6C66). Both reached `main` and failed only the Platforms Clippy step. The
Rust code itself cross-checks fine; only the C dependencies' build scripts fail, and `cargo
clippy` never links, so their outputs are not needed. `scripts/windows-cfg-check.mjs` runs the
`cargo lint` clippy pass with `--target x86_64-pc-windows-gnu` in `target/windows-cfg-check`:

- `CC_`, `CXX_` and `AR_x86_64_pc_windows_gnu` name stub tools that write empty objects and
  archives, which covers `ring`, `aws-lc-sys`, `libsqlite3-sys` and `libwebp-sys2`;
- a stub `nasm` on `PATH` (rav1e) and a stub `CMAKE` (libavif) do the same;
- `--config target.x86_64-pc-windows-gnu.dav1d.include=…` overrides libdav1d-sys's meson build
  through its `links = "dav1d"` key, and `SYSTEM_DEPS_DAV1D_NO_PKG_CONFIG` answers image's dav1d
  probe;
- `RUSTC_WRAPPER` is dropped, because cc-rs would hand the stub to sccache.

Host builds keep the real compiler, and nothing built there can link or run. A Windows host
skips the script, since its own `cargo lint` compiles these branches. The local gate runs it in
the `rust` group right after `cargo lint`, and the per-commit `windows-cfg` CI job runs it on
Linux. A dependency whose build script needs real C output would fail the check, and the
failure message points at the stubs.

Measured on 2026-11-22 on an M1 Pro, from `origin/main` 5e49ae3db:

| Run                                                      | Result                                                                           | Time    |
| -------------------------------------------------------- | -------------------------------------------------------------------------------- | ------- |
| Cold, empty target directory                             | fails: unused `commit_file`, `ok`, `health` in `ref_lock_race_tests.rs` (AZ6C66) | 69-92 s |
| With the AZ6C66 fix                                      | passes                                                                           | 61 s    |
| QNZ60H fix reverted                                      | fails: unused `SyncState` in `push_race_tests.rs`                                | —       |
| One test file or `hotsheet-ticketing/src/lib.rs` touched | passes                                                                           | 34-36 s |

The target directory takes about 4 GB. Running clippy on a `windows-latest` runner instead
would cost about 11 minutes per push at the 2x Windows minute rate: in Platforms runs
44932784177 and 44880687249, MSVC setup and the vcpkg dav1d build took 4-4.5 minutes and Clippy
5.5-6.5 minutes. It would also break the Linux-only per-commit policy (HS2-WSE3FJ). The
cross check does not cover `target_env = "msvc"` branches; the workspace has none.

### 12.7.6.1 Native Rust tests on a Windows ARM64 development machine (HS2-R7YM4W)

Everything that depends on `hotsheet-ticketing` needs the AVIF decoder built natively. A
development machine or VM needs what the `windows-arm64` job in
`.github/workflows/platforms.yml` installs, plus a few settings hosted runners already have:

- Visual Studio 2022 Build Tools with the ARM64 toolset and ARM64 clang-cl, Python with `meson`
  and `ninja`, the repository's pinned Rust toolchain and `cargo-nextest`.
- vcpkg with `--overlay-ports=.github/vcpkg-ports`, installing
  `dav1d:arm64-windows-static-md` and `pkgconf:arm64-windows`; then `PKG_CONFIG` and
  `PKG_CONFIG_PATH` as in the workflow. `pkgconf --libs dav1d` must name the
  `arm64-windows-static-md` directory.
- `scripts/install-windows-arm64-gas-preprocessor.ps1`, and clang-cl for AWS-LC as in
  `scripts/configure-windows-arm64-aws-lc.ps1`.
- The `vcvarsall.bat arm64` environment, including `VisualStudioVersion`. With several Visual
  Studio installations, vcpkg and CMake may otherwise pick one without ARM64 tools; also set
  `VCPKG_VISUAL_STUDIO_PATH`.
- Git's `usr\bin` last on `PATH`, so MSVC's `link.exe` comes before Git's.
- `__COMPAT_LAYER=RunAsInvoker` in a shell that is not elevated. Windows otherwise refuses to
  start test programs whose names look like installers, such as `coordination_dispatcher`
  (error 740).
- `CARGO_PROFILE_DEV_DEBUG` and `CARGO_PROFILE_TEST_DEBUG` set to `line-tables-only`, and
  `CARGO_INCREMENTAL=0`. The five-crate test build below still used about 40 GB.

Verified 2027-01-02 at `328cec5ca` on a 6-CPU VM: a test build of `hotsheet-ticketing`,
`hotsheet-plugins`, `hotsheet-jobs`, `hotsheet-cli` and `hotsheet-server` finished in 19
minutes, after an earlier partial build, and 869 of 870 selected tests passed. The other one has
a 2-second time limit, and passed 10 of 10 on its own (HS2-VHEA62).

### 12.7.7 AI-tool integration testing (the HS1 Codex pain, designed out)

Adding an AI tool to HS1 (Codex, when it started Claude-only) was a heavy **manual**
effort. The root cause: HS1 conflated two very different questions into one manual
test — **"does _our host_ handle the protocol correctly?"** (automatable) and **"does
the _real tool_ actually speak that protocol?"** (real-tool drift). Splitting them is
the whole strategy: ~95% becomes deterministic automation; the ~5% drift check is a
small, explicit layer. Build: **HS2-64**.

**1 — Testability is a plugin-interface rule.** Every side-effecting interaction a
plugin performs goes through an **injected adapter** (`ProcessSpawner`, config-file
writer, `PermissionTransport`, `McpConfigWriter`, `Clock`). No plugin touches a real
process, file, or global directly. This is the non-negotiable that makes everything
below deterministic — see [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.10.

**2 — `hs-fake-agent`: a scriptable test double.** A workspace test binary that speaks
the _same protocols a real tool does_, but scripted and deterministic. It can be told
to: connect over **MCP** and call `hotsheet_*` tools in sequence; **request a
permission** through a plugin's transport and await the decision; run in a **PTY** and
emit scripted bytes — OSC 7/8/9/133, **spinner glyphs**, output, chosen exit code;
emit **busy/idle** signals. So "does the Codex plugin's drive/permission/busy wiring
work?" is tested by pointing Hot Sheet at `hs-fake-agent` configured per the Codex
plugin's declared protocol — **no real tool, no LLM, no keys.**

**3 — Per-aspect automated E2E** (against the fake agent):

- **MCP usage** — a fake MCP client hits the per-project shim: assert the tool list +
  schemas, each call's store effect, error handling; each plugin's `mcp` capability
  writes a valid config entry in that tool's format.
- **Permission checks** — drive a request through the bridge: FIFO enqueue
  (concurrent requests preserved), WS push, answer routed to the _originating_
  connection, allow-once/always → persisted rules; each `permissions` capability's
  install-then-remove leaves foreign hook entries intact (merge-safety).
- **Terminal integration** — the terminal manager against the fake agent: scrollback,
  multi-viewer attach, sizing arbitration, OSC parsing, **survival across a broker
  restart**; the `command` capability is a pure resolve-the-launch-line test.
- **Busy-state monitoring** — a **transition-matrix** test: feed scripted hook signals
  _and_ byte-stream spinner glyphs; walk busy→sustained→idle, stale-clear, the
  spinner-liveness gate, dropped-Stop-hook recovery.

**4 — A conformance suite over every plugin, as a hard CI gate.** One suite
parameterized over the plugin registry, run against a temp fixture project — identity,
instructions, skills, command (injected spawner), drive, permissions (merge-safety),
MCP config. **A new tool inherits the entire suite by existing**, and can't merge
until it passes conformance _and_ the fake-agent E2E. This is the forcing function
that makes adding a tool boring instead of painful.

> **Built (HS2-64):** `crates/hotsheet-cli/tests/plugin_conformance.rs` — parameterized
> over `builtin_plugins()` **and** a fresh on-disk plugin (so a third-party tool is
> validated the same way): identity/detection, instructions (managed block present +
> safe target), **skills absence-as-feature** (accessor ⇔ manifest agree), **MCP config
> written + re-parses** in its declared format with the shim server present, **drive
> declaration resolves to a real host `Drive`** of the matching transport, no write
> target escapes the project, and a **full headless `setup` E2E** (idempotent). Runs
> under `cargo nextest run`, so it's already the hard CI gate. Testability rule (part 1)
> is enforced by `hotsheet-aitools`' injected adapters; the busy-state transition matrix
> (part 3) is covered by `ConnectionRegistry` tests (HS2-107). The `hs-fake-agent`
> PTY/permission emulator + terminal E2E (parts 2/3) need terminals (HS2-10) + the
> permission bridge (HS2-113) → **HS2-1GJY50**.

**5 — The drift layer (thin + explicit), for real-tool protocol changes:**

- **Recorded contracts** — capture each real tool's actual protocol messages once as
  fixtures (cassette-style) and replay them in fast CI; if a tool's real format
  diverges from its recording, a test fails and names exactly what changed.
- **Opt-in live smoke** — a tiny per-tool suite that runs the _real_ binary
  (creds-gated, nightly / pre-release) for the end-to-end sanity a recording can't
  give.

> **Built:** sanitized, version-pinned Codex 0.148 and Claude 2.1.241 usage cassettes
> captured by the deliberate HS2-CQ6B96 live verification replay through the production
> parsers in fast CI. The ignored, credentials-gated live tests remain the drift oracle.
> HS2-SW655F adds Codex 0.152.1 completed-item and Claude Code 2.1.258 PreToolUse
> activity cassettes, replayed through the production activity mappers and transport
> event adapters; their live vocabulary checks require the explicit
> `HOTSHEET_CODEX_LIVE=1` / `HOTSHEET_CLAUDE_LIVE=1` opt-ins.
> ACP/OpenCode now joins this gate via the ACP v1 contract cassette and the ignored,
> credentials-gated `HOTSHEET_OPENCODE_LIVE=1` smoke test (HS2-PEQ6Q8).

**Payoff:** adding a tool = write the plugin module + record its real protocol once;
everything else is inherited and automated.

### 12.7.8 Quiet test runs for agents (HS2-CP63FG)

Verbose runner output costs agent tokens without adding assurance. Agents run tests
through `node scripts/test-quiet.mjs <tier>[,<tier>...] [-- runner args]`, where the tier
is `rust` (`cargo nextest run`), `web-unit` (`clients/web` Vitest), `web-e2e` (the
binary build, then `clients/web` Playwright), or `migrator` (migrator Vitest). Arguments
after `--` go to the single named runner, so targeted runs keep their filters, for
example `node scripts/test-quiet.mjs rust -- -p hotsheet-cli -E 'test(claim)'`.

- The in-process repository watcher fixture signals and joins its worker before
  the repository directory is removed, including on test unwind (HS2-HK5PMF).
  The live application still stops checkout monitors asynchronously.

- Runners omit routine successful-test output: nextest uses live `--status-level leak`
  with final `--final-status-level fail` (there is no final `leak` level), Vitest uses
  `--reporter=dot`, and Playwright uses `--reporter=line`. The root gate also uses live
  `leak` status (HS2-ET5FF1).
- The wrapper prints one line per tier with PASS/FAIL, wall time, the runner's own count
  lines, and the log path. The complete output goes to
  `target/test-quiet/<tier>-<timestamp>.log` (`HOTSHEET_TEST_QUIET_LOG_DIR` overrides).
- Named nonfailing nextest `LEAK` statuses remain in the full log and compact summary,
  preserving diagnostic evidence even on a green run. They do not change the runner's
  exit code or become failure excerpts; `LEAK-FAIL` remains a failure. Test payloads are
  not included with these named statuses. A classification alone does not establish
  a surviving process or explain historical unnamed reports (HS2-JH6KV5, HS2-ET5FF1).
  `.config/nextest.toml` sets `leak-timeout = "500ms"`: with nextest's 100ms default,
  tests that start no thread or child were marked `LEAK` under machine load, while a
  real leaked child holds the output pipes for seconds (HS2-FXF07C).
- On a red run it prints each distinct failure block, capped at `--max-failures` (8)
  blocks of `--max-lines` (30) lines. A nextest block keeps its first third and its end,
  where the panic message sits. A failure with no recognizable test block, such as a
  compile error, prints the last 30 lines instead. Excerpt lines are clipped at 240
  characters; the log keeps them whole.
- The exit status is the runner's. A failed build step stops the tier before its tests run.
- Inside the Claude Code local sandbox (`SANDBOX_RUNTIME=1`), a failed `rust` or `web-e2e`
  tier and a failed `scripts/check.sh` stage end with a notice to rerun outside the sandbox
  (HS2-5PTT2Y). Seatbelt denies AF_UNIX bind/connect, PTY spawn, and file-system watcher
  events, so about 150 broker, terminal, server, session-push, launch, and coordination
  tests fail there, and coordination waiters can block until their timeout, without any
  regression. Those tests are not skipped in the sandbox, because a skipped suite would
  report success while proving nothing; run them, and the local gate, outside it. The notice
  never changes an exit code or records a receipt (`scripts/sandbox-notice.mjs`).

A primary agent may hand a test run to a cheaper background agent that returns only the
wrapper's summary. The wrapper's parsing is covered by `scripts/test-quiet.test.mjs`,
which uses real captured runner output and spawns real processes; CI runs it in the
`check` job.

### 12.7.9 Test speed: binary builds, profiling, and quarantine (HS2-3PX1E4)

- **Binary builds only when needed.** `clients/web/vitest.config.ts` splits the suite into
  `eslint-policy`, `unit`, and `binaries` projects. The `binaries` project holds the files that
  launch real debug binaries, listed in `clients/web/scripts/vitest-binary-suites.mjs`.
  Only `binaries` carries the cargo-build `globalSetup`, and Vitest runs a project's global
  setup only when that project has files in the run. A targeted run such as
  `npx vitest run src/foo.test.ts`, or `npm run test:unit:fast` (`--project eslint-policy --project unit`), never
  starts cargo. When the setup does run, it skips the build if every binary is newer than
  every build input: crates, manifests, the toolchain file, and embedded `plugins/` and
  skill files. `HOTSHEET_VITEST_BUILD=always|skip` overrides that check. The build still
  happens once, before any worker starts, so HS2-A0M8CM's no-relink-mid-run guarantee
  holds. A guard test fails when a test file launches a binary but is not in the list.
  The builder, web bridge, and stable dev snapshot resolve a nonblank `CARGO_TARGET_DIR`
  against the original checkout root, with absolute paths used as given (HS2-0XGJ5K).
  The debug directory defaults to `target/debug`, and explicit launcher binary paths still win.
- **Measured (2026-10-16, loaded 10-core machine).**

  | Run                                                    | Before               | After  |
  | ------------------------------------------------------ | -------------------- | ------ |
  | Full `npm run test:unit`                               | 64.4 s               | 57.3 s |
  | `test:unit:fast`: 2334 of 2350 tests, no binary suites | —                    | 16.4 s |
  | One web-only file after a `hotsheet-cli` source edit   | 9.3 s (cargo relink) | 1.9 s  |

  The full-suite gain is the build check, and the binary suites set the floor:
  `local-host.e2e` took 47 s and `stable-dev.e2e` 30 s in this profile. A later two-file
  measurement on the same loaded machine measured 43.1 s and 23.2 s respectively. The
  independent local-host cases now run concurrently after their shared production build;
  independent stable-dev process fixtures overlap in bounded pairs. In the comparable
  two-file run, those file times fell to 27.3 s and 15.6 s, respectively (HS2-XSP0GJ),
  a combined 42.9 s versus 66.2 s before. These are observed file times on a loaded
  machine, not a guaranteed CI wall-time reduction. The two local-host cases later went
  back to running one after the other (HS2-KK3YYS). Each host start snapshots about
  600 MB of debug binaries, and the ownership case writes another fresh copy. On the CI
  disk, the overlapping writes left a host still snapshotting at the 120 s test limit
  and slowed every other file's IO in the same job (HS2-PA1X6E). They still share one
  production build.

- **Slow-test profiles.** `node scripts/test-profile.mjs --top N` lists the slowest tests
  and files from runner reports. It reads `--nextest target/nextest/default/junit.xml`,
  which nextest writes on every run per `.config/nextest.toml`; `--vitest <json>`, from
  `--reporter=json --outputFile.json=<path>`; and `--playwright <json>`, from
  `--reporter=json`. CI prints the Rust and web-unit profiles after the tests.
- **Hung-test bound (HS2-TT8E7S).** `.config/nextest.toml` reports a test as SLOW every
  60 s and terminates it as a failure after ten periods, so one hung test cannot hold a
  CI job until the job's own timeout. Nextest prints a timed-out test's captured output.
- **Gate timing history (HS2-TCCKRZ).** `scripts/check.sh --timings` reads bounded,
  machine-local p75 stage and test-file estimates, with sample count and local/CI
  provenance. Only a fully passing gate adds executed stages; reused receipts and
  failed or interrupted runs add none. Passing CI runner reports can seed missing
  local file estimates via `--import-ci-timings <directory>`. See
  [29-affected-local-verification.md](29-affected-local-verification.md).
- **Full-suite bottlenecks (HS2-XSP0GJ).** A recent full nextest JUnit report covered 965
  cases; the longest was the terminal shell-history isolation case at 51.4 s
  (`HS2-5YC1E5`), followed by CLI permission-hook cases at 21.8–46.5 s
  (`HS2-KV8H01`). A targeted rerun of all five permission-hook integration cases with
  loopback access on 2026-10-17 passed in 1.181 s total (1.139–1.180 s per case),
  without changing the fixtures. The long full-suite durations were not reproduced
  and should be treated as host or suite contention rather than a fixed hook wait.
  A merged four-shard Playwright JSON report from CI run 39000860513
  covered 857 cases. `providers.spec.ts` accounted for 2,389 of 4,226 summed test
  seconds, far more than any other file; `HS2-JS8Q2K` tracks splitting it so shards
  can balance its flows. These sums are test durations, including retries, rather than
  elapsed suite wall time.
- **Flaky-test quarantine.** A known flake is skipped through a marker that names its fix
  ticket and is tracked in [test-quarantine.md](test-quarantine.md). CI's
  `scripts/check-test-quarantine.mjs` keeps markers and rows one-to-one. Nobody silently
  reruns a known flake, and every quarantined test has an owner.
- **Debug package hashing (HS2-ST2AT9).** The development and test builds
  optimize the pinned `sha2` dependency used by exact-package approval. On
  2026-11-30, the synthetic installed Jira package's median digest time fell
  from 2.441 seconds to 0.158 seconds with identical digest bytes. The manifest
  trust suite covers exact-byte approval and revocation. The relocated suite
  exercises native and approved attachment copies.
- **Shared compilation cache (HS2-HRE9G7).** Keep `sccache` optional at the machine
  level; do not enable it in the repository or share `CARGO_TARGET_DIR` between
  worktrees. On 2026-10-19, two isolated checkouts at the same commit ran
  `cargo check -p hotsheet-server --lib --quiet -j 4` with separate cold target
  directories. The unwrapped build took 142.43 s (warm rerun 1.01 s); the first
  `RUSTC_WRAPPER=sccache` build took 101.02 s (warm rerun 0.66 s), and the second
  checkout's wrapped build took 156.98 s. The shared sccache daemon recorded 616
  Rust cache misses and **zero Rust hits** after both wrapped builds, though it did
  reuse C and assembler outputs. Host load varied sharply, so these wall times do not
  establish a speedup. The default wrapper is therefore unproven for the intended
  cross-worktree Rust reuse. Sandboxed builds previously failed when a native build
  invoked sccache with `Operation not permitted`; the measured builds required an
  outside-sandbox run. Keep the separate target directories that protect test binaries
  (HS2-A0M8CM).
- **Cross-worktree Rust cache investigation (HS2-ZJXAXY).** In the two measured
  sccache target trees, Cargo's registry-crate fingerprints for `serde_core` and
  `serde_json` are identical, while the `hotsheet-server` fingerprint differs through
  dependency hashes. The server build-script outputs contain different absolute
  `HOT_SHEET_LOCAL_SOURCE_ROOT` values, as intended. These artifacts alone do not
  isolate every Rust cache-key input or prove that copying a target tree would make
  Cargo rebuild all path-sensitive outputs. Upstream confirms that sccache 0.17.0
  hashes Rust working directories and path-bearing arguments without applying
  `SCCACHE_BASEDIRS` ([issue #2652](https://github.com/mozilla/sccache/issues/2652));
  its proposed [Rust key normalization](https://github.com/mozilla/sccache/pull/2813)
  was still open on 2026-10-19 and explicitly warns that key-only normalization may
  return an artifact with another checkout's embedded path. Cargo's separate
  [`build.build-dir`](https://doc.rust-lang.org/stable/cargo/reference/build-cache.html)
  holds intermediate artifacts, including build-script output, so sharing it would
  reintroduce the same correctness question even with private final target dirs.
  No new wrapper, shared directory, or snapshot restore is recommended from this
  evidence. HS2-26PHYJ tracks a controlled, path-checked snapshot experiment once
  machine load permits; HS2-29RAR3 tracks an artifact-safe upstream Rust cache release.

### 12.7.10 Concurrent browser runs (HS2-BJ00D1)

Every Playwright run in `clients/web` starts its own Vite dev server, with
`reuseExistingServer: false` and a fresh Vite cache directory. Without
`HOTSHEET_WEB_TEST_PORT`, the runner picks a free loopback port once and records it in its
environment, so its workers reuse it and concurrent runs in any worktree never collide
(HS2-6WH4PQ, `scripts/playwright-port.mjs`). Set the variable only to pin a port:

```sh
cd <worktree>/clients/web
npx playwright test <specs> --retries=0
# pinned: HOTSHEET_WEB_TEST_PORT=<port> node ../../scripts/test-quiet.mjs web-e2e -- <specs>
```

Each run also passes its own random `HOTSHEET_WEB_TEST_SERVER_ID` to its Vite child and waits
on `/__hotsheet-test-server/<id>`. Only that run's server answers 200 there, and any other
server, including one with no id, answers 404. Before this check, a run that lost the port race
to another run's starting server tested that server's worktree and lost its connection when the
other run ended (`ERR_CONNECTION_REFUSED`).

Vite restarts a hot dev server whenever its config or a module the config imports changes, and
the restart closes the port until the config is bundled again. Playwright's stable-dev server
has HMR off, so it does not restart. The identity fixture
(`scripts/playwright-server-identity.e2e.test.mjs`) runs hot servers. It sets
`HOTSHEET_VITE_SOURCE_WATCH=off`, which turns the file watcher off through `sourceWatchPlugin`
in `vite.config.ts`, so a source write during a loaded gate no longer turns its run-b probe
into "refused" (HS2-1AYVAZ).

In the frozen stable-dev snapshot Playwright uses, the first request for the run's own identity
also transforms the client module graph once (`src/vite-module-warmup.ts`, about 900 modules in
under a second on an idle host). The identity answers 503 until that finishes, so Playwright's
readiness wait, not the first wave of tests, pays for the cold transforms (HS2-15EYK1). Every
browser context still fetches the roughly 850 unbundled modules itself. A fixture whose handler
only fakes app and API responses therefore routes `appRequests` (`tests/app-requests.ts`) rather
than `'**/*'`, so those module requests never round-trip through the test worker. Every browser
fixture does so, and a policy test in `src/eslint-policy.test.ts` rejects a new `'**/*'` or `'**'`
route unless an allowlist entry gives the reason its handler must see every request (HS2-7YN9VV).

Stable-dev fixtures set `HOTSHEET_STABLE_DEV_TRACE_STARTUP=1` when invoking the snapshot
launcher (HS2-XB6R9V). Its output records elapsed milestones for pruning, snapshot copy, and Vite
process launch. Failed fixture reads include the observed HTTP statuses or transport error codes
and the child output. This identifies whether a run had an answering listener before it failed.

The Vite child also gets its own temporary `HOTSHEET_HOME` and `HOTSHEET_LEGACY_HOME`, removed
when the run exits (HS2-9NB1KA). The dev bridge therefore never reads the developer's real remote
registry, machine secrets, bootstrap server or HS1 data. A fixture server that needs a home names
its own.

The bridge home does not isolate project roots. The Open Project dialog defaults its folder to `.`,
which the bridge resolves against Vite's working directory, `clients/web`. A spec that leaves
`/__hotsheet/projects/open` unmocked once opened that package as a project, and opening ran
`hotsheet-cli setup --refresh` there, writing AGENTS.md, CLAUDE.md, `.mcp.json`, `.codex/`, skills
and `.hotsheet2/` into the checkout (HS2-14BRKF). While `HOTSHEET_WEB_TEST_SERVER_ID` is set, the
bridge therefore refuses to open, set up or migrate a project at or inside the repository checkout
(`src/test-project-root-guard.ts`). Playwright's `globalSetup` (`scripts/setup-output-leak-guard.mjs`)
also fingerprints every setup output path in the package and the repository root, and its teardown
fails the run when any appeared, changed or disappeared.

Some bridge routes open native UI on the host: the folder and pairing bundle choosers, the
conversation export choosers, the corrupt ticket reveal, and the proxied server routes that open or
reveal a file or launch the diff tool. An unmocked one would open a real dialog on the developer's
machine, or hang on CI. While `HOTSHEET_WEB_TEST_SERVER_ID` is set the bridge refuses them with
code `native_ui_refused_under_test` and an error naming the route to mock with `page.route`
(HS2-Z5S49Z, `src/test-native-ui-guard.ts`). An attachment `path` action stays allowed because it
opens nothing. Its test classifies every bridge route and matches the server's host-launcher
inventory (HS2-S8R3PD), so a new native route fails until it is listed.

On Unix the Playwright Vite child sets the bootstrap's existing test-owner sentinel. The bridge
resolves it to Vite's PID when it starts the detached native server. When the runner dies, the
owned launcher closes Vite and the native watcher stops the bootstrap even when the runner's
exit handler never executes (HS2-KKB66R). Windows uses the existing runner cleanup and recorded
home sweep.

Every test-run `hotsheet-server` refuses its host launchers: opening a file, revealing it in the
file manager and starting the configured Git diff tool (HS2-69PZNK). `main.rs` sets a
process-wide switch at startup when its own environment holds `HOTSHEET_TEST_SERVER_OWNER_PID`
or `HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS=1`; request content cannot set it. Every test launcher
sets the explicit switch on every platform, because Windows has no owner PID (HS2-VDQTJ8):
`isolateHostLaunchers()` in `clients/web/scripts/test-ai-tool-isolation.mjs` runs in both
runner configs before workers start and at the top of each standalone Node test script,
`tests/real-ticket-server.ts` and the Playwright Vite child also name it, and `.cargo/config.toml`
forces it for every Rust test process. A policy test in `scripts/test-ai-tool-isolation.test.mjs`
flags any other test-side source that starts a server without it. Both
low-level spawners in `repository_browser.rs` and `code_review.rs` check
`host_launch_guard.rs` and answer 400 `native_ui_refused_under_test`, the dev bridge's own code,
so a spec that calls a fixture port directly cannot act on the developer machine. Routes that
only report a host path, such as the attachment `path` action, are unaffected.

The bridge starts a detached bootstrap `hotsheet-server` for `<home>/server-bootstrap.hs2` the first
time a spec opens a project through it. Removing the home does not stop that server, so the exit
handler first runs `hotsheet-cli serve -C <home>/server-bootstrap.hs2 --stop --force` through
`scripts/playwright-bridge-home.mjs`, then removes the directories (HS2-B0WP94). A failed stop
warns and retains the bridge home, store, and owner record for a later sweep. Independent run
directories are removed (HS2-X22F1Q). Removal retries the transient `ENOTEMPTY`, `EBUSY`, and `EPERM`
failures a just-stopped server's last writes cause, and a directory that still cannot be removed is
reported, not thrown, so the runner exits cleanly (HS2-XFFBA7). A runner killed by `SIGKILL` skips exit handlers, so each run
also writes `<home>/playwright-owner.json` naming its pid and run directories before launching the web server. The next runner
(never a worker) releases every `hotsheet-playwright-home-*` whose recorded owner no longer exists
through the same stop-then-remove path (HS2-P69XHN). A home without a record, or whose owner is
alive, is left alone, and only run-prefixed directories directly under the temporary root are removed.

A run on a taken port now refuses with `[WebServer] Error: Port <port> is already in use` and
`Process from config.webServer was not able to start`. Choose another port and rerun the whole
affected set. A `--last-failed` pass after such a refusal is not a clean run. Runs never stop
another worker's or the user's server.

`scripts/playwright-server-identity.e2e.test.mjs` proves this with two real Vite servers:

- each answers only its own identity
- a second server on the same port exits
- stopping one leaves the other serving

Its owned-process helper attaches both exit and close promises at launch. Cache removal waits
for close, including when the Vite parent has already exited: esbuild inherits the parent's
stderr pipe and can outlive its exit event (HS2-0BQ8J9; the same boundary as HS2-RTW97Q).
A deterministic real descendant writes only after an explicit release, proving both running
and already-exited parents cannot permit cache deletion before inherited pipes close.
Deletion errors remain failures; no removal retries or longer shutdown timeouts are used.

`src/playwright-config.test.ts` pins the readiness URL and `reuseExistingServer: false`.

#### Interrupted runs release the fixture server (HS2-F6F8MA)

Playwright starts `webServer` in a detached process group and stops that group only from a live
runner: its own teardown, or its `SIGINT` handler. A runner ended by `SIGTERM` (the integration
window's abort or any stop of the gate's group) or `SIGKILL` (an escalated stop or a crash)
never reaches that teardown, and signals to the gate's group do not reach the detached group.
Before this fix the Vite group kept listening on the fixture port after an interrupted local gate.

The config therefore runs Vite through `scripts/owned-server.mjs --exit-on-stdin-eof`. The runner
holds that launcher's stdin pipe, and the kernel closes the pipe however the runner ends. On EOF,
or on `SIGINT`, `SIGTERM`, or `SIGHUP`, the launcher sends `SIGTERM` to its own Vite child and
`SIGKILL` after a 5 s grace. When it leads its group, which it does under Playwright's
`sh -c`, it then sends one `SIGKILL` to that group, ending any same-group straggler and itself.
Vite stays in the launcher's group, so Playwright's normal group `SIGKILL` still covers both.

One group signal reaches the launcher and Vite together, and under CPU load the launcher can
observe Vite's exit before its own signal listener runs (HS2-DXVH3Q). When the server closes
without a recorded stop, the launcher therefore lets one full event-loop pass (two nested
`setImmediate` calls) deliver any signal already queued for it before it decides between the group
sweep and the server's own exit code. Without that pass it skipped the sweep, and a `SIGTERM`-ignoring
same-group straggler outlived it.

Ownership is only the launcher's `ChildProcess` handle and its own live group. Nothing searches
for processes by name, command, or port. Node disables `kill` on a reaped handle, so a reused pid
never receives the signal. A descendant that leaves the group (`setsid`/`setpgid`) is out of
reach of every group signal; it must be bound to its parent instead. Vite's only descendant,
esbuild's service, exits on its stdin EOF.

`scripts/owned-server.e2e.test.mjs` proves this with real processes launched the way Playwright
launches them (detached `sh -c` child, stdin pipe from a runner):

- runner `SIGKILL` and `SIGTERM` release the owned port and end the launcher, the server, a
  same-group straggler that ignores `SIGTERM`, and a detached descendant bound by stdin
- a same-command foreign server and its listener survive
- a server that ignores `SIGTERM` is killed after the grace
- a group signal with the runner alive stops everything; a server's own exit code propagates
- without `--exit-on-stdin-eof`, stdin closure does not stop the server
- a real Vite server's whole recorded descendant tree, including esbuild, exits when its runner is
  killed, and the port is released

Fixtures are matched by pid and start time before any cleanup signal. The file never leaks its own
fixtures (HS2-XH1S69). It refuses to start when `ps` cannot read the process table, as in a command
sandbox, because unrecorded fixtures could not be cleaned up. `afterEach` also SIGKILLs every POSIX
group the file created (runners, launchers and foreign fixtures). A pgid cannot be reused while any
member lives, so that sweep needs no process-table read. Every fixture also exits on its own after
five minutes, so a hard-killed run that skips `afterEach` still ends them.
`scripts/owned-server.test.mjs` covers the stop transitions with fake processes.
`src/playwright-config.test.ts` pins the launcher command.

## 12.8 Cross-references

- Core / server / CLI split: [04-core-server-cli.md](04-core-server-cli.md)
- Storage + merge driver (the property-test target): [02-ticket-storage.md](02-ticket-storage.md) §2.7
- Index + reconcile (a transition-matrix target): [03-indexing-and-query.md](03-indexing-and-query.md)
- Git-native claim (integration-test target): [08-distributed-and-remote.md](08-distributed-and-remote.md) §8.5
- Terminal-sizing arbiter (a transition-matrix target): [06-clients.md](06-clients.md) §6.7
- Migrator conformance test: [07-migration.md](07-migration.md) §7.2.1
- AI-tool plugin interface + its testability rule: [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.10

### Real ticket-server browser regression

`npm run test:e2e` in `clients/web` calls the shared `npm run test:fixtures` prerequisite
to build isolated CLI, server and terminal fixture binaries before Playwright (HS2-63ZK8W).
The prerequisite runs Cargo from the repository root, which is also where the Playwright
real-server harness resolves a relative `CARGO_TARGET_DIR` (HS2-9GT7AQ).
The required WebKit job installs pinned Rust/native build dependencies and runs that same
prerequisite in a separate step before the unchanged `npm run test:ci:webkit` command.
When those WebKit cases fail, the job keeps that verdict and uploads
`webkit-popup-failure-evidence-attempt-<n>` for 14 days (HS2-FPRQFQ):
`clients/web/scripts/playwright-failure-evidence.mjs` copies only each failed attempt's
Playwright `error-context.md` (case name, location, errors and ARIA page snapshot; at most
20 files of 512 KiB) beside a `manifest.json` naming the run, attempt, commit and cases.
A passing run, or a failure before any case ran, uploads nothing.
Focused `npx playwright test` runs can reuse those binaries after this build at the repository root:

```sh
cargo build -p hotsheet-cli -p hotsheet-server --bins --features hotsheet-aitools/test-permission-vault
```

The feature compiles the isolated permission vault and synthetic native credentials, so
unattended browser fixtures never reach the macOS Keychain (HS2-SFVWN5). A default build
does not have them, and a temporary `HOTSHEET_HOME` does not isolate native credentials.
`tests/real-ticket-server.ts` therefore checks each binary's `--test-fixture-capabilities`
before it creates any fixture state: the server must report `isolated_permission_vault` and
`isolated_native_credentials`, and the CLI must report `isolated_native_credentials`. A
default or older artifact is refused with the build command above. The harness then creates
an isolated store, checkout registry, ephemeral loopback server, and process cleanup for
browser flows that must prove real storage/classification/index behavior. The fixture
creates a private `CODEX_HOME` alongside its `HOTSHEET_HOME` before CLI initialization
and server startup (HS2-QEY2QC). A trusted UUID-bearing Codex report that uses the
default home starts its rollout watch within this fixture. Tests can use the `seed`
option to populate the supplied `env.CODEX_HOME` with fake rollout data. Fixture
teardown removes the home with the rest of the test directory. Optional
`HOTSHEET_TEST_CLI_BIN` and `HOTSHEET_TEST_SERVER_BIN` paths select frozen verified
artifacts: copies of binaries built with the same feature, kept outside a shared `target/`
so another worktree's rebuild cannot replace them during a run. They pass the same
capability check. Provider hook cases use the CLI returned by the fixture so their subprocesses
use the same verified build with a separate Cargo target or explicit path (HS2-RYBN6N).
Tests that intentionally use real native credentials stay explicit opt-ins
(`desktop:test:native`).
A test that mocks the project (`demo-checkout`) and proxies its HTTP routes to a real
ticket server also routes the project's channel sockets there with `routeProjectChangeSocket`
(HS2-B3Z8DS). Otherwise a channel socket reaches the shared Vite bridge, which has no session
for the mocked project and refuses it (1006). The page then runs only on its long-poll
fallback, so under parallel load live events such as a terminal halt arrived late. The helper
pipes the project's `tickets` and `host` channel sockets to the real server with the bridge's
binding (secret, checkout, and the tickets checkout scope), so the page follows the server on its
channels too (HS2-AD0BXV), and Terminal control's `terminal` channel socket without a checkout
(HS2-KDMHCQ). A spec that mocks the server entirely takes its change events from
`mockProjectChannels` (`tests/project-channels-fixture.ts`): it serves the project's scoped
tickets and host channels over the socket and the long poll, and `publish` routes a recorded
change event to its channel and topic as `realtime/mirror.rs` does. `openDemoProject` installs it
and returns the handle; `providers.spec.ts`'s `mockProject` installs it for every mocked project with
the `terminal` channel added (HS2-KDMHCQ). Specs inject change events this way; the server has no legacy `/ws/sync` or `/ws/poll` route
(HS2-WFNQKA), and `src/legacy-change-stream-policy.test.ts` (HS2-AD0BXV) fails when a browser
test names one. A mocked spec installs `mockProjectChannels` after its catch-all route, one per
project it opens, and a page with its own fake `WebSocket` passes `sockets: false` so its channels follow the long poll
(HS2-SEZK6F). Such a
test removes its routes before stopping the server, so the fallback poll that follows the
socket's close does not fail the test. `realTicketServer().stop(page)` does that: it calls
`unrouteAll({ behavior: 'ignoreErrors' })` on each page or context it is given, then stops
the server. A closed target's unroute error counts as disposed. Unexpected errors are surfaced
after the remaining routes, sockets, owned process, and private directory have been handled
(HS2-65YBWK). The first `HS2-QY232J` case in `src/eslint-policy.test.ts` rejects a bare
`await server.stop()` in a proxying spec unless the routes are already removed or the
page's context or browser is already closed. Never remove those routes with
`unrouteAll({ behavior: 'wait' })`: when the page cancels a poll its handler is still proxying,
`route.fulfill` and `route.abort` are both refused as already handled, Playwright never settles
that invocation, and teardown waits until the test times out. The `hs2_4gr8vh` case in
`src/playwright-config.test.ts` rejects it (HS2-4GR8VH).
Playwright cannot remove a `routeWebSocket` route (`unrouteAll` clears only HTTP routes), so
a page that reconnects after `stop()` still reaches the test's WebSocket handler. A handler
that proxies to a real server opens its upstream with `openUpstreamSocket(route, target)`
from `tests/real-ticket-server.ts` (HS2-N8FTCK). The helper always listens for `error`, so a
refused dial closes the route instead of throwing an unhandled `ECONNREFUSED` (HS2-6TK3SB);
`stop()` closes that server's open upstreams, and the helper then refuses new ones without
dialing. The `HS2-N8FTCK` policy case parses `tests/` and rejects a raw `new …WebSocket(`
inside a `routeWebSocket` handler; `tests/real-ticket-server.spec.ts` covers the stop and
refusal.
Every proxied request goes through `proxyFetch(route, options)`, never a raw `route.fetch`
(HS2-6E87E4). Playwright reuses keep-alive sockets, and the server closes an idle
connection after 30 s, so a request that picks up a closing socket fails with
`socket hang up` (HS2-NWFZ7J). `proxyFetch` retries GET and HEAD twice and never replays
POST, PUT, PATCH, or DELETE. It lives in the types-only `tests/proxy-fetch.ts`, which
`tests/real-ticket-server.ts` re-exports and vitest integration tests under `src/` import
(HS2-QY232J). The `HS2-6E87E4` case rejects a raw `.fetch(` anywhere under `tests/`, and in
any `src/` file that imports Playwright, outside that helper.
A test that clicks `New Drawer Item` right after `Show Terminal Drawer` first waits for
`.app-shell` to report `data-terminal-drawer-transitioning="false"`, because the button
slides with the ~220 ms open transition (HS2-S4FJ85). The second `HS2-QY232J` policy case
rejects the click without that wait.
A real server's schedule preview and validation read the real clock, and a browser clock
cannot move them. A spec that drives them therefore writes no literal date that the real
date will pass. It builds dates from next January 1 with `tests/future-dates.ts`
(`nextYear`, `isoDay`, `addDays`, `firstWeekdayOfYear`, `scheduleDayLabel`), as HS2-S0MX91
first did (HS2-Q8GEG2). `src/future-date-policy.test.ts` (HS2-Q8GEG2) scans every top-level
`test(…)` block under `tests/` that starts `realTicketServer(` and names a schedule surface.
It rejects any ISO or `Mon, Mar 1, 2027`-style date from today through the next ten years.
Past fixture dates and far-future ones such as 2099 stay allowed, and so does the schedule
fields' fixed example hint, which the policy checks against the component source. A unit test
whose code reads `Date.now()` passes an explicit time instead of comparing against a fixed
epoch literal. HS2-Q8GEG2 found `1_800_000_200_000` (2027-01-15) racing the real clock in
`runtime-split-controllers.test.ts`.

### Local Playwright parallelism and timeouts

Responsive inspector captures wait for the shipped rail's new `data-presentation`
and intended collapsed state before clicking Show Ticket Inspector. Desktop return
also waits for the restored open preference. `setViewportSize` completing or an empty
animation list alone does not establish those states (HS2-ZV9M6R, HS2-3HJP95).
Geometry read across the phone breakpoint waits the same way. In Chromium the
`resize` event that switches to the phone layout can land about 55 ms after
`setViewportSize` resolves, so `tests/viewport-layout.ts` `resizeToLayout` waits for
the shell's `data-mobile` to match the new width before a test measures (HS2-A2Y55Q).
The separately named controlled-delivery regression holds one actual resize event
until the first real readiness read, then invokes the registered application callbacks
and verifies a positive delivery count. It changes no product state or attributes;
the ordinary uninstrumented real-server flow remains required in both engines.

Every Playwright worker drives a browser against the one Vite dev server, so the suite is
CPU-bound on a single machine. Locally, `playwright.config.ts` starts from half the cores and gives
back one worker per core of existing load beyond that half, down to three workers
(`scripts/playwright-workers.mjs`, HS2-MHPHZB). CI keeps Playwright's default, and `--workers`
or `HOTSHEET_PLAYWRIGHT_WORKERS` overrides the count.

The default maximum for an individual test is ten minutes in nextest, Playwright,
Vitest, and root Node tooling (HS2-J0T5TF). Root test files pass
`ROOT_TEST_OPTIONS` from `scripts/root-test-options.mjs` at native test
declarations so Node retains file isolation and reporter locations (HS2-WVN2R3).
Playwright readiness assertions default to one minute and
Vitest hooks to ten minutes. Suite and CI job budgets apply independently.
Tests must tolerate a host running near CPU saturation. Synchronize
on observable state, events, or explicit fixture handshakes. Advance a controlled
clock when the test exercises time-dependent behavior. Never use a fixed
wall-clock sleep to infer readiness. Migrator cases do real PGlite WASM work that
scales with host load, so they inherit the default rather than pass a shorter
per-case or hook timeout. A root policy test enforces this (HS2-QQ9P0P).
Their synchronous subprocesses block Vitest's own deadline. They therefore keep a
watchdog only against hangs: `SUBPROCESS_WATCHDOG_MS` in
`migrator/test/subprocess-watchdog.mjs` equals the same ten-minute default and is never a
shorter fixed value. A root policy test enforces this too (HS2-C6RZAV).

Local runs also lower their own CPU priority to nice 10 before Playwright starts its workers,
browsers, and web server, which inherit it, so several parallel suites cannot starve the
machine (HS2-FVT34A). `PLAYWRIGHT_NICE` sets another niceness (`0` opts out). CI keeps its
priority unless that variable is set, and an already lower priority is never raised.

Playwright rotates its managed screenshots, traces, and failure evidence under
`clients/web/target/playwright-test-results`. Kerf UI doctor excludes this generated
directory, so lint and browser tests can run together without a directory-scan race
(HS2-ZJJ4K6). New screenshots should use `testInfo.outputPath(...)` to remain portable
and attach to the test result. Historical named captures and videos use the portable,
Git-ignored `clients/web/target/visual-captures` directory, which Playwright prepares
without rotating it (HS2-SRGAH3).

Browser specs open the mocked local project with `openMockedProject(page)` from
`clients/web/tests/open-mocked-project.ts`, which waits for the first ticket list read before the
spec asserts on rows, so a loaded gate cannot outrun it (HS2-GDBK53). A test that deliberately
holds or never answers that read keeps the raw clicks behind an `// HS2-GDBK53:` comment naming
why; `src/playwright-config.test.ts` fails on any other raw open sequence.

Specs find a project tab with `projectTab(page, name)` from the same module (HS2-YGSYJT). A project
tab's accessible name carries its work counts after the project name ("drafts 1 Up Next ticket").
Those counts change as the project gains Up Next or active tickets, so an exact-name match stops
finding the tab. `projectTab` matches the name followed by the end of the label or a space. The
same test file fails on a page-level `getByRole('tab', { name, exact: true })`. Scoped tab lists
(the inspector, the terminal drawer, a pending tab whose own name is the assertion) may still match
exactly.

When a browser test asserts an intermediate state that only exists while a request is
outstanding, the route fixture must hold that response behind an explicit gate (a promise the test
resolves after asserting). Examples are a pending spinner, an optimistic projection, an in-flight
cancellation, or a restore screen. A fixed `setTimeout` in the route handler is not enough: a busy
machine can let it expire before the assertion runs. Route delays may remain only to simulate
latency that no assertion depends on (HS2-ZZX0CV).

HS2-AVXYCB exercises the actual reader's quoted inline answer against that server,
checks the persisted ordinary note and cleared indexed/full-ticket review state, then
reloads to confirm persistence. Provider discovery stays deterministic; ticket reads and
writes cross the real HTTP and filesystem boundaries.

### Affected local verification (HS2-RS0FFT, HS2-FCCRCK)

The required local gate is `scripts/check.sh`, backed by the dependency planner,
bounded relevant browser checks, and exact-input receipts. Inspect it with `--plan`;
use `--full` for the full package gate. Full browser/platform regression remains
in CI, with an additional full local browser run only for a concrete unresolved risk.
See [the policy, input boundaries, and measurement limits](29-affected-local-verification.md).
HS2-GN06JT adds an explicit T0/T1 five-minute planning target based on measured
stage history, never a kill timer. The mandatory floor and direct tests always run;
HS2-VQ5ND5 resolves provider-neutral ticket tags for the normal profile: an
untagged or unresolved ticket gets the T1 target, deeper tags select affected
browser/performance checks or all affected stages, and `tier:T2` stays uncapped
with an explicit analyzed selection. HS2-A4HD9X adds synthetic local ticketing
and PGLite export performance commands for non-web `testing:perf` tags; unsupported
paths fail explicitly. See the profile vocabulary and bounds in the policy.
