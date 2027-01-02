# 05. AI-Tool Plugin Interface

> **Status: Proposed.** This carries over HS1's hard-won plugin design (docs/132)
> as a _starting point_, not an endpoint. HS1 spent an eight-phase epic clawing
> per-tool `if (tool === …)` branches back into one interface; HS2 begins there.
>
> **Ownership + extensibility decided (maintainer, 2026-08-20).** Two changes from
> HS1: (1) the plugin registry and all setup/instruction/skill/MCP/settings
> _management_ lives in the **core**, driven by **either the CLI (headless — no
> client, no server) or the server**, not the app layer (§5.1a, §5.12). (2) plugins
> are **external and loadable**, layered as manifest-only (data, no ABI) → behavioral
> by capability (**subprocess** for process-shaped behaviors), with built-ins shipped
> through the same loader and a trust gate (§5.12). Build tracked in HS2-91/HS2-92/HS2-93.
> **The behavioral boundary is now specified in [38](38-plugin-protocol.md)**
> (HS2-XE0ZVB, 2026-11-27): one out-of-process protocol for every code-bearing plugin,
> JSON-RPC or protobuf frames over stdio; WASM is dropped from scope.

## 5.1 The principle

**AI-tool integration is entirely plugin-based. No tool is first-class — not even
Claude.** Every tool (Claude, Codex, Gemini, OpenCode, Antigravity, Goose, and
the editor tools Cursor/Copilot/Windsurf) is one implementation of a single
interface. The interface must fit the tool it was _not_ designed around, or it is
a hierarchy, not an interface (HS1's acceptance test — Claude was migrated last,
precisely because it's the deepest integration).

The hard rule, enforced by a lint/boundary check: **outside a plugin's own module,
no code branches on a tool id.** Generic modules ask the plugin, never
`if (tool === 'codex')`.

## 5.1a Ownership: the core, not the app

**Who prepares a project for an AI tool** — writes its instruction file, its skills,
its MCP config, installs its permission bridge — was the **app layer's** job in HS1.
That is wrong for HS2 (maintainer, 2026-08-20): it makes setup impossible headless,
and it re-splits logic the way §4.5 forbids. In HS2 the plugin **registry and all
setup/settings machinery live in the core** ([04-core-server-cli.md](04-core-server-cli.md)
§4.1 `plugins`), reachable from **both** thin binaries:

- **CLI, headless** — `hotsheet setup claude` / `hotsheet setup --detect` prepares a
  project with **no client and no server running**. This is the load-bearing case:
  a purely terminal, server-less workflow can still install instructions, skills, and
  MCP config for whatever tools are present.
- **Server** — the same core code runs when a client asks it to (`POST …/setup/<tool>`).

For a completely clean checkout, `hotsheet bootstrap` composes store initialization,
checkout linking, detected (or explicit) tool setup, and optional existing-remote
configuration into one idempotent headless workflow. Graphical project setup invokes
that workflow instead of maintaining a client-only implementation (HS2-J90FXF).

The **client never implements setup**; consistent with "clients never embed the
core" ([04](04-core-server-cli.md) §4.1), it _requests_ setup through the server API
and renders the plugin's declared `preferences`. What moved is _authorship of the
artifacts_, from the app down into the shared core.

Freshness uses the same ownership boundary (HS2-40HZMB): the headless
`hotsheet setup --refresh` command and the server's non-blocking project-open hook both
invoke the core merge-safe writers. They migrate only settings files that already exist
and refresh detected or previously managed enabled plugins, which repairs stale or
partial setup without opting a clean project into an absent tool. A Hot Sheet hook by itself
counts as managed, so an undetected tool's pre-upgrade hook is refreshed on project open.
Identical output is a
byte-level no-op, and managed instruction markers remain the boundary around content
Hot Sheet may replace.

**First-run consent (HS2-8B0YZX).** In the default Automatic mode, opening or adding a
project in the app is consent to setup of detected, enabled AI tools and refresh of
previously managed, enabled tools. Later opens keep the managed files current. The app
uses the same idempotent setup path without a separate prompt for each tool, while the
AI tools themselves retain their own project trust requirements. The headless `init`
and `doctor --project` onboarding report recommends explicit setup and HS1 migration
commands ([04](04-core-server-cli.md), Headless first run). HS1 migration requires a
separate explicit action in the app or CLI.

**Automatic, ask first, or off (HS2-K99RB5).** The `ai_setup.refresh_on_open` setting
chooses what the project-open refresh does with generated AI-tool files (managed sections
of `AGENTS.md` and `CLAUDE.md`, bundled skills, MCP and hook configuration). The
maintainer chose an app setting with a per-project override that defaults to automatic,
and a permission card for "ask first" (decided 2026-12-17).

| Mode                  | On project open                                                                                                                                                                                                                      |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `automatic` (default) | The refresh runs as above.                                                                                                                                                                                                           |
| `ask`                 | The server plans the refresh without writing. When the plan would change files, the ordinary permission card (requester kind `setup_refresh`, headed "Hot Sheet", role "AI tool setup") lists them with **Allow** and **Deny** only. |
| `off`                 | Nothing generated is written. Settings migration still runs.                                                                                                                                                                         |

- The value lives in Global (every project on this machine, the default) or Local (this
  project on this machine). Shared is refused. Settings migration runs before the mode is read.
- One card per checkout. A repeated open with the same update adds nothing; a changed
  update replaces the waiting card.
- **Allow** plans again and applies only when the plan's fingerprint (a digest of the exact
  operations) still matches the card. Otherwise it shows the new update instead of writing
  bytes the person was not shown.
- **Deny** writes nothing. That exact update is not asked about again until it changes, the
  setting changes, or the server restarts.
- No automatic permission decision answers the card, and it offers no AI-session or
  remembered answer; `POST /permissions/{id}` refuses those scopes.
- A write or Reset of the setting in the settings view withdraws a waiting card once the
  effective mode is no longer Ask.
- Headless: `hotsheet-cli settings set ai_setup.refresh_on_open ask` (Global by default,
  `--scope local` for the project override), `settings unset … --scope local` (Reset), and
  `setup --refresh --on-open`, which honors the setting. An explicit `setup --refresh` always
  applies and is the headless Allow.
- Explicit setup, bootstrap and the per-tool Setup action are explicit requests and are not
  governed by this setting.

**Existing configs are merged, never replaced (HS2-RMQ5XX).** The MCP and hook
writers start from an empty config only when the file is missing. A config that
exists but cannot be read or parsed (invalid JSON or TOML, a top level that is not
an object or table, or bytes that are not UTF-8) stops setup, refresh, and
diagnosis before the first write, so the whole checkout is left byte-identical. The
error names the project-relative file and the parse error and ends with the exact
next step: fix the file or move it aside, then rerun `hotsheet-cli setup <tool>`.
OpenCode reads JSONC, so `opencode.json` may contain comments and trailing commas:
setup edits only Hot Sheet's `mcp` member in place, keeps every other byte including
the comments, verifies the edited text parses to the intended value, and leaves a
current file untouched. Codex's `config.toml` is edited the same way (HS2-3MH5FH):
setup replaces only the `[mcp_servers.hotsheet]` table where it stands, keeping the
comments above its header and every other comment, key order and blank line; a
current entry leaves the file byte-identical, and an edit whose result would not
re-parse to exactly the intended config is refused rather than rewritten. Disabling
Codex removes only that table (and an emptied `mcp_servers`); the file is deleted
only when nothing of the user's, not even a comment, remains. Disabling OpenCode
splices only Hot Sheet's `mcp` member (and an emptied `mcp`) out of a commented
`opencode.json`, together with its separator and a comment trailing it on its line,
so a file setup merged into is restored byte for byte (HS2-DWS3NS). The result must
re-parse to exactly the intended value or the file is left untouched, and the file
is deleted only when nothing but `$schema` remains and no user comment survives.

**Codex instruction budget (HS2-TJQFNS).** Codex reads at most `project_doc_max_bytes` of project instructions, 32,768 bytes by default, and silently drops the rest. A session joins the root `AGENTS.md` with every `AGENTS.md` on the way down to its directory.

- **Sizing.** Codex setup and refresh measure the largest such chain, walking the project but skipping hidden, `node_modules`, `target`, `dist` and `build` directories, with a bounded depth and directory count. Above the default, setup writes `project_doc_max_bytes` to `.codex/config.toml` at half again the measured size, rounded up to 16 KiB and at least 64 KiB, so ordinary growth does not change it every refresh.
- **Ownership.** The line carries the trailing comment `# managed by Hot Sheet (HS2-TJQFNS)`, which is how setup knows the value is its own. Setup updates it when the instructions change, removes it when they fit the default again, and removes it with the `[mcp_servers.hotsheet]` table when Codex is disabled. A value without the comment is the user's and is never changed or removed. When it is below the measured size, setup reports a notice that says how many bytes the instructions need. The app shows it as a dismissible banner ([06](06-clients.md), HS2-XQPB6Q).
- **Local ownership.** Hot Sheet's own key does not make the file the user's, so a file holding only Hot Sheet's server and budget keeps its machine-local launch and Git exclusion.
- **Paths.** The CLI setup path and the app's setup refresh run the same code.
- **Trust.** Codex applies a project's `.codex/config.toml` only once the project is trusted (`codex --trust`, or its first-run prompt), as it does for the MCP entry.
- **Live check (2026-12-05).** On a synthetic 59,768-byte `AGENTS.md`, `codex exec` at the default read a codeword near the top but not one at about byte 44,000. With setup's value of 98,304 it read both.

**Removal keeps the user's comments next to Hot Sheet's entry (HS2-SYBMFV).** A
comment on another line is the user's; a comment on Hot Sheet's own lines or inside its
entry is Hot Sheet content and goes with it. In Codex TOML, the comment lines directly
above a removed header (Hot Sheet's table, or an emptied explicit `[mcp_servers]`) can
be a file-header comment or a note on the table before, so they are kept verbatim: they
move to the start of the next table's comments, or to the end of the file when no table
follows. Blank lines alone there are dropped, so a merged file still restores exactly.
In OpenCode JSONC, an `mcp` object that the removal empties stays, with no members, when
a comment remains inside it; with no comment left it is removed as before.

**Unreadable instruction files are never rewritten (HS2-HXMGN8).** The same rule covers
the Markdown writers: the instruction target, the canonical target (`AGENTS.md` for
tools that import it), refresh's reconciled instruction targets, and this checkout's
`.git/info/exclude`. Only a missing file starts empty. A file that exists but cannot be
read, because it is not UTF-8 or cannot be opened, stops setup, refresh, and diagnosis
before the first write. The error names the file, says Hot Sheet left it unchanged, and
ends with "fix the file (or move it aside), then rerun `hotsheet-cli setup --refresh`".
Such a file can be shared by several tools, so the project-open refresh reports this as
one warning and does not hold a single tool. Removing a disabled tool's section skips an
unreadable file without writing it.

**Unreadable skill files are never overwritten (HS2-ETJ4TB).** Skill files are Hot
Sheet's artifacts, but a project may customize one (an equal-version skill with different
bytes, or a newer one, is preserved), so an unreadable skill cannot be shown to be safe to
replace. The worklist skill and every manifest `additional` skill follow the rule above:
a missing skill is written, and one that exists but is not UTF-8 or cannot be opened
stops setup, refresh, and diagnosis before the first write with the same error naming
the file. Disabling the tool leaves such a skill in place instead of deleting it.

**Project open reports each refused config (HS2-52X9PN).** The server's project-open
refresh treats a refusal like this per tool rather than for the whole run. It holds the
tool whose config was refused and refreshes every other tool. A held tool is not a
disabled one, so none of its files are written, removed or edited, and it keeps its place
in any shared instruction section. Each refusal is logged and published as a `warning`
notification scoped to the checkout. The app's notification inbox shows it, and so does
`GET /notifications?checkout=<id>`. The message is the same error text, naming the file
and the `hotsheet-cli setup <tool>` rerun. Each checkout and file gets one notification
until it is acknowledged. Any other refusal still stops that refresh before it writes
anything and is reported the same way. The inbox is the only surface for a refused file
(HS2-DXTJ51). The local app's bridge runs its own `setup --refresh` before opening the
project. When that run is refused for a file (its error says "Hot Sheet left the file
unchanged."), the bridge shows no **Project setup was skipped** banner for it, so one broken
file is not reported twice. Bridge-only failures, such as a stale development CLI, keep the
banner. Explicit `hotsheet-cli setup` and
`setup --refresh` keep the whole-run refusal, so the headless path fails with that message
and a nonzero exit.

**Read-only diagnosis (HS2-9N8KVR).** `hotsheet-cli setup --diagnose
[--tool <plugin-id>] [--project <directory>] [--json]` computes the same refresh
plan without applying it or migrating settings. It reports each plugin's enabled,
detected, and previously managed state; current, missing, outdated, preserved, or
disabled instruction, skill, MCP, and hook artifacts; the MCP command and expected
arguments; the checkout registry link; and the exact paths refresh would change.
Human output gives a cause and suggested fix per tool. JSON includes these findings
and a `would_change` array with write/remove actions. The local server and terminal
connection are reported when discoverable. Offline diagnosis cannot prove a tool's
MCP handshake or Codex hook trust; after changed hooks, use the tool's trust review
and restart its session. A malformed registry is reported without invoking its
repairing read path.

**Declared push policy (HS2-H0X9NC).** Shared project setting
`.hotsheet2/settings.json` uses `push_policy: "push-per-ticket"` or
`"push-per-batch"`. Setup writes the per-ticket default when the declaration is
missing; `setup --diagnose` stays read-only, reports the omission, and shows the
exact refresh that will add it. The worklist skill and shared workflow render
the same project policy and standing authorization. Per-ticket setup pushes each
verified commit before the next ticket. Per-batch setup keeps verified commits
until the queue drain or an earlier CI need, then pushes before the session ends.
Projects choosing per-batch record their measured gate or CI cost beside the
declaration as `push_policy_reason`. Changing the setting rewrites only Hot
Sheet's managed policy span, preserving surrounding project instructions.
Setup apply holds the shared Settings lock and re-reads the settings file before
adding a missing policy (HS2-0F2QC2). It preserves keys written after planning.
If the policy changed after planning, apply stops before writing and asks for a
new setup plan so the generated instructions match the policy.
A refresh plan also verifies the checkout directory it was built for (HS2-KN1AT8).
If the directory is missing or another checkout occupies that path, apply stops
before writing and asks for a fresh plan. The check runs again after waiting for
the shared Settings lock.
A refresh plan also checks the original contents of the project instructions,
MCP and hook configuration, and Git exclude file it will merge. If any has
changed and differs from the planned result, refresh names the stale file and
stops before applying changes. A new refresh merges the current content. This
check also runs after acquiring the shared settings lock (HS2-RV6M2K).

Claude's `.claude/skills/hotsheet/SKILL.md` and Codex's
`.agents/skills/hotsheet/SKILL.md` are fully managed plugin artifacts kept synchronized
with their canonical shared workflows; refresh replaces a stale Hot Sheet adapter while
preserving unrelated user-authored skills and instruction content. The worklist skill and the
instruction block share one declared commit/push policy: every ticket gets at least one
commit, ideally unique to it, whose message names its slug; the push cadence follows
the project's shared `push_policy` setting. Instruction blocks and
skills carry numeric workflow-version markers. Before refreshing either artifact, setup
re-reads both installed targets and compares each marker with its bundled counterpart. If
either installed half is newer, setup preserves both as one workflow bundle while
continuing merge-safe MCP and hook maintenance. An equal-version installed half is also
preserved when its bytes differ outside the managed push-policy span: equal versions identify
one semantic generation, but do not prove that a project-specific adapter or formatting
variant is owned by the current writer. Policy changes update that marked span only.
Semantic bundled changes therefore require a
version bump. This prevents a stale or same-generation long-running server or CLI from
producing a mixed, downgraded, or de-customized workflow. Unversioned and older managed
artifacts still upgrade normally when uncustomized. Bundled skill versions are checked against
the current shared adapters, and Windows detection honors command wrappers from `PATHEXT`,
so freshness does not silently skip npm-installed tools or replace a newer workflow with an
older bundle.

**Shared instruction sections (HS2-329EED).** Several tools can read the same instruction
file — Codex, Antigravity, and OpenCode all read `AGENTS.md`. When the tools being set up
for one file carry byte-identical instruction bodies, setup writes **one shared section**
instead of one copy per tool:

**Versioned shared guidance (HS2-GG03S7).** The four built-in tool manifests opt into
four independently versioned sections from `plugins/shared/`: ticket work,
testing, requirements documentation, and visual QA. First-party setup uses `AGENTS.md`
as their shared source, even for Claude; `CLAUDE.md` imports it with `@AGENTS.md`.
Setup installs each section once per canonical target, even when several tools share it. Refresh
upgrades only an exact known predecessor in `plugins/shared/legacy-*.md`. It preserves nested
project `hotsheet:specifics` text, unrelated content, equal-version edits, unknown older
variants, and newer versions. Disabled tools retire unmodified default sections only
when no enabled tool still uses that target and the section has no project specifics.
Plugin authors opt in with `instructions.shared_guidance = true`; external plugins do not
receive these defaults unless they explicitly request them. Repository-specific policies
remain local to each project.

The maintained reusable section and workflow prose now comes from versioned
[`Small-Tale/ai-playbook`](https://github.com/Small-Tale/ai-playbook) sources.
Hot Sheet ships pinned snapshots at the existing embedded paths; setup and refresh
remain offline and require no Rulesync installation. The source SHA and body hashes
are recorded in `guidance/ai-playbook.lock.json`; CI compares them with that exact
upstream revision. See [snapshot maintenance](../guidance/README.md) for the
reproducible update and legacy migration process (HS2-46J829, HS2-R5V3AZ).

Default setup and refresh deliver the guidance commit policy, opt-in
provisional-dependent rules, local testing during CI outages, and self-contained
maintainer feedback requests from ai-playbook v1.12.0. Clean, portable agent
guidance changes go into a dedicated commit. Refresh upgrades the exact previous
workflow and ticket-work sections while preserving project customizations. The
Hot Sheet 2 Rulesync selection also follows the installed Kerf interaction grammar
and updates its selected `ui-ux-review` skill to v2, which requires human attribution
for requested review findings (HS2-1GAXK6, HS2-5BNWVN, HS2-5TJNTH, HS2-CXN6NN,
HS2-AETN0N).

**Headless guidance commit (HS2-Z752E8).** After setup, refresh, or an explicit
guidance apply, the CLI prints the review command. Run these commands from the
Git project root.

```sh
hotsheet-cli guidance --project . commit --check
hotsheet-cli guidance --project . commit --apply
```

The default review reads changed instruction files, managed skills and plugin
guidance, MCP configuration, and Rulesync sources and pins. Each refusal gives
a path and reason without printing matched values. The checks use the same
machine-path policy as the instruction tests and flag common credential shapes
and literal credential assignments. Local-only configuration, redirected or
non-text files, and partly staged guidance also block application. A tracked
deletion can be committed without reading the deleted content.

`--apply` requires a named branch with an initial commit. It snapshots reviewed
guidance into a private Git index and runs the hooks configured for the selected
worktree. The command verifies the resulting tree, parent, and guidance subject
before advancing the branch. The live Git index lock covers the operation. Its
prepared replacement updates only the approved guidance entries, retaining
unrelated staging and worktree edits.
If the branch advanced but Git index replacement failed, the command reports
that the prepared replacement is still in `index.lock`. It refuses a
pre-existing lock so an interrupted application can be inspected before the
usual Git lock recovery.

**Canonical instruction imports (HS2-HP1S4H).** A plugin may keep its native
`instructions.target` and declare `instructions.canonical.target` plus the native
`instructions.canonical.import` text. Claude declares `CLAUDE.md`, canonical
`AGENTS.md`, and `@AGENTS.md`. Setup writes the common workflow and sections into
the canonical file and a small managed `hotsheet:claude` import adapter into the
native file. The adapter carries workflow v64 so an older writer preserves its
per-tool block. An existing plain `@AGENTS.md` line is reused. Claude-local content
outside managed blocks stays beside that import.

Refresh moves recognized legacy managed sections from CLAUDE to AGENTS, merges
identical defaults, and carries nested project specifics when the destination has
none or the same specifics. A newer or equal-version customized legacy workflow,
unknown section, malformed markers, or conflicting specifics retain the legacy
layout for manual reconciliation. No customization is guessed away. Repeated
refresh is a no-op. Disabling Claude removes its owned import and membership while
other enabled tools keep the canonical guidance; re-enabling restores the import.
Read-only diagnosis includes both the native adapter and canonical source paths.

**Opt-in Rulesync ownership (HS2-QS38E1).**
`setup --guidance-owner rulesync --project <code-repo>` writes the versioned shared
`.hotsheet2/guidance-owner.json` marker without rewriting instructions. The marker is
committed project data: the managed `.gitignore` block re-includes it, and writing the
marker restores an older block, so a fresh clone or worktree uses the same writer
(HS2-77HQZ7). Commit the marker with the switch. Explicit
setup, CLI/server refresh, and disabled-tool cleanup then leave native and canonical
instruction files untouched while maintaining MCP, hooks, and skills. Diagnostics
name Rulesync as their owner. An absent marker or owner `builtin` uses the built-in
offline writer; malformed or unsupported markers fail safely. Selection, lockfiles,
updates, local customization, migration review, and returning to built-in ownership
are documented in the [validated Rulesync guide](../guidance/rulesync/README.md).
Rulesync remains an optional external tool and is not invoked by normal setup.

**Project-selected rule and skill sources (HS2-2RD1M1, HS2-HBR6ZG).** Settings → Project guidance and
`hotsheet-cli guidance --project <code-repo>` share `.hotsheet2/guidance-sources.json`.
The Settings navigation names the page; its content begins with Instruction Writer,
then guidance recommendations, source updates, and the source and rule controls
(HS2-T0GHX5).
Register `Small-Tale/ai-playbook` (the default URL) or another Git repository at a
tag or commit; registration resolves a full commit, validates the versioned rule
manifest and SHA-256 body hashes, and caches the exact rule and skill files. Later
setup, refresh, and apply use that snapshot offline. Re-registering at another ref
retains selections and known prior bodies, so an exact older managed rule can be
upgraded while local edits remain protected. Rule IDs may be unprefixed or owned by
Hot Sheet, Kerf UI, or another project; owner and tag metadata power the picker.
The picker reports the installed and offered section versions.
Project guidance groups a pinned source's rules by declared owner, with selected
counts and the source's available tags visible while browsing a long catalog
(HS2-019VVA). The main toolbar searches rule names and descriptions
on Project guidance, with `owner:` and `tag:` chips; the Owner and Technology or Tag
selectors remain available for browsing (HS2-6ZA2RN).
The rule list scrolls within Project guidance while its page footer keeps Apply
Selected Guidance and the current rule-and-skill selection count visible. The
action shows a busy state while applying (HS2-VSXE33).
A rule preview reads the pinned snapshot and current installed section without
applying it. For the built-in writer, it uses the same section
renderer as Apply to show the resulting text; for Rulesync it compares the curated
rule input. A protected local edit or newer installed section is called out and
shown beside the offered pinned text. The preview is read-only and does not change
selection or the source pin.

`hotsheet-cli guidance --project <code-repo> check-updates` and authenticated
`GET /checkouts/{reference}/guidance/updates` query source refs without changing
the pinned commit, cached rule bytes, or installed guidance (HS2-RDBVTG).
The JSON results distinguish `current` (a branch still at its pin),
`revision_changed` (a branch moved, including a possible force push), `pinned`
(an immutable SHA or unchanged tag), `tag_moved` (review the tag before trusting
it), and `check_failed` (missing/ambiguous ref or transport failure). A changed
branch is a review candidate, not proof that its history advanced. Each remote
check is bounded to 20 seconds and transport errors are redacted. Checks also
list up to 12 other branch and tag refs with commit IDs, including refs outside
the selected source ref. These are leads for manual review, not claims of release
order, compatibility, or safe updates; larger lists are marked truncated. Ref
discovery is read-only and reports its own failure without hiding the selected
ref's result (HS2-B8M0QB). The command
is explicit; normal setup and apply continue to use the offline pinned snapshot.
Project guidance checks registered refs when the tab opens and caches the result
for 24 hours per checkout and running host/server build. Reopening on the same build
uses a fresh cache entry; opening after a Hot Sheet build change checks again
even within 24 hours. If the build identity is unavailable, the tab checks on
entry. A blue toolbar refresh action opens a dedicated source-updates dialog and
makes a fresh request; the dialog's **Check again** repeats it. A failed check
keeps any previous result visibly stale. A changed branch has a review action
that fetches and verifies the observed commit without changing the pin, then
lists rule and skill additions, removals, and changes with each item's
selection status. **Refresh
reviewed pin** rechecks the requested ref against that exact commit before
registration; if it moved again, repeat the review. **Apply Selected Guidance**
remains a separate explicit operation, and locally changed installed guidance
keeps its existing protection. A selected rule whose installed version differs
from the pin is labeled as pending installation even when the source itself is
current. When a candidate removes selected guidance, deselect and apply those
entries while the old pin is still available, then review the source again.
The headless equivalents are `guidance review --source <id>` and
`guidance register --id <id> --repository <url> --ref <ref>
--expected-commit <reviewed-sha>`, followed by `guidance apply`.

**Older rule revisions (HS2-63D6F9).** A source keeps its current pinned ref and
commit while each rule may choose an older, cached version by its body SHA-256.
Project Guidance shows the chosen version beside the available and installed
versions. Enter a full reviewed commit SHA in that rule's Older Version Commit
field to cache its earlier manifest entry, then choose it from Rule Version,
preview, and apply. The cache operation verifies that the ref still resolves to
the expected commit, checks the manifest and rule body hash, and requires the
offered rule version to be lower than the current pin. The chosen digest and
historic snapshot persist across a source refresh. Choosing the source pin
restores the current rule. An explicit older choice can replace a known newer
installation; local edits still require review. The headless equivalents are
`guidance cache-rule-version --source <id> --rule <name> --ref <sha>
--expected-commit <sha>`, `guidance choose-rule-version --source <id>
--rule <name> --sha256 <body-sha>`, and `guidance apply`. Omit `--sha256` to
restore the source pin. The source manifest may declare
`minimum_hotsheet_version` as a semantic version per rule. Selection, preview,
and apply reject a rule whose minimum exceeds the running Hot Sheet version;
older manifests without that field remain compatible. Separate source refs and
source connections are covered by HS2-1YXCCW.

**Turning off bundled sections (HS2-0CE1A1).** A project can leave out any of the five
bundled Hot Sheet sections (ticket-driven-work, testing-philosophy,
requirements-documentation, visual-qa, sandbox-recovery). The choice is the shared,
committed `disabled_sections` list in `.hotsheet2/guidance-sources.json`, validated
against the bundled names (sorted, no repeats). Like a rule selection, recording it
writes nothing; `guidance apply`, or the next setup refresh, does. The built-in writer
then treats a turned-off section as inactive: it removes the section's exact bundled
body (current or a known predecessor) and keeps a locally edited copy or one with
project specifics. The Rulesync path generates no `hotsheet-bundled-<name>` input for
it, `scripts/check-rulesync-generation.mjs` mirrors that from the same file, and no
blocked-update notice is raised for it. Only the bundled copy is affected: a selected
source rule that carries the same section marker still installs it. Project Guidance
lists the sections as checkboxes under **Bundled Hot Sheet guidance**. A toggle saves
the list, and **Apply Selected Guidance**, shown even with no source registered,
writes it. The headless equivalent is `guidance sections`, which prints each section's
name, version and state as JSON, and `guidance sections --disable <name>…
--enable <name>…`, which saves the list. REST: `GET /checkouts/{id}/guidance` returns
`bundled_sections`, and `POST` accepts `{"action": "bundled_sections", "disabled": […]}`.
The per-tool Hot Sheet ticket workflow section is not a bundled section; to drop it,
disable that AI tool (`enabled_plugins`).

**Several source refs in one review (HS2-1YXCCW).** Project Guidance accepts
several source rows, each with comma-separated branch names, tag names, or full
commits. A trailing `*` expands matching tags only; the review rejects empty,
duplicate, or overlarge expansions. It shows every exact full commit and the
verified rule and skill counts before registration. Registration resolves the
refs again and rejects a changed set, then writes all pins in one config update.
An overview response that arrives while a source row is being edited preserves
the edited ID, repository, and refs through review (HS2-4PNWAT).
Each expanded ref receives its own stable source id under the row's group id;
existing one-ref source ids remain valid. Selections and cached older rule
digests stay with the matching ref across refreshes. Applying guidance remains
a separate action, and selecting the same rule from two refs still fails the
existing cross-source collision check. Headless clients write an array of
`{id, repository, refs}` to JSON and run `guidance review-batch
--sources-file <file>`; save its JSON output and pass it to `guidance
register-batch --review-file <file>`.

Bundled Hot Sheet shared guidance is a separate offline channel. On setup refresh,
an exact known predecessor upgrades automatically. A locally changed older section
first tries a three-way merge (below). If no known base exists for its version, it
cannot be safely replaced, and the setup report emits `bundled_guidance_blocked` with
its project-relative path, section, and installed/bundled versions; Project guidance
shows a review notice. `hotsheet-cli -C <ticket-store> setup --diagnose --project
<code-project> --json` exposes the same case in `guidance_notices` without writing.
Compare the named section with `plugins/shared/<section>.md`, reconcile local
changes deliberately, then run `hotsheet-cli -C <ticket-store> setup --refresh
--project <code-project>`. An unchanged section, a known legacy body that refresh
can upgrade, an equal-version local edit, or Rulesync-owned instructions do not
claim a newer blocked bundled update (HS2-29BHX8).

**Customizing a managed section (HS2-762WT3).** A user may edit any `section=<name>`
block, bundled or from a selected source rule. When setup refresh or `guidance apply`
would install a newer version, Hot Sheet merges three versions:

- **Base:** the generated text the edit started from. This is the one known body whose
  begin marker has the installed `v=N`. Bundled sections compile in every earlier
  version, and source rules keep their `known_bodies` and `historical_versions` in
  `.hotsheet2/guidance-sources.json`. No new state is stored.
- **Your version:** the edited section without its project specifics.
- **New version:** the version Hot Sheet would install now.

The merge works line by line. A region one side left unchanged takes the other side's
change, identical changes merge, and anything else conflicts. Adjacent edits conflict,
as in Git.

- **Clean merge.** It is written automatically, and the specifics are kept. The setup
  report and `guidance apply` print `guidance_merged` ("Merged automatically").
- **Conflict.** Nothing is written. The report emits `guidance_merge_conflict` with the
  path, section and both versions. Project guidance shows it in the existing review
  notice until the merge screen ships (HS2-7QHYWQ).
- **Unknown or ambiguous base.** No merge is attempted, and the section stays protected
  as before.

`setup --diagnose` lists all three notices in `guidance_notices`. After a merge, the
section is an edit at the new version, so a repeated refresh changes nothing, and
later edits stay local until the next version ships.

Headless review and resolution:

- `hotsheet-cli guidance --project <code-project> merge --section <name> [--file
AGENTS.md|CLAUDE.md]` prints JSON with:
  - `status`: `current`, `upgrade`, `customized`, `clean`, `conflict` or `unknown_base`;
  - `base`, `yours`, `new`;
  - `proposed`, with `<<<<<<< Your version` / `=======` / `>>>>>>> New version`
    markers;
  - `conflicts` and `yours_sha256`.
- Save a resolution with one of:
  - `--result-file <file>` for a hand-merged section. It must keep its begin and end
    markers, and no conflict marker may remain.
  - `--keep-mine`, which keeps your text and marks it as the new version.
  - `--use-new`, which resets the section to the managed text.
- `--expected-sha256 <yours_sha256>` refuses the save if the section changed since the
  review.
- The saved section always carries the new version.

Rulesync-owned projects and the workflow block are not merged yet (HS2-QCMBN0).

Standalone Rulesync projects with `rulesync.jsonc` and no
`.hotsheet2/guidance-sources.json` have a separate read-only lock check:
`hotsheet-cli guidance --project <code-repo> check-rulesync-updates`. Project
guidance shows the same current, outdated, unlocked, or unknown source-lock
state, with the installed Rulesync version reported separately. The checker
requires an installed Rulesync 38.0.0 executable and runs
`rulesync --json install --outdated`; it never invokes `npx`, writes the lock,
or generates instructions. Review `rulesync.lock` and the generated diff before
explicitly running `rulesync install --update` and `rulesync generate`. Hot
Sheet-managed pins use `guidance check-updates` instead (HS2-SFMZVJ).

`guidance list` lists source, version, owner, tags, selection, and installed version
as JSON; `guidance register --id <id> --repository <url-or-local-repo> --ref <tag-or-sha>`
pins a source; `guidance select --source <id> --rule <name> [--skill <name>]` replaces
that source's selection; `guidance owner builtin|rulesync` chooses the instruction
writer. Switching to Rulesync saves unmarked `AGENTS.md` prose and nested project
specifics in `.rulesync/rules/project-local.md` before changing ownership. A
conflicting local rule or incomplete managed marker stops the switch for review.
When a project already has a reviewed local Rulesync rule, run
`guidance owner rulesync --preview` to see the current owner, preserved paths,
and an approval bound to this checkout, ownership marker, transition, and both
input files. After reviewing `AGENTS.md` and `.rulesync/rules/project-local.md`, run
`guidance owner rulesync --adopt-reviewed <approval>` to select Rulesync while
retaining both files byte for byte. A different checkout or changes to the
marker or either reviewed file require a fresh preview. Repeating a successful
adoption with the same files is safe. Use `guidance apply` to generate instructions
(HS2-4YX6K9).
Project guidance lists local Rulesync rule names and paths separately from pinned
source rules.
When a project switches to Rulesync or an applied Rulesync selection changes
`AGENTS.md`, Hot Sheet queues one open `Consolidate Rulesync project guidance`
task in its linked writable ticket source (HS2-34S102). Repeated changes reuse the open
task; after it is completed, a later change creates a new one. The task asks an
AI worker to compare generated and local guidance and review redundant text.
Hot Sheet also detects changes made directly with Rulesync to `AGENTS.md` or
`rulesync.lock` on the next standalone update check and queues the same task.
Only a content digest is stored in the machine-local Hot Sheet home. Hot Sheet
does not remove guidance automatically.
A review's own regeneration never queues another review (HS2-2QG2DR): when no review
is open and a completed (or verified) review for the project finished no earlier than
the latest Git commit touching `AGENTS.md` or `rulesync.lock`, and neither file has
uncommitted changes, the change is that review's output. Hot Sheet records the new
digest without creating a task. This decision uses the shared ticket source and Git
history, so another Hot Sheet home on the same checkout agrees. A change committed after
the completion, an uncommitted edit, or a project outside Git still queues a review.
Review tasks are keyed per repository, not per checkout path (HS2-AGT3WT): the
`rulesync-repository-<hash>` tag hashes the root commit reached by first parents from
`HEAD` and the project's path inside the repository, so clones, worktrees and other
machines sharing one ticket source reuse the same open or completed review. A shallow
clone, a repository without commits, or a project outside Git keeps the per-checkout
`rulesync-project-<hash>` tag. Lookups also accept that path tag, so reviews created
before this change are reused rather than duplicated. Tags never contain a path.
If no writable source is linked yet, the digest stays pending and Project guidance
shows a review notice. Linking or selecting a source retries ticket creation
immediately (HS2-C9FC2K); the standalone check remains a headless retry path.
Source linking still succeeds if that follow-up cannot be written, and the notice
persists until a later successful retry.
`guidance apply` reconciles the selected files. With the built-in writer,
selected rule sections are merged into `AGENTS.md` and exact deselected bodies are
removed. With Rulesync ownership, `apply` materializes the selected pinned rules in
`.rulesync/rules/.curated`, writes `.hotsheet2/rulesync.generated.jsonc`, and invokes
Rulesync to generate `AGENTS.md`. Detected tools with a skill directory receive
selected source skills. The five bundled Hot Sheet rules remain the offline default
until an explicit source selection; installed tool workflow instructions remain
managed by tool setup. A selected source workflow replaces the bundled one, including the copy setup
rendered with the project's push policy, even when both carry the same version number.
Tool setup and refresh then keep it: a tool whose shared section holds a newer or
customized workflow is preserved rather than rewritten, and the section still serves it, so
a refresh never retires it as member-less (HS2-VV9B85).

**Project guidance recommendations (HS2-EECHKV design).** A project may ask Hot Sheet
to suggest which available rules and skills fit its codebase, both during first
setup and later as the project changes. This is a review layer over the existing
pin → select → apply workflow, not another instruction writer. The first version
uses the bundled guidance and the exact snapshots of sources already registered
for the project. A recommendation may suggest registering another source, but
must not fetch, trust, or install it without the existing source-review step.

The headless recommendation scan and the Settings review use the same project
service. The scan records bounded, explainable signals such as recognized manifest
names, declared languages and frameworks, configured AI tools, guidance owner,
selected and installed rule versions, and the pinned source commits. It never
executes project code or follows a link outside the checkout. It does not send
file contents, environment values, credentials, or untracked private files to an
AI service. An optional AI interview can ask a small number of specific questions
when those signals cannot settle a recommendation (for example, whether a
framework is actively used or only present as a transitive dependency). Show the
exact context that would leave the machine and obtain an explicit choice before
sending it. With that choice, AI may rank and explain available candidates and
ask those questions; it cannot introduce an unverified rule body. The local scan
remains usable without AI or network access.

Each recommendation identifies the source and pinned version, evidence, expected
benefit, possible conflict with current guidance, and whether it is already
selected or installed. The user can accept or dismiss individual suggestions,
including only part of a set. Accepting changes selection; applying still uses
the current explicit `guidance apply` operation and its local-edit protection.
Neither an AI answer nor a re-evaluation may replace a pin, change the guidance
owner, rewrite instructions, or undo a deliberate selection. A project with no
registered source retains its bundled default guidance and can review a separate
source-registration proposal; no empty-source state should imply that external
guidance was trusted or that a bundled rule is individually selectable.

Re-evaluation is read-only on Project guidance entry or an explicit headless/UI
check, with a bounded cache and no timer-based network polling. Compare a stable
fingerprint of relevant project signals, source pins and versions, and prior
decisions. Project Guidance exposes a toolbar AI Recommendations action, including
the narrow toolbar overflow menu. Its dialog presents loading, empty, result, and
offline/unknown states, recheck, and individual decisions; the recommendation
review does not occupy the settings form (HS2-WEKNRD). Show a “New guidance
recommendations are available” notice in that dialog only when
the candidate set or a candidate's evidence materially changes since the last
review. Record accepted and dismissed decisions by stable source/rule identity,
version, and evidence fingerprint so reopening the tab does not repeat a rejected
pitch; a changed version or changed evidence can be offered again with a clear
reason. The notice opens a diff of new, changed, and withdrawn suggestions and
allows partial acceptance or dismissal. Withdrawal never removes installed
guidance automatically. Keep the review record separate from the source lock and
avoid storing raw project-file content in it.

The headless path needs JSON output for the evidence, questions, decision state,
and review diff, plus explicit commands to record decisions and apply selected
guidance. The Settings path must expose the same states and reasons, including
offline/unknown results, without making the AI interview a setup requirement.
Cover first setup, no source, multiple pinned sources, conflicting rules, manual
selection overrides, accepted/rejected/partially accepted sets, evidence changes,
version changes, stale scans, and restart before shipping recommendations.

The headless local service (`HS2-JZ8W32`) is available through
`hotsheet-cli guidance --project <code-project> recommendations` and
`guidance recommend-decide --source <id> --kind <rule|skill> --name <name>
--fingerprint <reviewed-fingerprint> --decision <accept|dismiss>` under the same
`--project` scope. The authenticated checkout route is
`GET/POST /checkouts/{reference}/guidance/recommendations`. Both return JSON with
bounded local signals, candidates, and new/changed/withdrawn review changes.
Decisions use project Shared Settings; a stale fingerprint fails and an accepted
item is selected without running `guidance apply`. The initial scanner recognizes
common language manifests and selected `package.json` dependencies, and matches
them to rule tags or skill names in registered pinned sources. It reports when a
source needs registration, without doing a remote fetch. It also warns when the
first explicit selection would replace the bundled default at the next apply.
Project guidance Settings loads that local report on entry, exposes the evidence and
new/changed/withdrawn review diff, and lets people accept or dismiss individual
suggestions. Accept changes selection only; applying remains an explicit action.
The Settings view reports an unknown scan or decision error without changing a
selection. When local evidence has a concrete ambiguity, the optional interview
preview (`hotsheet-cli guidance --project <code-project>
recommend-interview-preview` or authenticated
`GET /checkouts/{reference}/guidance/recommendations/interview`) shows the exact,
bounded prompt. It contains allowlisted technology labels and pinned candidate
identities, never manifest values, rule bodies, source URLs, or descriptions. The
user explicitly chooses to share the preview, then copies it to an AI tool of
their choice and pastes back final advisory JSON. The `recommend-interview-open`
and `recommend-interview-submit --answer-file <json>` CLI commands provide the
same headless path; the authenticated route has `/open` and `/answer` POST
actions. The review state survives restart in project Shared Settings and resets
when evidence or a pin changes. Hot Sheet does not send the prompt itself. AI
advice is bounded to listed candidate IDs and cannot register, select, or apply
guidance. The local scan remains available without a network or AI tool.

The visual QA section (HS2-7WPJQ2) requires direct review of changed UI at wide and
narrow sizes and a matching attached after image when the ticket contains visual evidence.
The shared hotsheet skill carries the same review rule itself, so an `AGENTS.md`-only
project can apply it without a `CLAUDE.md` file.

The testing section (HS2-QG215V) also applies in fresh Claude and Codex projects:
browser fixtures must match the real API contract, new API compositions need a real-server
flow, stateful controls must be tested in both directions across resets, and actions must
work through each shipped parent composition. Project test runners and paths belong in
local `hotsheet:specifics` blocks, which refresh preserves.

The lint and coverage rule (HS2-DHYWSD) asks each code package for a working local lint
command and configuration, warning-free results, and documented suppressions. Teams keep
a feature-by-feature unit, end-to-end, and manual coverage record and a manual plan for
behavior automation cannot verify. The shared target is 100% line, branch, and documented
feature coverage, treated as a floor for transition and interaction tests. Exact lint
stacks, coverage paths, validators, and thresholds stay project-specific. Refresh knows
both earlier testing-section versions and retains their nested specifics while upgrading.

The bundled instruction block's Testing list (instructions v59, HS2-CP63FG) asks agents to
keep test output quiet: run failure-only reporters, or the project's quiet wrapper when it
has one, and read the summary and failure excerpts rather than the full log. Hot Sheet 2's
own wrapper is `scripts/test-quiet.mjs` ([12](12-code-organization-and-testing.md) §12.7.8).

Risk-tiered testing (HS2-GC3D2X) arrives as testing section v5 and instructions v60. The
testing section opens with three tiers. **T0 trivial** needs lint, typecheck, and directly
related tests. **T1 normal** runs the affected tests, adds one regression test per fix, and
gives new features double coverage. **T2 high-risk** gets the full treatment and the full
affected suites, and the section names generic T2 surfaces (merge/sync, claims, indexes,
formats/parsers, shared components, auth, migrations) for projects to extend. The
instruction block asks the `## Preliminary thoughts` note to declare the tier, or the claim
note for trivial work. It also asks agents to judge the completion confidence's
verification factor against that tier. Refresh upgrades the exact v4 testing section.

Instructions v61 (HS2-AEE51Y) add rerun discipline to the Testing list. After a failure,
agents rerun only the failing tests, then the affected set once. A rebase that does not
touch the ticket's area needs no rerun, and a passing suite is never rerun just to
double-check.

The ticket workflow section (HS2-PDD7XG) includes project-neutral note guidance: use
activity history for meaningful subtask starts and finishes, preserve conclusions in
regular Markdown notes, pair AI activity with a short `note_summary`, and send multiline
CLI Markdown through `--note-file`. Setup installs it for Claude and AGENTS-based tools;
refresh upgrades the exact prior v4 section while preserving nested project specifics.

The requirements section (HS2-0Y6M00) asks for a codebase map and status-marked
requirements summary at project-chosen relative paths. Fresh setup installs the rule but
does not invent project facts or files; the first relevant change creates any missing
synthesis document and links it from the documentation index. Refresh upgrades the exact
v2 section and retains local paths inside `hotsheet:specifics`.

```markdown
<!-- BEGIN hotsheet:agents-md -->
<!-- hotsheet-shared-section: antigravity, codex, opencode -->

…the shared instruction body…
<!-- END hotsheet:agents-md -->
```

- The section key is the target path lowercased with non-alphanumeric runs folded to `-`
  (`AGENTS.md` → `agents-md`). The second line lists the served tool ids, sorted; it is
  membership, not content.
- A shared section is used once two or more tools write the file, or when the file already
  has one. A single tool writing a clean canonical file keeps its per-tool
  `hotsheet:<tool>` section, so nothing churns for unshared files.
- Setup and refresh **migrate** existing per-tool copies of the writing tools into the
  shared section — placed where the existing shared section or the first per-tool copy was,
  otherwise appended — and remove those copies, including duplicates. Content outside the
  managed markers is preserved, and a second run is a byte-level no-op.
- Membership: explicit `setup <tool>` only adds that tool to an existing shared section. On
  `setup --refresh` and the server's project-open refresh, the served list is rebuilt from the
  refreshed tools. A tool listed in a shared section counts as previously managed, so
  disabling one sharer (removing it from `enabled_plugins`) drops it from the list while the
  section stays for the others. When no listed tool remains enabled, refresh removes the
  section. A disabled tool's _per-tool_ section leaves the same way (HS2-FKC8VN): when
  `enabled_plugins` is set and excludes a tool, refresh removes that tool's
  `hotsheet:<tool>` section while preserving everything outside the markers. With no
  `enabled_plugins` setting nothing counts as disabled, so refresh never removes anything.
  When removing a per-tool or shared section leaves the instruction file empty or
  whitespace-only (setup created the file for that section, as with `CLAUDE.md` in a clean
  project), the file itself is deleted and reported as removed, pruning parent directories
  the deletion leaves empty. Any remaining user content keeps the file (HS2-G9CD1W).
- **An explicit empty list disables every tool (HS2-8B3VJP).** `enabled_plugins` is read
  the same way by `hotsheet setup` and the server's project-open refresh
  (`hotsheet_plugins::enabled_plugins_from_setting`):

  | Setting value               | Meaning                                                          |
  | --------------------------- | ---------------------------------------------------------------- |
  | absent or `null`            | no restriction — refresh only adds or repairs                    |
  | `[]`                        | no tool enabled — refresh removes every tool's managed artifacts |
  | `["codex", …]`              | only the listed ids are enabled (non-string entries are ignored) |
  | any other value (malformed) | treated as absent, so a corrupt setting never deletes setup      |

  With `[]`, `setup --detect` fails with a "no detected AI tool is enabled" error instead
  of "none detected", and `bootstrap` reports that nothing is enabled and still completes
  project/store setup. No Hot Sheet client or server writes `[]` as a default; the key is
  omitted until a project opts into a list. Explicit `setup <tool>` ignores the list.

- **Disabled tools leave no managed artifacts (HS2-ZTGX6P).** Refresh also removes a
  disabled tool's other wholly Hot Sheet-owned artifacts, so it stops counting as
  previously managed and cannot be half re-enabled later:
  - its worklist skill file (pruning directories the removal leaves empty);
  - its `hotsheet` MCP server entry — only when that entry's command is Hot Sheet's MCP
    binary. Unrelated servers and settings in a shared config stay; a config left holding
    nothing Hot Sheet did not write is deleted, along with the `.git/info/exclude` line
    setup added for it;
  - its Hot Sheet permission hooks. The user's own hooks and settings stay; an event list
    the removal empties is dropped, and a config left empty is deleted with its exclude line.

  Ownership follows setup's rules. The instruction section and skill are one workflow
  bundle: if either installed half is newer than the bundled one, or an equal-version
  customization, both are kept (the tool then still counts as previously managed), while
  MCP and hook removal proceeds. Older and unversioned halves are removed. A path an
  enabled tool also declares is never removed. Re-enabling a detected tool makes the next
  refresh write the complete layout again; an undetected tool needs an explicit
  `hotsheet setup <tool>`, because nothing marks it as previously managed any more.

- **Refresh reports what it removed (HS2-CAM9J5).** The core refresh returns a
  `RefreshReport`: the tools it set up, plus one `RemovalReport` per disabled tool that had
  something to remove, listing project-relative paths it `removed` (deleted outright) and
  `edited` (kept, with Hot Sheet's section, MCP entry, hooks, or shared-section membership
  dropped). `hotsheet setup --refresh` prints them under
  `Removed disabled <tool> setup in <project>:` as `removed <path>` / `edited <path>` lines,
  and prints `Setup is current; …` only when nothing was set up or removed. A repeated
  refresh reports nothing further. The server's project-open refresh surfaces the same
  removals (HS2-W3EZNE): it logs one line per tool and publishes one checkout-scoped `info`
  notice to the notification inbox the client shows, delivered on the live-update stream.
  The notice starts `AI tool setup removed for disabled tools` and then has one
  `<tool>: removed <paths>; edited <paths>` line per tool. Paths are project-relative.
  Setting tools up is not reported, and an open that removes nothing publishes nothing.
- Version preservation applies to the shared section's **body**. For every tool targeting
  the file, a newer shared body, or an equal-version body whose bytes differ, freezes that
  tool's instruction/skill bundle — even when it also has a stale per-tool copy — exactly
  like the per-tool rules above. Older and unversioned shared bodies upgrade in place.
- If the tools writing one file have **different** bodies (for example a third-party plugin
  with its own instructions, or a version-skewed plugin tree), each keeps a per-tool section.
  Those tools leave any existing shared section's served list, and a shared section left
  with no members is removed. Bundled first-party bodies are identical by construction
  (`every_plugin_shares_one_instruction_body`), so they always share.

In the source-backed web development bridge, the compiled CLI reports a digest of all
embedded setup assets and the bridge independently hashes the live `plugins/` tree. A
missing or mismatched digest refuses project setup with a rebuild command before any
managed file can be written; this covers instruction and manifest changes in addition to
the explicit skill-version check.
Machine-specific integrations never alter the shared ignore policy: Claude's permission
hook uses `.claude/settings.local.json`, Codex's uses `.codex/hooks.json`, and both are
added only to that checkout's `.git/info/exclude`. A newly created, wholly Hot Sheet-owned
MCP config is excluded the same way. A pre-existing config with unrelated user content
remains visible to git while the Hot Sheet entry is merged into it. That shared entry
uses `hotsheet-mcp --project .`: the shim resolves the code project and opens its
configured sources through the machine-local server, keeping the committed config
free of local binary and ticket-store paths (HS2-TSXSH6). That form only works when the
tool finds `hotsheet-mcp` on its launch `PATH` and starts the server in the checkout. An
app opened from the Dock or Finder gets launchd's minimal `PATH`
(`/usr/bin:/bin:/usr/sbin:/sbin`) and may use another working directory, so setup also
covers each client's local layer (HS2-PN848F):

| Client      | Shared config             | Per-checkout local layer                                                                                                                                                 | What setup does for a shared config                                                   |
| ----------- | ------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------- |
| Claude Code | `.mcp.json`               | `local` MCP scope: `projects["<checkout realpath>"].mcpServers` in `$CLAUDE_CONFIG_DIR/.claude.json` (default `~/.claude.json`), which takes precedence over `.mcp.json` | Registers `hotsheet` there with the absolute `hotsheet-mcp` and absolute project path |
| Codex       | `.codex/config.toml`      | None documented; project config is the highest file layer                                                                                                                | Prints a limitation notice                                                            |
| OpenCode    | `opencode.json`           | None documented; project config is the highest standard file                                                                                                             | Prints a limitation notice                                                            |
| Antigravity | `.agents/mcp_config.json` | None documented beside the global `~/.gemini/config/mcp_config.json`                                                                                                     | Prints a limitation notice                                                            |

The setup report carries these as `shared_mcp_without_local_layer` notices, and a skipped Claude
Code override as `mcp_local_override_skipped`. The CLI prints them, and the app shows each as a
banner until it is dismissed once for the project ([06](06-clients.md), HS2-CATASJ).

**Inside a Hot Sheet-launched session (HS2-JFE7JJ).** A shim whose environment names the
server that launched its terminal (`HOTSHEET_SERVER` and `HOTSHEET_SECRET`) opens the
project through that server, provided a live server with that route is recorded in the
shim's own machine home. A route inherited from another home is never used. The shim never
starts a machine host of its own, so it leaves no second server or terminal broker
behind, and the launching server receives its presence and permission traffic. If that
server is no longer running, the shim moves to a machine host that is already running. If
none is running, the shim fails and says so. Under a shared host (the Codex app-server
daemon) the inherited route belongs to another session, so it is ignored (HS2-MRR6Z0).
Outside a Hot Sheet terminal the shim starts or reuses the machine host as before.

A server never takes over the instance record of a store that another live server is
anchored on. Each record names its server's anchor store, and a machine host that also
hosts such a store leaves that record alone.

The plugin manifest declares the layer (`[mcp] local_layer = "claude-local-scope"`), so
the host never branches on the tool id. The Claude override is idempotent and refreshed on
every setup or refresh, so a moved binary is picked up on the next project open. It edits
only Hot Sheet's server in that one project entry: an unreadable user file or a same-named
server with another command is left alone and reported as a notice, and the planned edit
is replayed against the file's current contents at apply time because Claude Code rewrites
that file itself. A Hot Sheet-only `.mcp.json` already carries absolute paths, so setup
writes no override for it but keeps an earlier one current. Disabling Claude removes the
override. Tests point the file at `HOTSHEET_CLAUDE_USER_CONFIG`, which
`.cargo/config.toml` forces to a repository-local path. `setup` and `bootstrap` print each
limitation as a `Notice:` line and `--json` reports it as `shared_mcp_without_local_layer`
or `mcp_local_override_skipped`; for those clients, start the tool from a shell in the
checkout or add the shim's directory to the GUI `PATH`. In a linked git
worktree the entry goes to the common directory's `info/exclude` (via the gitdir's
`commondir`), because git never reads a per-worktree exclude file (HS2-8XTDZP).

Launched-agent guidance handles sandbox denials explicitly (HS2-DVZXSD).
A sibling `<repo>.hs2` ticket store can be outside the command sandbox even
when its configured MCP shim can reach it. When `hotsheet-cli` reports
`Operation not permitted (os error 1)` opening the store, the agent uses the
equivalent `hotsheet_*` MCP operation without treating the store as corrupt.
If Chromium or WebKit fails to launch with EPERM or a mach-port denial, the
agent reruns that browser gate through approved unsandboxed execution. Without
that approval or a browser, the gate remains blocked and is never reported as
passing. Setup renders this recovery path into the shared instructions and the
Claude/Codex worklist skills; it does not widen filesystem access automatically.
A Rulesync-owned project receives the same section, and every other bundled section
no selected rule carries, as a generated `.rulesync/rules/.curated/hotsheet-bundled-<section>.md`
input, which `scripts/check-rulesync-generation.mjs` materializes identically (HS2-6FSJCV).

All bundled instruction and ticket-workflow artifacts teach **portable durable
references** (HS2-ERKA8N). AI-authored documentation, ticket text, notes, and completion
summaries use repository-relative paths inside the current checkout. References to another
repository use its stable name and canonical URL when helpful, or a technical placeholder
such as `<repo-root>/path`; a developer's home directory, username, or absolute clone
location is not presented as shared project structure. An exact local path is retained only
when the path itself is indispensable evidence for a machine-local diagnostic.

AI-authored ticket notes are also optimized for **human scanning** (HS2-MBJX7C). The
bundled instructions, Hot Sheet skills, and derived `worklist.md` tell agents to lead with
the outcome rather than a chronological transcript; substantial notes use short Markdown
sections for results, verification, and follow-ups, with bullets for parallel facts and
tables only when they clarify a dense comparison or timeline. Simple updates stay brief,
empty sections are omitted, and raw logs or multi-part results are not left as one dense
paragraph. Multiline CLI notes use `--note-file` so the intended Markdown structure reaches
the ticket intact.

Thumbs feedback on AI-authored notes is saved as an ordinary ticket note. It does not
immediately change agent behavior; [the proposed feedback synthesis process](23-ai-feedback-synthesis.md)
describes how a maintainer can periodically review recurring themes and approve concise
repository guidance (HS2-355565).

Before implementing a ticket that is not trivially simple, the bundled instruction blocks
and Hot Sheet skills ask the AI to post its **preliminary thoughts** (HS2-C4X2MD): a short
`regular` note headed `## Preliminary thoughts` with its understanding of the problem or
likely root cause, the planned approach, the main risks or open questions, and how it will
verify the work. People can steer early, and a later reader sees the starting reasoning. A
quick, obvious change skips it, and it never replaces a `FEEDBACK NEEDED` blocker. Like
confidence, this is prompt-level guidance.

The bundled instruction blocks and Hot Sheet skills also require **integrating worktree and
background-agent work before completion** (HS2-YVV6A0). Work done in a git worktree, on a
side branch, or by a sub-agent or background worker is not done until it is merged, rebased,
or cherry-picked onto the branch the project ships from (or proposed through its pull-request
convention). The commit must be reachable there (`git branch --contains <sha>`), pushed where
the repository pushes, and gated. The completing note names the integrated commits, and the
worktree is removed afterwards. A delegated worker's report of completion is not completion:
the owning agent verifies the integration. An integration that fails or needs a decision
leaves the ticket `started`, with the branch, worktree path, and commit recorded. Agents that
share one checkout stage only their own files and check the staged diff for foreign changes.
This guidance shipped as instructions version 56 and skill version 57, so a setup refresh
updates existing projects.

Every AI completion also reports a **completion confidence** (HS2-DWTJ43). The bundled
instruction blocks and Hot Sheet skills require the note that moves a ticket to `completed`
to include a `## Confidence` section with an integer score (0-100) and one line per rubric
factor, each rated high/medium/low with a short phrase: clarity of the request; context and
supporting information available; comprehensiveness and realism of verification (unit, E2E,
real-browser visual QA; actually ran vs. assumed); scope deviation or unverified assumptions;
and known gaps deferred to follow-ups. The same integer is passed as structured metadata
(`--note-confidence` / MCP `note_confidence`) so clients never parse prose. Anchor bands:
90-100 fully verified end to end against the real system; 70-89 verified with minor
assumptions; 40-69 partially verified or an ambiguous ask; below 40 largely unverified, with
the gaps named. A bare number without the factor lines is non-compliant. Self-reported
confidence is weakly calibrated, so the factor lines — not the number — are the primary
value. External providers carry the score as a comment trailer (HS2-5YNASC).

**Actor role and the AI completion rule (HS2-RD4M29).** Every mutating surface accepts an
optional actor: CLI `--actor-role human|ai|system --actor-id <id>` (or the
`HOTSHEET_ACTOR_ROLE` / `HOTSHEET_ACTOR_ID` environment), MCP `actor_role` / `actor_id` on
every mutating tool (or the same environment in the shim), and an `actor:
{"role","id"}` object on server request bodies. A missing actor is _unspecified_, never
assumed AI, so older callers are unaffected.

Every AI session that Hot Sheet launches (`hotsheet-cli launch`, AI terminals, and client
drives) receives `HOTSHEET_ACTOR_ROLE=ai` and `HOTSHEET_ACTOR_ID=<worker id>`. Its CLI and
MCP mutations therefore act as `ai` automatically. This is the one deliberate behavior
change for existing callers: those sessions are AI by construction, so they now follow
the rule the bundled instructions already required.

External AI clients that Hot Sheet did not launch opt in through setup (HS2-28DM8B). Every
MCP config that `hotsheet-cli setup` generates declares `HOTSHEET_ACTOR_ROLE=ai` in its
`hotsheet-mcp` server environment: `env` in Claude-style `.mcp.json` and Codex TOML, and
`environment` in OpenCode. Their MCP mutations therefore act as `ai` too. MCP configs are
read only by AI clients, and an explicit `actor_role` argument still wins.

Rules are role-specific, and their feedback is written for the reader:

- **AI completion rule:** an `ai` actor that moves a ticket to `completed` (edit, batch,
  close as `completed`, or a provider route) must record a confidence score, either in
  the same request or earlier in the current completion cycle.
- **Refusal:** otherwise the write is refused before anything changes. The server and MCP
  answer 422 with the stable code `confidence_required`; the CLI exits non-zero with the
  same text. The message is machine-actionable: it gives the exact retry for each surface,
  the `## Confidence` section shape, and the rubric bands, so one retry succeeds.
- **Humans:** human and `system` actors are never required to score.
- **Remote-commit rule (HS2-R8ZH4K):** an `ai` completion through CLI `edit`/`close`,
  MCP `hotsheet_update`/`hotsheet_close`, or the git-backed server routes must have its
  commits on the remote, as the workflow requires (HS2-8HCBA1). The engine is
  `hotsheet_ticketing::completion_remote`, called beside the confidence rule:
  - **Code checkout:** the request's checkout, else a registered checkout linked to the
    ticket's store (the CLI prefers the one containing its working directory). The ticket
    store's own repository never counts. With no checkout the check is skipped and the
    response warns.
  - **Commits:** those named with `--commit <sha>` (MCP/HTTP `commits`), else every commit
    whose subject leads with the slug (`HS2-A HS2-B …` names both).
  - **Check:** after a best-effort `git fetch --all`, each commit must be reachable from a
    remote-tracking ref, or be patch-equivalent (`git patch-id --stable`) to a remote commit
    naming the slug, so a rebased or cherry-picked commit passes.
  - **Refusals (422, nothing changes):** `commit_not_on_remote` lists each missing SHA, its
    local branches, and the exact `git push origin <branch>:merge-pending/<SLUG>`;
    `commits_not_found` explains how to name commits or opt out;
    `commit_remote_unverified` means the fetch failed and a commit is not on the last
    fetched refs: offline completions are refused rather than passed silently;
    `commit_invalid` covers an unknown named commit or commits combined with the opt-out.
  - **Opt-out:** `--no-commit` (MCP/HTTP `no_commit: true`) is for tickets with no code
    (docs in the store, investigations, decisions). The completion appends an activity
    note, "Completed without code commits", to the history.
  - **Provider-backed tickets (HS2-Z0VYZ5):** the same rule covers GitHub, GitLab, Jira,
    and hosted Git connections through CLI `provider-edit`/`provider-close`, the
    provider-scoped routes (`PATCH /providers/{connection}/tickets/{id}`, `POST …/close`),
    the checkout-scoped routes for a provider ticket, and MCP `hotsheet_update`/
    `hotsheet_close` with `connection`. Each takes the same `--commit`/`--no-commit`
    (MCP/HTTP `commits`/`no_commit`). The provider never holds code. The code checkout is
    the route's checkout, else a registered checkout linking the connection as a ticket
    source (for a hosted Git connection, also one linked to its store). The CLI prefers
    the one containing its working directory. A GitHub or GitLab slug (`owner/repo#N`)
    also matches commit subjects that lead with `#N`. The opt-out note is written through
    the provider, for example as a GitHub comment. The checkout-scoped provider close now
    applies the confidence rule too, which it previously skipped.
  - **Pinned by** `crates/hotsheet-ticketing/tests/completion_remote_policy.rs`: every
    completion-rule site also checks remote commits, with no exemptions.

The actor is also recorded (HS2-32QDZ3):

- **What is stamped:** the author of every note appended through the git provider, and of
  the status-transition activity an edit or a completed close produces. It is stored as
  the `actor:` / `actor_id_hex:` note-marker tokens and exposed as `ApiNote.actor`.
- **Claim start (HS2-0YMSNB):** the Started and Analyzing activity a starting claim writes
  carries the claiming actor too: CLI `claim` / `claim-next` (`--actor-role` /
  `--actor-id` or `HOTSHEET_ACTOR_ROLE` / `HOTSHEET_ACTOR_ID`), MCP `hotsheet_claim` /
  `hotsheet_claim_next` (`actor_role` / `actor_id`), and the optional `actor` body on the
  server's exact and claim-next routes, default store and checkout alike. A malformed
  server `actor` is a 400 before anything is written. Claims Hot Sheet takes itself name
  the `system` component that started the ticket (HS2-A3CS42): `hotsheet-command-runner`
  for a manual or headless AI command run, `hotsheet-command-scheduler` for a scheduled
  occurrence, and `hotsheet-dist-work` for the distributed work loop. The launched
  session's worker stays in `claim_history`. A rule session keeps the status and writes
  no start activity.
- **Ticket creator (HS2-9FPHWY):** a create through the CLI (`new`, `provider-new`), the
  server's ticket and provider create routes, or MCP `hotsheet_create` records its actor as
  the ticket's write-once `created_by` frontmatter, exposed as `created_by` on full tickets
  and list rows and printed by `show`. An unspecified caller leaves it absent (unknown).
  External providers report none.
- **AI for a person (HS2-BZQ5V6):** a create may add `on_behalf_of: "human"` (CLI `new` /
  `provider-new --on-behalf-of human`, HTTP `CreateTicket.on_behalf_of` on the store,
  provider, and checkout routes, MCP `hotsheet_create` `on_behalf_of`) when an AI files a
  ticket a person asked for: in chat, one ticket or several, or through intake of the
  person's own request such as a UX review intake ticket. It is recorded as
  `created_by: {role: ai, id, on_behalf_of: human}`; the role stays `ai`, so every AI-only
  rule still applies to the creator. Only an `ai` actor may give it: a `human`, `system`, or
  unspecified caller is refused with 422 `on_behalf_of_requires_ai` (CLI error) and nothing
  is written; any value but `human` is `invalid_on_behalf_of`. Tickets an AI files on its own
  initiative (follow-ups, gaps, bugs it found) omit it. The Hot Sheet skill, the
  design-review skill's approved follow-ups, and the `hotsheet_create` tool description
  carry this rule. Plugin ticket sources carry it as `TicketSourceActor.on_behalf_of`
  (`ai` only; anything else is refused at decode). GitHub, Jira, GitLab, and the provider
  overlay record no creator, so there is nothing to carry there. Marking an existing AI
  ticket "for me" is HS2 follow-up work.
- **What is not stamped:** claim-driven Started transitions stay unattributed; the claim
  history already names the worker. Editing a note keeps its original author.
- **External trackers** attribute comments to their own authenticated account, so Hot
  Sheet does not write a separate actor trailer there.

**The web client is a human actor (HS2-XF81CJ).** It adds `actor: {"role":"human"}` to
the bodies of the actor-aware ticket routes: create (HS2-9FPHWY), update, close, and batch. A checkout batch
applies its single top-level `actor` to every update that does not name its own.

- **Effect:** people are recorded as the authors of their notes and status changes, and are
  never held to AI-only rules.
- **Paste:** pasting a copied ticket keeps each note's original author, and sends `null`
  for unknown authorship instead of claiming the paster wrote it.
- **Still open (`HS2-XF81CJ`):** which further AI-only rules to enforce, and how
  human-facing refusals should read, wait on the maintainer's decision.

The bundled instruction blocks tell an AI to identify itself as the `ai` actor. Further
role-specific rules and human-tailored feedback are follow-up work.

**Calibration (HS2-RD4M29).** `hotsheet-cli confidence-report [--json]` reads each
ticket's own history (`hotsheet-ticketing/src/calibration.rs`):

- **Events:** every completion is one event, scored with the newest score of its cycle.
  Its outcome is _reopened_ if a later reopen or Not Working report ends the cycle,
  _verified_ if it reached Verified first, and _pending_ otherwise.
- **Per-band totals:** for each rubric band (and unscored completions), the report gives
  counts, the reopen rate over resolved completions, and the mean score.
- **Reading it:** a well-calibrated rubric reopens less as the band rises, so these numbers
  are the evidence for tuning the anchors. The JSON lists every event for drill-down.
- **Other surfaces (HS2-Q1WCCY):** the same report is served by `GET /confidence-report`
  (default store), by `GET /checkouts/{reference}/confidence-report` (every git store the
  checkout links), and by the read-only MCP tool `hotsheet_confidence_report` (optional
  `checkout`), with or without a server. The web shows it in a project's statistics view;
  external trackers are excluded because their reopen history lives in native events.

Beyond the ticket-command reference, each bundled instruction block (`plugins/<tool>/
instructions.md`) carries a compact, **project-neutral** default policy so a brand-new
project that never customizes its `CLAUDE.md`/`AGENTS.md` still gets strong defaults
(HS2-3JMMAZ): ticket direct-terminal work by default (not only queue-driven work), create
every follow-up immediately, double (unit + E2E) test coverage with transition-matrix/
adversarial tests for stateful code, keeping requirements/docs in sync in the same change,
and per-ticket commit hygiene — while explicitly **leaving the push/PR decision to each
repository** rather than mandating it. The four first-party blocks share one body; the
`every_builtin_carries_the_full_default_guidance` test pins that content.

**Human ticket feedback delivery (HS2-25TP3N).** On a Started Git ticket, the web client's human note write uses checkout-scoped ticket PATCH with `actor: {role: "human"}`. After the note commits, the server sends a short ticket reference to the reachable session holding the live claim. The text is a notice from Hot Sheet, never the answer itself (HS2-KNRRCF): "Hot Sheet notice: a person answered FEEDBACK NEEDED on <slug>. Their answer is their own note on <slug>, attributed to them on the ticket; this notice carries no decision itself. Read the whole ticket before continuing." (a plain note reads "added a note to" and "What they wrote"), because a tool may present a pushed message as a peer's rather than the user's (§13.12). Without a reachable live-claim session it tries, in order, the AI that asked the FEEDBACK NEEDED question the note answers (HS2-N5BDE4) and then the **ticket's last session** (HS2-XG3RP6). The ticket's last session comes from records the ticket already keeps. Every claim-history event (claim, renew or release) names its worker, and every AI-authored note with an actor id names its writer. Both carry write-time ULIDs, so they rank the workers newest first. A person's and Hot Sheet's own records never count. The newest of those workers that has a live session in the note's checkout and source receives the note. So a session that worked the ticket and released its claim at the end of its turn still gets the person's next note, and a repeated answer goes to the same session again, once per note. When the claim returns, the live-claim rule names the same session. When another worker claims the ticket, its claim wins, and once it releases it becomes the ticket's newest session. If none of those sessions is connected, or the send fails, it uses the project's **primary AI session** (HS2-DB2FQ2): the oldest live terminal in the checkout whose reported session accepts pushed messages, by terminal connection start time and then id. The primary is derived, never stored, so closing it promotes the next oldest and opening another terminal never takes the role; a failed send drops that session and tries the next primary. `GET /terminals` marks it with `feedback_primary: true`, and an exited push-capable session is announced as a `terminal_ai_connection` change so clients refetch without polling. A person may override the derived primary (HS2-H3S7YQ): right-clicking an AI terminal's drawer tab, or the More actions menu of its drawer grid or workspace tile, offers **Receive Feedback Notifications**, which calls `PUT /terminals/{id}/feedback-primary`; the chosen tab then offers **Stop Receiving Feedback Notifications** (`DELETE /terminals/{id}/feedback-primary`). Headless: `hotsheet-cli terminal feedback-primary <terminal-id> [--clear]`. There are no MCP terminal tools, so no MCP equivalent exists. The choice is per checkout on this server instance and kept in memory: it lasts while the chosen terminal lives, is forgotten when that terminal exits or is closed (its id may be reused), and is not persisted across a server restart, which returns the project to the derived rule. Only a live terminal whose session accepts pushed messages may be chosen (`409 feedback_primary_ineligible` otherwise); the menu disables the command with its reason for a shell, an ended session, a session without push, or the current derived primary. While the chosen terminal is eligible it is the primary; once it is not, the oldest-terminal rule applies again at once. The choice changes only the no-claim fallback: a live claim's session, and the AI that asked a FEEDBACK NEEDED question (HS2-N5BDE4), still come first, and a failed send to the chosen session falls back to the next oldest. `GET /terminals` adds `feedback_primary_chosen` and `feedback_eligible`, and every choose, clear, or forgetting emits a `terminal_feedback_primary` change event so every client refetches its terminals without polling. Only when no terminal is reachable does the server use one same-project/source client drive, return an inline chooser among several drives, or return a start action. The chooser and the start action are an app-level prompt (HS2-6RXBS9): the same native top-layer notification card as a permission request or a halted session, naming the ticket and project, shown after any pending permission request or halted session and kept while the person selects another ticket, project, or view, until they choose a session, start one in the note's project, or dismiss it (the note stays for the AI's next read). It does not count toward project attention. The chooser has its own note notification POST. Each chooser entry carries the session's claim `worker` when it has one, and the client names it by its drawer tab title (or the tool), its project, and the ticket that worker claims (for example `Codex 2 · demo · HS2-ABC123`), keeping the session id only in the tooltip (HS2-5MCAKY). The server records delivery as an activity note, which names why that session received it, for example `HS2-25TP3N notified note <id> through session <id> (the ticket's last session, worker <id>).`. When a fallback received the note, the clause adds `the ticket's last session, worker <id>, is not connected` (HS2-XG3RP6). The delivery result says where the note went (HS2-XG3RP6). A `sent` or `queued` result carries `route`, which is one of `live_claim`, `asker`, `last_session`, `chosen_primary`, `primary`, `only_session` or `person_chose`, plus the session's `tool` and claim `worker`. Any outcome other than the last session itself, including `choose` and `start`, carries `fallback_from` with the ticket's newest worker when that session was not reached. The web client shows a `StateBanner` notice in the ticket inspector where the note was posted, for example **Sent to Claude 2** with "It last worked on this ticket.", and names the session in the toast. When `fallback_from` is present, the notice, the toast, and the Choose or Start an AI Session prompt add "The session that last worked on this ticket is not connected." MCP `hotsheet_update` in server mode returns the same `feedback_delivery`. Headless: a person's note appended by `hotsheet-cli edit --note` (actor role `human`) is written straight to the store. When the CLI runs inside a registered checkout of that store and a Hot Sheet server is running, the CLI then calls `POST /checkouts/{id}/tickets/{id}/notes/{note_id}/notify` with no `connection_id`. The server routes the saved note with the same rules, refuses a note that notifies nobody or was already delivered (409), and returns the result. The CLI prints where the note went, or says that no server is running and the AI reads the note at its next ticket read. A driven chat already busy receives the reference after its turn. Delivery is at most once (HS2-WKRFD5): before a Git ticket's reference is sent, the server durably writes a per-note `sending` entry under `${HOTSHEET_HOME}/feedback-deliveries/`, marks it `sent` after the send, and removes it once the activity note commits. If the intent cannot be written nothing is sent (503). If the activity write fails, the entry stays and refuses every resend; a retry, the next successful delivery to that store, or the server's next start writes the missing activity note: once the server has hosted its stores at startup, and whenever it hosts another store, it records every journaled delivery of each hosted store (HS2-5TE2TG). A `sending` entry found after a restart means the outcome is unknown: the reference is never resent, the retry gets a 409 with code `feedback_delivery_uncertain`, and the ticket records a "may have notified" activity note. A turn queued behind a busy drive is journaled only when it is sent, so a restart while it waits loses it and a later retry may deliver it. This path does not invoke the completed-ticket Not Working report. A person's note answering an AI's question on a Not Started or Backlog Git ticket is delivered only to the live session of the AI that asked, with no primary, chooser, or start fallback (HS2-A1M4KN); other notes on a ticket that is not Started notify nobody.

**External-provider tickets (HS2-H9Z9KZ).** A human note (including a FEEDBACK NEEDED answer) on a Started GitHub, GitLab or Jira ticket uses the same checkout PATCH and routing, best-effort and immediately. Authorship comes from the write request, because providers such as GitHub read comments back without an actor. A safe Jira advisory claim (remote-verified, not provisional or conflicted, exactly one live claim) selects the claimed session; without one, the AI that asked the FEEDBACK NEEDED question the note answers (the replied-to request, else the newest unanswered one) is chosen, as for Git (HS2-Z3SBRQ); otherwise one reachable session, the chooser, or Start. The asking AI is known because a provider comment written by an AI records its worker id in the comment's Hot Sheet metadata (docs/16). On a Not Started or Backlog provider ticket, a person's note that answers an AI's question is pushed only into that AI's live session, with no primary, chooser or start fallback (as HS2-A1M4KN for Git); a request written before the author was recorded names nobody, so its answer keeps the Started-only routing. Nothing beyond the human note is persisted, so there is no delivery activity record and no duplicate guard across restarts. A failed send returns `not_shared`, and the client shows a brief toast; the saved note reaches the AI when it next reads the ticket. The chooser's notify POST also accepts provider tickets.

The blocks and the worklist skill also make **releasing a claim the rule on every exit path**
(HS2-M3F0MS): an AI releases its claim the moment it stops working a ticket for any reason
(completion, a blocker or `FEEDBACK NEEDED`, handoff, switching tickets, deferring, running
out of time or budget, or ending its turn), leaves the status alone with a note on where it
stopped, and checks `hotsheet-cli ls --claimed` before its final response so no stale claim
falsely signals live work. `every_builtin_tells_ais_to_release_claims_whenever_they_stop`
pins that guidance.

**Launcher-owned worker ids** are the mechanical safety net behind that guidance
(HS2-1VAW1C). A launcher that starts an AI session gives it a worker id,
`<tool>-<session>`, in `HOTSHEET_WORKER_ID`. The blocks and skills tell the AI to claim with
that id whenever it is set. When the session ends, the launcher releases the unreserved
claims it can confirm still belong to that session, leaving other workers' claims and every
ticket's status alone. The release
scans the store resiliently: an unreadable ticket elsewhere, whether corrupt or caught
mid-write by another process, is skipped rather than aborting every other release
(HS2-JRPA23):

- **Connect terminals:** a server `connect` terminal uses its terminal id as the session. When
  the terminal exits or is deleted, the server releases the id's claims in every hosted
  store. This works both in-process and with the detached terminal broker. With the broker,
  only the broker's own answer that the terminal is gone or no longer alive ends the session.
  A broker that cannot be reached releases nothing: the server asks again with a backoff
  capped at 10 seconds. After 30 minutes unreachable it stops following the terminal and
  leaves the claims to their leases (HS2-YZHAYR). Opening the same id
  after its PTY exits creates a new AI connection and session-push registration; attaching to
  a still-live PTY keeps its existing registration.
- **Shell and command terminals:** every other server terminal gets `terminal-<terminal id>`,
  so a tool a user starts in it by hand claims under that id. The server releases the id's
  claims when the terminal exits or is deleted (HS2-RXWXQ8). It also releases them whenever
  a command the user started, such as an AI tool, exits back to the prompt while the shell
  stays open (HS2-WQQYT1). The signal is the PTY's foreground process group changing from the
  command back to the shell, checked every 500 ms on Unix, so it needs no shell integration. An
  ordinary claim in that terminal therefore lasts only as long as the foreground command that took it.
  On platforms without the signal, the terminal's exit still releases the claims.
- **After a server restart:** each terminal records the worker id from its launch
  environment and the detached broker reports it. On startup the server resumes the monitors
  of terminals that survived in the broker: an AI terminal gets its busy feed and exit
  release back, a shell terminal its exit release. A terminal hosted by a broker too old to
  report the id still relies on lease expiry. These startup broker round trips run before
  the server's listener binds, so each is bounded to 5 seconds (HS2-RSRATT): a broker that
  accepts but does not answer in time skips that resume (lease expiry covers its terminals)
  or that terminal's push-state restore, and never delays the bind. The server logs each
  startup step's elapsed time and the total at bind at INFO.
- **AI chat drives:** a client-owned drive (`POST /drive/connections`) gives its tool
  `<tool>-<connection id>`. The session spans turns, so the claims are released when the
  drive is closed: at once for an idle drive, or when the interrupted turn finishes for a
  busy one. Drives live only in server memory, so the server records open drives in its
  session catalog (`live_drives`). The next startup starts claim recovery in the background
  so the listener and unrelated drives can proceed. It opens each affected store directly,
  scans it once, and releases only the exact old attempts it finds. Reattaching the same
  drive waits until its recovery attempt finishes. A failed or interrupted recovery leaves
  its catalog record available for the next startup. The server logs store open, ticket
  scan, claim release and remote claim backend time (HS2-VFXEF4, HS2-P03SZJ).
- **External launches:** `hotsheet-cli launch <tool>` now spawns the tool and waits, instead
  of replacing itself. It ignores the terminal's interrupt, quit and hang-up signals, which
  belong to the tool, so it can release the session's claims even when the terminal window
  closes. It then exits with the tool's exit code, or `128 + signal`.
- **By hand:** `hotsheet-cli release --all --worker <id>` deliberately releases the worker's claims.

Automatic exit cleanup records and releases the exact observed claim attempt (HS2-2949EJ).
An admitted completion reservation survives terminal or tool exit, including after its
original lease expires. A replaced or unverified attempt remains untouched, including
on a managed store whose claim authority is unavailable or a Git-ref receiver that
cannot atomically record the release. A legacy
claim without a claim history can still be cleaned up on a local store if its claim
fields are unchanged when written. Deliberate release keeps its ability to fence a
pending finalizer. A manual or scheduled AI command requires a confirmed release or
already-clear outcome before trying a backup after refusal. A preserved or unverified
claim ends that candidate pass.

Lease expiry remains the backstop for anything a launcher cannot observe. That includes a
command shorter than the 500 ms foreground check, a server that crashes before recording a new
drive, and a session that picked its own id.

**Which set of artifacts** to write is determined by **which plugins are active** —
so "core-owned setup" and "external loadable plugins" (§5.12) are the same
capability seen from two sides: the loader decides _what_ tools exist, the setup
capability decides _what each writes_, and either binary can drive it.

Capabilities divide by lifetime, and that division is what makes headless work:

| Bucket                      | Capabilities                                                                                  | Runs in                                                                     |
| --------------------------- | --------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| **One-shot, host-agnostic** | `setup`, `instructions`, `skills`, `mcp`-config, `permissions`-install, settings read/write   | **CLI or server** — idempotent filesystem writes, no persistent host needed |
| **Persistent, server-only** | terminals/PTY, `drive`/trigger, busy tracking, connection registry, runtime permission bridge | **server** — needs the always-on host (§5.4–§5.7)                           |

The one-shot bucket is exactly the headless case. The persistent bucket is
unchanged — it always needed the server.

## 5.2 The general interface the ticket asks for

The ticket enumerates what the AI-tool interface must cover. Mapped to the design:

| Requirement                                                  | Where it lives                |
| ------------------------------------------------------------ | ----------------------------- |
| Initialize AI tools in terminals (MCP + similar connections) | §5.3 `setup` + §5.4 terminals |
| List AI-tool connections                                     | §5.6 connection registry      |
| Trigger commands to a target connection                      | §5.5 drive/trigger            |
| Permission checks & other user prompts                       | §5.7 permission bridge        |
| Track AI-tool busy-ness                                      | §5.6 busy tracking            |
| Carry over other useful concepts from HS1                    | §5.9                          |

## 5.3 A plugin's shape

A plugin is split into a **declarative half** (plain data — client-safe, no
filesystem) and a **behavioral half** (needs the host: fs, processes) — the split
HS1 discovered is unavoidable because the registry is reachable from client code.

**Declarative (data):**

- `id`, `displayName` (short, for running text: "Codex finished"), `productName`
  (full, for menus: "Codex CLI").
- `tier`: `cli-agent` (Hot Sheet drives it) vs `editor` (Hot Sheet only supplies
  context files).
- `maturity`: `stable | beta | unreleased` — a property of the _integration_, not
  a per-project setting; controls whether it ships to users at all.
- `detection`: `{ binaries, paths }` — evaluated by the host, not a closure, so the
  registry stays client-safe.
- `transport`: which drive transport this tool speaks (identity, not behavior —
  HS1 §132.11.7 learned this the hard way when a client "mirror" of transports
  drifted).
- `preferences`: declared per-tool settings (e.g. "interactive permissions
  on/off"), rendered by a shared settings renderer — no hand-written UI per tool.

**Behavioral (host-side, keyed by plugin id):**

- `instructions`: the managed instruction file (`CLAUDE.md` / `AGENTS.md` /
  `GEMINI.md` / a rules file) + frontmatter + adapter-family flag.
- `skills`: generate/refresh the worklist skill/rule artifact; report which
  artifact answers "is this tool prepared?" The shared Hot Sheet workflow asks agents
  doing user-visible UI work to attach representative real-browser captures across the
  changed states and relevant viewport sizes, then reference those attachments by name
  in the ticket's development and completion notes.
- `command`: the binary + how a launch line resolves (channel flags, model
  variants).
- `drive`: the transport implementation — run one turn; optional
  interrupt/reset/prestart/busy; optional long-lived backing service.
- `permissions`: install/remove the tool's permission bridge, merge-safe.
- `mcp`: write the `hotsheet-*` MCP server into the tool's config, in that tool's
  format (JSON / TOML / ACP session field).
- `metrics`: report **usage / cost metrics** from the tool's telemetry, mapped to a
  **unified metrics interface** all plugins conform to (HS2-46/HS2-69). Only
  usage/cost is kept — the HS1 debugging telemetry (span trees / tracing / waterfalls)
  is dropped. A tool without telemetry simply omits this capability.
- `activity`: emit **tool-agnostic progress / summary events** ("started ticket X",
  "edited file Y", "finished") that the **Announcer** (narration + TTS) and a timeline
  consume — a common cross-tool interface so narration isn't Claude-only (HS2-48).
  Design: HS2-70. A tool that exposes no activity stream omits it.

> **Cross-cutting theme:** `drive`, `metrics`, and `activity` are all _seams that
> generalize one concern across every tool_. Designing these capability interfaces
> well (and early, HS2-67/HS2-69/HS2-70) is what keeps adding a tool cheap — the
> §5.10 testability rule + conformance suite hold each to its contract.

**Absence is the signal.** A missing capability means "not supported" — there is
no `supportsDrive: false` boolean to drift from reality. Gemini has no drive;
Goose is only identity + a command; editor tools have no runtime. A missing method
can't be called by mistake.

**The host carries the machinery.** If two plugins would write the same code, that
code is a host helper, not per-plugin: the merge-safe hooks-file writer, managed
instruction sections, the adapter skill-tree writer, the MCP-config primitive, the
permission bridge, PTY/stdio framing, the commands-log emitter. A plugin _declares
what's specific_ and _calls host helpers for the rest_ — a common-shape tool
(AGENTS.md + a skills tree + a hooks file + a spawn drive) is nearly declarative.
That "nearly" is the whole external-plugin story (§5.12): for most tools a plugin
is _pure data_, which has no ABI problem and needs no code boundary.

**"The host" is whichever binary runs the capability** (§5.1a), not "the server."
The one-shot helpers above (instruction sections, skill-tree, MCP-config,
permission-bridge _install_) are plain filesystem writes and run inside the **CLI**
headless just as well as inside the server; only the persistent machinery (PTY,
drive runtime, busy, the _live_ permission bridge) requires the always-on server.

## 5.4 Terminals & initialization (init AI tools in terminals)

The **terminal/PTY manager** (in the core, hosted by the server) provides:

- One or more PTYs per project, spawned lazily, keyed by `(project, terminalId)`.
- A bare terminal-create request launches the host user's default shell (`SHELL` on
  Unix or `COMSPEC` on Windows, with `/bin/sh` and `cmd.exe` fallbacks), matching
  HS1's explicit new-terminal behavior.
- **No lost output from fast exits:** the server keeps its own PTY slave open until the
  child has exited and the master has nothing left to read, so a command that writes and
  exits while the drain is starved still lands in scrollback (macOS discards unread output
  shortly after the last slave close; HS2-BCE5XG).
- **Failed AI launch diagnostics (HS2-JRQG1T):** a nonzero AI PTY exit observed in
  the first ten seconds remains in the
  terminal list for up to two minutes after broker housekeeping, with its exit status.
  A response that includes this exit status reports the terminal as exited, including
  when the server reads it from an older broker (HS2-VBFGXR).
  The drawer shows a persistent failure banner and retains the terminal tab for the
  user to inspect its existing scrollback through the authenticated terminal view.
  A terminal-exit change event refreshes subscribed clients; no client polling is added.
  At most 16 failed AI terminals are retained, and closing a tab removes its PTY and
  output at once. Terminal content is not copied to a new log or telemetry record.
- A **scrollback ring buffer** and multi-client attach (many viewers see one
  stream, tmux-style). Retained scrollback and the live broadcast share one atomic
  handoff: output concurrent with attach appears exactly once in either the snapshot or
  the new subscriber. A lagged subscriber atomically takes a replacement snapshot and a
  fresh live receiver rather than appending an overlapping replay (HS2-5W0V9M).
- **Input never waits behind output (HS2-J52ZJ7).** Every attach (the server's direct and
  broker WebSocket paths, and the broker's own stream to the server) splits into an output
  pump, a writer, and an input reader joined by a bounded 32-frame queue. Under heavy output
  to a slow viewer, the viewer's keystrokes still reach the PTY at once. While the queue is
  full, the pump coalesces live output into one pending frame instead of letting the
  fan-out lag. Only past 256 KiB of coalesced output (the default replay size) does it fall
  back to a scrollback replacement. The replay buffer itself is configurable and sized from the
  client history (`docs/06` §6.7.8, HS2-Y5DYC0). The server writes liveness pongs ahead of queued output.
- **PTY input never blocks an async worker (HS2-FERD7N).** Each terminal owns one ordered
  input queue drained by a dedicated writer thread, shared by every input path so order is
  kept. An attach (server direct, broker WebSocket, and the broker stream) only queues its
  input and keeps reading resize claims and probes even while a child is not reading stdin;
  it waits, parking no thread, only once 1 MiB of earlier input is still unwritten (a larger
  single chunk is accepted into an empty queue). `POST /terminals/{id}/input` and the broker
  `input` request await the write result asynchronously. Dropping a terminal discards its
  unwritten input.
- **Shared clear (HS2-HA0Z3A).** `POST /terminals/{id}/clear` (broker op `clear_replay`) marks
  a replay boundary instead of writing to the PTY or appending clear-screen bytes to the ring.
  Under the ring lock it drops every retained byte before the cursor's line (the bytes after
  the last newline at a parser-safe position; with no such newline the whole ring is that line).
  When those bytes move the cursor to an absolute position (`CSI row;col H`), they are the tail
  of a repaint rather than the cursor's line: Windows ConPTY repaints the whole screen after every
  resize and ends with blank rows and a move back to the prompt. The clear then keeps from the
  last line that shows text, so the prompt survives (HS2-4PBGKF). ConPTY's own screen buffer
  still holds the cleared rows and would repaint them after the next resize, so on Windows
  `Terminal::clear_replay` then starts a short PowerShell on the terminal's pseudoconsole (through
  the kept slave handle) that scrolls the buffer up by the cursor's row and moves the cursor with
  it, as Windows Terminal's Clear Buffer does through `ClearPseudoConsole`. ConPTY answers with a
  repaint of only the prompt line, which the viewers already show (HS2-G1YTWQ). The program's
  input is held, in order, until the helper exits (at most 10 s): the helper scrolls by the
  cursor's row when it runs, so a line answered before then would be scrolled away with the
  cleared output. A program that
  reads its own screen buffer sees the same change; an elevated PowerShell also prefixes the
  console title, which Hot Sheet does not display. It
  gives the replay a new output-stream id so no viewer can `resume_from` across the clear, and
  publishes an in-band rewrite marker (an empty chunk) on the live fan-out. Each viewer pump
  resyncs on the marker and sends its existing replacement frame, so attached viewers in every
  client clear in order with surrounding output; broker attaches carry it as a `scrollback`
  frame. The shell is not told. The route answers `204`, `404` for an unknown terminal, and
  `501` when a detached broker predates the op (it answers `bad request` and its terminal is
  unchanged).
- **Typed broker errors (HS2-FW64Z1).** The protocol module owns the one classification of a
  broker's "unsupported" reply (`Response::is_unsupported_request`); servers never match reply
  text themselves. Brokers outlive servers, so the wire keeps the `bad request` reply rather
  than a new variant an older server could not decode. Terminal routes answer a broker
  failure with a stable `code`: `501 terminal_broker_unsupported` when the running broker
  predates the op, `503 terminal_broker_unavailable` when it cannot be reached, started, or
  heard from, and `502 terminal_broker_bad_reply` for a reply the server cannot decode or did
  not expect. An unknown terminal stays `404`, and an op the broker ran and failed stays `400`
  like the in-process path. Clients branch on the code, never on the message.
- **A killed terminal never strands its input writer (HS2-RA494E).** The PTY master is
  non-blocking: the writer thread waits for input room in `poll(2)` with a short local
  timeout and, once the child has exited or the terminal is gone, fails the in-progress and
  remaining queued input instead of waiting. This matters on Linux, where a kernel write
  blocked on a full input buffer is not woken when the child dies. The output drain shares
  the master and waits in `poll(2)` too, ending on EOF/EIO as before.
- Survival across server restarts via a **detached PTY broker process** (carried
  from HS1 `src/terminals/broker/`) — terminals aren't killed when the server
  recycles or is explicitly stopped. Detached hosting is the server default; ordinary
  `hotsheet serve --stop` preserves the project's terminals, while
  `hotsheet serve --stop --kill-all-terminals` deliberately clears them. The broker
  answers a protocol-level Ping/Pong health probe and exits
  cleanly (removing its socket) after a five-minute grace with no terminals and no
  connected clients; any activity resets the grace. A server that outlives that idle
  exit reconnects through one shared restart lock, launches a fresh broker when the
  socket is gone, and retries the connection before serving the next terminal request.
  For a push-capable AI terminal, the broker also retains its session-push launch details
  and resolved session id while its PTY lives. Startup reattachment restores the server's
  message adapter; the password stays on the machine-local broker protocol and is absent
  from HTTP terminal metadata (HS2-6WA2D9).
  The server's per-terminal status pollers (busy feed, session-exit release, and the shell
  AI exit watch, every 500 ms) and its attach/launch existence checks use the broker's
  `info` op, which returns the terminal's state without its scrollback. A `read`
  re-encodes the whole 256 KiB scrollback as a JSON number array, about 850 KB per call,
  and polling it kept an idle broker and server at roughly 30-50% CPU each (HS2-7RRAA8).
  A broker that predates `info` answers it as a bad request; the server's handle then
  falls back to `list`, which also carries no scrollback, so a long-lived older broker gets
  the same relief without a restart. MCP presence sweeps check lease pids with a direct
  `kill(pid, 0)` rather than spawning `kill -0`.
- **Broker build hand-off (HS2-H0WFJG).** A broker outlives the server that started it, so
  a server can find a live broker from another build. This happens when a development host
  starts the machine server first and the pinned production host then restarts it onto its
  snapshot (HS2-9AWEX5): the broker keeps running the development executable. On startup
  the server asks the live broker for its `identity` (pid, executable, compiled build
  revision, and hosted terminal count) and compares it with the broker it would launch
  itself. It differs when the executables are different files or both builds carry
  different revisions.
  - **Idle: handed off.** A broker from another build that hosts no terminals is asked to
    `retire_if_idle`. The broker decides in its serve loop, where the client count is
    exact. It retires only with no terminals and no client other than the requester, then
    stops accepting, exits, and removes its socket. The server then starts a broker from its
    own build.
  - **Live terminals: kept.** Live PTYs are never killed, restarted, or moved to another
    process; a broker hosting any is adopted unchanged. The server logs that it kept a
    broker from another build. After the user's last terminal closes, the ordinary idle
    exit ends that broker and the next terminal request starts one from the current build.
    The broker protocol's compatibility guarantee (unknown ops answer `bad request`, older
    fields default) keeps a newer server working with the older broker meanwhile.
  - **Unknown builds: adopted.** A broker that predates `identity`, or cannot name its
    executable, is adopted as before. An embedded broker without an idle lifetime never
    retires on request.
- **Dead bootstrap namespace (HS2-CY01TZ, macOS).** A process inherits its Mach bootstrap
  port from whatever launched it. A long-lived broker can outlive that context and keep a
  dead port; every terminal it spawns then inherits it, and FSEvents watchers, DNS, Keychain,
  user lookup (opendirectoryd), `pgrep`/`sysmond` and WindowServer (Chromium launch, screen
  capture) all fail with `MACH_SEND_INVALID_DEST`. That looks like sandbox, network or
  credential trouble. The broker therefore answers a `health` op with one cheap
  `bootstrap_look_up` of `com.apple.system.opendirectoryd.libinfo` (`live`, `dead`,
  `indeterminate`, or `unsupported` off macOS). Only `dead` (`MACH_SEND_INVALID_DEST`)
  changes behavior: the broker refuses to spawn a new terminal with an error naming the
  recovery (`hotsheet-cli serve --stop --kill-all-terminals`, then relaunch Hot Sheet from
  the Dock or Finder), while reattaching to a live terminal still works. The server logs the
  same warning when it adopts or spawns a dead broker, and when its own namespace is dead
  before spawning one. A broker that predates `health` is treated as unknown.
- **Host health from a launched terminal (HS2-V0WMCD).** Run `hotsheet-cli doctor host`
  in the affected terminal. It prints one JSON line with the process's `bootstrap` state,
  the existing `broker` health reply, a real `fsevents` wake on a synthetic temporary file,
  and `dns` resolution of `example.com`. The event, broker and resolver probes have a shared
  four-second deadline. A timeout means the observation did not arrive by the deadline.
  A broker that predates `health` reports `unsupported_health`, and a missing broker reports
  `no_socket`. Off macOS the Mach and FSEvents observations report `unsupported`. The command
  can run without a readable ticket store, and it leaves the broker and worklist intact.
  The report contains service states and Mach lookup codes, without paths, addresses or credentials.
- **Desktop-session launch relay (HS2-HYF56Y, macOS).** A dead namespace cannot be repaired
  from inside it: `launchctl asuser` and `launchctl print gui/<uid>` both fail with `141:
Reentrancy avoided`. So launchd itself runs a small relay in the per-user GUI (Aqua)
  domain, and that relay starts brokers.
  - **Installing it.** `hotsheet-cli terminal-relay install [--server <hotsheet-server>]` is
    the headless path. It requires the resolved server to be an executable regular file before
    changing the agent (HS2-R65SE1). It writes `~/Library/LaunchAgents/com.smalltale.hotsheet2.terminal-relay.plist`
    using a unique temporary file in the same directory for each publication (HS2-8MQBKZ).
    It loads the published definition with `launchctl bootstrap gui/<uid>`. The agent runs `hotsheet-server
--terminal-launch-relay <socket>` with `LimitLoadToSessionType=Aqua`, `RunAtLoad`,
    `KeepAlive`, `AbandonProcessGroup` and `ProcessType=Interactive`, and logs to
    `<home>/logs/terminal-relay.log`. A machine home other than `~/.hotsheet2` gets a label
    suffixed with a hash of that home, so a development or test home never replaces the
    real agent.
  - **Desktop startup deadline (HS2-WN437Z).** The app waits up to ten seconds for its
    bundled CLI to finish installation. If it times out, the app stops the installer's
    process group, including helpers it spawned in that group, then starts the local
    bridge. The LaunchAgent runs in its own launchd-managed process group.
  - **Idempotent install.** If the current definition is loaded and its relay answers,
    install changes nothing. For a changed definition, such as a moved binary, install stages the
    replacement before unloading the existing agent. A staging failure leaves the loaded agent
    and its plist intact (HS2-89P9BA). After unloading, install publishes the staged definition
    and loads it. If publication fails and the previous definition is still present and unchanged,
    install tries to load that definition and returns the original publication error (HS2-ECR42J).
    If launchctl refuses a published replacement, install restores the previous plist and
    tries to reload it when the rejected definition is still current and no service is loaded.
    The original bootstrap refusal is still reported. Installs and uninstalls of one label
    share a nonblocking lock under the machine home. Other labels can proceed independently
    (HS2-48BEA6).
    If the definition is loaded but its relay is silent, install runs
    `kickstart -k`.
  - **Desktop session required.** Install refuses unless this process's namespace is live
    and `launchctl managername` reports `Aqua`. In that case it writes nothing and names the
    next step: log in to the desktop and run the same command from Terminal, or open the
    desktop app.
  - **Status and removal.** `status [--json]` reports the plist (present, current),
    whether the agent is loaded, and the relay's `hello`. An existing plist whose contents
    are unreadable or malformed reports present and noncurrent (HS2-RC0FMM). `uninstall` boots
    the agent out and removes its plist.
  - **Desktop app.** On macOS, the desktop app runs the bundled CLI's `terminal-relay
install --server <bundled hotsheet-server>` before it starts the local bridge. The
    install is bounded to 10 seconds and never blocks startup.
  - **Relay socket and protocol.** The relay owns
    `/tmp/hotsheet2-brokers-<uid>/relay-<home-hash>.sock`, using the broker sockets'
    private 0700 directory, exclusive owner lock, and stale-socket recovery. It answers only
    peers with its own effective uid. The protocol is line JSON:
    - `hello` returns the relay pid, the broker executable it launches, and its own
      bootstrap health.
    - `launch` takes `{socket, project, journal_home, cwd, env}` and returns the broker pid.
    - `outcome` (HS2-97MJXR) takes `{pid}` and returns how a broker this relay launched
      ended: `running`, `exited` with its `code` or `signal`, or `unknown` (not launched by
      this relay, forgotten, or its wait failed). The relay keeps the most recent 64
      launches and fills each one in when it reaps the broker. A query whose broker is still
      `running` waits up to 500 ms for the reaper. The query is additive and the protocol
      version stays 1, because `launch` refuses any other version and a bump would send older
      servers to the direct spawn. A relay that predates the query answers `err` (bad
      request), and the server treats that as `unknown`. The query reveals only the exit
      status of this same user's processes that the relay itself started.
  - **What the relay launches.** It only ever launches its own broker executable, chosen
    the way the server chooses one: the sibling `hotsheet-terminal-broker`, else the server
    in `--terminal-broker-process` mode. That adds no capability beyond the same-user broker
    sockets. The broker gets the server's environment, so terminals keep the user's `PATH`.
    `XPC_*` launchd job variables are replaced with the relay's own: a dead-namespace
    process carries `XPC_NULL_BOOTSTRAP`, and libxpc would make the relayed broker discard
    its healthy port at startup. Each broker runs in its own session (`setsid`). The relay
    reaps it and journals it under supervisor `hotsheet-terminal-relay`, so stopping,
    upgrading or uninstalling the relay never ends running brokers.
  - **Server side.** On macOS the server asks the relay before every broker spawn. It
    authenticates the socket first: the directory is owned with mode 0700, the socket is
    owned, and `getpeereid` returns this uid. It uses the relay only when the relay's broker
    executable is the server's own. Otherwise a development server would silently get the
    installed broker build. A relayed broker is not the server's child, so the existing
    bounded readiness wait reports its state with a signal-0 probe. Once that PID is gone,
    the server asks the relay for its `outcome` once and keeps the answer (HS2-97MJXR).
    A relay that still reports the broker as running after its settle wait has not recorded
    the reap yet; the server treats that as still settling and asks again at the next probe,
    within the same readiness ceiling (HS2-V32W0E).
  - **Fallback.** If the relay is absent, stale, untrusted, unresponsive, refusing, or
    mismatched, the server spawns directly as before. It logs a warning naming the reason
    and `hotsheet-cli terminal-relay install`: once per process for an absent relay in a
    live namespace, and every time otherwise. Detached survival, owned socket identity, and
    `serve --stop --kill-all-terminals` recovery are unchanged. Linux and Windows have no
    bootstrap namespaces and never ask a relay; there `terminal-relay` reports that no relay
    is needed.
- **Compact broker byte payloads (HS2-9R751Y).** Byte payloads (attach scrollback and
  output frames, attach input, `read` scrollback) decode from either a legacy JSON number
  array or a base64 string (`hotsheet_terminals::WireBytes`), so mixed versions always
  interoperate. Encoding is negotiated per connection:
  - The server's `attach` and `read` requests carry `"bytes": "base64"`. A current broker
    then answers in base64. A broker that predates the field ignores it and keeps sending
    arrays, and a request without the field (an older server) gets arrays.
  - Attach input goes to the broker as base64 only after that connection has streamed a
    base64 payload, so an older broker never receives a string it cannot parse.
  - The request/response `input` op stays an array, since keystrokes are small.
  - A 256 KiB replay frame shrinks from about 934 KB to about 350 KB on the wire. Its parse
    through the tagged frame enum drops from about 38 ms to about 4 ms (debug build,
    `wire_bytes_replay_cost`).
    New broker sockets use `/tmp/hotsheet2-brokers-<effective-uid>/<home-project-hash>.sock`:
    the short path stays within Unix socket address limits even when `HOTSHEET_HOME` is
    under macOS's long temporary-directory root. The private directory is owned by the
    effective user with mode 0700; sockets and persistent ownership-lock files use 0600.
    The key includes the canonical configured home and project, so separate homes do not
    share terminal brokers. Indexes, instance registrations, settings, and other state
    remain under the configured home. An owned legacy socket is adopted under a shared
    namespace-selection lock and pinned by its persistent ownership-lock inode, even
    after idle socket cleanup. Retained and fresh server handles therefore reuse the
    same legacy address across exits/restarts; failed health probes never select a
    second namespace. This preserves terminals across upgrades. Symlink/shared directories and
    non-socket stale paths are rejected with a diagnostic; exclusive no-follow locks
    serialize detached ownership, and shutdown removes only the socket inode it bound.
    Connect probes themselves have a 500 ms deadline, separate from the Ping read/write
    deadlines (HS2-YDD60V). A full macOS accept backlog can report connection refusal;
    the held broker lock keeps that case uncertain, so startup does not spawn a replacement.
    A transient `WouldBlock` while probing an old socket is retried briefly; cleanup
    requires a free owner lock plus connection refusal or disappearance and never removes
    a socket whose liveness is uncertain.
    Lock files remain in place while a namespace is in use; they hold no durable
    application data and the operating system releases their lock on process exit.
    Stale namespaces are pruned safely (HS2-RHJ221): a prune takes the namespace-selection
    lock and then the ownership lock, both non-blocking, so contention means a live
    selection or owner and keeps the namespace. With both held it confirms the socket is
    gone or refuses connections, then unlinks the socket and each lock only while holding
    that exact inode. Every locker re-checks after `flock` that its inode is still the one
    at the path and relocks otherwise, so a process that waited on a pruned inode never
    shares ownership with one that locked the fresh file. Each detached broker sweeps the
    directory once at startup, in the background, for namespaces untouched for 24 hours;
    `hotsheet-cli terminal-brokers prune [--min-age-hours <n>] [--json]` runs the same
    sweep headlessly, and test fixtures prune their isolated homes' namespaces on teardown.
    If initial broker readiness exhausts its existing probe window, its diagnostic names
    the spawned PID, observed exit status or still-running state, and last probe error
    kind/numeric OS error (HS2-C8J6WS). Direct launches capture the broker's startup
    stderr in a private temporary file and include at most 4 KiB in the local startup
    error if the child exits (HS2-8GVYHQ). The broker disconnects that file once it
    binds, and the server removes it after an ordinary attempt. Each fallible broker
    startup call (socket directory, ownership lock, stale-socket inspect/probe/remove,
    listener bind, socket permissions, test owner PID, stderr detach) labels its
    error with the operation name and keeps the error kind. The dedicated binary
    prints `Error: <operation> failed: <message> (os error N)` instead of a bare OS
    error (HS2-PY4GH2). Lock contention stays the typed exit described below.
    An abrupt server kill
    can leave a private 0600 capture file in the per-user broker socket directory;
    inspect and remove it locally during crash recovery. Commands,
    environments, and this diagnostic are not sent to telemetry. A healthy Pong still
    succeeds even if this launch's contender exited; startup preserves ownership.
    The readiness window follows the spawned broker (HS2-KCM23W), at server startup and when
    a request restarts an idle broker: every start gets the 2 s grace window (40 probes,
    50 ms apart). A still-running process can be waited on up to a 30 s ceiling,
    because the first launch of a newly installed or copied
    executable on macOS can wait more than 3.5 s in the host's assessment queue
    (HS2-04D6DW). For request restarts, a confirmed held lock keeps the same ceiling
    available after an ordinary exit or a typed ownership-contention exit. The
    async restart can adopt that owner if it binds and reports the observed lock on
    failure (HS2-2ETGGC). A relayed broker's process state is read with a signal-0
    probe. The failure text also names the elapsed wait.
    During synchronous server startup, a confirmed held owner lock lets the server
    adopt a delayed healthy broker within that same ceiling (HS2-2ETGGC). If the
    dedicated or self-hosted contender exits specifically after losing the ownership
    lock, the next missing or refused socket with a free lock permits one successor
    under the original deadline. With a relayed contender, recovery requires an
    observed held-to-free transition and process exit. Other child exits with a free
    absent socket still fail promptly. Starting or adopting a successor preserves
    the existing socket namespace and the old owner's cleanup rights. A request
    restart applies the same rule (HS2-V8M8YB): a typed ownership-contention exit, or an
    untyped relayed exit after an observed held lock, followed by a free lock and an absent
    socket starts exactly one successor inside the original ceiling. This covers a request
    that restarts a broker while the previous one is still finishing its idle exit.
    Relayed exits are typed by the relay's `outcome` reply (HS2-97MJXR), at server startup
    and on a request restart. A reported exit 86 is the same ownership contention a direct
    child reports, so a short-lived holder that released the lock before the first probe
    still gets one successor. Any other reported status is an ordinary exit that an
    observed hold never recovers. Without a typed answer the exit is untyped: an older
    relay, no relay, no record, or a timeout. An untyped exit with no observed hold stays a
    prompt failure, and the next request starts a fresh broker. The query runs once per
    contender, after its PID is gone, and is bounded by a 2 s round trip. The one-successor
    cap, the original ceiling, launchd and detached PTY lifetimes (the relay still only
    reaps), and invalid-lock fail-closed behavior are unchanged. HS2-THXDWN owns real
    launchd and packaged-desktop verification.
- Environment scrubbing (drop tool-marker vars like `TSX_*`/`npm_*`, plus the host's `HOT_SHEET_*` build pins, that leak into
  child shells — HS1 §22.13.1). Every launched process also drops the inherited
  repository-locating git variables (`GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, …;
  HS2-J79CZF): PTY shells through `scrub_env`, and AI tools, configured commands, the
  terminal broker, external apps, and `hotsheet-cli launch` through
  `hotsheet_ticketing::git::launch`. A server started from a git hook therefore
  never hands the hook's repository to an agent or shell working in a checkout
  ([`02` §2.12.1](02-ticket-storage.md)).
- **No fork of a multi-threaded host (HS2-E5B0K0).** The standard library starts a
  child with `fork` + `exec` instead of `posix_spawn` in these cases:
  - a bare program name under a changed `PATH`;
  - a relative path under a changed working directory;
  - a `pre_exec` hook.

  On macOS such a forked child can abort before `exec` and read as killed
  (HS2-H1EK8R). A launch whose environment may set `PATH`, or whose program may be
  relative while it sets a working directory, therefore starts through
  `git::launch_resolved`. That covers AI sessions and probes, configured commands,
  catalog probes and validation steps. `launch_resolved` resolves the program with
  `execvp` semantics for the child's own `PATH` and directory.

  A source-scan policy test lists every remaining fork trigger with a reason.
  PTY sessions need a controlling terminal and must fork.

  On macOS the journal's detached launches are a `posix_spawn` with attributes
  (HS2-Y4VDBK). They cover the Job monitor, code review, the repository browser, the
  terminal broker and the terminal launch relay:
  - `POSIX_SPAWN_CLOEXEC_DEFAULT` closes every descriptor except the null standard
    streams;
  - `POSIX_SPAWN_SETPGROUP` gives the child its own process group (the Job monitor);
  - `POSIX_SPAWN_SETSID` gives it its own session (the relay's broker).

  This launch reads the command through its public getters, so a launch that must not
  inherit the environment states it with `replace_environment` instead of
  `env_clear`. Linux and Windows keep the standard-library path with its `pre_exec`
  hooks.

- **Server-arbitrated PTY sizing.** A PTY has exactly one size, but many viewers
  (across devices) attach at once and want different sizes. The **server is the
  sole arbiter** of the size: viewers send _size claims_, the server picks the size
  by a focus-follows policy with leases + hysteresis, and broadcasts the result.
  Full design: [06-clients.md](06-clients.md) §6.7. (This replaces HS1's ad-hoc
  "largest-or-last-writer" consensus, which never worked for remotes.)

**Initializing a tool** in a terminal = the plugin's `setup` composed from host
helpers: write the tool's MCP config (so `hotsheet_*` is available), write its
instruction file + skills, install its permission bridge if opted in, and resolve
its `[launch]` command. `[launch]` is explicitly separate from `[drive]`: the former
starts the interactive REPL, while the latter may start a headless protocol such as
Codex app-server or Claude stream-json. `POST /terminals` with `connect:<tool>` and no
`command` runs setup, safely resolves `[launch].program`, injects the server permission
route, and spawns it in the PTY. Launching then spawns that command in a PTY. `GET /terminals`
reports such a terminal as `kind: "ai"` with `tool: "<tool>"` (from its immutable `<tool>-<id>`
session worker id; an explicit `command` that also connects a tool reports no `tool`), which clients
use to name AI tabs after the provider (HS2-HZK0NK). This is exactly
the ticket's "initializing AI tools in terminals including setting up MCP and
similar connections."

That setup runs in the registered checkout that contains the terminal's `cwd`, against
that checkout's linked Git ticket store (or the serving store when it links none), and
the HS1 launch-safety check looks at that checkout (HS2-MBDKWQ). A drawer AI terminal
opened in another checkout therefore starts with that checkout's MCP, instruction and
hook configuration, as an orchestrator-started session does, which runs the same setup
before it launches ([26](26-orchestration-projects.md) §26.16, HS2-WEFJV8). Without a
`cwd` in a registered checkout, the setup runs in the store the server serves, as
before.

A plugin may also declare **`[session_push]`** (`mechanism`, `port_args`, `password_env`) so the
host can message the interactive session its `[launch]` started (HS2-PEJ962). The launch then
appends the port wiring and exports a per-session random password; the connection advertises the
`message` action and `POST /connections/{id}/message` delivers a prompt (with an optional banner)
or a tool UI command through that mechanism's adapter. OpenCode's v1 manifest declares
`opencode-http`; HS2-W42KWS selects a supervised `opencode-v2-http` launch for v2, where prompt
push is supported and TUI commands are explicitly unavailable. A tool with no section
(Antigravity) reports the capability as unsupported. Details and the OpenCode
protocol are in [13](13-drive-transport-interface.md) §13.12.

`[launch] prompt_args` (HS2-2DPGDY) says how the interactive launch takes a first
prompt, with `{prompt}` substituted, for example `["{prompt}"]`. The host uses it
only for an orchestrator-started session's role prompt, so a tool without session
push still receives its role; `POST /terminals` carries the prompt as
`initial_prompt` and the role as `session_role`, which also puts
`HOTSHEET_SESSION_ROLE` and `HOTSHEET_ROLE_SKILL` in the tool's environment.
Antigravity declares `["-i", "{prompt}"]` (`agy --prompt-interactive`, verified on agy
1.5.10, HS2-KK3CCE), so its orchestrated sessions report `at_launch`
([26](26-orchestration-projects.md) §26.16).

A spawn-transport `[drive]` may name **`error_line`** (HS2-86MK1Y): the prefix of the one
typed JSON line the tool writes on stderr when a turn fails (Antigravity: `"AGY_ERROR: "`). The
spawn drive then keeps a bounded 64 KiB stderr tail, still passed through to the host's stderr,
and reads only that line's typed members (`status`, an HTTP or gRPC code, `retryable`,
`short_error`). A limit becomes the failed turn's `error_type` (`rate_limit` or
`usage_limit_exceeded`), never a search of its text.

It may also name **`usage_query_args`** (HS2-JM0GVB): arguments that make the drive's
`program` print its usage report as JSON without an agent turn or quota spend (Antigravity:
`["-p", "/usage", "--output-format", "json"]`, which answers
`command.data.groups[].buckets[]`). When a driven turn fails on a typed usage limit, the host
runs it once in the background, under the same `model_catalog_identity` check as the model
catalog, and only when AI-tool probes are enabled (`HOTSHEET_AI_TOOL_PROBES`). It reads each
bucket's typed `remaining_fraction` and `reset_time`, never names or descriptions; the latest
reset of a spent bucket still ahead becomes the limit's reset time. Nothing polls it.

It may also name **`auth_status_args`** (HS2-S1FEYY): arguments that make the drive's `program`
say whether it is signed in through its exit status alone (Claude: `["auth", "status"]`, Codex:
`["login", "status"]`; 0 is signed in, 1 signed out). Capability detection runs it once per
detection beside the version probe, bounded like every probe, in a fresh empty directory, and
only while AI-tool probes are enabled. The host never reads its output, so no account name or
credential is read or reported; the machine reports only `signed_in` (true, false, or absent when
unknown) in its capacity snapshot's `capabilities.ai_tools[]` ([26](26-orchestration-projects.md)
§26.10), which the Systems screen shows (docs/06 §6.13). A tool reported signed out is not
placed on that machine (HS2-ZRPZJJ); an absent state is still tried. OpenCode and Antigravity
declare none.

It may also name **`structured_call_args`** (HS2-17NWC1): arguments for one bounded call of the
drive's `program` that answers a single JSON object, with no tools, MCP servers, hooks, slash
commands, or saved session, on the tool's own small model. An argument that is exactly `{prompt}`,
`{schema}`, or `{system_prompt}` is replaced by that value; nothing else is substituted. The reply
is the object itself, or an envelope carrying it as `structured_output` or as `result` text. The
announcer's AI importance score and wording ([15](15-activity-narration-interface.md) §15.6.1) run
the first detected plugin declaring it, so the host never picks a tool by id. Claude declares it
(`claude -p {prompt} --model claude-haiku-5-5 --output-format json --json-schema {schema} …`);
the other built-in tools declare none.

A plugin may also declare **`[capacity]`** (HS2-AHG7HW): which limit signals the host can observe
from the tool. It is data only and selects no parser. Each of `rate_limit_errors`,
`usage_limit_errors`, `reset_times`, `usage_events` and `cost` is `"reported"` or `"unknown"`, and
an omitted key or section is `unknown`. No value means that a limit never happens, so a tool that
cannot report a limit is never assumed to be available. The loader refuses an unknown key or value,
`reset_times` without a reported limit error, and `cost` without reported `usage_events`. Claude
and Codex declare all five (Codex's request-rate limits since HS2-2BAVAM); OpenCode rate and usage
limit errors (HS2-MJZ2QV) and `usage_events`; Antigravity rate and usage limit errors (HS2-86MK1Y) and reset times (from
`usage_query_args`, HS2-JM0GVB). Orchestration reads the declaration when it judges tool capacity
([26](26-orchestration-projects.md) §26.11). A plugin changes its declaration in the same change
that adds or removes the detection it describes.

The optional **`native_auth_profile`** field names the local profile directory context a
bundled plugin supports (HS2-6HQ3TJ). Codex and Claude declare their existing context names.
The host resolves the exact plugin ID and asks the built-in capability for the effective
default before registering a named profile. It uses bundled declarations for local profile
selection. An explicit terminal launch can choose that registered profile (HS2-62M866),
while the observation source must establish the profile's actual native context before attributing
readings. See [the headless profile commands](04-core-server-cli.md#44-the-cli-hotsheet-cli).

The optional **`[provider_usage]`** declaration selects a read-only subscription observation
source (HS2-81BSTR). `subscription = "codex_app_server"` requires an App Server drive and
uses the current profile's authenticated `account/rateLimits/read` snapshot and sparse
`account/rateLimits/updated` notifications. `subscription = "antigravity_usage"` requires
the typed `usage_query_args` and reads the compatible quota buckets once.
`subscription = "session_status_line"` needs no drive: the host reads nothing itself, and a
bound session's status-line reports (HS2-B93V1H) supply the windows as a session-scoped
reading (HS2-6Q98HJ) or an explicitly verified named-profile observation (HS2-62M866,
[host health](host-health.md)). Claude Code declares it. Undeclared tools
report unsupported subscription observations. These readings leave scheduling, limit
signals, and recovery decisions in `[capacity]`.

The RPC reader stamps the Codex subscription reply and its sparse notifications
on receipt. A caller that resumes later still compares the observations in
their received order (HS2-ZDX4WA).

The native default credential context is reported under the local `default` binding.
Unavailable credential contexts never inherit this reading. The source retains bounded
bucket identifiers, observed percentages, window durations and resets, and native credit
amounts or a reset-credit count. It preserves independently missing or aged observations.
Provider account identity, credentials, raw errors, labels and payloads do not cross the
binding. The host honors `HOTSHEET_AI_TOOL_PROBES=off`. See the cached headless read in
[Host health](host-health.md#provider-allowances).

[Codex App Server allowance API](https://learn.chatgpt.com/docs/app-server#6-rate-limits-chatgpt)

The Codex App Server source also reads account-wide token activity with `account/usage/read`
(HS2-R9N7D0). The App Server determines support when its account read omits account details.
API-key, Bedrock and older App Servers without this method report
unsupported. Scope changes discard measurements from the earlier binding. The host snapshot
keeps provider totals separate from a conversation's context.

[Codex App Server token activity](https://learn.chatgpt.com/docs/app-server#7-token-usage-chatgpt)

Use `hotsheet-cli terminal message <terminal-id> --text "Your message"` against the local
server to message a capable session (HS2-NN6EXP). It uses the authenticated
`POST /connections/{id}/message` operation and reports unavailable or unreachable sessions.
`hotsheet-cli terminal feedback-primary <terminal-id> [--clear]` chooses or clears the project's
feedback-primary session through the same route the terminal menus use (HS2-H3S7YQ).
The terminal drawer's Message AI Session button and browser-native prompt were removed after
UX review (HS2-JVSFES); CLI messaging, Drive-to-session routing, and the transport remain available.

## 5.5 Drive / trigger (send a command to a target connection)

> **Status: first slices built (HS2-106/107/108/110).** `crates/hotsheet-aitools` — the
> `Drive` trait; the **`AppServerDrive`** (Codex, **persistent** app-server daemon — a
> `turn/start` on a resumed thread, not a fresh process); the spawn-per-run `SpawnDrive`
> (agy, `codex exec` fallback) over an injected `ProcessSpawner`; the `ConnectionRegistry`
> (§5.6); and `host::trigger` which builds a `Drive` from a plugin's manifest `[drive]`
> and registers a `Connection` — all fake-tested (`docs/13` §13.7). **Drivability is the
> integration priority** (see the current-tool matrix, `docs/13` §13.0). **Still to
> build:** the live Codex daemon connection, the Claude channel drive + async `TurnEvent`
> stream (HS2-9), the ACP drive (OpenCode), the permission bridge (§5.7), and the real
> CLI/server trigger injecting `SystemSpawner`.
>
> **`hotsheet-cli trigger` launch safety is baked in (HS2-117).** A bare `trigger <tool>`
> is safe by default: it prepends a `hotsheet` → `hotsheet-cli` shim (+ the CLI's own dir)
> to the launched tool's PATH so a bare `hotsheet` can't hit an HS1 launcher; refuses to
> run in a project that still holds a live HS1 store unless the selected HS2 store has a
> schema-valid durable import receipt whose canonical `sourceProject` matches that checkout;
> fails closed for any absent, malformed, relative-path, or unrelated receipt; refuses
> when the tool isn't set up; and defaults `--mcp-config` to the tool's project config
> so it reaches **only** the Hot Sheet shim (Claude via `--strict-mcp-config`). `setup`
> now writes an
> **absolute** `hotsheet-mcp` path so the config works without the shim. Codex reads its
> MCP servers from `$CODEX_HOME`, so `trigger` **auto-builds a throwaway MCP-free
> `CODEX_HOME`** for it (HS2-YRDQNX) — a copy of `auth.json` plus a `config.toml` whose
> only server is the Hot Sheet shim — so a bare `trigger codex` can't reach the user's
> global MCP servers. For a linked git-backed ticket store, that isolated config grants
> workspace-write access to the canonical store path and its exact Git metadata directories;
> Codex otherwise protects `.git` even inside a writable root. The checkout remains the
> thread's working directory, and other filesystem paths stay sandboxed. The isolated
> Hot Sheet MCP entry approves its own store-scoped tools so a `never` approval-policy
> chat can query and create tickets; no other MCP server is loaded. An explicit
> `--env CODEX_HOME=…` overrides the isolated home. See
> `crates/hotsheet-aitools/src/launch_safety.rs` and `docs/04` §4.4.
>
> **`hotsheet-cli work` is the headless loop (HS2-118)** built on this: it drives one
> safe turn at a time — each turn takes the top eligible Up Next ticket under the shared milestone focus — until the queue drains,
> a `--max` cap, or a thrash stall (`--max-stall` turns with no queue change). It's the
> north-star bootstrap step (HS2 driving its own dev). Cross-turn session resume (one
> persistent instance rather than a fresh process per turn) is **HS2-3C1XK3**.

> **Direction confirmed (maintainer, 2026-08-19, HS2-41):** there is **no single
> transport all tools share** — but there is **one interface with optional
> capabilities that each tool conforms to as applicable** (absence = not supported,
> §5.3). Different tools implement different subsets. **Designing this interface is
> an early priority** — investigate it sooner rather than later, since it's the seam
> every tool and the whole test harness hang off (design ticket: HS2-67).

A **drive transport** is how the app steers a running tool. HS1 has four; HS2
models them as implementations of one `Drive` trait so a fifth is additive:

- **Persistent channel** (Claude): a long-lived MCP channel; a trigger injects a
  `<channel>` event into the running session ("run the worklist"). Permissions and
  busy flow back over the same channel.
- **Spawn-per-run** (Codex `exec`, Antigravity `agy --print`): each trigger spawns
  a one-shot process; done = process exit. The manifest's `content` says where the
  prompt goes: `arg` appends it as the last positional word, `stdin` pipes it, and
  `flag` attaches it to the last declared `args` word as one `<flag>=<prompt>` word
  written after the resume, model and effort flags. Antigravity uses `flag` because
  agy 1.5.10's `--print` takes the next word as its prompt, so `--print` followed by
  `--model` read the flag as the prompt and exited 2 (HS2-EX0RKJ). A spawn tool may
  also declare `output`, a structured stdout protocol the host reads instead of
  inheriting the child's stdout. Antigravity declares `step-stream-json` and passes
  `--output-format stream-json`. Each `agent_response` step's `text_delta` streams as
  reply output, and the `conversation_id` its events carry becomes the turn's session
  id, which the next turn resumes with `--conversation` (HS2-93YCV5, HS2-WXM1WD). A Stop
  reaches a turn blocked on a quiet tool's stdout through the turn control's waker.
- **App-server / daemon** (Codex app-server): a long-lived backing service driven
  over JSON-RPC.
- **ACP** (OpenCode, Goose, Kiro): the Agent Client Protocol —
  `session/prompt` = trigger, `session/update` = busy, `stopReason` = done,
  `session/request_permission` = the permission overlay.

`Drive::run(target, content)` sends a command/prompt to a **target connection**
(the ticket's "triggering commands to a target connection"). `target` selects
_which_ connection when several exist (e.g. a git-worktree worker's channel vs the
main one). `run` may be sync (spawn) or async (POST to a running session) — both
allowed by the trait.

**Optional drive sub-capabilities** (a tool implements only what it supports —
absence = not supported): `interrupt`, `reset`, `prestart` (a daemon warm-up),
`isBusy`, and a long-lived **backing service** (Codex's app-server; Claude's channel
arguably). The host calls `drive.interrupt?()` etc. as no-ops for tools that don't
have them, so a new tool declares its subset and nothing branches on the tool id.
The v1 tools exercise two shapes: **Claude** (persistent channel) and **Codex**
(spawn / app-server) — enough to prove the interface isn't Claude-shaped. Getting
this trait boundary right early (HS2-67) is what lets a third tool be nearly
declarative.

### Runtime-loaded drives (HS2-8Q4K4S)

Tool-specific drive behavior leaves the host for runtime-loaded `ai_drive` plugins
(maintainer, 2026-11-27, HS2-FR0PAE; protocol in [38](38-plugin-protocol.md) §38.9).

Decision per piece of `hotsheet-aitools`. A piece stays in the host when it is a generic
shape that manifest-only plugins select by declaration, or shared machinery the docs/38
§38.12 list keeps in core. A piece moves when only one tool speaks it.

| Piece                                                                                                                      | Decision | Why                                                                                                                                             |
| -------------------------------------------------------------------------------------------------------------------------- | -------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| `drive.rs` types, `registry.rs`, `host.rs`, the `live.rs` pump and busy heartbeats                                         | Stays    | The host-side interface every drive, in process or plugin, reports through.                                                                     |
| `spawn.rs` (spawn per turn)                                                                                                | Stays    | A generic shape fully described by manifest data (`program`, `args`, `content`, `resume_flag`, `error_line`).                                   |
| `acp.rs` (Agent Client Protocol)                                                                                           | Stays    | An open protocol several vendors speak (OpenCode, Goose, Kiro); a new ACP tool stays declarative.                                               |
| Permission bridge, vault, patterns and suggestions                                                                         | Stays    | Shared machinery (§5.7); plugins ask the host, never keep decisions.                                                                            |
| `procio`, `system`, `ports`, `launched_env`, `CommandModelCatalog`, `provider_usage`, `usage_resets`, `structured_failure` | Stays    | Tool-neutral process, metrics and failure helpers.                                                                                              |
| `claude.rs`, `claude_status_line.rs`, `claude_transcript_usage.rs`                                                         | Moved    | Claude's stream-json channel and its private files.                                                                                             |
| `codex.rs`, `codex/`, `codex_rollout_watch.rs`, `appserver.rs`, the Codex home in `launch_safety`                          | Moved    | Only Codex speaks the app-server thread/turn protocol, so `AppServerDrive` is Codex's drive, not a generic shape.                               |
| `session_push/{claude,codex,opencode*}`, `anthropic_billing`, `openai_billing`                                             | Moved    | Tool- or provider-specific clients. Session push is reached through the host registry (HS2-1EWG1G); billing still runs in process (HS2-RR7J5R). |

**Built (stage 1).** The `ai_drive` contract, `hotsheet_aitools::ai_drive_plugin`, and
the first-party `hs-ai-drive` executable:

- **Plugin side.** `AiDriveHandler` serves `ai_drive.Info`, `ai_drive.Run` and
  `ai_drive.Interrupt` with the same drive code the host runs in process.
- **Host side.** `run_plugin_trigger` runs a live trigger through the plugin supervisor.
  It returns the same `TurnDone` and the same `LiveError` text and `io::ErrorKind`, and
  streams the same events. It keeps the connection registry effects, busy heartbeats,
  activity mapping and Stop behavior of `run_trigger_controlled`.
- **Environment.** The plugin process starts with the supervisor's cleared environment.
  `Run` therefore carries the environment a host-launched tool would inherit, minus the
  repository and build-pin variables every launch removes. An explicit pair replaces an
  inherited variable of the same name. The plugin removes its own `HOTSHEET_PLUGIN_*`
  variables, so the tool's environment is unchanged.

**Built (stage 2, HS2-FDNC72): Claude route activation and packaging.**

- **Package.** `hs-ai-drive` ships as the first-party package `ai-drive`, a manifest
  (`crates/hotsheet-ai-drive/bundled/ai-drive/manifest.toml`, capability `ai_drive`,
  `.exe` targets for both Windows architectures) beside its executable. It is staged at
  `share/hotsheet2/ai-drives/ai-drive/` in a headless prefix (`scripts/stage-headless.mjs`,
  the release headless archive) and at `Resources/ai-drives/ai-drive/` in the desktop app.
  The macOS bridge passes `HOTSHEET_DESKTOP_AI_DRIVES` the way it passes ticket sources.
- **Consent.** The package is discovered but grants nothing. A turn uses it only while
  its directory matches a machine approval: the same digest approval as the packaged
  ticket sources (docs/38 §38.7). Approve it headlessly with
  `hotsheet-cli plugin install <prefix>/share/hotsheet2/ai-drives/ai-drive`, or over the
  server's `POST /plugins/ai-drive/trust`. `GET /plugins` lists it as packaged first-party.
- **Routing.** `SafeTrigger` sends a turn through the package (`AiDriveRoute`) only when
  all of these hold:
  - the tool declares the `claude-channel` transport;
  - the package's manifest and executable are in place;
  - its bytes match the approval at that moment.

  Every other turn keeps the native in-process drive, and a debug diagnostic says why.
  If an approved plugin cannot answer `Info`, nothing has launched yet, so the turn runs
  natively after a warning. A turn is never started twice. The tool always runs once.

- **Supervisors.**
  - The CLI's `trigger`, `work` and sync-AI asks use a supervisor of their own command,
    stopped when the trigger drops.
  - The server uses its lifetime supervisor, shared with the ticket sources (HS2-2RZVFF).
    That covers chat turns, the distributed work loop, sync repair asks and private turns.
    `stop_code_plugins` stops it on shutdown.
- **Journal context.** `journal_home` and the process purposes travel in `Run`, so tools
  the plugin starts are journaled as they are in process.
- **No user-visible change.** Launches, permission prompts (the Claude permission hook),
  usage metrics and feedback flows see the same events and outcome.

**Built (stage 3, HS2-MP8ZRQ): Codex app-server and the permission round trip.**

- **Routing.** `app-server` joins `claude-channel` among the routed transports, with the
  same admission and native fallback as stage 2. ACP and spawn stay native: they are
  generic host transports (table above).
- **Approvals.** The host keeps the shared permission bridge and vault (§5.7):
  - `Run` says whether the host has a bridge for the turn, and how long it waits for a
    person.
  - The plugin gives the turn a bridge of its own with no rules, so the Codex and ACP
    drive code blocks on each approval exactly as in process. Its pending hook streams a
    `permission_request` (tool, action, agent). Its removed hook (the tool stopped
    waiting) streams `permission_withdrawn`.
  - The host asks its own bridge on a separate thread for each request. It scopes the
    request to its own permission project and connection; a plugin never chooses them.
    Remembered rules, a person's answer over `POST /permissions/{id}`, a host cancel or
    the host's timeout decide, and the decision goes back with
    `AnswerPermission{connection_id, request_id, decision}`. The plugin applies it once.
    Its own wait is a safety net 60 s longer than the host's.
  - A request may arrive before `started`. When the turn ends or the plugin is lost,
    every request still open is withdrawn, so no prompt is left behind.
  - Without a bridge (a bare headless run) the plugin declines every approval itself, as
    in process (HS2-0G1FP6).
- **Shared daemon** (`--shared-daemon`, HS2-B7C66H). The plugin runs
  `codex app-server daemon start` and attaches over `UdsWsTransport`. The daemon start
  gets exactly the environment a host launch would (the host-inherited variables plus
  `CODEX_HOME`), never the plugin's cleared one. It is journaled under the host's machine
  home (`LiveTrigger.plugin_launch`).
- **Isolated `CODEX_HOME`.** The host's launch safety (`SafeTrigger`) still builds the
  isolated home, and it reaches the plugin as `CODEX_HOME` in the `Run` environment, so
  the isolation is unchanged. Moving the Codex parts of `launch_safety` into the plugin
  crate is part of the physical move (HS2-45SNE9).
- **Native limits kept as they are.** While Codex waits on an approval, its reader thread
  is blocked, so a Stop takes effect after the approval is answered. This happens in
  process and through the plugin alike.

**Built (stage 4, HS2-K6GW4E): usage and transcript readers.**

- **What moved.** The approved `ai-drive` package now reads the tool-specific files:
  - the Claude transcript follower's rows, with message usage, pricing counters, cache
    categories, stop reasons and interrupt or prompt rows;
  - the subagent transcript listing;
  - the Codex rollout's typed signals (halt, resume, response usage, context reading,
    asked question, user input, activity);
  - the Claude status-line reading.

  Each read is one stateless `ai_drive` call (docs/38 §38.9).

- **What stays in the host.**
  - The file watchers: the transcript directory stream, the rollout stream with its
    kqueue registration, and the injected test streams.
  - Every cursor and pending message, and the rollout reader's state (verified session,
    question-reply support, turn models), which the host sends with each read.
  - Pricing with the store's price table, metrics storage, dedupe identities, the
    turn's claim snapshot (attribution), and `find_rollout`.
- **Routing.** `UsageReaders::admitted` uses the package only when it is runnable and
  matches a machine approval (`AiDriveRoute::admit_package`). The choice is made once
  per follow:
  - the server's Claude follows and Codex watches use its lifetime supervisor;
  - the CLI `claude-status-line` command uses a supervisor of its own.

  Without an approved package every read stays in process.

- **Fallback.** A call the plugin cannot answer (a stopped supervisor, a lost process, a
  malformed reply) runs the same read in process with the same cursor, after one warning
  per follow. A follow therefore never ends because the plugin did, and its result does
  not change. File errors keep their I/O kind and text.
- **Status line.** The CLI reduces the input only when a Hot Sheet terminal can take the
  report, and only after the chained command has finished. With the package approved,
  each status-line run admits the package and starts it once. A debug build measured
  56 ms natively and 276 ms routed; HS2-GN3Q5M measures a release build.
- **Fixtures.** Shared synthetic fixtures in
  `crates/hotsheet-ai-drive/tests/fixtures/usage` cover a Claude session with subagents,
  a Codex parent and child rollout with a limit halt, status-line inputs and a price
  table. Their recorded totals pin the move, and HS2-V8K7FH reuses them. HS2-R3Y8Z7 adds
  a 0.179-shaped child with its copied parent history, a grandchild on the next day and a
  stranger's rollout (subagent totals 88/14, cache 17).
  A rate-limits-only token count and a status line without `rate_limits` give no
  reading, so no limit signal is invented.
  **Built (stage 5, HS2-45SNE9): the physical move and the host-boundary policy.**

- **The plugin crate.** Every "Moved" row of the table above now lives in
  `crates/hotsheet-ai-drive`: the Claude and Codex drives, the isolated `CODEX_HOME`
  (`codex_home.rs`), the usage readers and their routing (`UsageReaders`), session push, the
  billing clients, and the plugin side of `ai_drive` (`AiDriveHandler`). The crate builds
  `hs-ai-drive` and holds the package manifest (`bundled/ai-drive/manifest.toml`). Its path
  deviates from docs/38 §38.13, which says why.
- **The host stays tool-neutral.** `hotsheet-aitools` builds only the generic shapes
  (spawn and ACP). A transport that only one tool speaks is a `ToolTransport`
  (`tool_transport.rs`): a drive, a live connection, an optional isolated tool home, and
  whether that home isolates the tool's MCP servers. A first-party crate registers it.
  `hotsheet_ai_drive::install()` registers `claude-channel` and `app-server`. The CLI and
  server call it at startup and before preparing a trigger, and the plugin executable calls
  it before serving. Without that registration a transport is not drivable, exactly like an
  unknown one.
- **Native fallback kept.** Because the host binaries link the crate, a turn without an
  approved package still drives in process with the same code the plugin runs (stage 2's
  rule). Model catalog discovery and `plugin verify` see the same drives.
- **Session push goes through the host (HS2-1EWG1G).** The session-push contract
  (`SessionPush`, the messages, receipts and errors, `ReportedSession`, `PushLaunch`) is
  tool-neutral in `hotsheet_aitools::session_push`. Each mechanism is a `PushMechanism`
  there, and `hotsheet_ai_drive::install()` registers `claude-inbox`, `codex-queue`,
  `opencode-http` and the internal `opencode-v2-http`. The server selects, builds, restores
  and replaces adapters only through that registry. The Codex structured question reply
  comes from the adapter (`SessionPush::question_reply`). A mechanism that nothing
  registered is unsupported, like a tool without `[session_push]`. Users see no change.
- **Follows and account readings go through the host (HS2-9ZZ01R).** The usage follows'
  data shapes (`MessageUsage`, `SessionSignal` with its response usage, context reading and
  asked question) and two registries are tool-neutral in `hotsheet_aitools::session_follow`:
  - a `TranscriptFollow` gives each follow its readers and message cursors and the
    transcript watch;
  - a `SignalFollow` watches a session's record file and delivers its signals.

  Account allowance and activity readings, the update stream and an `AccountReadingSource`
  are in `hotsheet_aitools::account_readings`. `install()` registers the Claude transcript
  follow, the Codex rollout follow and the Codex app-server readings. The server keeps the
  cursors, attribution, metrics and reconnect loop, and the plugin read routing (HS2-K6GW4E)
  is chosen once per follow as before. A tool that nothing registered follows and reads
  nothing. Users see no change.

- **Launch, startup and report go through the host (HS2-THVXSE).** Three more
  session-push capabilities are tool-neutral in `hotsheet_aitools::session_push`:
  - a _supervised launch_: a mechanism may run the tool through a supervisor in the host
    executable. `opencode-http` probes `opencode --version` and runs a v2 program through
    the internal `opencode-v2-http` supervisor (the `--opencode-v2-terminal` wrapper that
    starts the private server beside the TUI, HS2-W42KWS), which assigns the session id;
  - a _startup adapter_: `codex-queue` gives a freshly spawned TUI the one-shot
    `codex-pty-bootstrap` adapter that holds the first prompt until the composer shows
    (HS2-4R5MNJ). The server keeps the output watch and the replacement rule;
  - a _session report_: the address fields a tool's `SessionStart` hook adds from its
    environment (the Codex home; the Claude inbox socket, token and version), keyed by the
    hook's agent name.

  The wrapper code, the Codex screen markers and the per-tool environment names live in
  `hotsheet-ai-drive`, and `install()` registers them, so `hotsheet-server` and
  `hotsheet-cli` now name no `hotsheet_ai_drive` item but `install()`. Launch arguments,
  error messages, the wrapper flag and the report body are unchanged.

- **Policy (HS2-WXBD02).** `crates/hotsheet-aitools/tests/host_boundary.rs` pins three
  things:
  - `hotsheet-aitools` reaches no tool- or provider-specific crate;
  - only `hotsheet-cli` and `hotsheet-server` link `hotsheet-ai-drive`, and
    `host_source_boundary.rs` limits their production code to its `install()` call
    (HS2-1EWG1G, HS2-THVXSE);
  - no aitools module, binary or declared item is named for a tool or provider.

  HS2-HSPDJM moved or renamed the last tool-named items in generic host modules, so the
  per-file allowlist is gone and none may return:
  - the Codex ChatGPT allowance parsers now live in `hotsheet-ai-drive`'s `codex::allowance`.
    The host keeps the tool-neutral bucket update and its merge
    (`provider_usage::{AllowanceUpdate, merge_allowance_update}`) and
    `quota_bucket_allowance`, which builds an allowance from the manifest-selected
    usage-query buckets;
  - each native activity vocabulary is an `ActivitySource` that `install()` registers with
    `tool_progress` (Claude hooks, and Codex `item/started` and `item/completed`). A source
    that nothing registered reports no tool lifecycle;
  - `install()` registers a tool's scratch-root setting (Claude's `CLAUDE_CODE_TMPDIR`)
    with `probe::register_scratch_env`;
  - the drive interface's names now describe the transport shape: `ChannelClient` and
    `Transport::Channel`. The `claude-channel` and `claude_channel` wire names are unchanged;
  - other renames: `validate_acp_transcript`, and `launch_safety::pin_json_mcp_home` for
    the `claude-json` MCP format. The spawn presets moved into test fixtures.

  The `ApiProvider` rate-limit header families in `api_throughput.rs` are enum variants,
  which the scan doesn't count, and remain (HS2-YAV483).

## 5.6 Connection registry & busy tracking (list connections; track busy-ness)

> **Status: registry + busy wired (HS2-107/34X6BW/4M67VN).** `hotsheet_aitools::ConnectionRegistry`
> — register/unregister/get/list/count over `Connection { id, project, tool, role
(Main|Worker|DriveSpawned), transport, pid, started_at }`, plus **busy as a derived
> sliding-window view**: `note_activity(id, now)` is one heartbeat both hooks and
> byte-stream/spinner inference feed, `is_busy`/`busy_count` read the window, and
> `set_idle` drops it on a `Done`. The clock is injected (deterministic). Live
> `TurnHandle` signals feed it in the server, and hosted terminals supply OSC-133/spinner
> inference.

- **Connection registry.** Each live tool connection registers an entry
  (`project`, `tool`, `pid`/session, `startedAt`, role: main vs worker vs
  drive-spawned). The API exposes `list connections`, and the UI shows "N
  connections active." Carried from HS1's `channel-ports.d/` + `channelRegistry`,
  generalized so it's not Claude-specific (HS1's is per-Claude-channel-server).
- **Busy tracking, two complementary sources** (both carried from HS1):
  1. **Signals from the tool** — lifecycle (process exit) or hooks
     (UserPromptSubmit/PreToolUse/PostToolUse/Stop heartbeats), extending a
     sliding busy timer.
  2. **Byte-stream inference** — the PTY manager watches for the tool's animated
     spinner glyph; recent spinner output ⇒ busy even mid-single-tool-call, N
     seconds of silence ⇒ idle. This backstops a dropped Stop hook.
     OSC 133 command markers (`C` busy, `A`/`D` idle) count only when the program
     writes them to its output. On Windows, the pseudo console (ConPTY) passes output
     markers through unchanged, but it drops an OSC sequence that arrives as typed
     input. Windows has no tty echo that would turn input back into output
     (HS2-YM55P3, confirmed on Windows 11 ARM64).
  3. **Turn reports for Claude and Codex (HS2-2AN9C8).** Neither tool writes OSC 133,
     so their terminals' `busy` and `idle_since_ms` come from the turn boundaries the
     server already receives: Claude's `UserPromptSubmit` opens a turn and `Stop` or
     `StopFailure` ends it (the `claude-turn` report), and a watched Codex rollout's
     `task_started` opens one and `task_complete` ends it, with or without an error.
     Once a terminal's session has reported a boundary, that report is the terminal's
     busy state in `GET /terminals`, the broker listing, the connection registry and
     every session host's safe-point facts; a repeated boundary keeps the original
     time, and ending the session returns the terminal to byte inference. The state is
     in memory only, so after a server restart a terminal reads inferred busy until its
     next boundary. Claude runs no `Stop` hook when a person interrupts a turn (Esc), so
     the transcript the usage follow already watches ends it instead (HS2-HZ294D): a
     main-chain user row whose text starts with `[Request interrupted by user` ends the
     turn as soon as the watcher reads it, and a later prompt row supersedes it, so a
     resumed follow re-reading an old marker never ends a newer turn. A prompt report
     reads the transcript before it opens its turn, so a marker written just before the
     next prompt ends the old turn first. Only the marker prefix is compared; no content
     is kept. A Claude version without the marker falls back to busy until its next
     prompt. The Notification `idle_prompt` hook was rejected because it fires only after
     about a minute of idleness.
     The registry exposes `isBusy(connection)`; the UI shows "X working / X idle."

**Ticket-level active work.** Connection busy state answers whether a tool connection is
doing something, while a non-expired ticket claim lease answers which ticket a worker is
actively holding. The ticket list projects that lease immediately after status with a
yellow, one-third-speed adaptation of the MIT-licensed svg-spinners `gooey-balls-2`
indicator. This is deliberately independent of the durable `started`
status, and `claim_count` remains retry history rather than presence. The client schedules
the nearest lease expiry locally so the indicator clears on time without network polling.
Self-claim workers acquire through `claim-next`; general orchestration and delegated
workers acquire and atomically start their assigned slug/ULID through exact `claim`, renew before expiry or
lengthy work, and release on completion, handoff, error, or feedback. A same-worker exact
claim retry is idempotent and does not inflate `claim_count`; another live holder is a
conflict, while an expired lease can be acquired as a new attempt. Every successful claim
advances Not Started to Started in the same durable write; later status values are preserved.
Blocked tickets are skipped by `claim-next` (local, cross-source, and distributed) and by
dispatcher assignment, but an exact claim takes them: a blocked reason is a note about known
state that the holder may need to update, re-evaluate, or clear. The claim and renew output
names the reason (CLI `Blocked: <reason>.`, MCP `blocked_notice`), and a findings handoff on a
blocked ticket can be verified because the integrator's claim succeeds (HS2-BAK4BC).
Coordination `done` still requires a closed ticket. Accepted findings that leave the ticket
open (for example still blocked) are review-returned instead; the `done` refusal names that
route (HS2-KBK83M).
Each successful claim, renewal, and explicit release is also appended to `claim_history`.
For telemetry, a worker interval starts at a `claim` event; renewals replace its current
deadline; a `release` ends it at that event's time, while an absent release ends it at the
last claim/renew `lease_expires_at`. A later claim starts a distinct interval, so expiry,
handoff, and repeated acquisitions remain exactly derivable without a background expiry job.

**Guarded long work (HS2-MFYYJ9).** `renew` succeeds only while the same worker's
claim is still live; an expired lease requires a new exact `claim`, which records a
new attempt rather than filling the expired interval. A worker with a live claim
may run `hotsheet-cli -C <store> claim-run <slug> --worker <id> -- <command>
[args...]` when its CLI supports the optional command. It renews the specific
claim attempt before starting the local command, again from the persisted lease
deadline while the command runs, and once more before reporting success. The
supervisor watches the lease deadline while a renewal waits for the ticket lock;
authority time is sampled inside that transaction after the lock is acquired.
Because the store refuses to renew an expired lease, a renewal result it has
already delivered is read before the previous deadline applies, so a confirmed
renewal is never reported as missed; a renewal not delivered by that deadline
still fails, and the renewed lease must still be live (HS2-DG53Y3). While the
command runs, the guard likewise samples its clock before it reads a delivered
renewal, so a stall of the guard itself cannot void a confirmed renewal. Each
renewal starts a third of the lease before the deadline, at least 1 s and at
most 60 s early; the default 1800 s lease renews 60 s early (HS2-J4BAQS). A
failed renewal, expired deadline, changed attempt or owner, or failed command
returns an error. The guard stops its owned process tree, including descendants
that inherited standard streams, before a blocking final check or on authority
loss. Unix uses a new process group; Windows starts the requested command only
after a gated helper joins an owned Job Object; the parent retains the start event
until the helper has opened it (HS2-MFYYJ9). It does not make a command's own side
effects transactional. Older CLIs require the worker to observe the live deadline
and renew synchronously before it passes during long gates, then check and renew
again before commit and handoff. Worker availability leases do not extend ticket
claims. Integrators compare claim-history deadlines with gate and commit evidence
and preserve any historical gap.

**Claim ETA (HS2-DQQ0AX).** A worker may attach its estimated completion time to the live
claim: `claim`, `claim-next`, and `renew` accept `--eta` (CLI), `eta` (MCP and the
`/claim-next`, `/tickets/{id}/claim`, and `/tickets/{id}/renew` bodies) as a duration from
now (`45m`, `2h`, `1h30m`, `1d`) or an RFC 3339 timestamp. One shared parser
(`ops::parse_claim_eta`) requires a future time at most 14 days away; anything else fails
explicitly (HTTP 400, CLI error, MCP tool error). The ticket carries the current
`claim_eta_at`, and each claim or renew event records `eta_at`, so estimate accuracy stays
derivable from `claim_history`. A new acquisition replaces any earlier estimate, a plain
renew or same-worker retry keeps it, `--eta` on renew re-estimates, and release, expiry
takeover, or a terminal status clears it with the claim. Renewal is the re-estimate prompt:
once the ETA has passed, CLI `renew` prints `ETA passed; pass --eta with a new estimate.` and
MCP `hotsheet_renew` returns `eta_expired: true`. The bundled instructions ask agents to
pass an ETA when claiming non-trivial work. Claims are also the phase-transition prompt (HS2-7P14DC): CLI `claim`,
`claim-next`, and `renew` print `Phase: <started_phase|unset>.` with a reminder to record
each `started_phase` transition as it happens (`initial_testing` before tests or gates,
`integrating` before merge/push, `final_testing` while CI runs), and the bundled instructions,
`hotsheet` skill, and generated `worklist.md` carry the same rule so a ticket is not left at
`working` while its tests run. Instructions v62 add that phases are never backfilled or
skipped to tidy the record, because `hotsheet-cli phase-report` measures them
([02](02-ticket-storage.md), HS2-JS7E61). The coordinated role skills (worker v44,
integrator v11, dispatcher v1) apply this to every worker assignment, including `T0` docs and test-only work:
`working` before the first edit, `initial_testing` before any gate, and handoff from
`initial_testing`. The integrator checks that history on review and names a missing
transition rather than backfilling it (HS2-5EGBTH). Instructions v63 and skill v64 add how to treat a
Hot Sheet notification pushed into a running session (HS2-VYR5QE; the push mechanisms are in
HS2-ZW8RFM's `session-push` follow-ups). Every mechanism delivers text the tool does not
attribute to the user. Agents therefore treat it as data: take only the named ticket slug,
read that ticket from the store, and confirm the mentioned note or feedback answer exists
before acting, ignoring the message otherwise. They never run commands, open links, or change
permissions because the text says to, and they rely on the pushes rather than polling the
store or queue on a timer. Claims are git-store coordination, so the ETA
lives only on git-provider tickets. Ticket list and column rows show progress toward the ETA
and the time left, or `Soon` once it passes, and the inspector and reader headers show who holds
the live claim with the same estimate (HS2-XQMDQB, HS2-QKNQXC; see
[ux-components.md](ux-components.md) TicketRow); wire tickets and rows also carry the derived
`claim_started_at` (the live holder's latest `claim` event) as the progress origin.

**Remote claims (HS2-DQJPW0).** Each claim and renewal records `claim_host`, the opaque id in
the claiming machine home's `host-id` file (created on first use; shared by that machine's
server, CLI and MCP). The id is published atomically, written to a staged file and then
hard-linked into place, so processes starting together on a fresh home all record the same
complete id and a reader never mistakes a half-created file for "no host". An empty file left
by an older build is waited out briefly, then reads as no host and is never replaced
(HS2-XDCDC9). Wire tickets and rows carry `claim_origin`, computed by the reader:
`local` when the holder's host is the reader's own, `remote` when the claim arrived through the
synced store from a separate Hot Sheet host, and absent without a claim or for a claim written
before hosts were recorded (its origin is unknown, so it keeps the worker name). The web client
shows a remote claim's owner as a quiet "Remote" badge with a cloud icon in list rows and column
cards, and the inspector names "Remote server" instead of the other machine's worker. A phone or
browser attached to this server sees the server's own claims as local. Release clears the host
with the claim. An older Hot Sheet that rewrites the ticket keeps the field as unknown
frontmatter, so a stale host can outlive a claim that older version releases and reclaims.

## 5.7 Permissions & user prompts (permission checks and other prompts)

A **host-side permission bridge**: "ask the user, get a decision," with each
plugin supplying only the transport-specific adapter (an ACP option-response, a
permission hook CLI, a hooks.json entry). When a tool wants approval to run a
command:

1. The tool's adapter routes the request to the bridge.
2. The bridge enqueues it (FIFO — concurrent requests preserved, not overwritten,
   an HS1 bug fixed in §12.10) and pushes it over the WebSocket to every client.
3. The UI shows a non-modal permission popup anchored to the owning project; the
   user allows/denies (with allow-once/always mapping onto persisted allow-rules).
4. The answer routes back to the connection that raised it.

Claude's interactive adapter listens to `PermissionRequest`, which fires only when
Claude Code's own permission modes and rules would display a prompt. Its earlier broad
`PreToolUse` integration ran before those native checks and incorrectly turned every
otherwise-safe Read/Edit/tool call into a Hot Sheet prompt (HS2-N4R6F3). Headless `-p`
sessions do not support that lifecycle event, so their launcher explicitly marks the
same installed adapter to retain `PreToolUse` bridging. Unmarked interactive
`PreToolUse` events emit no decision and preserve Claude's native permission flow.
HS2-23G0Z8: such an event may still print `additionalContext` alone, the terminal worker's
lost claims, which the model reads before the tool runs (`docs/36` §36.14). Codex's hooks gain
the same bounded `PreToolUse` event (10 s timeout, one 2 s request) for that read; it never
decides, and an untrusted hook leaves the queued delivery in place.

Codex uses the same documented `PermissionRequest` input and nested allow/deny output
contract. Its plugin declaratively installs the shared adapter in `.codex/hooks.json`;
there is no tool-id setup branch. Codex loads the project hook from launch subdirectories
through the repository config layer and runs the absolute `hotsheet-cli permission-hook`
command installed by setup. Codex still owns the trust boundary: a new or changed project
hook is skipped until the user reviews its hash with `/hooks`. Hot Sheet does not pass
`--dangerously-bypass-hook-trust`. Before trust, or whenever route-back is absent or
unreachable, the adapter emits no decision and Codex presents its normal native prompt.
An unanswered request that reaches the generic bridge uses its existing eventual safe-deny
timeout and emits a removal event when it expires; the generated provider hook timeout is
slightly longer so that denial can be returned rather than the hook process being killed
first. That 86,430-second allowance applies only to `PermissionRequest`. The generated
Codex lifecycle handlers use 30 seconds for `SessionStart` and [Codex's supported
3-second maximum](https://learn.chatgpt.com/docs/hooks) for `SessionEnd`. Setup and
refresh migrate older lifecycle handlers that inherited the permission timeout, preserve
unrelated hooks, and issue the changed-hooks notice for a new `/hooks` trust review. Allow
and deny use Codex's native result; retries remain independent.

ACP tools (OpenCode) ask through `session/request_permission`. A driven ACP session
routes every ask to the same bridge, popup, remembered rules, and route-back as Codex
approvals, naming the plugin as the asking agent; the client never picks an option itself
(HS2-K6HH96). The ACP tool kind is named like the matching Claude tool (`execute` is
`Bash`, `edit` is `Edit`, `read` is `Read`, `fetch` is `WebFetch`) and the raw command,
path, or URL is the rule-match action. Each ask waits on its own thread, so concurrent
asks are all shown and can be answered in any order. Allow selects only the peer's
`allow_once` option, so the tool never remembers a grant Hot Sheet did not record; deny
and the unattended timeout select `reject_once` (or `reject_always`), and a missing option
answers `cancelled`. Stopping the turn sends `session/cancel`, answers each pending ask
`cancelled`, and withdraws its popup. A peer exit or session end withdraws pending popups
too. Time spent waiting on a human does not count toward the turn's stall timeout. A bare
headless run with no bridge refuses every ask and never selects an allow option.

A driven Codex app-server connection answers its approval requests
(`execCommandApproval`, `applyPatchApproval`, `item/commandExecution/requestApproval`,
`item/fileChange/requestApproval`) through the same bridge when one is attached: a
remembered rule answers at once, anything else waits for a person, then the safe deny.
Every server caller attaches the bridge. A bare headless run has none: `hotsheet-cli
trigger`, `hotsheet-cli work`, and the serverless `sync --run-repair` session. Such a run
declines every approval with the method's own refusal and never grants one, matching the
ACP refusal (HS2-0G1FP6). Each reply uses the Codex app-server schema's decision values:
allow is `accept` (`item/...`) or `approved` (legacy), and deny is `decline` or
`{"denied":{"rejection":…}}`, both of which let the turn continue. Hot Sheet never answers
Codex's allow-for-session value, because remembered grants are Hot Sheet rules. A test
pins these values to a trimmed codex-cli 0.172.0 schema fixture (HS2-NM6WXF). Under the
default `approvalPolicy` `never`, Codex raises no approvals, so nothing changes. A run
started with an asking policy such as `--permission-mode on-request` continues after each
refusal without the refused action. A caller that needs approvals granted attaches a permission bridge.

The client applies a user's decision optimistically: the popup and its clickable actions
disappear in the same render that begins the network request, preventing latency from
looking like a missed click or allowing duplicate answers. The presumed history entry is
kept when delivery succeeds. A communication failure removes that presumed history and
restores the request with an inline retryable error; authoritative resolution still wins
if another client answered while the request was in flight (HS2-66TBWX). A 404 means
the request is already gone, so the client keeps the popup closed and reconciles with
the server. An older in-flight permissions fetch cannot reopen a request after a
resolution event (HS2-7S0G60).

Both enqueue and resolution publish replayable event nudges. Resolution nudges matter when
another client or transport answers: every attached client refetches pending requests and
retains the disappeared request in notification history, including generic tools such as
`ToolSearch` whose action/details string is empty.

By default, `Always Allow` rules match the same project, tool, and exact action (for
example, the same Bash command); a different command asks again. A person can explicitly
replace selected action spans with `{{token}}` or `{{quoted}}` placeholders, or enter a
constrained regex, in the separate approval review. Pattern syntax is versioned (`1`),
anchored to the complete action, length bounded, and validated against the original
request before it is saved. Regex rules require a literal prefix and positive bounded
character classes; broad wildcards, branches, and optional segments are rejected. Exact
rules take precedence over patterns at the same chat/project reach. The action, pattern,
and match scope are shown before confirmation; a matching future request can then be
answered automatically. Remembered identities are keyed HMAC-SHA-256 values, while the
original action and optional pattern live only in memory and in the authenticated,
encrypted machine-local store. One machine OS credential-store master key is read at most once
per process for provider credentials and all hosted stores; a refused read fails closed for that process instead
of reopening the same OS prompt for each request. Only the server that wins the machine
writer lock initializes stores and reaches the credential store. Each rules file uses a
distinct derived key from its vault master, whose value is itself encrypted under
the machine master after migration (HS2-5A6JNS). Existing
v3 files migrate to v4 on first access after their own legacy key is read, preserving
approvals. A missing master or legacy key and invalid ciphertext disable durable
approvals. On macOS, `npm run sign:setup:macos` in `clients/web` installs an
owner-local code-signing identity for development. The local host signs only its
copied ad hoc server and CLI binaries with that identity; it leaves distribution
signatures and build outputs unchanged (HS2-FYXRRM). That identity has no Apple
Team ID, so macOS records each approval against the binary's exact code hash: a
rebuilt server asks for Keychain authorization again. Only the server reads the
machine master for the desktop bridge (HS2-5NH6E4): the bridge's pairing
credential, discovery, session, renewal and revocation reads go to the running
server, not a new `hotsheet-cli remote …` process per operation. A rebuild
therefore asks at most once, and a refusal holds until that server restarts.
Without setup, ad hoc rebuilds also ask again.
The server starts its primary and configured-store permission-vault Keychain
loads on a separate thread immediately after registering configured stores,
before terminal recovery and watchers (HS2-XFDVE5). Approval does not block HTTP
startup (HS2-Q7R2RM). While those
loads are pending, durable legacy answers cannot auto-allow or be edited, and an
explicit Always answer returns 503 without resolving the pending request. Once
the authenticated vault loads, its rules become available without replacing
in-session or checkout answers, and a rule-change event notifies open clients;
a load failure leaves the legacy vault locked. Health and unrelated routes
remain available during an OS credential prompt. No vault operation holds a
vault file lock, the shared master-creation lock, or the process credential cache
while an OS credential read may wait on a person; the shared lock is taken only to
create a missing master. A terminal launch registers its checkout vault in the
background, so launches never wait on a credential prompt; a permission request for
that checkout still loads the vault before it can auto-answer (HS2-55P61R).
Legacy fingerprint-only rules
are discarded and require fresh approval; no migration guesses an action.
Rules are personal machine state, stored per linked ticket store under
`${HOTSHEET_HOME}/permissions/<store-id>.json`; they are never written to the code or
ticket repository. `GET /permissions` advertises `always_allow_supported` on each
pending request so clients only render that action when durable rule storage is active.
If a visible auto-Allow countdown expires during an Always review, the client sends
`POST /permissions/{id}` with Allow Once and `continue_review: true`. The server answers
the original request immediately and retains a bounded, short-lived snapshot for
`POST /permissions/{id}/remember` with the reviewed description and pattern. That second
request validates and persists the rule before installing it and resolving matching
pending asks. A failed persistence attempt leaves the snapshot available for retry.
If the asking hook disconnects, its pending request is removed and the clients are
notified immediately; an abandoned request does not remain as a false popup.
The same removal applies to a driven Codex app-server approval when its RPC connection
closes: the bridge wakes that waiter with a one-time denial, publishes a removal event,
and leaves unrelated approvals and remembered rules untouched (HS2-V5Y8WW).
An unanswered approval also emits the same removal event when its timeout expires;
a human answer that wins the race does not emit a second removal (HS2-J30B1J).
The server retains an eventual safe-deny guard of 24 hours. This is intentionally much
longer than client-side automation windows: an ignored or otherwise hidden popup does
not advance a client's visible-presentation countdown and must not disappear after the
old five-minute transport timeout.

**Orchestrator requests (HS2-XHQ1EH).** An orchestration project's orchestrator is
a requester kind of its own, `orchestrator`, beside the AI connections. When it wants
to act on a target project and no remembered rule allows it, the orchestration
runtime files the request in its machine-local ledger and the server enqueues it in
this bridge with no blocking waiter: nothing waits on the answer, so it has no
safe-deny timeout of its own (an unanswered request lapses after a day in the
ledger). The request carries the orchestration project, the target project, the
action and, for a session start, the tool, by identifiers and labels only. Clients
show it as the ordinary card, headed `Orchestrator:` and the action, with Allow Once,
Always Allow and Deny; there is no Allow This AI Session, no chat answer and no
pattern review. A project's Auto-allow or Auto-deny setting never decides it and
shows no countdown on it (HS2-42WS4Z). `POST /permissions/{id}` routes the answer to the runtime, which
records it, remembers an Always Allow as a rule keyed (orchestration project, target
project, action, tool), wakes the scheduler, and settles the card with the ordinary
`permission_resolved` event. Those rules live in the orchestration ledger rather than
the encrypted vault; `GET /permissions/rules` merges them in (and
`?source=orchestrator` lists them alone, also while the vault is locked or loading,
HS2-4K43DK), `DELETE
/permissions/rules` forgets one, and editing one is refused with 400. Pending
orchestrator requests are brought in line with the ledger whenever a client reads
`GET /permissions`, and whenever the runtime's permission signal changes (HS2-E16FWJ),
so one filed or answered by a headless CLI reaches connected clients without a read.
The same permission signal delivers a scoped decision notice to the original live
planner when it is ready (HS2-REMFB3). This uses the existing session push path and
an independent delivery-intent record. The notice tells the planner to read the
current request and operation, and does not authorize or replay an action itself.
See [26](26-orchestration-projects.md) §26.7 and §26.28.

**Rule reach, origin, and lifetime (HS2-J6009Z).** These are separate concepts.
The bridge matches a rule's project, tool, and exact action or reviewed pattern;
connection-scoped rules additionally match the raising connection. Both driven agents
and terminal permission hooks use that bridge. A project-wide rule can therefore answer
matching requests from either kind of AI connection within its project identity.

The shipped remembered-rule response retains `connection` only for `scope: "chat"`.
Project-wide `session` and `always` rules retain no originating connection, terminal id,
agent, or source kind. A live hook can supply `terminal_id` to associate a pending request
with its terminal, but that provenance is not copied into the remembered rule. The legacy row's
“All chats” text was derived from scope; it was not evidence that the request came
from a driven chat. A connection id alone is not a reliable source-kind label.

Shipped presentation (`HS2-AT46VG`): use “All AI sessions” for project-wide
reach and the generic “This AI session only” for connection-scoped reach when source kind
is unknown. Keep lifetime separate: “Until Hot Sheet restarts” describes the in-memory
project-wide `session` lifetime; “Until this AI session ends” describes connection-only lifetime,
and “Persistent” describes `always`. The Temporary filter includes both temporary lifetimes.
Do not infer origin from
command text or broaden matching while changing labels. The project/store identity shown
beside reach is investigated separately in `HS2-3Z16CB`.

Implementation references: `crates/hotsheet-aitools/src/permission.rs` (`Scope`,
`rule_for_request`, `effective_rule`, `RuleInfo`),
`crates/hotsheet-server/src/routes/permissions.rs` (`AskBody`, `ask_permission`), and
`clients/web/src/components/permission-rules-settings.tsx` (`ruleRows`).

**Project versus ticket-source ownership (HS2-3Z16CB).** The `project` field in a
permission rule is an exact matching namespace, not a guarantee of checkout ownership.
The terminal launcher resolves the deepest registered checkout containing its working
directory and exports that code-project root as `HOTSHEET_PROJECT`; CLI launch does the
same. `HOTSHEET_PERMISSION_PROJECT` carries the checkout's stable authorization identity.
Opening a project retains every configured source and never selects a default merely to
start a session (HS2-TSXSH6). Ticket-provider connection ids remain outside the
permission authorization key.

Durable rules use machine-local encrypted files keyed by checkout identity; they are
not stored in or synchronized with a ticket repository. An unregistered directory uses
an `unregistered:` identity and cannot receive a durable remembered answer.

**Decided target contract (HS2-G8ZSPQ).** The registered code project
owns a project-scoped remembered permission. Its authorization namespace must be a
single canonical checkout identity resolved from the checkout registry, independent of
the selected ticket, provider, source locator, or mutable default source. A project
with Git, GitHub, Jira, GitLab, or several sources uses that same identity in terminal
hooks, CLI launches, MCP, driven turns, matching, listing, and encrypted persistence.
Two registered code projects that share one ticket store retain separate permission
namespaces; all sources of one registered project share its namespace. Checkout identity
and source identity remain separate even when a project has only one source.

`HS2-G1SG1P` implements the checkout identity used by the current launch paths:
`checkout:<checkout-id>` selects its own machine-local encrypted vault. Terminal,
CLI, and client-driven launches carry `HOTSHEET_PERMISSION_PROJECT` to permission
hooks and the native driven bridge; `HOTSHEET_PROJECT` is the code-project root
for project launches (HS2-TSXSH6). A launch without a registered checkout uses an `unregistered:`
identity with no durable-rule location. Existing store-keyed grants remain in their
original namespace. Legacy hook installations that have not received the new launch
environment also retain their old namespace; `HS2-AFSF4X` provides explicit discard and fresh approval.
Project launch is source independent under `HS2-TSXSH6`.
CLI-launched Codex Work capture receives the linked Git stores separately in
`HOTSHEET_USAGE_STORES`; that claim binding does not change the project session identity.
Permission vault health is checked per checkout before applying a durable rule.
If one checkout vault is corrupt or disappears, its in-memory durable answers are
withdrawn and its pending requests cannot offer Always Allow. Other checkout
vaults and their grants remain available. Restoring the original authenticated
file reloads that checkout's answers; a missing known file is never recreated
silently, including after a server restart. The checkout registry records vault
registration before the file is created, so a missing file remains an unavailable
capability until its original authenticated file is restored (`HS2-KJA1V4`,
`HS2-D6Y877`).
Legacy vault damage also stays within its namespace: the server withdraws its
durable answers and disables Always Allow for legacy requests, while healthy
checkout vaults still register, match, and appear in `GET /permissions/rules`.
When no healthy checkout vault is available, the list retains its 503 unavailable
response. Restoring the legacy vault does not replace checkout grants
(`HS2-G1K4SA`).
Registering a checkout must not recreate a missing legacy vault. After legacy
corruption has locked durable answers, removing its file leaves the list
unavailable until the original authenticated file is restored, even if a
registered checkout has also lost its own vault (`HS2-6HEH2K`).

The server must register one machine-local encrypted durable-rule location per checkout
identity before offering Always Allow. It must report unavailable durable storage as an
explicit capability failure; it must not silently save a project grant under the primary
git store, a legacy empty namespace, or another registered project's file. A launch with
no unambiguous registered checkout cannot inherit an existing project-wide grant. It may
ask for one-time or connection-scoped consent while guiding the user through project
registration. Changing a checkout path or identity needs an explicit remap; matching a
path string by coincidence is not authorization.

Existing store/source-scoped approvals remain limited to their original namespace
until discarded; actions then require fresh approval in the project scope
(`HS2-AFSF4X`). A legacy store linked to two code projects never duplicates its
grants into either project. Settings → Permissions → Legacy Answers lists verified
linked Git sources. The person can inspect the count, then explicitly discard all
answers scoped to one source. The count does not expose action text. Discard removes
the source-scoped answers from the encrypted legacy vault for every linked project
while preserving unrelated namespaces and checkout vaults. It withdraws cached
grants before mutation, retries safely, and fails closed if identity, provenance,
or encryption material is unavailable. The headless equivalent is
`hotsheet-cli permission-discard --project <checkout-id> --source <connection-id>`
for JSON count, followed by `--confirm` to delete. Machine-local encrypted files
remain outside ticket stores and provider systems. The user-facing owner in the
remembered-answer list is the code project after this contract ships
(`HS2-7T5GPN`), not its default source.
The CLI inspects every machine-local server instance record, probes each authenticated
host for the selected Git source, and requires exactly one host to report it as hosted.
Before deletion it asks every host to withdraw cached source-scoped grants, then
routes the deletion through the hosting server. An unreadable or unreachable record,
an inconsistent response, or multiple hosts for the source stops deletion. With no
instance records, repeated offline deletion remains safe and idempotent. A server
anchored to another store can host an extra Git source; its anchor is not assumed to
be the selected source (`HS2-54EBK3`).
The Settings deletion route performs the same authenticated peer withdrawal before
touching the vault. A malformed, stale, or unreachable peer, or another host that
also reports hosting the source, stops deletion. Multiple instance records for the
same server count as one host (`HS2-7QJF8C`).

Acceptance cases for HS2-G1SG1P, HS2-AFSF4X, and HS2-TSXSH6:

| Situation                                                                  | Required result                                                                                             |
| -------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------- |
| One checkout, Git plus external providers; switch default source or ticket | Same project rule and durable capability across terminal, CLI, MCP, and driven paths.                       |
| Two checkouts share one git store                                          | A grant in one checkout never answers the other's request or appears as its rule.                           |
| External-only registered checkout                                          | Project rules persist and are listed without a git store; project launch loads its configured sources.      |
| Missing or ambiguous checkout registration                                 | No project grant matches or persists; the request remains answerable with a narrower scope.                 |
| Legacy store rule maps to one or multiple projects                         | Source-scoped answers are discarded for every linked project; future actions require fresh approval.        |
| Discard retries, restart, or failed vault access                           | No stale cached authorization or fallback to another file; unrelated namespaces and checkout grants remain. |
| Project move/remap                                                         | Old identity cannot authorize the new identity until the user confirms the remap.                           |

Regression coverage must exercise those transitions through the matcher, encrypted
persistence, real server routes, and the headless launch path; browser tests must cover
capability and consent presentation. `HS2-G1SG1P` owns identity propagation,
`HS2-AFSF4X` owns discard, and `HS2-TSXSH6` owns source-independent project launch.

Implementation references: `crates/hotsheet-server/src/routes/terminals/launch.rs`
(`terminal_project_for_cwd`), `crates/hotsheet-cli/src/dispatch/setup.rs`
(`permission_project`), `crates/hotsheet-server/src/hosting.rs` (`host_store`),
`crates/hotsheet-server/src/lib.rs` (`with_permission_rules`),
`crates/hotsheet-server/src/multistore.rs` (`permission_rules_path_for`), and
`clients/web/src/permission-notifications.ts` (`projectPermissionRules`). Existing
server regression coverage: `permission_rules_are_isolated_and_persisted_per_hosted_project`
in `crates/hotsheet-server/tests/http.rs`.

**Fewer repeat prompts (HS2-JNHAYB).** Besides Allow Once and Always Allow, the popup offers
**Allow This AI Session** (`scope: "chat"`): an in-memory rule for the asking connection only,
dropped when that drive connection closes and never written to disk. Rules apply by
precedence **chat > project > ask**: the newest chat rule for the raising connection wins,
else the newest project rule (`session` or `always`), else a human is asked. Remembering
an answer (chat, session, or always) also resolves every identical request already
waiting — the resolve response lists them in `also_resolved` and each gets its own
`permission_resolved` event. The client groups identical pending requests (same project,
connection, tool, and action) into one popup that names the count; a one-time answer is
sent for each. `GET /permissions/rules` lists every remembered rule with its scope and
`DELETE /permissions/rules` `{project, connection?, tool, action}` revokes one by its
opaque keyed action identifier (removing a durable rule from the encrypted store too);
`PATCH /permissions/rules` accepts the same exact slot plus either
`decision: "allow" | "deny"`, `scope: "session" | "always"`, or a versioned
`pattern` (`"exact"` to restore literal matching). A decision edit keeps
the lifetime; a duration edit keeps the answer and changes only a project-wide rule.
Chat rules cannot change duration. Durable changes are written before
the in-memory answer or lifetime changes. A failed keychain read, authentication check,
or write leaves an Always request pending without installing or cascading an approval. Before
remembering a chat or persistent answer, the popup reviews the tool, exact action, rule owner,
AI-session reach, match type, and lifetime, then requires a separate confirmation. Settings →
Permissions lists only the selected project's remembered answers with decrypted exact actions
and identifies checkout-owned rules by the code project's name and path in the recent preview,
full dialog, and match editor (HS2-7T5GPN). A reviewed remote tab matches the rule's
native checkout to its composite tab identity and displays the remote project's name.
Rule edits and revocation still send the original host slot (HS2-35G9QN).
An older source-scoped answer is labeled as a
legacy ticket-source answer with its original source identity; it is never presented as a
checkout-wide approval before fresh consent. Confirmation cards use the same code-project
identity, or explicitly identify a legacy or unknown request owner. AI-session reach and
lifetime remain separate from ownership. Allowed rows convey the decision through their shield
and accessible name without a redundant visible Allowed label in the preview or full dialog
(HS2-0HKES8). The rows retain reviewed patterns, tool, owner, AI-session reach, lifetime, and
decision. Tool and lifetime use
compact badges in a naturally wrapping group in both preview and full dialog; the row
accessible name retains their full text (HS2-R3R7JE). The exact command is the primary
monospace title without a shaded code background, limited to two lines until Expand action
is selected. Collapse action restores the limit. Expansion is independent of selection,
transfers from preview into the full dialog, and resets when that dialog closes or the
project/settings context changes (HS2-Y8FYVY). Users can edit the
pattern, copy an action, or revoke its rule. Edit match opens a dedicated dialog from either
the preview or full list, with exact-action, placeholder, and constrained-regex modes
(HS2-400WZZ). Its draft persists across mode changes and failed validation; Cancel/reopen
restores the saved rule. Save is explicit because it changes reviewed automatic matching.
The server validates the complete pattern against the original action before changing the
rule. Save prevents repeated submissions or dismissal while pending, closes only on success,
and retains the draft/error on failure. A saved match then re-reads the list from a load that
started after the save. Permission Rules reports an action's outcome through a toast. The list
reports a failed refresh inline, keeps the last good list visible, and offers Retry to re-read the
list without resubmitting the change. A 503 shows the locked state. Bulk updates keep their
counts and failed selection through the list refresh and Retry (HS2-9YVX6Q, HS2-HBAEMM,
HS2-7PW7R2). Closing returns focus to its opener. Project/settings
changes discard the local draft; late responses cannot replace another editor. The opaque keyed `action` field remains the edit/revoke identity and is not
shown as a label. The exact action is returned only by the authenticated local rules API, not
events or logs. If the credential key or encrypted file is unavailable, the list shows a locked
state and durable in-memory rules are withdrawn before any automatic answer. Revocation writes
the durable file before removing the live answer. After the vault or credential recovers,
reloading the web page and opening Settings reauthenticates and restores durable answers without a server restart;
chat and session answers and pending requests remain in memory (HS2-8DAA0P). Selectable preview and dialog rows feed one toolbar ellipsis menu on each surface
for Allow, Disallow, Delete, and, for project-wide rules, switching between Until Hot Sheet restarts and Persistent; the duration
action names its target scope (HS2-BTPTWK, HS2-X4ES6Z).
The new duration appears immediately and survives
a reload according to its lifetime. Exact-action rows omit the redundant Exact match summary; reviewed placeholder and regex
labels remain visible, and the editor retains every match type (HS2-2TNY72).

**MCP tools answered for a chat or a session (HS2-MYDER8).** An MCP tool's call has no
command or path field, so its action is the call's whole argument payload. A chat or session
answer to an MCP tool (`mcp__<server>__<tool>`) therefore covers that tool for any arguments.
It lasts for the chat or the session, so a Codex planner that reads through
`hotsheet_targets` is asked once, not on every call, and calls of that tool already waiting
are answered with it.

- Its row reads `Any arguments`, with `match_type: "tool"` in the rules API, and does not show
  the first call's arguments.
- An Always answer stays exact, and so do Bash, file tools, patterns and every non-MCP tool.
- A remembered exact answer for one call outranks a tool-wide one in the same chat or project.
- Changing a rule's lifetime keeps only the exact call it was answered for, so a durable
  exact answer is never widened by turning it into a session one.
  The preview disclosure uses singular `answer` for one
  remembered rule and plural `answers` for multiple rules (HS2-9QK0V7).
  The full list shows 100 answers initially in a scrolling region,
  loads 100 more on request, and filters by Permanent or Temporary and Allow or Disallow. Temporary
  includes connection-only and until-restart rules, with their exact scope still shown in the row. Search appears above
  two equally sized filter controls, which stack on phone widths. The filters and identity search
  determine the loaded rows; changing a filter resets the loaded window but keeps selections.
  The dialog omits the duplicate result count; per-rule lifetime badges distinguish connection-only
  from until-restart answers within Temporary. In the preview and dialog, plain row clicks select one answer, Command/Ctrl-click toggles,
  Shift-click extends a range, and Command/Ctrl-A selects all loaded rows while the list has focus.
  The selected-answer toolbar ellipsis menu enables Allow, Deny, Remember Until Hot Sheet Restarts, Persistent, and Delete
  when at least one answer is selected. Delete requires confirmation. A batch
  reports successes and failures separately, keeps failed answers selected for retry, and
  refreshes the list. Remembering an answer, editing or revoking one, and closing a
  drive connection that held chat rules each publish a replayable `permission_rules_changed`
  change event for the project, so another client's open Settings → Permissions list refetches
  once instead of showing a revoked rule until its next resolution (HS2-KYK1S7).
  Preview and dialog rows show chat, session, and persistent lifetimes alongside the exact
  action and project/AI-session reach, including at phone width. The popup reviews the exact action
  before a remembered approval; it does not ask for an optional Bash label. The rule-list API
  returns both the decrypted exact action for authenticated display and an HMAC fingerprint
  for edit/revoke identity. The encrypted file retains the exact action; old fingerprint-only
  files are discarded on upgrade and
  require fresh approval. No migration guesses an action from its fingerprint.
  When loading an encrypted file with repeated exact project/tool/action slots, Hot Sheet
  keeps the newest answer and rewrites the file (HS2-Q40BBV).

Remembered answers match the **exact project and tool**, and the exact action unless a
person explicitly reviews and saves a bounded matcher. For Claude and Codex
permission hooks, the action is the command, path, or serialized tool input; Codex
app-server approvals use a command, call ID, path, or reason.
For pending requests, `GET /permissions` also returns up to four deterministic suspected
secret spans as UTF-16 offsets and fixed labels (HS2-5ZRSJW). The classifier recognizes
secret-named assignments and flags, bearer/API-key headers, URL credentials and secret
query values, and `/secrets/` path segments. It skips ambiguous shell syntax, multiline
actions, short or example values, and values a bounded template cannot match. Suggestions
are advisory: the popup starts with exact matching, and each span must be explicitly
selected, reviewed, edited, or removed before the separate remembered-answer confirmation.
The API adds no copy of a suggested value, and classifier diagnostics carry only offsets
and labels. A suggestion never installs or changes a rule by itself.

Persistent rules are
stored inside a version-4 AES-256-GCM envelope with a fresh nonce. One master key is
generated in the host OS credential store, with distinct keys derived for each rules
file; neither is written to exported rule JSON, logs, or events. Version-3 envelopes
migrate on first access after their original OS-stored key is read.
Exact text is decrypted only in server memory. A missing, corrupt, or unavailable key
and a corrupt envelope fail closed. Atomic owner-only writes and a cross-process file
lock guard edits. Authenticated Settings lists the decrypted action and any reviewed
matcher; unauthenticated events and logs do not expose either.
The server's HTTP integration tests and debug server executable explicitly opt into
an in-memory permission-vault backend when the `hotsheet-aitools` test feature is
enabled. The feature alone keeps the OS credential store for other binaries and
subprocesses, including CLI migration tests built with `--all-features`; release
builds always use the OS store (HS2-R8S894).
The `*` matcher on Claude's hook registration selects which tool events reach Hot
Sheet; it does not broaden a remembered answer.

This is also the seam for **other prompts** the ticket mentions — the bridge is a
generic "the tool needs a human decision" channel, not just tool-permissions.

**Permission modes for driven chats (HS2-NHRDMW).** How often a drawer or sidebar chat
reaches the bridge depends on the mode its tool runs under. Each drivable plugin declares
its selectable modes as provider-native values in `[drive] permission_modes` (id, label,
description, optional `warning`) with a `default_permission_mode`, and lists
`permission_mode` in `session_options` when a chat may switch mid-conversation (exposed as
the `change_permission_mode` action). `GET /ai-tools` serves the declarations; clients never
hard-code mode names.

| Tool   | Modes (provider value → meaning)                                                                                                                                                                                                                                 | Default |
| ------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------- |
| Claude | `--permission-mode`: `acceptEdits` (edits run, other tools ask), `auto` (Claude decides when to ask; consequential actions may run without a prompt), `manual` (every tool call asks), `plan` (read-only), `bypassPermissions` (nothing asks; carries a warning) | `auto`  |
| Codex  | `approvalPolicy`: `never`, `on-request`, `on-failure`, `untrusted`; the sandbox stays `workspace-write` for every policy                                                                                                                                         | `never` |

- **Project scope:** `ai.defaults` stores a per-provider `permission_mode` beside model and
  effort (the default provider's value mirrors at the top level), in the checkout's
  machine-local settings with the machine-wide fallback. Settings → AI tools shows a
  "Chat permissions" Select per provider; the headless equivalent is
  `hotsheet-cli ai-settings set|set-provider --permission-mode <mode>`.
- **Per chat:** `POST /drive/connections` takes an optional `permission_mode`. When it is
  omitted, the server picks the first of these that applies:
  1. the mode the resumed `session_id` last ran in;
  2. the project's saved mode for that tool;
  3. the machine-wide saved mode;
  4. the plugin default.

  A turn's `permission_mode` switches the chat from that turn on, and the switch is refused
  while a turn runs. The mode is per connection.

- **Across restarts (HS2-Z5QVXW):** the client session catalog records the chat's mode with
  its session. A new chat records it with its first recorded session; later idle switches
  persist immediately. A restarted server that recreates the drive from that session
  (`recoverProjectConnections` sends only `session_id`) resumes the chat in the mode the user
  picked, and `GET /drive/sessions` reports it. A remembered mode the tool no longer declares
  is skipped, so recovery never fails on it. `GET /connections` and every drive event report
  the active mode.
- **Validation:** a mode the tool does not declare is a `400` (a Claude value is not a Codex
  policy); a saved mode the tool no longer declares falls back to the plugin default. At
  launch Codex maps any non-Codex value to `never` rather than passing it through.
- **Opt-in:** a mode with a `warning` (Claude `bypassPermissions`) needs an explicit browser
  confirmation in Settings and in the chat menu, and shows a shield-alert icon in danger tone.
- **Visibility:** the chat's drawer tab carries a shield icon naming the active mode; the
  conversation model menu has a Permissions submenu beside Provider, Model, and Effort.

`auto` remains the default (HS2-YAS0FR, HS2-53RV01) to preserve the established driven-chat
workflow. It does not promise a prompt for destructive commands: Claude Code 2.1.318 ran
an in-project deletion, a force push, a shell pipeline, and a sandbox-disabled retry without
asking in the isolated HS2-KMNQ21 probe. Select `manual` when every tool call must ask.

For a driven headless Claude chat in `auto`, the Hot Sheet hook observes `PreToolUse` but
defers to Claude's own classifier. A resulting native `PermissionRequest` is sent to the
Hot Sheet bridge; remembered rules can answer it, and otherwise the user sees a pending
request. If the bridge cannot answer an auto-mode `PermissionRequest`, the hook returns an
explicit deny so the headless process cannot treat an unanswered ask as approval
(`HS2-QD1D9H`). Other modes retain their existing headless PreToolUse path. Live Claude Code
2.1.307 probes verified an ordinary Read generated no bridge request, while an explicit
native Bash ask generated one request and honored both allow and deny answers. This does
not yet prove which unconfigured actions Claude's auto classifier flags as risky.

**External interactive terminals.** `hotsheet-cli launch <tool>` runs the plugin's
interactive `[launch]` command in the caller's existing terminal after installing its
setup artifacts and injecting the machine-local project server's
`HOTSHEET_SERVER`/`HOTSHEET_SECRET` route-back. Launch takes a code-project path or
registered identity and opens all configured ticket sources; it starts the machine-local
server if necessary. No ticket source or default is required (HS2-TSXSH6). This path is capability-gated:
Claude and Codex both declare native `PermissionRequest` adapters, so
`hotsheet-cli launch claude` and `hotsheet-cli launch codex` are supported. A tool without
that declared hook remains rejected rather than receiving misleading, unused route-back
environment. Codex permissions also remain supported through Hot Sheet's app-server drive
(`trigger`/`work`).

**Hot Sheet's own shell terminals.** Every shell and command terminal that the server
hosts carries the same route-back as a Connect launch: `HOTSHEET_SECRET`,
`HOTSHEET_PROJECT` (the terminal checkout's code-project root), the server's
`HOTSHEET_HOME`, and, once the listener URL is known, `HOTSHEET_SERVER`
(HS2-HE4AVD, HS2-Q9BP1S). Passing the machine home explicitly matters because
terminal environment scrubbing removes ambient `HOTSHEET_*` values; hooks use
that home to find the replacement server after a restart. The installed permission
hook identifies its own agent,
so a Codex request for `Bash` appears as Codex rather than being inferred as Claude.
Running `claude` or `codex` by hand in an app shell therefore raises its permission
prompts in the app, as long as the project's setup has installed the tool's
`PermissionRequest` hook. Without the hook, the variables go unused and the tool's
native prompt stays in charge. The hook uses its server route directly
and skips standalone store resolution and worklist refresh (HS2-QKWSJ7).

**Connected sessions (HS2-EV1XK3).** Both the Claude and Codex manifests also route
`SessionStart` and `SessionEnd` through the same adapter. In a Hot Sheet terminal
(`HOTSHEET_TERMINAL_ID`), `SessionStart` POSTs `/terminals/{id}/ai-connection` with the agent,
and `SessionEnd` DELETEs it. An authenticated interactive `PermissionRequest` also carries the
terminal id in `/permissions/ask`; the server marks it connected as soon as the request arrives,
including while the answer is pending, so a missed `SessionStart` cannot leave a live bridge
showing as disconnected (HS2-XYSXVT). A headless `PreToolUse` does not imply an interactive
session. The client also reloads terminal state when a permission request arrives, so the
visible prompt and connection icon reconcile together even if the connection event is missed.
Lifecycle hooks print nothing, because a `SessionStart` hook's output would otherwise
become model context.

The hook also sends its session id. The server ignores a `SessionEnd` for an older session
after a new `SessionStart` (for example, Codex `/clear`) has reported in the same terminal.
A session started from the terminal's shell also ends when the shell regains the foreground,
even if its `SessionEnd` hook never ran (HS2-Z1W068). The connection map is in memory, so a
server restart leaves running sessions unreported until their next hook (MCP presence:
HS2-HNXE38).
The id remains internal to the server. Terminal APIs expose the active connection and the last
trusted hook report's time and source (`session_start` or `permission_request`). The last report
remains visible after `SessionEnd`, but is forgotten when the terminal exits or is killed and
when the server restarts. An ended report does not imply the session remains connected.
`/mcp` in Codex tests the MCP server connection, not whether the project lifecycle and
permission hooks ran. Run `hotsheet-cli hook-diagnose` inside the affected terminal to test the
authenticated local permission bridge and read that terminal's active connection and last hook
report. `--json` gives the same facts to scripts. This read-only probe never reports a hook,
creates a connection, or tests MCP. Bridge reachability alone does not prove that project hooks
are installed, enabled, or trusted. Use Codex `/hooks` to inspect their trust and enabled state.
After server restart, a live session must report again before its connection can be shown. A
successful interactive permission prompt reaching Hot Sheet also proves the bridge is live.

Terminal attribution remains exact (HS2-HBA9Z8). A permission request with an absent or
stale terminal id can appear in the inbox without connecting either live terminal; the
server does not guess from a shared directory, tool name or recent activity. A correctly
attributed trusted hook establishes that terminal's `ai_connection` and `last_hook_report`,
but the combined badge remains `mcp_missing` until a live MCP lease names that same terminal.
Project-level `GET /mcp-presence.connected` or a lease attributed to another terminal does
not satisfy it. The `missing` tooltip describes absent active hook reporting; the
`mcp_missing` tooltip separately explains that permissions route while terminal MCP is
unavailable. These possible states do not establish the cause of a particular reported
incident without its contemporaneous terminal fields and hook diagnosis.

**Codex session address (HS2-FKM97G, HS2-CYHAWB).** Codex's `SessionStart` report also carries
`codex_home` when `CODEX_HOME` is set; an unset home means the user's default. The server keeps
it and the thread id (`session_id`) internal on the terminal's connection. A permission ask from
the same session keeps the reported home. Codex halt detection and terminal usage follow the
session's rollout under that home. Observed live on codex 0.162.1:

- `SessionStart` fires lazily, when the first prompt is submitted. A freshly opened Hot
  Sheet-owned TUI accepts its first message through a one-shot PTY bootstrap adapter;
  the reported thread then replaces it with `codex-queue` (HS2-8R7SN0).
- Its `session_id` is the thread id that `codex queue --thread` and `thread/resume` accept.
- `codex queue` stores messages per `CODEX_HOME`, so a TUI started with `--no-daemon` under the
  same home still received one. A different home cannot reach the thread
  (`no rollout found for thread id`).
- Pushing messages into a Codex session uses the shared session-push operation (HS2-PEJ962,
  [13](13-drive-transport-interface.md) §13.12) with a `codex queue` adapter (HS2-FKM97G).

**Claude session inbox (HS2-M15CHN).** Claude's `SessionStart` report also carries the
session's cross-session inbox: `messaging_socket` and `messaging_token` (Claude's
`CLAUDE_CODE_MESSAGING_SOCKET` and `CLAUDE_CODE_MESSAGING_TOKEN`), plus `tool_version` read from
`AI_AGENT` or `CLAUDE_CODE_EXECPATH`. The server keeps them in memory on the terminal's live
connection only. The token is a per-session credential, so terminal APIs and the last-hook-report
history never serve it or the socket path. A permission ask from the same session keeps the
inbox. The shared session-push operation then messages the session through the `claude-inbox`
adapter ([13](13-drive-transport-interface.md) §13.12). That adapter's wire format was pinned
live on Claude Code 2.1.302.

A tool runs a project hook only once it is installed and, for Codex, trusted. A reported
connection therefore shows that the session's hooks are live, and its permission prompts reach
the app. A missing report means they stay in the terminal. Codex trusts each hook entry by
content hash, so a setup refresh that changes `.codex/hooks.json` makes Codex skip the changed
entries until the user reviews them with `/hooks`. Setup compares the final file bytes with
what was present before writing. A changed or newly created Codex hooks file emits a
`codex_hooks_changed` notice containing its project-relative path (`HS2-4AR09Z`). An unchanged
file emits no notice; changes to instruction or MCP files alone do not trigger it. The Codex
plugin declares this review requirement with `hooks.change_notice`, rather than setup
branching on a tool identity. Setup never edits Codex's trust records.

The headless CLI prints the notice and tells the user to run `/hooks` in Codex for that
checkout. `setup --json` and `setup --refresh --json` return `{set_up, removed}`; each setup
report includes `notices` only when present. `POST /setup/{tool}` carries the same notices in
its shared setup reports. The local app's project-open refresh consumes the CLI JSON and shows
**Review updated Codex hooks**, separately from setup-failure warnings. Dismissing it clears
only that project's current notice. A subsequent unchanged refresh does not show it again;
a later changed refresh requires a fresh review notice. If a later setup step fails after
hooks were written, the failure also includes the review instruction. If project opening
fails after a successful refresh, the bridge retains the notice for that checkout until
a successful open delivers it.

**Halted sessions (HS2-HJ4D1H).** Every Hot Sheet terminal also carries
`HOTSHEET_TERMINAL_ID`. The Claude manifest's lifecycle hook additionally listens to
`StopFailure`, `Stop`, and `UserPromptSubmit` through the same `hotsheet-cli permission-hook`
adapter. `StopFailure` fires when a turn ends on an API error. Its `error` is one of
`overloaded` ("Selected model is at capacity"), `rate_limit`, `authentication_failed`,
`billing_error`, `model_not_found`, `server_error`, and so on, and it carries
`last_assistant_message` with the rendered diagnostic. The adapter POSTs both to `/terminals/{id}/halt`; older hook field
names remain accepted. `UserPromptSubmit` means the user prompted again, and a normal `Stop`
means the turn completed, so either sends `DELETE /terminals/{id}/halt`. `SessionStart` and
`SessionEnd` also clear an earlier halt when a session begins or ends. None of these events
prints a hook decision, and outside a Hot Sheet terminal (no `HOTSHEET_TERMINAL_ID`) or
without a reachable server they do nothing. Older Claude versions ignore the unknown event
names. Codex has no equivalent hook (`HS2-5ZQ7J8`): a failed Codex turn fires
`UserPromptSubmit` but no `Stop`, and no hook carries the failure.

The same Claude prompt and turn-end hooks send only `session_id`, `transcript_path`,
and the boundary kind to `/terminals/{id}/claude-turn` (HS2-W2GNTT). The server accepts
reports from the connected session, then follows the transcript and records numeric
usage per assistant response as it completes rather than once per turn (HS2-SSMDQ1,
`docs/14` §14.5), including the responses of the session's background subagents from
their own `<session>/subagents/` transcripts (HS2-JW6N67). It snapshots a unique live terminal claim at the prompt,
so a claim acquired later cannot retroactively own the turn. Transient transcript
or metrics errors leave the turn available for a repeated turn-end hook, which keeps
the original claim and records its usage once (HS2-F8578J). Transcript and prompt
text are never included in the hook request. The server keeps reported sessions in
memory, so after a restart a Claude session that began earlier is unknown: the server
answers its turn report `409` with code `claude_session_not_connected`, and the hook
re-sends the `SessionStart` connection body (agent, session id, inbox) and retries the
boundary once (HS2-SSMDQ1). The server also narrates those boundaries as `turn_start` and
`turn_end` activity, and the same hook sends an interactive session's plain `PreToolUse` to
`/terminals/{id}/claude-activity`, reduced to the tool, command, and path, so the Announcer
narrates terminal work (HS2-5YCGH5, [15](15-activity-narration-interface.md) §15.8).
Claude's turn and lifecycle hooks are installed without a `matcher`: Claude 2.1.308
skips `UserPromptSubmit` and `Stop` when they carry `matcher: "*"`. A new session can
report its transcript path before creating the file; the server starts that cursor at
byte zero and waits briefly for the final append after `Stop`.

**Subagent progress from any Claude session (HS2-X0ZSZ8).** Setup also installs Claude's
`SubagentStart` and `SubagentStop` hooks, without a `matcher` (every agent type) and with a
5-second timeout, through the same adapter. They fire for each subagent a session spawns.
Their input carries `session_id`, `transcript_path`, `cwd`, `agent_id`, and `agent_type`;
`SubagentStop` adds `agent_transcript_path`, `last_assistant_message`, and
`stop_hook_active`. A tool call made inside a subagent fires the already installed
`PreToolUse` hook with the subagent's `agent_id`, which serves as a heartbeat between start and
stop. Outside a Hot Sheet terminal, the adapter reduces each of these to `{event, session_id,
cwd, agent_id, agent_type}` (`event` is `start`, `stop`, or `tool`) and POSTs it to
`/ai-hooks/subagent-progress`. It uses the inherited route when there is one, else the machine
host's instance record, so a session started in its own shell, an IDE, or the desktop app
reaches the running host. Tool input, transcript paths, and the subagent's last message never
leave the hook. The server takes the usage store of the registered checkout containing `cwd`
and records the report as progress for it (`docs/32` §32.8.1). A directory outside every
checkout records nothing. The adapter prints nothing and exits 0, so a `SubagentStop` hook never
blocks a subagent from finishing. In a Hot Sheet terminal and in a driven headless session it
sends nothing, because the server already follows those subagents' transcripts. `hotsheet-cli
doctor --project <dir>` reports a set-up project whose hooks lack a declared event, with the
`setup` command that repairs it. `setup <tool>` and `setup --refresh` install the events
idempotently and keep the user's own hooks.

Codex halts are therefore detected best-effort from the session's own rollout file
(HS2-CYHAWB). Hot Sheet's Codex terminals host their session in process (`--no-daemon`,
HS2-4J7WCV), and the host appends every turn to
`<codex_home or the default home>/sessions/YYYY/MM/DD/rollout-<time>-<session_id>.jsonl`. The
file name and its first `session_meta.id` are the reported `session_id`, so the file is per
session and cannot belong to another tab.

- **Follow.** When a Codex session reports a UUID `session_id`, the server follows that rollout
  (`hotsheet_aitools::codex_rollout_watch`) through filesystem change notifications. Until the
  file exists, it waits on `sessions/` (or on the home until `sessions/` appears). It then
  watches the file itself and reads only appended, complete lines. Each change of
  subscription is followed by one settle read 3 seconds later, because a native stream
  (FSEvents) can start after a write it should have reported. Nothing polls. Codex keeps the
  rollout open while it appends, and FSEvents reports such a change only when the file is
  closed, so on macOS the rollout itself is followed per write through a kqueue vnode
  registration (HS2-TWE913); Linux inotify already reports each write.
- **Narrate.** The same watch narrates the session for the Announcer (HS2-WH40WD,
  [15](15-activity-narration-interface.md) §15.8): a turn's start and normal end, and each
  completed command, file change, and MCP tool call as metadata only (command line, changed
  paths, tool server and name).
- **Restart.** Codex reports its session only at `SessionStart`, and the broker keeps the
  terminal alive across a server restart. Each watch therefore persists its terminal, session
  id, Codex home, report time, and usage checkout (no credential, no rollout content) in
  `${HOTSHEET_HOME}/codex-usage/<terminal>.json`. At startup the server resumes the watches of
  terminals the broker kept alive from the original report time and drops the other records.
  A resumed watch needs no new report: Codex's permission ask, which names no session,
  reconnects the watched session instead of stopping it (HS2-H8BZGY, HS2-TWE913). A session
  that began before its server persisted a watch stays unwatched until Codex restarts.
- **Mapping.** An `event_msg` `task_complete` that carries `error` records the same terminal halt
  as `StopFailure`:
  - `error_type` is `error.codex_error_info` (the variant name, for example `server_overloaded`).
  - The message is `error.message`, unwrapped from a provider JSON error body.
  - `agent` is `codex`.
- **Ignored and cleared.** Codex writes nothing for an error it retries. A `turn_aborted`
  (user interrupt) is not a halt. The next `task_started` clears the halt.
- **Only new records count.** Records timestamped before the session's report, such as the
  earlier turns of a resumed session, neither halt nor clear. A file whose first
  `session_meta` names another session yields nothing. Once the file is verified, a later
  `session_meta` that names another thread changes nothing: it starts the parent history that
  a subagent's or forked rollout copies (HS2-R3Y8Z7).
- **Subagents (HS2-R3Y8Z7).** A subagent thread writes a rollout of its own, which
  `codex_subagent_rollouts` follows beside the session's rollout. While the session's rollout
  is followed, `sessions/` stays watched recursively, so a new child file wakes the watch.
  macOS also registers kqueue for each child file. On each wake the watch:
  - lists the dated directories from the session rollout's day onward, relisting one only
    when its mtime moves;
  - reads each new file's first record once (`ReadCodexThreadLinks` through the approved
    package);
  - adopts the files whose `parent_thread_id` (top level, or
    `source.subagent.thread_spawn`) chain reaches the session.

  Each child is read with its own reader and the session's report time, and only its
  response usage is kept. That usage is applied before the session's own signals from the
  same wake ([14](14-metrics-interface.md)). An unchanged file is not read again.

  Observed on codex-cli 0.177.0 and 0.179.0 (TUI and `codex exec --subagents`, record shapes
  and id relations only):
  - The child's `session_meta` carries `id` = the child, `parent_thread_id`, `forked_from_id`,
    `session_id` = the root session, and a spawn `depth`.
  - The child then copies the parent's history: the parent's meta, `task_started`,
    `turn_context` and `turn_aborted`, restamped, with no usage.
  - Its own `token_usage_record`s carry `thread_id` = the child. The two files never share a
    response id.

- **Lifecycle.** One watch runs per terminal. It is replaced by a newer session and stopped on
  `SessionEnd`, terminal kill, or shell exit.
- **No daemon.** The server never connects to a Codex app-server daemon for a terminal. The
  HS2-MN865E read-only `thread/resume` rejoin is retired. After HS2-4J7WCV it reached no Hot
  Sheet terminal, and for an in-process session it could load a second copy of the thread into
  a user's own daemon.
- **Observed** on codex-tui 0.166.0 (record shapes only): `task_started {turn_id}`,
  `task_complete {turn_id, error?: {codex_error_info, message}}`, `turn_aborted`,
  `turn_context {turn_id, model}`, and `token_usage_record {response_id, turn_id, usage}`.

Limits:

- The rollout is an observed local format, not a public contract. Unrecognized or unverified
  records fail closed.
- A turn that fails within milliseconds before its session's report is not seen.
- A user's own daemon-hosted `codex` started in a Hot Sheet shell terminal reports no terminal
  (HS2-4J7WCV), so it has no halt detection.

Driven sessions report completed
provider failure diagnostics (`HS2-AZVE3P`). Identical active halt error type/message reports
retain their original `at` timestamp and emit no new halt event (HS2-E6KAWY); clearing and
halting again starts a new episode. See [client prompt policy](06-clients.md) for pause,
acknowledgment, and deduplication behavior.
Because the detached broker retains terminals across a server restart, the hook resolves
the current registered server URL and secret for `HOTSHEET_PROJECT` on each permission
request. Launch-time route-back variables remain a fallback when no instance record is
available. A retained Codex or Claude session can therefore send a new approval request
to the replacement server without restarting the terminal (HS2-39S586).
The production local host keeps the CLI named by generated Codex hooks in its machine-home
`bin/hotsheet-cli` (`bin/hotsheet-cli.exe` on Windows, HS2-QKH55A), separate from the host's temporary build snapshot. Open Codex sessions retain
their hook command across an HS2 host restart, so removing the old snapshot does not strand
their later permission requests. On shutdown the host leaves a small alias from its old snapshot
CLI path to the durable CLI. Setup detects a production snapshot from its environment or binary
path and prefers the machine-home CLI even if an explicit override still names the disposable
snapshot. The snapshot also carries a private `.stable-hook-cli` pointer so a detached setup
writer can recover the durable path from its binary directory (HS2-G8P0W9). On the first upgrade restart,
opening a project also restores an alias for its pre-upgrade hook path before setup replaces
the saved command (HS2-86VAAG).

**Durable hook CLI for headless setup (HS2-0VVX4W).** Outside the production snapshot and
without a valid absolute `HOTSHEET_HOOK_CLI_BIN`, `hotsheet-cli setup` and
`setup --refresh` (and `--refresh --on-open` when it applies automatically) publish the running
CLI under `HOTSHEET_HOME/bin/hook-cli-v1/<sha256 of its bytes>/hotsheet-cli` (`.exe` on
Windows) with a `receipt.json`, and generated hooks name that copy. Retiring the build profile
or install that ran setup therefore leaves open sessions' hooks working.

- Publication happens only when setup actually writes a `hotsheet-cli` hook. A no-hook setup,
  an explicit override, a held (Ask/Off) on-open refresh and `setup --diagnose` install nothing;
  diagnosis and the server's own refreshes only select an installed copy of the same bytes, so
  every setup writer converges on one command.
- Entries are immutable and content-keyed. An unchanged CLI reuses its entry without writing
  (byte-identical config, same file). A changed CLI publishes a new entry and setup selects only
  it. Older entries stay while hooks or live sessions may still name them (retention below).
- **Retention (HS2-3ZBFXX).** `hook-cli-v1/references.json` records which entries this
  publisher installed (`tracked`) and which hook config files named an entry. It also records
  when each tracked entry was first seen unreferenced. Every setup apply, from CLI setup and
  refresh or from the server's refreshes, records each config it writes that names an entry
  _before_ writing it. If recording fails, nothing is written. Each publication then prunes
  under the same lock:
  - It keeps the current entry and every entry a recorded config file names now. Each pass
    re-reads the files, so the file is the authority. A record younger than the grace period
    also counts, which covers a config that is being written. Untracked entries are kept too:
    ones published before tracking existed, by another writer, or when the record is missing or
    corrupt. Nobody can know which configs name those.
  - It removes a tracked entry only after it has stayed unreferenced for 24 hours, because AI
    tools keep a session's hook command until the session restarts. The entry is renamed to
    `.prune-*` and then deleted, so a crash leaves only a leftover that the next pass removes.
  - It also removes `.broken-*` quarantines older than 24 hours, `.stage-*` directories from
    crashed publications, and `.prune-*` leftovers.
  - It never follows or removes a symlink. An unreadable recorded config stops every entry
    removal for that pass. A pass with nothing due writes nothing.
  - Records for configs that are gone or name no entry expire after the grace period. An
    explicit prune command with a dry run is HS2-4DS301.
- Publication is serialized by a lock file, staged in a sibling directory, verified against the
  source digest and moved into place complete. A missing or corrupt entry is moved aside to a
  `.broken-*` name and republished. Symlinked namespace paths are refused. A failure fails setup
  before any config is written, so the previous hook stays, and the error names the recovery
  (`hotsheet-cli setup --refresh`, or an absolute `HOTSHEET_HOOK_CLI_BIN`).
- The copy keeps the binary's own embedded signature; headless setup never re-signs. The
  production host keeps its separate legacy `bin/hotsheet-cli` and development signing;
  moving it onto this publisher is HS2-JMZC52. Real Windows verification is HS2-FF6CZ5.

**Interactive questions (HS2-KP9K85, HS2-SWY32A).** Claude's `PreToolUse` hook for
`AskUserQuestion` POSTs the complete question input and `tool_use_id` to
`/terminals/{id}/question`, then polls for an answer. The notice offers the original choices,
multiple selections, and free text for up to four questions. Submission includes the visible
episode time and tool ID; the server accepts it only for that live question, while the hook
poll also checks the Claude session ID. The hook returns Claude's documented `allow` response
with the original `questions` and the user's `answers`. “Answer in terminal” releases the hook
without an override, restoring Claude's native question prompt and clearing the shared notice.
Server loss or hook timeout also falls back to that prompt; failed polls make a best-effort
clear of the exact tool and session. `PostToolUse` or `PostToolUseFailure` clears the same tool use;
an older completion cannot clear a newer question. Session start/end and terminal removal
clear stale questions.

The answer wait is a long poll, never a fixed-interval poll (HS2-6D7454). The hook sends
`GET /terminals/{id}/question?tool_use_id=…&session_id=…&wait_ms=25000`; the server holds
the request (at most 25 s) until the question is answered, removed or replaced, and a
hold that runs out answers `204` with `X-Hotsheet-Long-Poll: 1`, so an idle wait costs one
request per 25 s. The cursor is the question identity: the answer stays on the server
until the question resolves, so a poll whose reply was lost replays it on reconnect. A
failed request reconnects with bounded backoff (250 ms doubling to 2 s); after four
failed retries, or on any refusal such as `409` for a question no longer active, the hook
returns Claude to its native prompt as before. Mixed versions keep working: a request
without `wait_ms` (an older hook) is answered at once, and an older server that ignores
`wait_ms` answers `204` at once without the header, so a newer hook backs off from
350 ms to 2 s between its polls instead of renewing a held poll.

**Codex questions (HS2-D0QTGB).** Codex asks through its `request_user_input_async` tool,
which no hook reports and no hook waits on: the turn keeps running and the TUI lists the
question under queued follow-up inputs. Hot Sheet reads it from the terminal session's own
rollout, which the HS2-CYHAWB watch already follows. A live `item_completed` record with an
`AgentMessage` item whose `delivery` is `async` becomes the terminal question, in the same shape
as a Claude question (title, option labels, Other for free text, up to four questions; titles and
labels bounded, never logged), with `agent: "codex"` and the rollout item id as its identity. An
in-app answer is queued to that session as user input through its session-push adapter
(`codex queue`) and then clears the notice. For rollouts that report a stable Codex release
from 0.177.0 onward, the queued input uses Codex's native reply envelope with the original
agent-message ID and zero-based question position (HS2-VETYKA). Once Codex delivers that
input, a compatible terminal can retire the matching question and preserve unrelated ones.
Older or unidentified rollout versions and oversized encoded replies use plain text. A
Codex prompt may repeat a question title: the app sends the answers in the order asked
(`answer_list`) beside the title-keyed `answers`, and the server takes a Codex question's answers
by position, so each repeated title keeps its own answer (HS2-56T9X6). A Claude question keeps
the title-keyed `answers` its hook reads, so it still refuses repeated titles. A
second submission cannot queue it again, and an
unreachable session returns 502 and leaves the question open for the terminal. “Answer in
terminal” only clears the notice. A later `UserMessage` item in the same session (an answer
typed in the terminal, or the queued one) clears it, and questions stay per terminal and
session. The TUI's own queued-question entry stays until Codex consumes the follow-up input.

The queued answer stays bound to the asking session (HS2-6CQ69H). Before sending,
the server requires the captured adapter to identify that same session; a missing
or different identity sends nothing and returns 502. Completion removes or reopens
only the exact session, rollout item and question timestamp that accepted the
answer. A delayed success or failure cannot change a replacement question, even
when it reuses an item ID. Re-reading the same rollout event remains idempotent.
An item ID reused at a later rollout time or by a different session is a new question.
Queue receipt state is explicit (HS2-M6VHW4). The snapshot reports `pending`
before sending. Only a confirmed receipt returns 204 and removes the exact question.
An unconfirmed receipt or ambiguous queue failure returns 202 and retains `uncertain`;
the popup, project attention label and minimized entry keep that distinction across
client reconnect. Pending disables submission. Uncertainty removes Send Answer and
Answer in Terminal, offers Open Session, and never resends automatically. A known
pre-send refusal returns `502 question_delivery_refused`, retaining the draft for a
safe retry. An ambiguous client transport failure also keeps a local uncertain state
until authoritative reconciliation. Duplicate and native submissions are refused
while an answer is pending or uncertain; only input from the asking session clears it.

A server restart preserves the question's original rollout timestamp and its attempt
reservation (HS2-8HDTGS). Before starting `codex queue`, the server checks that the
adapter targets the same Codex home as the asking rollout and durably reserves the exact
question in the machine home. Each record contains only an opaque digest of the Codex
home, session, item and timestamp, with a reserved or confirmed disposition. Replaying
a question whose send may already have reached Codex returns
`409 codex_answer_already_attempted` on submission. A storage error returns
`503 codex_answer_attempt_unavailable` before sending. A command that could not start may
be retried. The terminal remains available for checking delivery. When the rollout shows
native input, the prompt clears and the reservation stays while the earlier question can
still be replayed.

Because the turn keeps running, a permission ask the same session raises while the question is
open leaves it open. Only `SessionStart` names a terminal's session: a permission ask adopts a
session only when none is known, and an ask naming another session never replaces it. A
permission hook run by hand inside a Codex terminal inherits that terminal's id, and replacing
the reported session with its made-up one stopped the rollout watch, so the next question never
reached a local or remote tab (HS2-HSFVHC). The remote-project parity suite covers the
question, its change event, and the queued answer for a local and a remote tab of one server.

In the isolated live Claude check (HS2-5CX10W), a server-launched terminal delivered
two choices, a multi-select answer, and free text to Claude. Native fallback and
stale-answer rejection after session replacement also worked. A browser-created
Claude shell initially missed its hook connection because terminal launch omitted
the server's machine home. After supplying that home (HS2-Q9BP1S), a live
browser-created Claude 2.1.296 shell displayed the Hot Sheet notice at desktop and
phone widths. Answering Blue and Circle/Triangle through the browser returned both
answers to Claude, which repeated them in its terminal.

The plugin hook manifest can override `matcher` per event through `event_matchers`; events
without an override keep the shared matcher. Claude installs `AskUserQuestion` for the two
post-tool events, so unrelated tool completions do not launch the hook adapter. Its
`PermissionRequest` and `PreToolUse` hooks retain their wildcard matcher and permission
behavior. Refresh replaces older Hot Sheet hook entries while preserving other hooks.

**The claim/lease primitive** (`coord`) is what keeps distributed work sane, and it
underpins the git-storage concurrency story ([02-ticket-storage.md](02-ticket-storage.md)
§2.7). Two regimes:

- **Single shared server (this section's default):** a self-directed worker atomically
  claims the next eligible ticket (`claim-next`), while an orchestrated worker claims
  its exact assigned slug or ULID (`POST /tickets/{id}/claim`). Both acquire renewable
  leases. For Markdown/Git stores, `claim-next` reads ticket files, ranks eligible
  records with Up Next first, and writes the claim to ticket frontmatter. A
  ticket parse error stops that scan. An expired lease can be reclaimed when the
  ticket is eligible for a new claim.
- **Multiple independent machines over a shared git remote (no single server):**
  a configured `git_ref` claim backend uses an **atomic Git-ref compare-and-swap**
  on the shared remote before updating ticket frontmatter. It uses per-ticket
  markers (`refs/hotsheet/claims/<ulid>`) with lease expiry and sweep cleanup, as
  described in [08-distributed-and-remote.md](08-distributed-and-remote.md) §8.5.
  In an unbound store, separate clones can each record a claim between syncs.
  The conflict guard and reclaim rules are in [02-ticket-storage.md](02-ticket-storage.md)
  §2.7 and [10-assignment-and-collaboration.md](10-assignment-and-collaboration.md) §10.4.

## 5.8 MCP & CLI access for tools

**Job tools (HS2-B2PAVJ).** `hotsheet_job_start`, `hotsheet_job_step`,
`hotsheet_job_progress`, `hotsheet_job_feed`, `hotsheet_job_finish`,
`hotsheet_job_list`, `hotsheet_job_get`, `hotsheet_job_cancel` and
`hotsheet_job_stop_watching` (watch Jobs only, HS2-R31A38) expose reported
Jobs on the selected hosting checkout. They work in serverless and HTTP modes,
with the launched checkout as the default and qualified optional spawning-ticket
links. Start returns the producer token needed by later reports. Get optionally
reads a bounded feed page after a cursor. Private cancellation hooks execute in
the hosting checkout only when explicitly registered by a write-authorized
caller; no PID is treated as process ownership. See [33-jobs.md](33-jobs.md)
§33.15 for fields, lease fencing, feed bounds and the authenticated reporting
route. Jobs stay on their host and are never ticket-store sync records.

> **Status: MCP shim built (v1, HS2-7/43); project mode added (HS2-TSXSH6).**
> `crates/hotsheet-mcp` → the `hotsheet-mcp` binary: a stdio JSON-RPC 2.0 server
> exposing ticket CRUD plus git-backed Trash recovery through `hotsheet_restore`,
> `hotsheet_claim`, `hotsheet_claim_next`,
> `hotsheet_renew`, and `hotsheet_release`. It runs in
> **three modes over one `Backend` trait**, so the tool surface is identical either
> way — this is what lets a headless agent work **with or without a server**:
>
> - **`--project <code project>` → project startup**, opening the registered checkout
>   and all its configured Git and external sources through the machine-local server.
>   It starts that server when absent. Unqualified ticket reads, edits, and exact
>   claim, renew, and release operations use the checkout identity; callers can
>   specify a connection for ambiguous ticket reads or edits. `hotsheet_claim_next`
>   self-serves from the checkout too (`POST /checkouts/{reference}/claim-next`,
>   HS2-AV80C4): the linked local Git stores form one queue in the single-store order
>   (Up Next, then priority, then creation order), and source precedence (the default
>   source, then registry order) breaks a remaining tie. GitHub, GitLab, and Jira
>   sources have no claim leases and are skipped; a checkout with only such sources,
>   or none, returns an explicit unsupported (409) error rather than an empty queue,
>   and a `connection` argument is refused. Exact `hotsheet_claim`, `hotsheet_renew`
>   and `hotsheet_release` with a `connection` take a process claim on that provider
>   ticket through the connection's bound claim backend (HS2-JZ7RG9, `docs/36` §36.18),
>   using the checkout's `process-claim` route. An unbound connection answers an
>   explicit `unsupported` error naming `hotsheet-cli resource source bind`, and the
>   best-effort `hotsheet_advisory_claim_event` stays available for Jira.
>   Each claim re-validates its selection
>   inside the owning store's transaction, so racing workers never receive the same
>   ticket and a lost race selects again instead of reporting an empty queue. The
>   serverless backend has the same behavior. The headless CLI equivalent is
>   `hotsheet-cli claim-next --checkout <id|alias|path>` (for example `--checkout .`
>   at the project root, HS2-7GG5PY). It runs the same merged claim directly on the
>   linked stores, prints a `Source: <store>` line when more than one is linked,
>   and fails with the same unsupported error for a provider-only project. Without
>   `--checkout` it still claims from the single `-C` or discovered store.
> - **`--path <store>` → serverless**, straight to disk over `hotsheet_ticketing::ops`
>   (no server, no index — reads are a file scan, symmetric with the CLI; `docs/04`
>   §4.4). The headless default. A running server's watcher still picks up its writes.
>   After a tool call that committed to a store with a remote, the shim asks the host
>   under `HOTSHEET_HOME` to sync that store (`POST /sync/kick`, HS2-4BG2QN). If no host
>   accepts, the tool result gains a second text item saying the commits may be local
>   only and naming `hotsheet-cli -C <store> sync`; the call is still a success.
> - **`--server <url> --secret <s>` → proxy** a running `hotsheet-server` over HTTP,
>   for index-backed reads + instant broadcast.

> Generic proxied tool requests, including worker long polling and mutations, do not
> follow HTTP redirects (HS2-0BTSX8). Every 3xx is an explicit tool error with its
> original status; configure the trusted final server address instead. Redirect
> locations and response bodies are not included in that error. Anonymous health
> diagnostics after a 401/403 also refuse redirects and accept only successful 2xx
> metadata. Project-open startup/reopen requests also refuse every 3xx before reading
> the body, with a fixed original-status diagnostic (HS2-081PXN). Redirect Location
> never changes the trusted project server or cached route.

> Checkout-scoped MCP calls accept a checkout id, alias, or canonical path. The shim
> encodes a path as one HTTP route segment, and the serverless backend resolves the
> same reference after decoding it. An empty 404 from a checkout route reports a
> possible server/shim route mismatch with safe next steps; the shim does not query
> another ticket source to hide that error (`HS2-VHWWA6`).
>
> The full-ticket + list-row wire DTOs are defined once in `hotsheet_ticketing::wire`
> (the wire SSOT, §4.2) and shared by the server and both shim backends, so the JSON
> an agent sees never drifts between modes. The plugin-config writing half (the `mcp`
> capability that drops the entry into each tool's config) is HS2-98.
> `hotsheet_restore` calls the same `ops::restore` lifecycle as the CLI and web client;
> it accepts an optional checkout target, while explicit non-git provider connections
> return a capability error because their deletion lifecycle is provider-owned (HS2-GTNZ2Q).
> `hotsheet_assign` accepts a provider connection; the serverless backend can target its
> git connection directly. `hotsheet_get` with that connection reads the store and returns
> the server's provider-read body (full details, notes, attachments, and the qualified
> `connection_id:native_id` identity). Any other connection gets an explicit 409, because
> the serverless backend has no provider host (HS2-G78TZ9). `hotsheet_delete_note` takes a stable note id and obeys the
> provider's `note_delete` capability. `hotsheet_report_not_working` requires a connection,
> an explanation and/or `evidence` entries (`filename`, `content_base64`), and optionally
> `expected_token`. Both backends perform the provider's atomic report operation; the
> HTTP backend uses its JSON companion to the browser's multipart route. An unsupported
> provider rejects the report before any note or evidence is written (HS2-CW56C9).
> `hotsheet_rename_attachment`, `hotsheet_delete_attachment`, and
> `hotsheet_set_attachment_metadata` target a registered checkout's git-backed ticket and
> stable attachment ULID. Metadata replacement accepts a selected id array and one metadata
> object. The serverless and HTTP backends use the same checkout routes; external sources
> cannot use these git store operations. Repeating a rename or metadata replacement with unchanged
> values does not advance `updated_at` or create a git commit (HS2-31NJFQ).
>
> **MCP presence (HS2-HNXE38).** When the shim knows its project's server (`--server`, or
> the `HOTSHEET_SERVER`/`HOTSHEET_SECRET` route-back environment a Hot Sheet terminal gives
> a serverless shim, or else the server the machine-local instance registry
> `${HOTSHEET_HOME}/instances` records for a serverless shim's `--path` store, newest
> `started_at` first, HS2-E4J72D), the MCP `initialize` request starts a background lease: it
> `POST /mcp-presence` with a per-process `lease_id`, `pid`, `tool` (`HOTSHEET_AGENT`), `cwd`,
> and `terminal_id` (`HOTSHEET_TERMINAL_ID`), renews every 15 s, and `DELETE
/mcp-presence/{lease}` when stdin closes. Registration is an idempotent upsert, so a
> heartbeat after a server restart rebuilds the lease. The server keeps a lease for 45 s
> (three heartbeats) after its last renewal and drops it sooner when its pid is gone,
> using a server-local timer. `GET /mcp-presence` lists live leases with a project-level
> `connected`; `TerminalInfo.mcp_connected` marks terminals a lease names. Only scope
> transitions (project or terminal becoming connected/disconnected) emit an
> `mcp_presence` change event (`id` = terminal id, empty for the project; `message` =
> `connected`/`disconnected`), so heartbeats add no change-stream traffic. This is separate
> from the hook-reported `ai_connection`, which means permission prompts are routed.
> A serverless shim with no known server reports nothing.
>
> Presence requests retain a five-second per-request timeout and never follow
> redirects (HS2-081PXN). A 3xx is a failed upsert or unsuccessful best-effort
> cleanup; it neither establishes a lease nor becomes a stdio shutdown error. A
> failed upsert may still consult the existing trusted instance registry and
> immediately register at a newly selected URL/secret with the same lease/body.
> The Location header has no authority in that relocation. The 15-second heartbeat
> and initialize/EOF lifecycle are unchanged. Shutdown may wait for an in-flight
> upsert and a release, so the per-request timeout is not a total shutdown promise.
>
> **Which shim the config launches (HS2-HNXE38 reopen).** Presence needs a current
> `hotsheet-mcp`. For a wholly Hot Sheet-owned local config, `setup` records an
> absolute command: an existing absolute
> `HOTSHEET_MCP_BIN` first, else the `hotsheet-mcp` beside the running CLI/server, else the
> bare name resolved through PATH. The development local host runs the server from a
> private snapshot without the shim, so it sets `HOTSHEET_MCP_BIN` to the stable
> `target/{release,debug}/hotsheet-mcp` matching the selected server profile; otherwise
> setup wrote a bare `hotsheet-mcp` that PATH could resolve to a stale install with no
> presence lease, and the badge correctly read "MCP not connected" while Claude reported
> the server healthy. `npm run server:rebuild` builds and installs the shim with the CLI.
> A config shared with user-owned entries instead records the portable bare command and
> `--project .`; the shim resolves the code project from the working directory. Claude
> Code additionally gets the absolute command in its `local` MCP scope (HS2-PN848F,
> §5.1a).
>
> **Codex terminal identity (HS2-MRR6Z0).** Codex starts stdio MCP servers with a minimal
> allowlisted environment plus the entry's `env` table, so setup's `[mcp_servers.hotsheet]`
> entry (shared and local configs) also lists `env_vars`: `HOTSHEET_TERMINAL_ID`,
> `HOTSHEET_SERVER`, `HOTSHEET_SECRET`, `HOTSHEET_AGENT`, and `HOTSHEET_HOME` (so a terminal
> of a server with a non-default machine home does not send its shim to the default one).
> These are names only, never values; setup rewrites the entry, so older configs refresh.
> Where Codex hosts the session decides whose values those are. Observed on 0.166.0 with an isolated `CODEX_HOME`:
>
> - A TUI launched with any `--config` override (Hot Sheet's effort launch) or `--no-daemon`
>   hosts its own session. Its MCP servers and hooks are its children and see its
>   environment, so the forwarded identity is that terminal's.
> - A TUI launched without one (including `--model` alone) runs its thread on the shared
>   `codex app-server --managed-daemon`. MCP servers and hooks are daemon children that see
>   the environment of whichever process started the daemon, and `initialize` carries only
>   `clientInfo {name: "codex-mcp-client"}`, nothing per thread or per TUI.
>
> So the shim never trusts identity inherited through a shared host. A plugin declares such
> hosts in its manifest as `[mcp] shared_hosts = [{ program, subcommand }]`; Codex declares
> `codex app-server`. When the nearest ancestor (command lines read with `ps`, at most four
> levels) running a declared program has that subcommand among its later arguments, the shim
> ignores `HOTSHEET_TERMINAL_ID`, `HOTSHEET_AGENT`, `HOTSHEET_SERVER` and `HOTSHEET_SECRET`,
> finds its server through the instance registry, and holds a project-only lease. A
> daemon-hosted Codex session therefore shows MCP not connected rather than connecting the
> tab that started the daemon.
>
> **Codex terminals host their own session (HS2-4J7WCV).** Hot Sheet launches every Codex
> TUI with `--no-daemon` (the manifest's `[launch] args`), before any `--model` or effort
> `--config` the selection adds. The terminal drawer, `POST /terminals` and headless
> `hotsheet-cli launch codex` all use these arguments. Each tab's MCP server and hooks are
> then its own children and name its own terminal. Halt detection (§5.7) and native per-ticket
> Codex usage ([14](14-metrics-interface.md)) come from the session's own rollout (HS2-CYHAWB),
> so they cover every launch kind, with or without an effort or model.
> `codex queue` messaging still reaches a `--no-daemon` session under the same `CODEX_HOME`.
> `hotsheet-cli trigger codex` and AI commands use the app-server drive, not a TUI.
>
> **Hook guard (HS2-4J7WCV).** The hook applies the same classifier, so a user's own `codex`
> started in a Hot Sheet shell terminal can't credit a prompt to another tab. The classifier
> is `hotsheet_plugins::shared_host`, shared with the shim:
>
> - When the hook's `--agent` plugin declares shared hosts and the nearest such ancestor is
>   `codex app-server`, `hotsheet-cli permission-hook` ignores `HOTSHEET_TERMINAL_ID`.
> - A PermissionRequest there still reaches Hot Sheet, with no `terminal_id`. SessionStart
>   and SessionEnd report nothing.
> - It also names no inherited project (`HOTSHEET_PERMISSION_PROJECT`/`HOTSHEET_PROJECT`), which
>   belongs to whichever session started the daemon. The ask sends the hook input's `cwd`
>   instead, and the server files it under the registered checkout containing that directory
>   (`checkout:<id>`), falling back to the primary store when none contains it. That checkout's
>   tab, a remote tab included, shows the prompt; before, a Codex ask could land in another
>   project and never reach the remote tab it came from (HS2-HSFVHC).
> - Codex runs hook commands through a shell. Arguments after a shell script flag (`-c`,
>   `-lc`, `/C`) are therefore not program candidates, so the wrapper's `--agent codex` never
>   hides the daemon above it.
> - Claude declares no shared host, so its hooks never read the process table.
> - Windows reports no ancestors, so the guard and the shim's filter are Unix-only.
>
> **Following a moved server (HS2-HNXE38 reopen).** A Hot Sheet terminal outlives a server
> restart through its broker, so its `HOTSHEET_SERVER` route-back can name a dead port, and a
> restarted server listens on a new port. After any failed heartbeat a serverless shim
> re-reads the instance registry for its `--path` store and, when it names a different
> endpoint, moves the lease there and registers at once (keeping `terminal_id`). Proxy-mode
> shims (`--server`) never relocate. A project-mode shim follows the bootstrap server's
> instance record, reopens the same checkout after a restart, and routes later tool calls
> to that server without changing the checkout identity (HS2-TSXSH6).
>
> **Client display (HS2-670ADP).** The web client folds MCP presence into the existing
> terminal AI connection badge on drawer tabs and dashboard tiles; there is no separate MCP
> icon and no project-level indicator. The connection is either fully connected or it is
> not: the neutral `plug` only when the hook reported in **and** `mcp_connected` is true. A
> hook-only session gets the same 15 s grace, then keeps the plug in the warning tone with an
> accessible label that names what is missing ("MCP not connected", how to fix it), because its
> permission prompts still reach Hot Sheet (HS2-YHQM67); `unplug` is reserved for a session
> whose hooks never reported. The project's primary session adds a Lucide `heart` beside its plug (HS2-YHQM67, HS2-1WFGX1). A
> current server always serializes `mcp_connected`; one that omits it predates MCP presence and
> keeps the hook-only verdict (version skew). The client
> re-reads terminals on `mcp_presence` events, never by polling.

Ticket groups are part of the MCP and CLI surface below (HS2-PDSHNN, HS2-8CDFKR, HS2-9KZSD4):
`hotsheet_create`, `hotsheet_update`, and `hotsheet_batch` take `group` (a group id, or with
a checkout a name resolved through its group registry; `null` clears on update),
`hotsheet_query` takes `group` and `has_group`, and `hotsheet_groups` lists, creates,
renames, ungroups, merges, deletes, or migrates groups. A checkout without a connection
override supports full listing (`all: true`), removing the registry source after a merge
(`remove_source: true`), and deletion without deleting tickets (HS2-7Y4J3E). The CLI
equivalents and the routes are in [04](04-core-server-cli.md) §4.3. `hotsheet_milestones` (HS2-9PYNCN) lists, shows, creates,
edits, closes, and reopens the milestones of the launched or named checkout through the
checkout-scoped milestone routes, with or without a running server
([38](38-milestones.md) §38.6); without a checkout it refuses with
`milestone_registry_required`. HS2-A820C1 adds roll-ups to `list` and `show` (with the
project `time_zone` in `list`), `delete` (clears every member first) and `move_open`, the
`milestone` and `due_on` fields of `hotsheet_create`, `hotsheet_update` and `hotsheet_batch`
(a title resolves through the checkout's registry and never creates a milestone), and the
`milestone`, `has_milestone` and `due_before` filters of `hotsheet_query`.

AI tools reach the shared ticketing operations through MCP or the CLI.

- **MCP** — the `hotsheet_*` tool surface (create/update/get/query/claim/etc.).
  **Decided (maintainer, 2026-08-19): a small per-project MCP shim** spawned into
  each tool's config (as HS1 does with `channel.ts`), _not_ the server exposing MCP
  directly. This keeps the per-project namespacing (`hotsheet-channel-<slug>`) and
  the channel model tools already expect, and lets a tool reach the right project by
  its own config. The plugin's `mcp` capability writes the entry in the tool's
  config format.
- **CLI** — `hotsheet-cli` commands ([04-core-server-cli.md](04-core-server-cli.md) §4.4),
  for tools that shell out.

In project and proxy modes, the shim sends authenticated HTTP requests to the
running server. In serverless mode it calls shared ticketing operations against
the selected local store. The CLI uses the same domain crates for direct local
operations.

### 5.8.1 MCP tool inventory

The shim advertises these tool names through `tools/list` (HS2-JEZNSM). Run the
command entries with `hotsheet-cli`. For `coordination` commands, put
`--project <checkout-path>` before the subcommand. HTTP entries use the server's
authenticated routes. Provider actions require the named connection and its
corresponding capability. See `tools/list` for MCP argument names and command
`--help` for CLI flags.

| MCP tool                           | CLI command or HTTP route                                                                                                                                                                                                                              | Owning requirements                                                                         |
| ---------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------- |
| `hotsheet_advisory_claim_event`    | `provider-advisory-claim` with the `claim`, `renew`, or `release` action                                                                                                                                                                               | [External provider advisory claims](16-external-sync-interface.md)                          |
| `hotsheet_advisory_claim_status`   | `provider-advisory-claim` with the `status` action                                                                                                                                                                                                     | [External provider advisory claims](16-external-sync-interface.md)                          |
| `hotsheet_annotate_attachment`     | `annotate`                                                                                                                                                                                                                                             | [Ticket storage and media annotations](02-ticket-storage.md)                                |
| `hotsheet_announce`                | No CLI equivalent. Use `POST /announce` to broadcast to live Announcer subscribers.                                                                                                                                                                    | [Announcer and speech](04-core-server-cli.md)                                               |
| `hotsheet_assign`                  | `assign` for a Git store, `provider-assign` for a named connection                                                                                                                                                                                     | [Assignment and review requests](10-assignment-and-collaboration.md)                        |
| `hotsheet_batch`                   | `batch` for Git-store updates. Use `POST /checkouts/{reference}/batch` for checkout-scoped resolution across sources.                                                                                                                                  | [Batch ticket updates](04-core-server-cli.md)                                               |
| `hotsheet_checkouts`               | `checkout list`                                                                                                                                                                                                                                        | [Checkout registry](04-core-server-cli.md)                                                  |
| `hotsheet_claim`                   | `claim` for a Git-store ticket lease                                                                                                                                                                                                                   | [Ticket lease workflow](05-ai-tool-plugins.md)                                              |
| `hotsheet_claim_next`              | `claim-next` for Git-store work                                                                                                                                                                                                                        | [Queue and claim workflow](05-ai-tool-plugins.md)                                           |
| `hotsheet_close`                   | `close` for a Git store, `provider-close` for a named connection                                                                                                                                                                                       | [Ticket lifecycle](02-ticket-storage.md), [provider actions](16-external-sync-interface.md) |
| `hotsheet_confidence_report`       | `confidence-report` for a Git store. Use `GET /checkouts/{reference}/confidence-report` to aggregate a checkout's Git sources.                                                                                                                         | [Completion confidence](05-ai-tool-plugins.md)                                              |
| `hotsheet_copy`                    | `copy` for Git-store transfers                                                                                                                                                                                                                         | [Store and ticket lifecycle](02-ticket-storage.md)                                          |
| `hotsheet_create`                  | `new` for a Git store, `provider-new` for a named connection                                                                                                                                                                                           | [Ticket lifecycle](02-ticket-storage.md), [provider actions](16-external-sync-interface.md) |
| `hotsheet_delete_attachment`       | `attachment-delete`                                                                                                                                                                                                                                    | [Attachment lifecycle](02-ticket-storage.md)                                                |
| `hotsheet_delete_note`             | `delete-note` for a Git store, `provider-delete-note` for a named connection                                                                                                                                                                           | [Ticket notes](02-ticket-storage.md), [provider actions](16-external-sync-interface.md)     |
| `hotsheet_feature_settings`        | `settings get features.<id>`, `settings set features.<id>`, and `GET`/`PUT /feature-settings`                                                                                                                                                          | [Feature Areas](06-clients.md)                                                              |
| `hotsheet_get`                     | `show` for a Git store, `provider-get` for a named connection. Use `GET /checkouts/{reference}/tickets/{id}` for checkout-scoped lookup.                                                                                                               | [Ticket reads and the checkout API](04-core-server-cli.md)                                  |
| `hotsheet_groups`                  | `groups`                                                                                                                                                                                                                                               | [Ticket groups](35-ticket-groups.md)                                                        |
| `hotsheet_job_cancel`              | `job cancel`                                                                                                                                                                                                                                           | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_feed`                | `job feed`                                                                                                                                                                                                                                             | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_finish`              | `job finish`                                                                                                                                                                                                                                           | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_get`                 | `job show` with optional feed pagination                                                                                                                                                                                                               | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_list`                | `job list`                                                                                                                                                                                                                                             | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_progress`            | `job progress`                                                                                                                                                                                                                                         | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_start`               | `job start`                                                                                                                                                                                                                                            | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_step`                | `job step`                                                                                                                                                                                                                                             | [Jobs](33-jobs.md)                                                                          |
| `hotsheet_job_stop_watching`       | `job stop-watching`                                                                                                                                                                                                                                    | [Watch Jobs](33-jobs.md)                                                                    |
| `hotsheet_link_follow_up`          | `link-follow-up` for a Git-store source and target                                                                                                                                                                                                     | [Follow-up links](02-ticket-storage.md)                                                     |
| `hotsheet_milestones`              | `milestones`                                                                                                                                                                                                                                           | [Milestones](38-milestones.md)                                                              |
| `hotsheet_move`                    | `move` for Git-store transfers                                                                                                                                                                                                                         | [Store and ticket lifecycle](02-ticket-storage.md)                                          |
| `hotsheet_note_doctor`             | `note doctor`                                                                                                                                                                                                                                          | [Note diagnostics](04-core-server-cli.md)                                                   |
| `hotsheet_phase_report`            | `phase-report` for a Git store. Use `GET /checkouts/{reference}/phase-report` for the checkout aggregate.                                                                                                                                              | [Started phases and time reporting](04-core-server-cli.md)                                  |
| `hotsheet_provider_copy`           | `provider-copy`                                                                                                                                                                                                                                        | [Cross-provider transfers](16-external-sync-interface.md)                                   |
| `hotsheet_provider_move`           | `provider-move`                                                                                                                                                                                                                                        | [Cross-provider transfers](16-external-sync-interface.md)                                   |
| `hotsheet_provider_outbox`         | `provider-outbox` list, retry and discard on a running host; serverless `--path` forwards to the store's host                                                                                                                                          | [Jira write-behind controls](25-write-behind-sync-plan.md)                                  |
| `hotsheet_provider_usage`          | `provider-usage` on a running host                                                                                                                                                                                                                     | [AI provider allowances](05-ai-tool-plugins.md)                                             |
| `hotsheet_providers`               | `providers --json`                                                                                                                                                                                                                                     | [Provider connections and capabilities](16-external-sync-interface.md)                      |
| `hotsheet_query`                   | `ls` for a Git store, `provider-ls` for a named connection. Use `GET /checkouts/{reference}/tickets` for an aggregate or paged checkout response.                                                                                                      | [Indexing and query](03-indexing-and-query.md), [checkout API](04-core-server-cli.md)       |
| `hotsheet_release`                 | `release` for a Git-store ticket lease                                                                                                                                                                                                                 | [Ticket lease workflow](05-ai-tool-plugins.md)                                              |
| `hotsheet_remotes`                 | `remote` subcommands for identity, list, registration, review, revocation, checkout discovery, machine readings, and session status or renewal                                                                                                         | [Remote access and server registration](08-distributed-and-remote.md)                       |
| `hotsheet_rename_attachment`       | `attachment-rename`                                                                                                                                                                                                                                    | [Attachment lifecycle](02-ticket-storage.md)                                                |
| `hotsheet_renew`                   | `renew` for a Git-store ticket lease                                                                                                                                                                                                                   | [Ticket lease workflow](05-ai-tool-plugins.md)                                              |
| `hotsheet_repair_attachment_names` | `doctor --repair-attachment-names` (one corrupt ticket's store)                                                                                                                                                                                        | [Unsafe attachment-name repair](17-ticket-file-format.md)                                   |
| `hotsheet_report_not_working`      | `provider-report-not-working` for a connection that supports the report                                                                                                                                                                                | [Provider-native reports](16-external-sync-interface.md)                                    |
| `hotsheet_repository_size`         | `checkout repo-size --json`                                                                                                                                                                                                                            | [Repository size reporting](04-core-server-cli.md)                                          |
| `hotsheet_resolve_checkout`        | `checkout resolve`                                                                                                                                                                                                                                     | [Checkout registry](04-core-server-cli.md)                                                  |
| `hotsheet_resource_claim`          | `resource` subcommands for acquiring, renewing, releasing, showing, or listing claims                                                                                                                                                                  | [Machine resource claims](36-resource-claims.md)                                            |
| `hotsheet_restore`                 | `restore` for a Git store, `provider-restore` for a named connection                                                                                                                                                                                   | [Trash lifecycle](02-ticket-storage.md), [provider actions](16-external-sync-interface.md)  |
| `hotsheet_set_attachment_metadata` | `attachment-metadata`                                                                                                                                                                                                                                  | [Attachment metadata](02-ticket-storage.md)                                                 |
| `hotsheet_speculation`             | `coordination speculation-policy`, `coordination speculation-status`, `coordination speculation-explain`, `coordination speculation-result`, `coordination speculation-sync`, `coordination speculation-rebase`, and `coordination speculation-reopen` | [Speculative prerequisite workflow](05-ai-tool-plugins.md)                                  |
| `hotsheet_sync_health`             | `sync --status --json`                                                                                                                                                                                                                                 | [Store synchronization health](02-ticket-storage.md)                                        |
| `hotsheet_targets`                 | `orchestration` subcommands by action. See the owning chapter for the target, run, policy, planning, and other command and route families.                                                                                                             | [Orchestration projects](26-orchestration-projects.md)                                      |
| `hotsheet_update`                  | `edit` for a Git store, `provider-edit` for a named connection                                                                                                                                                                                         | [Ticket lifecycle](02-ticket-storage.md), [provider actions](16-external-sync-interface.md) |
| `hotsheet_worker_plan_dispatch`    | `coordination plan-dispatch`                                                                                                                                                                                                                           | [Worker plan and dispatch](05-ai-tool-plugins.md)                                           |
| `hotsheet_worker_plan_events`      | `coordination plan-events`                                                                                                                                                                                                                             | [Worker plan events](05-ai-tool-plugins.md)                                                 |
| `hotsheet_worker_plan_replace`     | `coordination plan-replace`                                                                                                                                                                                                                            | [Worker plan revisions](05-ai-tool-plugins.md)                                              |
| `hotsheet_workers`                 | `coordination workers`                                                                                                                                                                                                                                 | [Worker view and change cursor](05-ai-tool-plugins.md)                                      |

## 5.9 Other HS1 concepts to carry over (evaluated)

Per the ticket's "evaluate other AI-tool interface concepts to carry over":

- **Worklist-as-file** (`worklist.md`) — keep. The file-based contract lets _any_
  tool participate without the API.
- **Auto-context** (HS1 docs/4 §4.18) — **keep; critical (HS2-25).** Per-category and
  per-tag guidance the user configures is **injected into the generated worklist**
  so the AI tool gets the right context automatically for each ticket. It rides the
  worklist-as-file contract (the guidance is composed into `worklist.md` during
  generation — [03](03-indexing-and-query.md) §3.6), so it works for every tool with
  no per-tool code. **Built (HS2-BZBVAS):** HS1-compatible read-time category
  defaults plus global/shared/local overrides are resolved once in
  `hotsheet_ticketing::auto_context`; an explicit empty entry suppresses a default,
  category matching is exact, and tag matching is case-insensitive with matched tags
  sorted by key. The computed structured `{source,key,text}` blocks are returned by
  REST and both MCP modes for get/query/claim and rendered beneath each generated
  worklist row. They are never persisted in a ticket or the index. For investigation and research
  (HS2-8N6YJG), the built-ins keep the ticket focused on findings. They ask for a primary source or
  reproducible observation for decisive findings, the tradeoff behind each recommendation, and
  links to follow-up tickets for proposed work. Short factual findings stay concise. **Settings UI
  (HS2-6HNKGA):** Project Settings › Ticket guidance shows the effective guidance for the
  project's categories and every configured tag, with the scope that supplies each entry.
  You can edit, turn off, reset, add, and delete entries there. It writes one scope's array
  through the settings registry ([06](06-clients.md), [04](04-core-server-cli.md) §4.7.1).
- **Skills/instructions generation** for editor tools (Cursor/Copilot/Windsurf) —
  keep; it's the whole Tier-B story and already tool-agnostic in HS1.
- **Assigned worker loop + worktrees** (the `/hotsheet-worker` skill) — keep the
  claim/lease + worktree isolation + "worker never merges, the main agent
  integrates" model. Drop the retired imperative worker-pool orchestration (HS1
  moved to prompt-driven, docs/90 partial retirement); keep it prompt-driven.
  **Reversed for orchestration projects (HS2-YCJDEB, decided 2026-11-03).** An
  orchestration project may start, refill and wind down AI sessions imperatively,
  inside a checked-in throughput policy and delegated grants
  ([26](26-orchestration-projects.md) §26.8). The reason: balancing priority,
  machine resources and tool limits across several projects, and filling time spent
  waiting on CI, needs a scheduler that counts sessions, which a prompt cannot do
  reliably. The decision above still holds inside one project: sessions the
  orchestrator starts join the same dispatcher, integrator and worker roles, the
  dispatcher still assigns each exact ticket, and an ordinary project without an
  orchestration policy stays prompt-driven.
  **Built (HS2-GDJXGZ).** Starting, listing, safe-point checks, winding down and a
  person's takeover of those sessions are in [26](26-orchestration-projects.md)
  §26.16. A session still launches through the plugin's interactive launch described
  in §5.4 and takes up its role by running the same role skill a person would invoke;
  the orchestrator decides only that it starts and when it may stop.

- **Telemetry/cost attribution & the Announcer** — defer (they ride Claude's OTLP
  stream; port later as their own tickets, tool-agnostic where possible).
- **Commands Log** transcript of triggers/permissions/shell runs — keep; plugins
  emit, the host owns the log shape.

**Assigned worker handoff (HS2-W3TKX9, HS2-7E5R4A).** In a parallel Codex/Claude session, the
runtime-designated assignment authority (dispatcher in three-role mode, integrator
in legacy mode) assigns an exact ticket after checking dependencies and file overlap. The
worker uses a separate ticket branch and worktree linked to the same ticket store,
claims that ticket, verifies and commits the branch, then writes an `Integration
handoff` ticket note naming its full commit SHA, branch, machine-local worktree
location, checks, and follow-ups. It releases the claim while the ticket remains
Started. The integrator owns merge or cherry-pick, push, CI confirmation, ticket
completion, and worktree removal. Claims coordinate ticket ownership; worktrees
isolate code changes. No worker independently completes a ticket from its branch.
`crates/hotsheet-plugins/src/tests.rs # hs2_w3tkx9_worker_skills_require_integration_handoff`
checks both skill variants and the completion boundary.

**Main-branch integrator (HS2-BNSQF9, HS2-7E5R4A).** The `/hotsheet-integrator` skill keeps one
integrator in `main`. It publishes the safe base, blockers and in-flight scopes for
the dispatcher; in legacy mode only, it also assigns exact tickets. On handoff it verifies the stored note, branch, SHA, and
released claim. It serializes integration, tests the resulting main commit, pushes
under the repository policy, and waits for a covering green CI run before removing
the clean worker worktree and completing the ticket. A failed handoff leaves the
ticket Started with a specific recovery note. Hot Sheet notifications trigger a
store read; there is no fixed-interval queue polling.
`crates/hotsheet-plugins/src/tests.rs # hs2_bnsqf9_integrator_skills_preserve_main_ownership`
pins the mirrored skills and integration boundary.

**Handoff return route (HS2-J81Y9W).** Every assignment records an exact recipient and
one supported route: the native parent channel within the same tool's agent tree,
or a live Hot Sheet terminal connection whose `GET /connections` entry advertises
`message` for the expected integrator session. Separate Codex and Claude sessions
do not share the native parent channel. With a running local server, the worker can
use `hotsheet-cli -C <shared-store> terminal message <integrator-terminal-id> --text "<slug>"`.
It first writes the durable handoff and releases its claim, then sends only the
ticket slug. The integrator reads the store before acting. The terminal route uses
the existing session-push adapters in [13 §13.12](13-drive-transport-interface.md#1312-messaging-a-live-interactive-session-session-push-hs2-pej962);
an unconfirmed receipt does not establish that the integrator acted.

Without a supported recipient, or after failed or unconfirmed delivery, the worker
reports the delivery state and asks for human relay: resume the integrator and give
it the ticket slug to read from the shared store. An independent Codex Work/app
session without an advertised terminal connection uses this fallback: HS2-4H7D8D
found no general address for an independent app session, so human relay remains
required. Shared-store notes and the notification feed alone do not wake independent
sessions. Human notes on a Started Git ticket are delivered to the claimed or
primary session (HS2-25TP3N, see Human ticket feedback delivery above); AI-written
handoff notes between independent sessions are not delivered automatically, and
this workflow does not poll the queue on a timer.
`crates/hotsheet-plugins/src/tests.rs # hs2_j81y9w_role_skills_require_addressed_handoff_delivery`
pins the route choices, fallback, and note-before-release-before-cue ordering.

**Per-assignment route (HS2-HM9FRV).** `coordination assign` optionally accepts
`--return-route <native:...|terminal:...|human>` together with
`--route-evidence-note <id>`. The integrator first checks that the selected CLI
supports the flags and writes a regular note on the exact ticket, authored with its
integrator id. With dispatcher authority (HS2-TWZW7X) the dispatcher, as the active
assignment authority, authors that evidence for new operations instead; the default
handoff return route stays the integrator's registered route. The note starts with `## Assignment return route` and contains JSON
identifying the operation, worker, worker generation, and exact route. Assignment
checks those fields and the author against the requested reservation. The note is
durable address evidence; transport reachability still requires checking the exact
native parent or advertised terminal connection. When both flags are omitted, a new
assignment copies the integrator's registered route. A replay without an override
keeps its original route even if registration changed; a conflicting override is
refused without changing the coordination state. Overrides do not change the global
registration or the state schema. Older CLIs continue to use the registered default.

### 5.9.1 Continuous local integrator/worker sessions (HS2-76VMYG)

The repository-local role skills keep an active agent session running between exact
assignments. Either role can start first. A worker invoked without a slug announces
availability and waits; it does not claim an arbitrary queue item or infer that Up
Next is empty. The integrator discovers waiting workers and retained handoffs,
reviews dependency/file overlap, assigns one exact ticket per worker, and serializes
main integration. Workers return to availability after durable handoff and claim
release while earlier tickets may remain in CI. Tentative multi-ticket planning and
a graphical worker board are separate work; this runtime has one active assignment
per worker.

Both skills preflight `hotsheet-cli coordination --help` on the selected executable.
An older installed CLI is a capability blocker, not an empty queue. The integrator
supplies a verified updated executable. In an HS2 source checkout an isolated
`cargo build -p hotsheet-cli` yields `<build-checkout>/target/debug/hotsheet-cli`;
other code projects use their installation method's maintained artifact/upgrade
command. Workers neither assume those projects are Cargo workspaces nor install
globally or restart the running host.

`hotsheet-cli -C <shared-source> coordination --project <shipping-checkout> setup`
idempotently creates versioned local state under the code Git common directory's
`hotsheet-coordination/`. All code worktrees share that directory; it identifies the
code project, not a ticket provider. The pool persists and validates the canonical
selected-source identity. A different `-C` source cannot silently join the same pool.
Its schema uses qualified `(connection_id, native_id)` references, session generations,
operation ids, availability deadlines, return-route identifiers, and typed handoff
evidence (a code commit or findings note id);
it stores no session credentials or ticket content.
The first `Coordinator::open` with a schema-three executable immediately migrates
version-one or version-two state, preserving pending code CI and original findings,
and persists schema three. This also happens for `status` and `setup`. Schema three
is a semantic fence: older schema-two mutators do not recognize returned findings
and could incorrectly resolve an original record. Both older versions therefore
refuse the upgraded state. Stop old waiters and switch all members to the verified
schema-three artifact before any live pool open; checking `coordination --help`
alone does not prove this capability (HS2-A1F615/HS2-AEBJYN).

**Moved checkouts and stores (HS2-67N8SJ).** The pool's `project_id` and `source_id`
derive from the checkout and store paths. Moving either one changes the recomputed ids.
Every open, under the pool lock, migrates the stored ids only when the machine's
checkout registry (`$HOTSHEET_HOME/checkouts.json`, read-only here) proves both.

- **Project:** the stored project id is this checkout's id, or the durable registry id
  of the checkout registered at this shipping root. `checkouts relocate` keeps that id.
- **Source:** following that checkout's `sourceAliases` from the stored source's
  connection id reaches a Git source the checkout links at the current store path.
  The connection id is the 16-hex prefix of the stored hash. Following stops on a cycle.

A migration rewrites only the two ids and appends one provenance line to
`hotsheet-coordination/identity-migrations.log`; the pool schema does not change.

**Ticket references (HS2-M9AYEA).** Each record names its ticket by
`(connection_id, native_id)`, and a store move changes the connection id too. The same
registry proof also moves those references. A record's connection id that differs from
today's store connection is rewritten only when that checkout's `sourceAliases` chain
leads from it to today's store; any other connection is left unchanged and reported.

- Both the automatic in-lock migration and `repair-identity` do this. `repair-identity`
  also handles a pool whose ids are already current but whose records still name an
  older connection, as a hand-edited pool did.
- `repair-identity` also rewrites the batch ledger's (`batches.json`) references.
- It reports `ticket_ref_evidence`, `ticket_refs_migrated` (the count a dry run would
  move) and `unresolved_ticket_connections`, and logs one provenance line.
- Without this, `retire-finished` skipped every such record as "another source", and its
  stale scopes kept refusing overlapping assignments.

An assignment refusal for an ineligible ticket names each reason: not in Up Next, a status
that cannot be selected for work, a blocker, or another worker's live claim.
Any other mismatch is refused as before ("incompatible coordination state" or "bound to
another source"), and the error names the headless recovery:
`hotsheet-cli -C <store> coordination --project <repo> repair-identity [--dry-run]`.
That command prints the stored and current ids, the evidence, and whether they are
equivalent. Without `--dry-run` it migrates a proven pool with the same proof. It
never creates a pool. It exits nonzero for an unproven pool and leaves the pool unchanged;
it never force-rebinds. `scripts/push.sh` refuses a mismatched pool with
`Incompatible coordination pool or ticket source`, naming the same command. In a linked
worktree without its own `.hotsheet2/store` link, `push.sh` resolves the source store
through the shipping checkout's link before falling back to the repo path, so
`--source-store` is no longer needed there.

Use the same prefix, with `--project` before the subcommand:

| Command                                                                                                                                                                                                                                                        | Effect                                                                                                                                                                             |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `register --role <role> --id <id> --session <generation> --route <return-route> --lease-seconds <seconds>`                                                                                                                                                     | Announce or renew availability for this live invocation; route recipients must be verified as described above.                                                                     |
| `next --role worker --id <id> --session <generation> --route <return-route> --lease-seconds <seconds>`                                                                                                                                                         | Announce availability and block until this exact generation has an assignment or the run ends.                                                                                     |
| `next --role integrator --id <id> --session <generation> --route <return-route> --lease-seconds <seconds> --after <cursor>`                                                                                                                                    | Reconcile durable state, then block until a semantic local event changes it. Omit the cursor for an initial snapshot.                                                              |
| `status`                                                                                                                                                                                                                                                       | Read worker availability, qualified reservations, retained handoffs, integration/CI phases, and selected-source queue facts.                                                       |
| `assign --id <integrator> --session <generation> --worker <id> --worker-session <worker-generation> --operation <unique-id> --connection <source> --native-id <native-id> --slug <slug> --base <full-sha> [--return-route <route> --route-evidence-note <id>]` | Reserve one exact assignment after the integrator's scope review. A retried operation id returns the same reservation. An override requires matching addressed evidence.           |
| `worker --id <id> --session <generation> --assignment <id> --phase <phase> [--commit <full-sha> \| --findings-note <note-id>]`                                                                                                                                 | Acknowledge the real claim, durable code or findings handoff/release, or blocker. This is not itself a ticket claim.                                                               |
| `mark --id <integrator> --session <generation> --assignment <id> --phase <phase>`                                                                                                                                                                              | Record code integration/CI or findings verification, then resolution after ticket completion. Multiple code CI records may coexist.                                                |
| `recover --id <integrator> --session <generation> --assignment <id> --evidence-note <note-id> --inspected`                                                                                                                                                     | Fence a stale reservation only after inspecting and preserving its ticket/worktree/commit. The selected local source must have no live claim and must contain the inspection note. |
| `review-return --id <integrator> --session <generation> --assignment <id> --evidence-note <note-id> --inspected [--ticket-branch <ref>]`                                                                                                                       | Preserve a reviewed handoff and fence its integration, permitting a new stable correction assignment (HS2-65ETRJ). Abandons an admitted handoff's admission (HS2-K3D6CP).          |
| `retire-finished --id <integrator> --session <generation> [--dry-run]`                                                                                                                                                                                         | Retire every non-done assignment whose selected-source ticket is closed, including review returns and findings handoffs, with an inspection note on each ticket (HS2-V9BXWF).      |
| `merge-pending-prune [--remote <name>] [--shipping <ref>] [--apply] [--no-fetch]`                                                                                                                                                                              | Report, and with `--apply` delete, integrated `merge-pending/<SLUG>` branches of closed tickets; no pool (HS2-ZTG8FD).                                                             |
| `finish --id <integrator> --session <generation> --reason <reason>`                                                                                                                                                                                            | End the run only when no work/handoff/CI remains in flight; waiting workers receive the outcome.                                                                                   |
| `leave --role <role> --id <id> --session <generation>`                                                                                                                                                                                                         | Withdraw availability on final exit without erasing assignments or handoffs. `setup --resume` explicitly reopens a stopped run.                                                    |

Each assignment in `coordination status` carries an ordered `transitions` history
(HS2-4273QB). A successful Offered, Accepted, Handoff, Verifying, Integrating, CI,
Done, Blocked, or Review return mutation records its RFC 3339 instant and the known
role/id. Retries of the same transition do not append another event. Older assignments
without this field remain readable and display an empty history; their timing remains
unknown unless independent ticket evidence supplies it.

`next` re-registers the session from its own `--route` and `--lease-seconds` flags; it
does not inherit what an earlier `register` recorded. Omitted flags keep their CLI
defaults (`human` relay and 120 seconds), so a bare `next` silently replaces a verified
terminal or native route and shortens availability. The worker and integrator workflows
therefore pass the same explicit route and lease (10 to 3600 seconds, the longest for
long gates) on `register` and on every `next`, reconnect, and renewal (HS2-CP6GWA). The
public CLI defaults and the state schema are unchanged.

The local default-source CLI checks eligibility before offering an assignment,
requires the assigned worker's live ticket claim before `accepted`, and requires
explicit claim release plus an `Integration handoff` note naming the full commit
before a code `handoff`. Assignment eligibility (including a worker's other claims),
acceptance and every acceptance replay, and stale recovery compare fresh full-precision
ticket timestamps after the relevant ticket reads (HS2-35R7M3). A claim expiring at
or before that instant is available; its fractional remainder is never extended by
the separate integer mailbox availability/wake clock. Expiry alone still does not
satisfy the explicit release required by handoff or blocked reporting.
For findings, the worker uses `--findings-note` with the id
of a nonempty `NoteKind::Regular` `## Findings handoff` note on that exact qualified
ticket and releases its claim first. The integrator must hold the exact live ticket
claim to mark or replay `verifying`; it compares the full timestamp, including
fractional seconds, and rechecks the note kind and evidence.
The optional `preflight` command (HS2-NNSWDS) accepts a machine-local JSON file bound
to the qualified ticket, exact assignment scope, claim-attempt id, ticket update time
and last note id. It verifies the live claim and `initial_testing` phase. Code evidence
also names the worktree, branch, full commit/tree and risk tier; the command checks
clean source, assignment-base ancestry, declared path/section scope and the
exact-tree root gate marker. Findings evidence supplies a proposed nonempty findings
note and requires no commit or code gate. Both kinds attest latest-instruction,
requirements and coverage review and list unresolved findings with existing follow-up
tickets. For rendered web code, the worker attests inspection of the real parent,
affected states and wide/medium/narrow/resize viewports; a ticket with reference
attachments also needs a matching after attachment. These subjective reviews remain
explicitly self-attested. The report classifies checked facts and attestations;
failed checks name a repair. `--publish` repeats preflight, refuses intervening notes
or claim loss under the ticket mutation lock, atomically writes its note and releases
the exact claim, then records mailbox Handoff. Exact-evidence replay is idempotent.
The worker can take independent work immediately after the durable released handoff.
Older runtimes retain the manual note, release and `worker --phase handoff` path. The
integrator still reviews the result and may return it.

The ticket must be Completed or Verified before `done`. Findings never enter
`integrating` or `ci` and require no empty commit,
push, or remote CI. Existing ticket claims remain authoritative. A mailbox phase does
not complete a ticket. Availability expiry never reallocates an in-progress ticket:
the integrator must inspect its artifacts and record a recovery note first. Old
session generations cannot acknowledge replacement assignments.

Reviewed code and findings handoffs can be explicitly returned for in-scope
corrections (HS2-65ETRJ/HS2-AEBJYN). Code returns require Handoff; findings permit
Handoff or Verifying. Before returning Verifying, explicitly release the integrator
claim, even after lease expiry. The exact live integrator adds a nonempty regular
`## Review return` note to the assigned ticket, naming the assignment id and original
evidence (full code commit or exact findings note id) as whitespace-separated tokens,
plus preserved artifacts and corrections. Original findings must still be a nonempty
regular `## Findings handoff` note on the exact qualified ticket.

`review-return` checks source and absence of a live claim under the ticket mutation
lock, retaining original typed evidence in Blocked state with the review note id.
An identical return replays without altering a later assignment or claim; conflicting
evidence is rejected. A NEW stable `assign` operation reserves corrections. The
original remains fenced from verification, integration and Done, even after the
corrected ticket completes. A return inside a scheduler-driven orchestration run keeps
the run unfinished and its correction is placed again by the orchestrator (docs/26
§26.24, HS2-ESVYQH). Integrating, CI and ordinary blocked records cannot be
returned. Existing fields are reused, but the schema-three startup fence still
applies before opening the pool; old mutators are not semantically compatible.
A returned code handoff that carries an admitted `completion_operation` leaves batch
integration for good. After the durable return, the command abandons that admission
on the ticket remote through the registered checkout (`--ticket-branch`, default
`refs/heads/main`) and prints `{assignment, completion_operation, admission}`. If it
stops between the two halves, replaying the same return repairs it
(HS2-K3D6CP; docs/34 Batch member admission).

The coordination library returns typed review-return refusals for malformed
input, missing assignments, unavailable source support, stored-state problems and
review conflicts. CLI diagnostics retain their existing wording (HS2-J6MP01).

`next` subscribes to filesystem events before reading snapshots, so either startup
order and reconnect after a lost cue reconcile durable state. Queue edits, source
configuration changes, and known claim-expiry deadlines wake it; overflow/rescan
events force reconciliation. Availability lease deadlines renew only the local
registry, without queue scans or network requests. Semantic cursors ignore those
heartbeats. A duplicate live wait for the same worker/session is rejected by an OS
file lock, which is released even on process death. An active yielded CLI wait is
kept running; an ended Codex Work/app turn is not resurrected (HS2-4H7D8D).

Queue observation and claim/handoff verification initially support the selected local
Git source. `local_queue: null` means an unsupported provider query path, never empty;
enabled additional sources appear in `uncovered_sources` and prevent `drained`.
The additive `coverage_gaps` list in the snapshot, `coordination status`/`workers` and
`GET /checkouts/{reference}/workers` reports each of those sources once (HS2-83KFB5), keyed by
connection id. Its `name` is the connection's own name, else its provider descriptor name
(`GitHub owner/repo`), else the provider and locator, or a local store's directory. Its
`reason` is one of:

- `unsupported`: the provider has no coordination by design;
- `failed_read`: missing, invalid or mismatched configuration or metadata, which may recover;
- `unobserved`: a Git source or store this pool does not observe.

`details` carries the metadata-only reason codes. A gap means that source's workers, claims and
assignments are not shown; it never means ticket access failed or that a worker is known to
be missing. `connection_coverage: false` stays the separate, explicit unknown for live
connection observation. The Workers view presents these as described in
[06](06-clients.md) (HS2-7WE7CQ).
HS2-3ETJ26 owns provider-native query, claim-verification, and genuine event adapters.
HS2-53Q87P adds an explicit authenticated GitHub Up Next preview in Workers.
Its checkout-qualified read and source-change subscription are independent of the
local mailbox, the uncovered-source list and the drained predicate.
Its native claim and authenticated event/setup prerequisites are HS2-BPKM76 and
HS2-SGQ183. Additive `source_support` snapshot entries expose registry-only implementation
support (HS2-FG7ZMF): canonical provider capabilities (with the host-dependent
`write_behind` always false, HS2-15RTJ9), native query/evidence-read support,
current queue/claim/event verification support, configuration state and explicit reasons.
A source with Up Next names its `up_next_label` (GitHub `up-next`, a Jira source's
configured label, default `up-next`; HS2-W95F5Z); the field is omitted otherwise.
These entries never resolve an adapter, credential or external ticket, and do not prove
remote availability or authorize a mailbox transition. Disabled, missing, invalid and
reconfigured source metadata stay distinct; an unregistered connection gets an explicit
unknown-source error. Additional Git stores remain outside the selected local observer.
Older snapshots omit `source_support`; reading them defaults this field to an empty report,
without changing the persisted pool schema or role versions. Foreign-source assignment
replay, handoff, recovery, review-return and code/findings completion remain rejected before
state mutation. HS2-SGQ183 (GitHub) and HS2-J3N1TR (Jira, GitLab) add signed ingress;
server descriptors report `watch:true` only after a verified, re-read delivery in the
current server process. Git retains its implemented watch capability in coordination.

**External source coverage (HS2-SFQ7C0).** An external source is _covered_, and leaves
`uncovered_sources`, only while all of these hold; when any is missing it stays uncovered
(fail-closed) with the matching reason:

1. the connection is enabled, its descriptor validates and checkout metadata agrees
   (otherwise `source_disabled`, `provider_descriptor_unavailable` or
   `checkout_source_metadata_mismatch`);
2. it has an Up Next selector, `capabilities.up_next`: GitHub's label or a Jira source's
   per-source label. GitLab has none, so it stays uncovered for automatic dispatch
   (`up_next_unsupported`);
3. it is bound to a claim backend (`resource source bind`, project binding first, then
   machine; HS2-3SJ8JX), so process claims are real (`native_claims_unsupported`
   otherwise; reported as `claim_verification`);
4. a live server on this machine verified and re-read a signed delivery from this exact
   source (connection id, provider, locator and webhook key reference) during its current
   process (`coordination_events_unavailable` otherwise; reported as
   `event_subscription`).

Each server mirrors its in-memory proof set, metadata only (never a key value or digest),
to `<machine home>/coordination-watch/<pid>.json`; a key-reference change withdraws it.
A proof counts only while an instance record names that live pid and the proof is not
older than the record, so a stopped, crashed or restarted server proves nothing until its
own next verified delivery. A covered source reports `queue_observed:true`. Waits also
watch the proof directory, so publishing or withdrawing a proof wakes them; snapshots and
waits read local files only and never a provider. `coordination finish --reason drained`
is the one explicit read: for each covered source it queries the provider's open Up Next
and lists the bound backend's live claims once, refusing `drained` when either is
non-empty or the read fails. `finish --reason blocked` reads nothing. A webhook key whose
value is rotated under the same reference is only noticed by the server; the coordinator
keeps the proof until that server withdraws it (HS2-DG8CNX).
This workflow adds no timer network polling. Remote CI completion needs an actual
supported status/event route or human cue; without one the integrator reports the
specific pending CI and unavailable wake route instead of reporting exhaustion.

#### Dispatcher assignment authority (HS2-TWZW7X)

Long review, gates and CI no longer delay refilling workers: an optional dispatcher role
can own assignment while the integrator keeps integration. Exactly one **assignment
authority** is in force per pool, recorded as `authority`:

- `integrator` (legacy and default): the integrator assigns, as above. Every pool at
  schema three or older has this authority. A dispatcher may not register or assign.
- `dispatcher`: one live dispatcher generation owns `assign`; the integrator's `assign`
  is refused. The integrator keeps `mark` (integration, verification, CI, done),
  `review-return`, `recover`, `finish`, push and CI completion. Recovery of an
  interrupted reservation stays with the integrator in both modes because it inspects
  the preserved artifacts; expiry never reassigns automatically.

Workers keep their exact atomic ticket claims, and every role uses the same durable,
source-qualified assignment records, operation-id replay and filesystem-event waits; there
is no second scheduler store. A duplicate dispatcher generation is refused while the live
one holds the lease; a replacement may register only after it expires or leaves, and the
old generation's assignment replays are then fenced. A released handoff frees the worker
for its next assignment while earlier operations stay Handoff, Integrating or CI; each
worker holds at most one Offered/Accepted assignment and keeps every historical record.

The integrator publishes an **integration report** with `publish`: the latest safe shipping
base (full SHA), qualified tickets it blocks from new work, and repository-relative path
scopes held by serial integration or review. The report records the publishing integrator
generation; after an integrator replacement the dispatcher is refused until the new
generation republishes. In dispatcher mode `assign` additionally requires, under the state
lock: the published base; a ticket outside the blocked list; at least one declared `--scope`
path that overlaps neither an in-flight scope nor any pending (not Done, not review-returned)
assignment's scope, comparing whole path components (or reviewed sections, below). The existing eligibility, claim, worker-generation,
stopped-run and unsupported-source checks still apply. Under either authority, `assign` also
requires every `blocked_by` dependency to be closed in the selected source, as automatic
selection does (HS2-BSYW6F). The refusal names each open or unknown dependency by slug, id and
status (HS2-PWDXB6). An open dependency is satisfied when the new assignment stacks on it
(HS2-0H90R3). Its pending assignment must have handed off code and be in handoff,
verifying, integrating or CI, and the requested `--base` must contain that handoff commit
(`git merge-base --is-ancestor`). This lets the same worker continue from its own handed-off
ticket, or the next ticket of a reviewed batch start on the earlier one, in order. A
dependency that is still being worked, blocked, suspended, returned for review or done
without being closed, or whose commit the base lacks, is still refused and named. The refusal
names the stacking option. This does not change an exact `claim`, which may re-evaluate a
`blocked_reason` (HS2-BAK4BC). Every reservation check runs at one
serialized boundary: under the selected source's ticket transaction and then the
coordination state lock (the order review returns use), after the caller is verified as the
current assignment authority, from fresh ticket reads. A concurrent authority switch,
dependency reopen or claim therefore cannot slip between the checks and the reservation.
Explicit return-route evidence for a new operation must be authored by that active
assignment authority (the dispatcher here, the integrator in legacy mode) and still name the
exact operation, worker, worker generation and route. A reserved operation's route is
immutable across authority changes: replaying it with its full original arguments, including
the original evidence note, succeeds for whichever authority now holds the role, even after
an authority switch or a different dispatcher identity takes over, because the replay only
acknowledges the identical durable reservation. Its evidence must still address that exact
operation, worker, generation and route, and a different route is a different operation.
The reservation reads the clock inside that serialized boundary and again after ticket
validation, before the final authority and worker availability checks. Neither waiting
behind a held ticket mutation nor slow eligibility reads can authorize a reservation after
availability expires. A replay also rechecks its current authority after validation.

Either role may start first. A dispatcher `next` on a pool without dispatcher authority does
not register; it waits on genuine state events and reports why, then registers when the
integrator enables the authority. That registration is atomic with the authority check: if
the integrator returns authority in between, the same waiter stays unregistered and keeps
waiting, while duplicate or stale generations remain conflicts. An unregistered waiter has
no lease to renew, so only genuine events and real peer or claim deadlines wake it; it never
spins on an elapsed deadline. Snapshots add `live_dispatcher` and `dispatch_blockers`,
explicit reasons the dispatcher cannot reserve work now (for example
`assignment_authority_is_integrator`, `no_live_dispatcher`, `no_integrator_registered`,
`no_safe_base_published`, `integration_report_from_replaced_generation`,
`no_available_worker`, `selected_source_queue_unsupported`, `stopped`), never an
empty-queue inference. Older readers default both fields.

**Schema and rollout.** New fields are additive and omitted at their defaults, so a pool with
integrator authority keeps being written as schema three, field for field, and a schema-three
artifact keeps operating it; a schema-four executable never migrates a pool on open.
`coordination capabilities` reports supported schemas, roles and authorities without opening
the pool. Rollout: verify the candidate's capabilities; stop every waiter and switch all
participants to that one artifact (the pool stays schema three); then the exact live
integrator runs `authority --mode dispatcher --all-participants-upgraded`, which persists
schema four. Schema-three artifacts refuse a schema-four pool without rewriting it, so two
assignment authorities or mixed-version mutators cannot coexist. `authority --mode
integrator` returns assignment to the integrator only when no dispatcher session is live; it
stays schema four and never downgrades. Version six or newer is refused. Candidate builds
are exercised only on disposable, independently initialized projects and stores: a linked
worktree shares the live checkout's Git common directory and therefore its pool.

| Command                                                                                                                                                                      | Effect                                                                                                           |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `capabilities`                                                                                                                                                               | Print readable schemas, written schemas, roles and assignment authorities without opening the pool.              |
| `authority --id <integrator> --session <generation> --mode <integrator\|dispatcher> [--all-participants-upgraded]`                                                           | Switch assignment authority as the exact live integrator (see rollout).                                          |
| `publish --id <integrator> --session <generation> --base <full-sha> [--blocked <connection:native>]… [--in-flight <path>]… [--shared <file>]… [--all-participants-upgraded]` | Replace the integration report the dispatcher reads before each reservation (schema four; five with `--shared`). |
| `register`/`next`/`leave --role dispatcher …`                                                                                                                                | Announce, wait as, or withdraw the single dispatcher generation.                                                 |
| `assign … --scope <path>[#row:<id>\|#heading:<slug>]…`                                                                                                                       | As the authority holder; dispatcher reservations must declare non-overlapping scopes.                            |

#### Reviewed shared sections (HS2-YHYNJ6)

Every ticket updates related documentation, so a whole-path scope makes unrelated work
collide on shared documents. In the measured corpus all five released handoffs (HS2-TWZW7X,
HS2-MFYYJ9, HS2-DEVEYE, HS2-VBFSZJ, HS2-G3JVSR) changed `docs/TEST-COVERAGE.md`, so at most
one could be pending at a time. Every one of their documentation edits stayed inside keyed
sections, often several per document (HS2-TWZW7X touched three headings of this one).
Sharing the coverage document by section raises the corpus limit to two;
also sharing the codebase map, the documentation index and `docs/04`–`06` raises it to
three. The rest are genuine conflicts: shared code between HS2-MFYYJ9, HS2-DEVEYE and
HS2-VBFSZJ, and one codebase-map section edited by both HS2-MFYYJ9 and HS2-DEVEYE.

- **Reviewed documents.** `publish --shared <file>` lists documents the integrator has
  reviewed as section-addressable; each must be a file at the published base. A worker
  never chooses sharing. The first shared document persists schema five, and only with
  `--all-participants-upgraded`, so schema-four executables refuse the pool instead of
  dropping the review. Schema four and older pools must carry no shared or section data.
- **Section scopes.** A scope entry is a path, or `path#row:<id>` (a Markdown table row
  whose first cell is that lowercase id) or `path#heading:<slug>` (a heading with its
  non-row lines, slugged to lowercase hyphenated words). Fenced code is content. Any other
  `#` form is refused, which also closes a gap where a free-form fragment escaped the
  whole-file overlap.
- **Overlap.** A directory overlaps everything beneath it and a whole file overlaps every
  section of it. Two entries for the same file are disjoint only when both name different
  sections. Section scopes, whether reserved by the dispatcher or reported in flight by the
  integrator, require that document in the current report. Withdrawing a review keeps held
  sections pending but refuses new section reservations of that document.
- **Truthful handoffs.** A dispatcher-scoped code handoff is checked against the commit
  before any state is written. The assignment base must be an ancestor of the commit, and
  every path changed from base to commit (renames counted on both sides) needs a covering
  whole-path entry or, for a shared document, declared sections. Changes to undeclared
  sections, to text before the first heading, to a duplicated key, or adding or removing a
  sectioned document are refused. So is moving unchanged headings: every heading kept on
  both sides must keep its order, level and parent (the nearest preceding heading of a
  lower level), so a reorder, a level change, or a new heading inserted above existing
  children fails closed even when no block's text changed. New headings that reparent
  nothing, such as a new sibling or a section appended at the end, stay confined to their
  own keys. Whole trailing blank lines (empty, or spaces and tabs only) only separate
  sections; every byte of a section's last nonblank line, including trailing spaces, tabs
  and non-breaking spaces, is content. Findings handoffs carry no commit.
- **Reviewed scope changes.** There is no bypass for a scope that turns out too narrow. The
  worker records `--phase blocked` with a note naming the needed scope; the integrator
  reviews it and marks that operation Done, which releases its scope; the dispatcher then
  reserves a new operation under the same rules.
- **Integration.** Two sections inserted at the same line (HS2-DEVEYE and HS2-VBFSZJ in the
  corpus) still conflict textually when cherry-picked. The serial integrator keeps both
  blocks, and the merged document touches exactly the union of the declared sections.
  Table rows are keyed by their id alone: row order, and which table a row sits in, are
  deliberately not part of any section's content.
- **Fresh publication authority.** `publish` checks the exact live integrator generation
  with a clock read inside the state lock, after the shared documents are validated against
  Git, so an integrator whose lease lapses meanwhile cannot publish a review or persist
  schema five.

The real-process tests prove this contract with separate CLI processes in disposable
repositories; they are not the connected multi-session AI pilot, which HS2-K1QNGC recorded on
2026-12-09 in a private synthetic fixture, and no live pool is upgraded here.

The worker read model (HS2-DBECD0) consumes this authority. The tentative next
plan (HS2-XCMAVT) uses the same coordination artifact; the connected multi-session
pilot is HS2-K1QNGC, and ordinary-ticket throughput comparison is HS2-H86J3G.

**Tentative worker next plan (HS2-XCMAVT).** An authority may replace an ordered
plan through `coordination plan-replace`, authenticated
`PUT /checkouts/{reference}/worker-plan`, or MCP `hotsheet_worker_plan_replace`.
Each row has a stable operation id, exact worker session generation, qualified
ticket reference, and optional file scope. The first write requires an explicit
schema-seven participant upgrade. Replacement requires the current plan revision;
duplicate operations and duplicate ticket placements are rejected. The plan and
its bounded revisioned event history survive process restart. Consumers can replay
events through `plan-events`, authenticated `GET .../worker-plan/events`, or MCP
`hotsheet_worker_plan_events`; an overflow requires a fresh workers snapshot.
The worker view includes planned rows and current readiness reasons, including
priority changes, claims, open dependencies, source limitations, worker replacement,
active assignments, overlapping scopes, and integration state. Planning does not
claim tickets or create assignment cards. `plan-dispatch`, authenticated
`POST .../worker-plan/dispatch`, and MCP `hotsheet_worker_plan_dispatch` promote
one row through the same serialized ticket eligibility checks as direct `assign`
(HS2-DFGCY5). Both check live claims at full precision. With speculation off, a
refusal names all open dependencies by slug and status and identifies missing
dependencies by id. A manual assignment of
the same ticket consumes its planned row and emits an event. The worker still takes
its own ticket claim after accepting an offer. External provider dispatch remains
explicitly unsupported until its source can be verified at the transaction boundary.

Worker and plan responses distinguish invalid requests (400), missing resources (404),
state and revision conflicts (409), unsupported state versions (426), corrupt state
(500), unsupported sources (501) and storage failures (503). Typed REST failures
include a stable `code` with their diagnostic. Serverless MCP uses the same statuses,
and the CLI keeps its human-readable diagnostics (HS2-F6JFZ3).

**Worker read model (HS2-DBECD0).** `coordination workers` and MCP
`hotsheet_workers` read the same source-scoped coordination projection. The
authenticated `GET /checkouts/{reference}/workers` route first resolves a
registered checkout and linked Git source, then adds host-registered connections
scoped by checkout id or an exact match to its registered root (the existing PTY
connection identity). An external Codex or Claude terminal hook may supply that
registered `checkout_id` when reporting `ai-connection`; only then can its
terminal id join the project view. A hook without this binding remains unavailable
to the project view, even if its cwd is inside the checkout. Its cursor includes
exact lease deadlines and connection observations;
long polling wakes on filesystem changes, connection registration/activity, and
busy-window or coordination lease expiry without periodic requests (HS2-X02H47).
A connection without an explicit terminal return-route binding appears with its
connection identity and an unresolved coordination role, separately from a live
coordination lease. Each assignment operation and live claim remains a distinct
row even for one ticket.
Assignment rows expose typed handoff evidence and any integration suspension,
including its main commit, without exposing raw prompts or credentials.
Headless reads set `connection_coverage: false`;
source coverage and unsupported provider capabilities remain explicit. Assignment
phase, ticket Started phase, live claim, worker availability, and process busy are
separate fields. Consumers should reconnect from the last applied cursor after a
transient error with bounded backoff.

**Finished tickets and past workers (HS2-V9BXWF).** A non-done assignment whose
selected-source ticket is closed (completed, verified, archived, deleted or moved)
is terminal for the Workers view and for `finish`, including a review-returned
handoff and a findings handoff that can no longer be verified because claims refuse
closed tickets. The snapshot lists these ids as `finished_assignments`; the semantic
cursor includes them, so closing a ticket wakes waiting readers. The pool keeps each
record unchanged for audit until `retire-finished` runs. A registered session whose
lease has expired and that holds no non-terminal assignment, live claim, plan entry or
observed live connection is a past worker. The default view omits past workers and
reports their count as `past_workers`; `coordination workers --include-past`, the
route's `include_past=true`, and MCP `hotsheet_workers` with `include_past: true`
(HS2-7R945V) list them too. An assignment on another source keeps its
phase, because its ticket status is not read here.

`merge-pending-prune` cleans up the remote `merge-pending/<SLUG>[-<label>]` branches
that the workflow requires for completed work not yet on the shipping branch
(HS2-8HCBA1, HS2-ZTG8FD). It runs `git fetch --prune <remote>` (skipped with
`--no-fetch`; a failed fetch is reported as `fetch_error` and the last fetched refs are
used), then evaluates every `<remote>/merge-pending/*` branch against the shipping ref
(`--shipping`, else `<remote>/HEAD`, else `<remote>/main`). Each branch commit is
integrated by one of three named rules, and the branch reports the weakest one it
needed as `rule` (HS2-R91GM7): `ancestor` (on the shipping branch), `patch_id`
(a non-merge commit with the same `git patch-id --verbatim` id is on the shipping
branch since the merge base, as after a clean cherry-pick), or `own_slug_subject` (the
patch changed during integration, for example by conflict resolution, but the commit
subject's first token is the branch ticket's own slug and that exact subject is on a
shipping-only commit). Patch identity is verbatim (HS2-NNFFXA): `git cherry`'s default
ids ignore whitespace, so a shipped version that differs only inside a string literal
or in indentation counted as shipped. A whitespace change is now a different patch, a
merge commit off the shipping branch is never judged by patch, and a Git without
`--verbatim` fails the run before anything is deleted. `own_slug_subject` is reported
but never deletes: a subject cannot show the branch's content shipped, so such a
branch is kept as `changed_patches` for review (HS2-NNFFXA). The subject rule never
matches another ticket's commit, so a stacked or batch branch carrying other tickets'
changed patches stays too. `patch_equivalent` and `subject_matched` count the commits
each fallback matched; `unintegrated` counts the rest and `unintegrated_commits` lists
them as `<short sha> <subject>`. A branch is eligible only when no commit is
unintegrated and its slug resolves to a completed, verified, archived or deleted
ticket in the selected store; the closed ticket is what vouches for a subject match.
Otherwise it is kept with a reason: `malformed_name`, `unknown_slug`,
`unintegrated_commits`, `ticket_open`, `ticket_moved` or `changed_patches`. The default is a dry run (`would_delete`); `--apply` runs
`git push <remote> --delete` and reports `deleted` or `delete_failed` with the Git
error. The repository's `pre-push` hook lets a delete-only push of non-main branches
skip the local gate, because it sends no code (HS2-12K3FN). It also lets a push that
only creates or advances `merge-pending/*` branches skip it, because parking branches
reach `main` only through the gated integration (HS2-0BP0G8). A rerun is a no-op. The
integration ticket runs it for its own branch before
completion; an integrator or maintainer can run it for every branch.

`retire-finished` is the one supported step that retires these records, so an
integrator never edits the pool file. It needs the exact live integrator session. For
each finished record whose ticket has no live claim, it reuses or appends a regular
`## Coordination retirement` note naming the assignment id as a whitespace-separated
token, with its worker, previous phase, ticket status and evidence. Under the ticket
mutation lock and the pool lock it then checks every record again and records `done`
with a `done` transition and `retirement_note`. Original evidence, the review-return
note and the transition history stay. A closed ticket with a live claim, another
source, or a record that changed during the run is reported under `skipped` with its
reason. `--dry-run` writes nothing. A rerun is a no-op, and a run interrupted after a
note was written reuses that note. `retirement_note` is an additive field at the same
schema, so older executables still open the pool. The findings `mark --phase done`
check also accepts an archived or otherwise closed ticket, not only a completed one.

A worker records the worktree it works an assignment in with `coordination worker
--phase accepted|handoff --worktree <path>` (HS2-TRP2MJ): an existing directory,
stored by its resolved path as the assignment's optional `worktree`, recorded after
the phase transition and only by the assignment's own session while it is
unfinished. The same path again changes nothing. Like `retirement_note` it is an
additive field at the same schema. An orchestrator counts only that worktree's
uncommitted work against the worker's session ([26](26-orchestration-projects.md)
§26.16).

#### Integration strategies (HS2-NEY1QH)

The integrator runs under one named integration strategy per session generation.
`serial` is the default and the behavior described throughout this section: one
handoff at a time, its own exact-tree affected local gate, a push, and covering CI.
The typed registry (`crates/hotsheet-coordination/src/coordination/strategy.rs`) also names
`batch` (implemented, HS2-9G0M3V; see "Batch integration" below), `ci-staged`
(implemented, HS2-GT57BQ; see "CI-staged integration" below) and `pr-review`
(implemented, HS2-SHA5NM; see "PR-review integration" below). Each strategy carries
`StrategyRules`, which the runtime consults instead of matching on names:

- `exclusive_integration` gates the one-integrating-or-verifying fence in `mark` and
  `resume-integration`. Every strategy except `pr-review` keeps it; several pull
  requests may await review at once, and the code host serializes their merges.
- `batch_integration` (batch and ci-staged) permits `batch-open`, which moves several
  handoffs into integration together as one integration unit.
- `staged_integration` (ci-staged only) pushes batches to an integration branch,
  lets them stack while CI runs, and moves `main` only by fast-forward to an exact
  green staged SHA.
- `review_integration` (pr-review only) sends each code handoff to `main` through its
  own reviewed pull request, merged by the code host after approval and CI.

A strategy ticket adds its rule together with the code that reads it.

**Project policy.** The committed shared project setting `integration_strategies`
holds `{ "default": "serial", "allowed": [{ "strategy": "<name>", "reason": "<why>" }] }`.
`serial` is always allowed and is never listed. Every other allowed strategy needs a
1-500 character reason, because such strategies deviate from shared rules such as
`push-per-ticket` and "a remote run never replaces a failing local gate". The default
must be `serial` or an allowed strategy. Local and global settings are never
consulted for this decision. One validated read/write workflow serves:

- `coordination strategies`, which prints the policy and the registry without opening
  (and so without migrating) the pool;
- `coordination strategy-allow --strategy <name> --reason <why>`, `strategy-disallow`
  (the current default cannot be withdrawn), and `strategy-default`. For batch and
  ci-staged, `--max-red-batches <n>` (1-100) and `--max-red-minutes <m>` (1-10080)
  record the circuit breaker as `"circuit_breaker": {"max_red_batches": n,
"max_red_minutes": m}` on that strategy's entry; each strategy keeps its own.
  Absent thresholds mean 2 batches and 120 minutes. For ci-staged,
  `--staging-branch <name>` records `"staging_branch"` (default `integration`; a plain
  branch name, never `main`). Re-allowing without these options keeps the recorded
  values;
- authenticated `GET`/`PUT /checkouts/{reference}/integration-strategies`, which
  returns the same `{ policy, registry }` report and answers `400` for an invalid
  policy.

**Per-launch selection.** `coordination register|next --role integrator
[--strategy <name>] [--all-participants-upgraded]` resolves the strategy against the
policy before taking the state lock. An explicit name must be allowed and
implemented; otherwise the project default applies. A renewal of the same session
generation keeps its recorded strategy, including the renewals `next` performs while
it waits. An explicit different strategy for that generation is refused; switching
strategy means `leave` and a new generation. `--strategy` with any other role is
refused.

**Schema eight.** The strategy is recorded on the integrator's session. A `serial`
session serializes exactly as before, so serial pools stay on their current schema
(three through seven), and older participants keep operating them. Recording the
first non-serial strategy requires `--all-participants-upgraded` and persists schema
eight, which every older executable refuses. A refused registration changes nothing.
The schema fence rejects a non-serial session below schema eight, and the version
is never lowered when a later generation returns to `serial`. `coordination
capabilities` reports `schemas_read` through 8,
`schema_written_with_integration_strategy: 8` and the registry. A later coordination
schema change (for example worker preferences, HS2-6WFCZR) composes the same way: an
additive field skipped at its default, its own fence line, and its own explicit
upgrade flag.

**Visibility.** The snapshot printed by `status` and `next` reports
`integration_strategy`: the live integrator's strategy, or null without one. The
worker view (`coordination workers`, `GET /checkouts/{reference}/workers` and MCP
`hotsheet_workers`) reports the same top-level `integration_strategy` and a
per-integrator-row `integration_strategy`. The web Workers view shows it as a badge
on the integrator card. The dispatcher reads the field and, under `serial`, applies
its rules unchanged. The `$hotsheet-integrator` skill accepts the strategy as its
argument; `$hotsheet-dispatcher` documents that a project's allowance alone never
relaxes assignment.

#### Worker preferences and requests (HS2-6WFCZR)

A worker states what it would like on its availability session; the assignment
authority (the dispatcher, or the integrator in legacy mode) remains the only role
that reserves work. Preferences are inputs to its decision and never bypass the
overlap, dependency, blocked, claim, source or safe-base checks. The model lives in
`crates/hotsheet-coordination/src/coordination/preferences.rs`.

**Flags.** `coordination register|next --role worker` accepts repeatable
`--prefer <filter>`, `--only <filter>` and `--avoid <filter>`, plus `--request <slug>`
and `--clear-preferences`. A filter is `tag:<name>`, `category:<name>`,
`priority:<highest|high|default|low|lowest>` or `tier:<Tn>` (matching the `tier:<Tn>`
tag); matching ignores ASCII case. Repeated `--only` filters mean any of them,
`--avoid` none of them, and `--prefer` any of them. A filter cannot be both `--only`
and `--avoid`. Other roles are refused.

**Replay.** The flags given on a call replace the whole preference set. A call with
none keeps a same-generation session's set, so the lease renewals inside `next` and a
plain `register` renewal replay it, as with the route and lease (HS2-CP6GWA) and the
integrator strategy. `--clear-preferences` empties it, and a new session generation
starts empty unless it states flags. Re-registering while assigned changes only the
preferences, never the assignment.

**Matching.**

- `--only` and `--avoid` are strict. `assign` and `plan-dispatch` read the ticket
  under the reservation transaction and refuse a ticket outside a worker's strict set,
  whoever holds assignment authority. A strict set on a ticket source this executable
  cannot read is refused rather than ignored.
- `--prefer` is soft. The snapshot's `worker_matches.<worker>.candidates` lists ready
  tickets the strict set admits, ordered by priority, then preferred, then queue
  order (at most ten). A preference never outranks a higher-priority ticket, so a
  soft preference cannot starve a ticket.
- An idle live worker whose strict set admits no ready ticket gets an `idle_reason`,
  for example `no ready tickets match only tag:glance; 2 matching not ready (blocked,
claimed or assigned): HS-4, HS-7`. It never falls back silently.
- `unmatched_tickets` lists ready tickets that no live idle worker's strict set
  admits: the starvation signal. It is empty without a live idle worker.

"Ready" means in Up Next, open, without a `blocked_reason`, without a live claim, not
already reserved, and, under dispatcher authority, with closed dependencies and not
blocked by the integrator's published report.

**Requests.** `--request <slug>` asks for one ticket. The snapshot's
`worker_matches.<worker>.request` names the reasons it can see: `not_ready`,
`blocked`, `claimed`, `assigned` (reserved for another worker), `filtered` (outside the
worker's own strict set) or `unsupported_source`. Overlap depends on the scopes the
authority chooses, so only the authority judges it. Assigning the requested ticket to
that worker consumes the request. Otherwise the authority records a refusal:
`coordination refuse-request --id <authority> --session <generation> --worker <worker>
--worker-session <worker-generation> --slug <slug> --reason
<blocked|claimed|overlap|unsupported_source|not_ready|assigned|filtered> [--detail
<one line>]`. Only the current assignment authority may refuse, only the worker's
exact pending request, and an identical refusal is a no-op. A newly recorded refusal
wakes that worker's `next` once with no assignment; a refusal that already existed
when the wait started does not, so restating the same request keeps waiting. The
refusal is kept while the same request is restated and dropped when the request
changes. When two workers request one ticket, the authority picks by its normal
rules and the other sees `assigned`.

**Schema nine.** Preferences live on the worker session and are skipped when empty,
so pools without them stay byte-identical on schemas three through eight and older
participants keep operating them. The first non-empty set requires
`--all-participants-upgraded` on the worker's `register` or `next` and persists
schema nine, which every older executable refuses. A refused upgrade changes
nothing. The schema fence rejects preferences below schema nine, and the version is
never lowered. `coordination capabilities` reports `schemas_read` through 9,
`schema_written_with_worker_preferences: 9`, `preference_filter_kinds` and
`request_refusal_reasons`.

**Visibility.** `status` and `next` print the session's `preferences` (with any
`refusal`), `worker_matches` and `unmatched_tickets`. The worker view (`coordination
workers`, `GET /checkouts/{reference}/workers`, MCP `hotsheet_workers`) adds a
per-row `preferences` and `matching` and a top-level `unmatched_tickets`. The web
Workers card shows preference chips (`only: glance`, `prefer: bug`), the pending or
refused request, and the idle reason. `$hotsheet-worker` maps a short natural-language
argument to the flags; `$hotsheet-dispatcher` documents the matching and refusal
rules.

**Fairness delay (HS2-JXQJKR).** The live assignment authority's ordinary `next` wait
records when it first observes an unmatched ready ticket in a small versioned ledger
beside the pool (`hotsheet-coordination/starvation.json` in the Git common directory). An observation with a
matching worker or no live idle worker ends that episode. A source that cannot be read
supplies no resolution evidence. The ledger survives restarts; pools that have never
had an unmatched ticket leave it absent. The positive integer Shared project setting
`coordination.starvation_delay_seconds` defaults to 1800 (30 minutes).

After the delay, `status`, `next`, `workers`, REST and MCP provide the same
`starving_tickets` entries (`slug`, `unmatched_since` in Unix seconds, `age_seconds`,
`strict_filters`, the current idle workers and their strict summaries, and
`notification_state`, the durable notification outcome). The snapshot's
`dispatch_blockers` includes `starving_ticket`. Read paths project current eligibility
against the ledger and never record episodes. The cursor changes for episode start,
resolution, threshold crossing and notification outcome, with age derived at read time. `next --after`
waits on the earliest pending threshold using a one-shot deadline, alongside real
state changes; lease renewal alone still schedules no queue scan. The Workers view
shows the matching warning per source. Re-registering an idle worker whose strict
set now admits the ticket resolves the warning. Strict filters stay strict at every age,
and normal priority still precedes soft preferences.

The authority claims one `coordination.starving_ticket` notification for each episode
at the threshold and routes it through configured notifier rules ([32](32-notifier-plugins.md)).
The notification names the ticket slug and elapsed unmatched time, with ticket facts for
ordinary notifier rules. A failure proven to precede dispatch can retry on a subsequent
authority `next` invocation, once per wait. The notification outcome is durable; a delivery failure
or an uncertain interrupted attempt is visible and is never automatically replayed.
A later independently observed episode can announce again.

#### Batch integration (HS2-9G0M3V)

A batch integrator collects several reviewed, non-overlapping code handoffs,
integrates them onto `main`, runs one smoke gate, pushes once, and lets one covering
CI run test them together. Failures become follow-up bugs, attributed on a best-effort
basis back to the source tickets (HS2-HAHX20). The project must allow `batch` with a
recorded reason (above). This is the recorded deviation from `push-per-ticket` and
from "a remote run never replaces a failing local gate", written beside the push
policy in `AGENTS.md`. The integrator registers with `--strategy batch`.

**Lifecycle.** Every command takes the exact live integrator id and session, and is
refused unless that session runs a strategy with `batch_integration`.

| Step                | Command                                                                                                              | Effect                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| ------------------- | -------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Collect             | `coordination batch-plan [--max <n>]`                                                                                | Read-only proposal. It lists ready code handoffs (Handoff phase, not review-returned, no live ticket claim, ticket in the selected local store) ordered by ticket priority, then handoff transition time, then assignment id. A handoff whose paths overlap an earlier selection waits for a later batch with a stated reason. Its paths are the declared scope plus the commit's changed paths since its base.                                    |
| Open                | `batch-open --batch <id> --assignment <id>...`                                                                       | Atomically moves every member from `handoff` to `integrating`. Refused while another assignment is integrating, verifying or suspended, while another batch is open, while the circuit breaker is tripped, or when two members' paths overlap. The open batch is the one integration unit, so a single `mark --phase integrating` is refused until it is pushed or aborted.                                                                        |
| Smoke gate and push | `scripts/push.sh ... --assignment <id>... --phase-ticket <slug>... --gate-arg --smoke`                               | One main-window reservation. The pool must show exactly these members integrating under a batch integrator. `scripts/check.sh --smoke` must pass for the exact tree, then one push, then every phase ticket moves to `final_testing`.                                                                                                                                                                                                              |
| Abort               | `batch-abort --batch <id> --reason <text>`                                                                           | Only before push, for example after a failed smoke gate or a non-trivial conflict. Every member returns to `handoff`; nothing was pushed.                                                                                                                                                                                                                                                                                                          |
| Pushed              | `batch-pushed --batch <id> --main-commit <sha> --shipping <assignment>=<sha>... --smoke-check <check>...`            | The CLI checks that the main commit is the checked-out HEAD, that it equals its upstream, and that it contains every shipping SHA. Every member enters `ci`.                                                                                                                                                                                                                                                                                       |
| Record              | `node scripts/integration-batch.mjs record ...`                                                                      | Adds one `## Batch manifest` note per ticket, with `CI gate commit: <batch main SHA>`, the qualified ticket, source and shipping SHAs, members and smoke checks. Writes the ticket's `integration-record.mjs` record. Idempotent by batch id.                                                                                                                                                                                                      |
| CI result           | `node scripts/integration-batch.mjs ci ...`, or `batch-result --batch <id> --run <id> --conclusion success\|failure` | Reads the batch commit's CI push run once, with no polling. A missing, running or cancelled run records nothing. Green records `green`. Red records `red`, writes the HS2-HAHX20 attribution manifest, runs `scripts/ci-failure-attribution.mjs`, and records its non-flaky `filed` follow-ups with `batch-follow-ups --attribution-file <json>` (or `--failure <key>=<slug>`). The CLI verifies that each follow-up exists in the selected store. |

**Recover an interrupted ordinary batch push (HS2-FGNNZP).** For a
recoverable ordinary `origin/main` batch, supply `--batch-journal <review.json>`
to the guarded smoke push. The review file has `batch` with the open batch ID
and `shipping` with one array of full shipping SHAs per assignment ID. Explicitly
pass the inspected previous main with `--gate-arg --base --gate-arg <sha>`
so the smoke receipt can be verified after the upstream moves. The guard checks
the exact reviewed local checkout, live ordinary-batch generation and smoke
receipt, then writes the immutable journal in its Git common directory before
the push. The same batch ID cannot replace that journal with different evidence.
Sealing and recovery both require accessible Git history without local grafts
or shallow boundaries.

If Git published but the local projection stopped, use
`node scripts/integration-batch.mjs reconcile-published --project <checkout>
--store <source> --batch <id> --main-commit <exact-sha> --integrator-id <id>
--integrator-session <session>` in the producing checkout. It requires the
original live generation, exact actual `origin/main`, the sealed mappings and
the verifiable smoke receipt. It replays the ordinary pushed ledger and local
integration records. Existing ticket notes, normal CI and completion continue
through their ordinary commands. A missing journal, replaced generation, moved
main or unavailable authority requires inspection. Another clone cannot
recover the producing checkout's local journal.

**Completion rule.** `mark --phase done` on a batch member is refused until its batch
is `green`, or `red` with a recorded follow-up for every failure the batch caused.
Individual `mark` moves to `integrating` or `ci`, and `suspend-integration`, are
refused for batch members, which move only with their batch. A rerun that turns a red
batch green is accepted. A green batch never turns red.

**Circuit breaker.** A red result counts toward the breaker. It trips when the
consecutive red batches reach `max_red_batches`, or when `max_red_minutes` has
elapsed since the first red batch in the current interval. The next result or
`batch-open` checks the time limit and records the trip before refusing.

- The tripping `batch-result` output carries a `notify` line, which the integrator
  relays to the user.
- While the breaker is tripped, `batch-open` is refused and the integrator integrates
  serially with the same session. Single `mark` calls keep the exclusive fence, and
  `status` reports `batches.effective_strategy: serial` with the trip reason.
- A green batch clears the breaker. So does `batch-recover --run <id> --main-commit
<sha>` (`integration-batch.mjs recover` reads the newest green full main CI run). The
  CLI requires that run's commit to contain the last red batch push.

**State, without a schema bump.** Batch state lives in a ledger beside the pool,
`<git-common-dir>/hotsheet-coordination/batches.json` (`version: 1`, `version: 2`
once it holds a ci-staged batch, or `version: 3` once a member records a managed
completion intent, HS2-Q0SN8S; it is written at the lowest version that holds its
contents, a lower version holding a newer record is refused, and so is any other version). It holds each manifest (id, integrator generation, state
`integrating|aborted|ci|green|red`, members with qualified tickets, source commit,
paths and shipping commits, main commit, smoke checks, run, abort reason, failures
with follow-ups) and the breaker. The ledger is read and written under the pool's
`state.lock`.

The pool schema stays at eight:

- a batch integrator session already persists schema eight, which every artifact
  without strategies refuses;
- only batch commands create the ledger, so serial pools never have one;
- schema nine belongs to HS2-6WFCZR's worker preferences, which compose with
  batch state independently.

Every batch transition is idempotent by batch id, so replaying a command repairs a
write interrupted between the two files. `coordination capabilities` reports
`integration_batches` (the newest ledger version, `4` since HS2-RCKZSE release train departures; `3` added HS2-Q0SN8S completion intents), and the
integrator uses only an executable that reports it. `coordination batch-status` prints the ledger. `status` and `next` report
`batches` (effective strategy, breaker, and batches whose tickets are not all done)
once a ledger exists, and the ledger takes part in the snapshot cursor.
The worker view (`GET /checkouts/{id}/workers`, MCP `hotsheet_workers`) projects the
same facts as `batches`: the effective strategy, the tripped breaker's time and reason,
and each unfinished batch's id, state, members (qualified ticket and slug), CI run,
follow-ups and abort reason, without ledger internals such as paths, commits or
generations (HS2-S76HW1).
`scripts/main-integration-window.mjs` reads pool schemas 3 through 10, including
HS2-6WFCZR's schema nine (HS2-JBAD2Z) and HS2-H1CBM8's schema ten.

A batch member's managed completion admission (HS2-H1CBM8) travels in its code
handoff evidence as `completion_operation`, and `batch-open` copies it into the
member's `completion_operation` (ledger version three). `HandoffEvidence` accepts
unknown fields, so an older executable would drop the operation when it rewrote the
pool. The pool therefore holds an admitted handoff only at schema ten, which every
older executable refuses; a schema newer than this executable's is refused with
"upgrade hotsheet-cli on this machine before using this pool". The first admitted
handoff in an older pool requires `--all-participants-upgraded` once, after every
machine that uses the pool runs this build; the schema fence rejects an admitted
handoff below schema ten. Pools without admitted handoffs serialize exactly as before.
The admission workflow is in docs/34-development-strategies.md (Batch member
admission).

**Moving hosts (HS2-Z24GMK).** The pool and its ledger live only in the old host's
`.git/hotsheet-coordination/`, so an integrator that moves to a fresh clone carries
`batches.json` over and runs `coordination batch-replay --id <integrator> --session
<generation> --ledger <file> [--ticket-branch refs/heads/main] [--source
<carried-connection>=<connection>]... [--dry-run]`. The carried file passes the same
version and content checks as the pool's own (`corrupt`, `unsupported_version`). Every
member's `completion_operation` is checked against its receipt on the ticket remote,
read through this checkout's registered Git source. Connection ids name a store by its
local path, so an unknown carried id uses `--source` or the checkout's only linked Git
store, and the retained evidence must name that source's store instance. The installed
ledger keeps the carried ids (HS2-S4SFWX). Replay installs
the ledger into a pool with no batches, or accepts it unchanged when the pool already
holds the same ledger (`ledger_diverged` otherwise). A member whose receipt completes it
moves from `ci` to `done` when this pool holds the assignment, and is reported with
`assignment_phase: null` on a fresh clone. Pending, legacy and superseded members keep
their states. A tampered, incomplete or unconfirmed receipt, a receipt that disagrees
with the ledger, or a local `done` member with no receipt (`missing_receipt`) refuses the
whole replay with `replay_refused`, and nothing is written. The command prints
`{ledger: installed|unchanged|empty, dry_run, members, moved}`, never pushes code or
writes a receipt, and a repeat changes nothing.

#### CI-staged integration (HS2-GT57BQ)

ci-staged is batch integration with `main` kept green. The integrator collects, opens,
smoke-gates and aborts batches exactly as above. Each batch is pushed to an
integrator-owned integration branch instead of `main`, and CI tests the exact staged
SHA. `main` fast-forwards to that SHA only after its run is green. The project must
allow `ci-staged` with a recorded reason, and the deviation is recorded beside the push
policy in `AGENTS.md`. The integrator registers with `--strategy ci-staged`.

| Step         | Command                                                                                                                | Effect                                                                                                                                                                                                                                                                                                                                                                                                            |
| ------------ | ---------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Open         | `batch-open --batch <id> --assignment <id>... [--remote origin]`                                                       | Under ci-staged, records `staging`: the policy's branch, the parent (the pending staged tip it stacks on) and the base commit (that tip's staged SHA, or the remote-tracking `main`). Refused while a red staged batch is not re-staged, for a held suspect, or when the staging branch changed under a pending batch.                                                                                            |
| Staged push  | `scripts/push.sh --staged [--staging-branch <b>] ... --assignment <id>... --phase-ticket <slug>... --gate-arg --smoke` | The same local window and smoke gate as batch, but it pushes HEAD to the staging branch. Remote `main` must be an ancestor of HEAD. A rebuilt tip uses `--force-with-lease` over the exact old staging tip, and only when `main` does not contain that tip. The pre-push hook verifies the reservation and the smoke receipt instead of running the root gate.                                                    |
| Staged       | `batch-staged --batch <id> --staged-commit <sha> --shipping <assignment>=<sha>... --smoke-check <check>...`            | The CLI checks that the remote-tracking staging ref equals the staged commit, that the commit descends from the batch base, and that it contains every shipping SHA. Every member enters `ci`; `main_commit` stays empty. `batch-pushed` refuses a staged batch.                                                                                                                                                  |
| Record       | `node scripts/integration-batch.mjs record ...`                                                                        | The `## Batch manifest` note carries `CI gate commit: <staged SHA>` and the staging facts. The integration record is deferred until promotion.                                                                                                                                                                                                                                                                    |
| CI result    | `node scripts/integration-batch.mjs ci ...` (after `ci-gate.mjs status --branch <b> --covers <sha>`)                   | Reads the staging branch's push run for the staged SHA once. Green also marks unconcluded ancestors green (`implied_by`). Red invalidates every batch stacked above it (members return to `handoff`) and runs the attribution against the staged SHA. Main stays untouched.                                                                                                                                       |
| Promote      | `node scripts/integration-batch.mjs promote ...`                                                                       | Runs `scripts/push.sh --promote <sha>`: no local gate, no force, and a fast-forward of remote `main` to exactly the green SHA. Then `batch-promote --batch <id> --main-commit <sha>`, which requires the remote-tracking `main` to equal the green staged SHA and promotes its green ancestors with it. Only then does it write each ticket's integration record against `main`.                                  |
| Re-stage     | `batch-restage --batch <id> --reason <text> [--hold <assignment>...]`                                                  | Withdraws a staged batch: red with a follow-up for every failure, or in CI, or green but stale. Every member returns to `handoff` and stacked batches are invalidated. A red batch may hold suspects; `batch-plan` defers them and `batch-open` refuses them until they are review-returned or released.                                                                                                          |
| Release hold | `batch-release-hold --batch <id> --assignment <id> --reason <text>`                                                    | HS2-2N6CZ2: releases one held suspect of a re-staged batch once the integrator concludes the attribution named the wrong member. The release is recorded in the ledger with its reason, integrator and time, while the original hold stays listed. Repeating it is idempotent, and a different reason for a released hold is refused. `batch-plan` and `batch-open` then take the member without a review return. |

**Release train (HS2-RCKZSE).** When the project's strategy has a `release_train`, a
green staged tip waits for a departure: a scheduled occurrence or `coordination
train-depart`. Then the integrator runs `scripts/check.sh --full` on the checked-out tip
and promotes as above. `push.sh --promote` refuses without an open departure or that
receipt, and `batch-promote` records the departure's train id on every promoted batch.
See [34 › Release train](34-development-strategies.md#release-train-hs2-rckzse).

**Completion rule.** A staged member's `mark --phase done` is refused until its batch
is `promoted`. A red staged batch never reached `main`, so its members are re-staged
rather than completed.

**Replay an already published promotion (HS2-MYCHV4).** If the fast-forward
landed before local recording finished, run `node scripts/integration-batch.mjs
reconcile-promoted --project <checkout> --store <source> --batch <id>
--main-commit <exact-sha> --integrator-id <id> --integrator-session <session>`
for the reviewed tip batch. Recovery confirms the recorded direct successful
staging CI run on the named GitHub origin and the exact SHA on actual
`origin/main`. It replays the local promotion ledger and immutable integration
mappings for that tip and its promoted stack. An interrupted mapping write can
be replayed under the same batch and SHA. A different or unavailable remote tip,
missing CI evidence, or conflicting mapping requires inspection. Any new code
push uses the ordinary promotion command. Ticket completion and its receipts
remain separate from the local projection.

HS2-706ETM verifies each staged member against its own stage before recovery
projects the ledger. The original source commit must be available locally
and may differ from the shipping commit. Each shipping commit must follow
that member's batch base and be contained in that batch's staged tip. Recovery
ignores Git replacement objects and refuses a local graft file. It checks the
ordered qualified member mappings and the exact stack boundaries again before
writing the integration records.

**Inspect a portable staged evidence anchor (HS2-91NE78).** From a code
checkout that already has the object, run
`node scripts/staged-batch-anchor.mjs <full-anchor-sha>`. The original commit
must have the promoted tip as its first parent, followed by every distinct
original source commit in its first reviewed appearance. The read-only
inspector verifies the chronological stage chain, each member's shipping range
and complete local Git history before returning JSON.
Use a full Git checkout. Inspection refuses partial or promisor declarations
before looking up objects, and disables Git's lazy fetching and transport.
The commit may occupy up to 256 KiB and describe up to 64 stages, 256
members and 1,024 shipping OIDs.

The V1 commit message uses compact or two-space JSON with `version`,
`codeRepository` (the reported `github.com:<numeric-id>`), `promoted`,
`stages` and `reportedCi`. Each stage has `id`, `parent` (null for the first
stage), `branch`, `base`, `staged` and `members`. A member has
`storeInstance`, `ticketBranch`, `nativeId`, `operation`, `source` and
`shipping` (an array). The reported historical CI identity has `workflow`,
`branch`, `head`, `runId` and `attempt`. Inspection uses locally available
objects only. Reported repository and CI identifiers still require separate
trusted verification before the owner, claim and ticket CAS can authorize a
terminal change. Anchor publication and receipt projection remain with
HS2-Q0SN8S.

**Produce a portable staged evidence anchor (HS2-MRBG0T).** From the reviewed
code checkout run `node scripts/staged-batch-anchor.mjs produce <review.json>`.
The review contains these fields.

- `batch`, `branch`, and `staged` name the exact tip batch, unqualified staging
  branch, and full staged SHA. The producer matches the existing coordinator
  ledger and the locally observed `origin` staging ref.
- `repository` contains the GitHub `identity` (`github.com:<numeric-id>`) and
  `slug` (`owner/repository`). `runId` names the directly recorded run and
  `attempt` selects one successful historical staged push attempt.
- `checkout` is the JSON for the reviewed checkout. Export it with
  `hotsheet-cli -C <store> checkout resolve <checkout>`.
  `bindings` lists each exact member with `connectionId`, `nativeId`,
  `operation`, `storeInstance`, and `ticketBranch` (the full `refs/heads/...` ref).
  The current local branch metadata in each linked Git source must still prove
  its reviewed durable store identity.

The producer verifies original Git ancestry and the exact GitHub attempt,
then rechecks the staged ref, selected ledger chain, and source bindings. It
writes one detached commit with fixed metadata and returns the inspector's
JSON with the full `anchor` OID. Repeating the same evidence produces the same
OID. The portable message carries the durable store identity and ticket branch.
Checkout-local connection IDs are used for matching the review. The verified
attempt is historical evidence. HS2-Q0SN8S owns publication and receipt projection.

**Main moved (decision).** When `main` moved and no longer fast-forwards to a green
staged SHA, `push.sh --promote` refuses and `main` is untouched. `batch-promote` also
refuses any SHA other than the green staged one. The integrator re-stages the batch
with a reason and integrates its members again on the new `main`. `main` is never
merged or rewritten.

**Circuit breaker.** A red staged batch counts toward the strategy's
`max_red_batches` and starts or continues the shared red interval for
`max_red_minutes`. It leaves `last_red_main` reserved for batches pushed to main.
The reason identifies staged validation or main CI when the recorded history
establishes one branch. Mixed or incomplete histories report the overall batch CI
interval. Status and open refusals apply that same wording to previously saved
elapsed-time trips without rewriting the ledger (HS2-8198M1). While
the breaker is tripped, `batch-open` is refused, and a plain `main` push by the
ci-staged integrator is allowed only then, as serial fallback. Promotion and
re-staging of existing batches stay allowed. A green staged batch or `batch-recover`
clears the breaker.

**Never rewriting shared history.** The integration branch is integrator-owned
scratch space, never a shipping branch, and nothing outside the integrator builds on
it. Moving it forward is a fast-forward. A rebuild after a red or stale batch is a new
tip pushed with `--force-with-lease` over the exact old tip, and only when `main` does
not contain that tip. `main` itself only fast-forwards. This is the recorded deviation
beside the push policy.

**State.** Staged batches live in the same ledger. A staged manifest adds
`staging: {branch, base_commit, parent, staged_commit, implied_by, promoted_at,
invalidated_by, restage_reason, held}` and the states `promoted`, `restaged` and
`invalidated`. A ledger holding a staged batch is written as `version: 2`. This
executable reads versions 1 and 2 and refuses a version-1 ledger that holds a staged
batch, so a batch-only executable fails closed. The pool schema stays eight.
`coordination capabilities` reports `integration_batches: 2`.

`coordination batch-status` adds a `staging` summary, which `status` and `next` also
report under `batches.staging`. It holds the branch, the tip batch and commit, the
batches in CI, awaiting promotion or red, the slugs of their waiting tickets, and the
held suspects. A restarted integrator registers a new ci-staged generation and
continues from the ledger.

**CI trigger.** `.github/workflows/ci.yml` runs on `push` to `integration`, on pull
requests and on `workflow_dispatch`. Main gets its full run by dispatch from the `CI quick`
cadence job (HS2-WKEN4X, [34](34-development-strategies.md)).
`scripts/ci-gate.mjs status --branch <name> [--covers <sha>]` finds the covering run on
either branch. A project that names another staging branch adds it to its CI push
trigger.

#### PR-review integration (HS2-SHA5NM)

Under `pr-review` the integrator never pushes `main`. Each reviewed code handoff gets
its own GitHub pull request, and GitHub merges it after approval and the required
checks. A project allows the strategy with `coordination strategy-allow --strategy
pr-review --reason <why>`; it has no circuit breaker and no staging branch. The
deviation from `push-per-ticket` is recorded beside the push policy like the other
strategies. `scripts/push.sh` (through `scripts/main-integration-window.mjs`) refuses
a live pr-review integrator in every mode and names `pr-open` and `pr-merge`.

| Step  | Command                                                                               | Effect                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| ----- | ------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Open  | `pr-open --id <id> --session <s> --assignment <id> [--base main] [--remote origin]`   | Requires a pr-review integrator and a code handoff. Pushes the worker's exact handoff commit to `review/<SLUG>` (a lease-checked force push replaces only an older review head), opens the pull request (title `<SLUG> <ticket title>`, body with the qualified ticket, declared scope and the handoff commit) or reuses the open one on that branch, records it and moves the assignment from handoff to integrating in one transaction. Replaying returns the stored record. |
| Sync  | `pr-sync --id <id> --session <s> [--assignment <id>]`                                 | Re-reads each integrating pull request and its reviews. A change request on the current head, or a pull request closed unmerged, writes (or reuses) a regular `## Review return` note naming the assignment, handoff commit and pull request URL and review-returns the handoff (`review_return` transition, legal from integrating only under pr-review). Merged moves the assignment to `ci` and prints `shipping_commit`. Approved only records `approved`.                 |
| Merge | `pr-merge --id <id> --session <s> --assignment <id> [--method merge\|squash\|rebase]` | Re-reads first. Merges only an approved pull request whose head is still the reviewed commit and whose GitHub `mergeable_state` is `clean`, which encodes branch protection's required reviews and checks; otherwise it refuses with the reason. The merge request carries only the head SHA guard and the method (default `merge`, which keeps the reviewed commit unchanged); no administrator or bypass parameter exists. Then behaves like a merged sync.                  |
| List  | `pr-list`                                                                             | Prints the ledger.                                                                                                                                                                                                                                                                                                                                                                                                                                                             |

**Review decision.** Each reviewer's latest approving, change-requesting or dismissing
review counts; comments never override one. Any outstanding change request on the
current head returns the handoff. A change request on an older head (after a
correction was pushed) awaits re-review: it is neither a return nor an approval, and
GitHub's own protection still holds the merge.

**Corrections.** A returned handoff is preserved exactly as under serial review
returns. The dispatcher (or legacy integrator) assigns its correction as usual; the
correction's `pr-open` pushes to the same `review/<SLUG>` branch and so updates the
same pull request, with its own ledger record. `pr-open` refuses while another
assignment's pull request on that branch is still integrating.

**Ledger.** `pull_requests.json` beside the pool, under the pool lock: `{version: 1,
pull_requests: {<assignment>: {assignment, ticket, slug, repository, branch, base,
number, url, head_sha, state, merge_commit, provider_updated_at, opened_at,
last_synced_at, last_signal, review_return_note}}}`, with `state` one of `open`,
`changes_requested`, `approved`, `merged` or `closed`. Unknown fields and other
versions are refused. Each code-host read applies with a revision guard: a read whose
`updated_at` is older than the stored one is ignored. The pool schema stays eight.
`status` and `next` report `pull_requests: {open: {<state>: <count>}, signaled:
[<assignment>]}` once a ledger exists, and those facts are part of the cursor.

**Credentials and host.** The commands resolve the token like the CI watch:
`GH_TOKEN`, `GITHUB_TOKEN`, then `gh auth token`, in memory only, sent only over HTTPS
or to a loopback `HOTSHEET_GITHUB_API_URL`. The repository comes from the configured
`remote.<name>.url` (before any `insteadOf` rewrite); only github.com, or the host of a
configured GitHub Enterprise API root, is supported. Any other host is refused as an
unsupported code host. Provider-neutral GitLab merge requests are not implemented.

**Wake without polling.** A GitHub source linked to a checkout whose `origin` is that
GitHub.com repository selects `pull_request`, `pull_request_review` and
`check_suite` webhook events as well. A verified delivery (signature, repository and
delivery-id dedup as for issues) records a metadata-only signal at `<machine
home>/coordination-pr-signals/<owner>__<name>__<number>.json` (repository, number,
event, delivery id, receipt time) and emits a `pull_request_changed` change event
whose id is `<owner>/<name>#<number>`. A `check_suite` delivery counts only once
`completed`. The integrator's `next` wait watches that directory; a pull request
whose latest signal is newer than the delivery it last synced appears in
`pull_requests.signaled`, changing the cursor so the integrator wakes and runs
`pr-sync`. Without a reachable webhook, a person tells the integrator to sync.

#### Three-role guidance and setup (HS2-7E5R4A)

`plugins/shared/role-skills/` is the authored source for dispatcher, integrator and
worker instructions. `scripts/sync-role-skills.mjs --write` generates byte-checked
Codex and Claude mirrors, including the plugin-bundled sources. Both first-party
manifests declare the three additional skills beside the worklist skill. The same
core setup path used by headless `setup <tool>`, `setup --refresh`, authenticated
server setup and graphical Project guidance installs or refreshes all three in
their tool skill directories; disabled-tool cleanup removes only managed copies.
A newer or equal-version customized role file is preserved and diagnosed.

The first-party Claude and Codex manifests also install the focused `note-repair`
skill (HS2-5E8Y9R). It tells a configured AI conversation to propose one
note-level JSON change for human review, never to mutate the ticket directly or
answer a feedback request. Headless setup and graphical guidance use the same
manifest-declared skill path; the repository mirrors are byte-checked in plugin
tests.

Both manifests also install the `hotsheet-design-review` skill (HS2-C679CZ), the
Hot Sheet half of the annotated design-mock workflow. Kerf's installed
`kerf-ui-design-mock` skill (`@kerfjs/ui/ai/design-mock/SKILL.md`, KF-NDHN2C,
shipped in `@kerfjs/ui` 5.0.0-beta.129) owns composing and capturing concepts. The
Hot Sheet skill only points to it and reports the missing prerequisite when that
file is absent. It owns the ticket loop:

- re-read the whole ticket before each action;
- attach a labeled baseline batch and labeled revision batches (`attach
--batch-label … --purpose reference`, AI actor);
- write a coverage and open-decision note per revision;
- read annotations by stable attachment id and classify them by intent (a
  text-less shape is only a location);
- add new batches instead of replacing annotated originals;
- record an explicit `## Design sign-off` before linked follow-ups (`new
--follow-up-to <slug> --project <checkout>`), which keep app work and `KF-*`
  gaps separate.

It reads `providers --json` and stops explicitly when the source lacks
`attachments`, or falls back to notes when it lacks `attachment_edit`. No new
gallery UI or annotation API was required. A synthetic exercise (baseline, v1,
change, question and text-less annotations, v2 with change log, sign-off, linked
follow-up) ran end to end against the current CLI.

The dispatcher reviews the whole queue and reserves only independently ready
qualified tickets at the integrator's published safe base. It rechecks open
dependencies independently of the visible `--unblocked` filter (HS2-BSYW6F),
claims, source capability, worker generation and path or reviewed section scopes.
It refills a worker after that worker's durable released handoff, while the
integrator serializes main review, local gates and push. Both consume the same
durable events. The worker preserves older source artifacts until integration and
returns to `next` without waiting for earlier CI. An unavailable terminal or native
route requires human relay; guidance does not claim an ended independent app
session automatically wakes. The worker's scoped self-review uses the optional
executable preflight on current runtimes (HS2-NNSWDS); bounded, integrator-addressed
advisory reviews use durable request/result/cancellation notes with a separate reviewer
identity and exact source/currentness checks ([contract](31-advisory-reviews.md), HS2-E20S6K), and
HS2-1C1565 CI completion proposals. The full required local gate remains until
HS2-FCCRCK changes that policy.

Rust transition tests and real separate CLI-process tests cover startup in both
orders, duplicate dispatch/waits, fenced generations, stale recovery, source scope,
claim expiry, lost cues, handoff during integrator absence, worktree integration, and
refill while CI remains pending. These synthetic process tests are not a real AI
session pilot. HS2-AJ7FJY separately records real Codex/Claude evidence and remaining
continuous-loop acceptance; no automatic app-session wake is claimed.

#### Suspended integration after an independent gate failure (HS2-2D3099)

An unpushed code handoff that has already been cherry-picked stays linked to its source
commit and exact local main SHA. If an independent required local gate fails, the live
integrator records a regular, operation-addressed `## Integration prerequisite` note on
the assigned ticket. `coordination suspend-integration` verifies the note, current
main SHA, unpushed upstream, and exact prerequisite ticket, then persists
`suspended_integration`. The state is distinct from `ci`: no push or covering
remote run is implied. It releases only the active main-mutation fence, so the
prerequisite may enter integration while the original source evidence remains
durable. It still prevents the pool from being declared drained.

The first suspension requires an explicit all-participants-upgraded assertion and
persists schema six. Older executables refuse the pool instead of dropping the new
evidence. A prerequisite may use the same serial fence. After its commit passes the
exact clean-tree root gate, the integrator records an operation-addressed regular
`## Prerequisite gate` note on the prerequisite ticket. `resume-integration` checks
the new main SHA descends from the suspended SHA, the tree is current, the root-gate
receipt names it, and no other integration or findings verification holds the fence.
It records the gate receipt on the original assignment and returns that assignment
to `integrating`. Another independent gate failure requires a new unpushed main
commit before another suspension. Earlier prerequisites, failure notes, and passed
gate receipts remain in ordered schema-six history. Every schema-six code handoff,
including a prerequisite, checks that the exact main SHA reached its configured
upstream before `ci`; same-phase `ci` replay remains idempotent. `done` follows
covering green CI and ticket completion.
Failed or missing evidence leaves the suspension intact. Provider sources without
local exact-ticket note verification report unsupported instead of inferring
authority from metadata.

HS2-34PWSK has no historical role-bounded main-mutation or local-gate durations, so
it cannot quantify a production before/after critical-section gain for this path.
The HS2-2D3099 real CLI-process fixture demonstrates the transition and serialization
with synthetic tickets, commits, evidence notes, and an exact tree receipt; it does
not represent a live multi-session pilot.

#### Provisional readiness of a prerequisite awaiting CI (HS2-2SJPCH)

By default a `blocked_by` prerequisite satisfies a dependent only once it is closed.
A ticket in `final_testing` (local gates passed, commit pushed, remote CI running)
therefore keeps its dependents blocked for a whole CI run. A project may opt in to
**provisional readiness**: the assignment authority starts the dependent on the
prerequisite's pushed commit, and the gate's result decides what happens to that work.

**Rule.** `hotsheet_ticketing::provisional` is pure. A prerequisite is

- _confirmed_ when it is closed, or when it waits in `final_testing` and its gate is
  already green;
- _provisional_ when the policy is enabled, neither ticket carries the
  `speculate:never` tag, the prerequisite is in `final_testing`, its newest note line
  `CI gate commit: <full SHA>` names a commit reachable from the shipping branch, its
  gate is pending or unwatched, and no more than `max_depth` unconfirmed gates stack
  beneath the dependent;
- _blocked_ otherwise, with one reason code: `speculation_disabled`,
  `prerequisite_unknown`, `speculation_opted_out`, `prerequisite_not_awaiting_ci`,
  `gate_commit_unrecorded`, `gate_commit_unreachable`,
  `gate_commit_reachability_unknown`, `gate_red`, `gate_superseded`, `gate_cancelled`
  or `speculation_depth_exceeded`.

Depth counts the unconfirmed gates stacked at the prerequisite, itself included. A
prerequisite that was itself started on an undecided gate counts two, so the default
`max_depth` of 1 refuses a dependent of a dependent. A dependency cycle never
qualifies. Reachability that Git cannot determine is never treated as pushed.

**Policy.** The committed shared setting `speculation` holds `enabled` (default
`false`), `max_depth` (default 1, at most 8), `integration` (`push-per-ticket` or
`parked`) and an optional `base_branch`; without one, a gate commit must be reachable
from the shipping checkout's upstream. `coordination speculation-policy` reads and
writes it without opening the pool. A machine-local value is never consulted. With
the policy disabled `coordination assign` runs the same dependency check, with the
same refusal text, as before the policy existed, and no pool, snapshot or worker view
carries a speculation field.

**Recorded base.** A provisional reservation requires that `--base` contains every
pending gate commit. It is recorded in `speculation.json` beside the pool, under the
pool's `state.lock`, with its own `version`; like the batch ledger it needs no pool
schema bump, because only an opted-in project ever creates it. The record holds the
assignment, the speculative base SHA, the depth, the integration rule in force and
each pending gate (prerequisite, commit, result, run). A replayed reservation keeps
the first record. The record is written in the reservation's own lock session
(`assign_recorded`), and the snapshot reads the pool and both ledgers in one session,
so no `status`, `workers` or `next` reader ever sees the reservation without its
record (HS2-26JAEN). A record that cannot be written refuses the reservation. `coordination speculation-branch` writes the same facts to the
worker's branch as Git config (`branch.<name>.hotsheet-speculative-base`,
`hotsheet-pending-gate`, `hotsheet-speculation-state`).

**Results.** The event source is the CI watch Job of the gate commit
([33](33-jobs.md) §33.9). `coordination speculation-sync` reads the newest watch Job
of every commit the ledger still waits on from the local Job store; with `--wait-ms`
it blocks on that store's file events. It performs one read per wake, sends no
request to the CI provider and has no timer. `coordination speculation-result`
records a result by hand for a project without a watch. A ledger change moves the
`status` and `workers` cursors, so `coordination next` waiters wake on it.

| Result                  | Effect on each record that depends on the gate                                                                                                                                                                              |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| green                   | The gate is green; the record is `confirmed` once every gate is. Nothing else changes.                                                                                                                                      |
| red                     | `at_risk`. One regular note on the dependent names the run and its recovery, and one on the failing ticket says its repair comes first. A later red run of the same commit is noted again; a replay of the same run is not. |
| superseded or cancelled | Stays `provisional` and is listed under `reevaluate` until the newest covering run reports, or until `speculation-rebase` names the commit that replaced it.                                                                |
| pending or unknown      | Recorded on an undecided gate. Nothing short of a verdict clears a verdict: a pending re-run never clears red, and only red clears green.                                                                                   |

While any gate is red, the failing tickets are listed under `repair_first` and the
runtime refuses new provisional reservations, so the repair has priority over new
speculative work; confirmed-ready tickets still dispatch. Recovery depends on where
the dependent is. Work still on its branch is rebased onto the fix and its affected
gates rerun, then recorded with `speculation-rebase --replaces <red sha> --gate-commit
<fix sha> --base <new base>`; the command checks that the fix is reachable and that
the new base contains it. Work already on the shipping branch is re-verified by the
next covering run and recorded the same way without `--base`. Work the fix
invalidates is reopened with `speculation-reopen --reason`: the record and branch
stay, the ticket gets a note, and a ticket that was already closed returns to
Started. No transition deletes a record.

**Integration rule.** `mark --phase integrating` refuses provisional work that its
rule holds back. Under `push-per-ticket` the dependent may integrate once its own
local gates pass and is then covered by the batch CI rule. Under `parked` it stays on
its branch until its record is confirmed. At-risk work integrates under neither rule
until it is rebased, and reopened work never does. A batch or ci-staged integrator
applies the same rule to every member (HS2-CK4S3F): `batch-plan` defers a held member
with the rule's reason, and `batch-open` refuses the whole batch, moving nothing,
while any member is held. A replay of an open batch is not judged again.

**Surfaces.** `speculation-explain --ticket` answers `confirmed`, `provisional on
<slug> CI <run>` with the base commit, pending gate and depth, or each blocking
reason. `speculation-status`, `coordination status`, `coordination workers`, `GET
/checkouts/{reference}/workers` and MCP `hotsheet_workers` list the records,
`repair_first` and `reevaluate`. Opting a ticket out is the ordinary tag edit in the
CLI (`edit --tag`) and MCP (`hotsheet_update`).

**Uncoordinated claims (HS2-XYF4YT).** A single agent without a coordination pool
claims exactly as before: `claim-next` stays edge-blind (HS2-E3C530) and the policy
never changes which ticket is claimed. Under an enabled policy the answers of `claim`,
`claim-next` and `renew` inform. The CLI prints one line per `blocked_by` prerequisite
that is provisional (`Prerequisite <slug> awaits CI (<gate>): build on a base that
contains its CI gate commit <sha>; integrate <rule>`), and the server routes
(`/claim-next`, `/tickets/{id}/claim`, `/tickets/{id}/renew` and their
`/checkouts/{reference}/…` forms), MCP `hotsheet_claim`, `hotsheet_claim_next` and
`hotsheet_renew`, and the serverless MCP backend add a `provisional` member:
`integration`, `prerequisites` (each `ProvisionalBase`) and `red_gates` (slug, gate
commit, gate reading). A prerequisite whose recorded gate reads red is reported once
per claim attempt: the machine-local `HOTSHEET_HOME/provisional-claim-warnings.json`
(file-locked, the newest 1024 keys) records `(ticket, claim attempt, prerequisite, gate
commit, run)`, so a repeat `renew` stays quiet, while a new red run or a new claim
reports again. A record that cannot be read or written repeats a warning rather than
losing one. Closed and green prerequisites, and every other blocking reason, are not
named. The code checkout is the checkout route's, else the one registered checkout that
links the store, else (CLI) the working directory's. With the policy off, unreadable or
absent, or nothing to report, every answer is byte-identical to the bare ticket. The
rule is `provisional::claim_prerequisites`; `hotsheet_cli::provisional_claims` is the
one runtime the CLI, the routes and the MCP backend call.

**REST and MCP (HS2-7J2ZSE).** The same requests are authenticated routes beside
`integration-strategies`, and the MCP tool `hotsheet_speculation`, over one library
(`hotsheet_cli::coordination::speculation_api`) that the commands use too:

| Route                                                                 | Command                         |
| --------------------------------------------------------------------- | ------------------------------- |
| `GET`/`PUT /checkouts/{reference}/speculation/policy`                 | `speculation-policy`            |
| `GET /checkouts/{reference}/speculation/status`                       | `speculation-status`            |
| `GET /checkouts/{reference}/speculation/explain?ticket=`              | `speculation-explain`           |
| `POST /checkouts/{reference}/speculation/{result,sync,rebase,reopen}` | `speculation-result` … `reopen` |

A `PUT` changes only the members it names, and the same change again writes nothing.
`sync` waits at most 25 seconds per request over HTTP and MCP. The changing requests
are `PUT` and `POST`, so a read-only device is refused them like every other write.
`speculation-branch` writes into a local worktree path and stays a command of the
machine that holds it. MCP actions: `policy_show`, `policy_set`, `status`, `explain`,
`result`, `sync`, `rebase`, `reopen`; they work with or without a running server.

**Following gates by themselves (HS2-X6FB9V).** Recording a provisional reservation
(`assign`, `plan-dispatch`) starts the CI watch Job of each pending gate, and each
`speculation-sync` starts any watch still missing: for every gate the ledger waits on
and for every pushed `CI gate commit` of a prerequisite in `final_testing` that open
work depends on. The watch names the shipping checkout's `origin` repository, the
policy's `base_branch` (else the upstream's branch) and its `ci_workflow` (default
`CI`, set with `speculation-policy --ci-workflow`); outside test builds the machine's
Job monitor is started too. A watch that cannot be started is reported as
`watch_unavailable` (`origin_repository_unknown`, `shipping_branch_unknown`,
`job_store_unavailable`, `job_monitor_unavailable`) and retried by the next sync; the
reservation stands either way. Nothing here contacts the CI provider except the
monitor, and nothing runs on a timer.

After a red, superseded or cancelled gate, the sync compares the prerequisite's newest
`CI gate commit`: a newer one is listed under `repairs` with its result and is watched.
Work already on the shipping branch (`ci` or `done`) is moved onto it once it is green
and reachable, exactly as `speculation-rebase` without `--base`, and is then confirmed;
work still on its branch waits for `speculation-rebase --base`. While a gate is red, the
failing prerequisite is offered first in worker matches and the unmatched list,
ahead of priority.

**Plan rows and worker matches (HS2-J77XJA).** With the opt-in, the next plan, its
`plan-dispatch` (CLI, `POST /checkouts/{reference}/worker-plan/dispatch`, MCP
`hotsheet_worker_plan_dispatch`) and the worker preference candidates use the same
rule as `assign`. A plan row whose only open dependency is provisionally satisfied
loses `dependency_open_or_unknown` and carries `provisional: true`; a candidate the
dispatcher would otherwise hold back is listed with `provisional: true`. Dispatch
then runs the reservation check (the base must contain each pending gate commit) and
records the ledger entry, and a replay keeps the first record. While a base gate is
red no row or candidate is provisional, because the reservation refuses new
provisional work until the repair. Disabled, the rows, candidates and dispatch
refusal are exactly what they were, and neither field is serialized.

**Stacked plan rows (HS2-P92BEM).** A plan row whose open prerequisites were all handed off as
code drops `dependency_open_or_unknown`. Each such prerequisite has a pending assignment in
handoff, verifying, integrating or CI. The row then lists those commits in `stacks_on`.
Dispatch accepts it only from a base that contains each commit (HS2-0H90R3). A prerequisite
still being worked, or any other open dependency, keeps the row held with no `stacks_on`. The
snapshot reads no Git history. `stacks_on` is serialized only when non-empty.
Under dispatcher authority, worker preference candidates apply the same rule (HS2-F91313).
A dependent whose open prerequisites were all handed off as code is offered, with its
`stacks_on` commits, so the worker that handed off a prerequisite can be matched to its
dependent.

**Not built here.** Automatic `claim-next` does not use this rule to choose work: it
stays edge-blind (HS2-E3C530), and under the opt-in its answer only names
prerequisites awaiting CI and their red gates (HS2-XYF4YT, Uncoordinated claims
above). The Workers view shows each record on its ticket's card,
through the shared orchestration line ([26](26-orchestration-projects.md) §26.31,
HS2-N8H97X). The shared playbook wording for
`final_testing` is proposed in HS2-5BNWVN. The cross-target form is
HS2-JSF985 ([26](26-orchestration-projects.md) §26.22): there this setting is the
target project's own opt-in, which its machine reports with its capacity, and the
orchestration policy must allow speculation as well.

## 5.10 Testability — injected adapters + the fake agent

> **Load-bearing rule** (maintainer, 2026-08-19): adding a tool to HS1 was a manual
> testing slog. HS2 designs that out — the plugin interface is built to be tested
> against a **fake agent**, not a real LLM.

- **Every side-effecting interaction a plugin performs goes through an injected
  adapter** — `ProcessSpawner`, config-file writer, `PermissionTransport`,
  `McpConfigWriter`, `Clock`. **No plugin touches a real process, file, or global
  directly.** (HS1 half-learned this — docs/132 §132.7's "run() with an injected
  spawner reports the content it _would_ send"; here it's non-negotiable.) This is
  what makes drive / permissions / MCP-config / command all deterministically
  testable, and it's a hard rule the conformance suite enforces.
- **Tested against `hs-fake-agent`** — a scriptable test double that speaks the same
  protocols a real tool does (MCP calls, permission requests, PTY bytes/OSC/spinner,
  busy signals), so the host side is exercised end-to-end with no real tool.
- **A conformance suite parameterized over the whole registry is a hard CI gate** —
  a new tool inherits it by existing and can't merge until it passes conformance +
  the fake-agent E2E.
- **Real-tool drift** is caught by a thin, explicit layer: recorded protocol
  contracts (replayed in fast CI) + an opt-in, creds-gated live smoke per tool.

Full testing design: [12-code-organization-and-testing.md](12-code-organization-and-testing.md)
§12.7.7. Build: **HS2-64**.

## 5.11 Plugin loading & extensibility (external plugins)

> **Decided (maintainer, 2026-08-20); manifest-only loading built (HS2-92).** Plugins
> are **external and loadable** — a third party can add a new AI tool without
> recompiling the core — layered so the common case has no ABI at all. `hotsheet-plugins`
> now loads a plugin from a **bundled** first-party dir (`include_dir`) **or a real
> on-disk dir** through one code path (`Plugin::from_fs_dir` / `all_plugins(search_dirs)`);
> the machine search dir is `${HOTSHEET_HOME:-~/.hotsheet2}/plugins/<id>/` (kept **off**
> HS1's `~/.hotsheet`). `hotsheet-cli plugin list|install|remove` manages them, and
> `hotsheet-cli setup <third-party-id>` works with no recompile. A first-party id wins a
> collision (a third party can't shadow a built-in). The behavioral subprocess
> host and trust gate are implemented through the shared protocol
> ([38](38-plugin-protocol.md), HS2-XY0VTN). The source tree builds and loads the
> first-party GitHub, GitLab and Jira executables through that host. Provider
> migration acceptance remains tracked by HS2-5P32MR.

Rust has no stable ABI, so "loadable plugin" cannot mean "load a `.dylib`." The
**declarative/behavioral split (§5.3) is the escape hatch**: most of a plugin is
_data_, and data has no ABI problem. Plugins are therefore layered:

- **Manifest-only plugins — the bulk.** A directory with a manifest (id,
  `detection`, `preferences`, `tier`, `transport` id, launch command, the
  MCP-config _format_) plus template files (instruction file, skills/rules tree).
  **No code, no ABI, no code sandbox** (there is no code). A common-shape tool
  (§5.3) ships as _just this_. Loaded identically into the CLI and the server, so
  `hotsheet setup <third-party-tool>` works headless.
- **Behavioral plugins — manifest + code**, only for the custom bits (a persistent
  channel, an app-server drive, a bespoke permission bridge). The execution boundary
  is a **subprocess speaking the out-of-process plugin protocol**
  ([38](38-plugin-protocol.md)): JSON-RPC or negotiated protobuf frames over stdio,
  one supervised process per plugin. Drives are _already_ subprocess-shaped in HS2
  (ACP, Codex app-server, the `hotsheet-mcp` shim), so an external drive plugin is
  just another executable speaking the `ai_drive` capability. Language-agnostic; OS
  crash-isolation. (The earlier WASM option for pure-compute transforms was dropped by
  HS2-XE0ZVB: no such plugin need exists.)

**Built-ins are first-party plugins, in this repo, through the same loader — from
day one** (maintainer, 2026-08-20). Claude and Codex are not special-cased and are
not compiled-in-then-extracted later: the initial set ships as first-party plugin
directories **in the HS2 repo**, bundled into the binaries as the built-in
search-path entry, and loaded by the exact same loader a third party's plugin uses.
This is the §5.10 anti-drift discipline applied to the loader itself — our own tools
ride the external interface, so it can't rot. **Third-party plugins are a
post-release capability:** once HS2 ships, developers add their own plugins
(machine `${HOTSHEET_HOME:-~/.hotsheet2}/plugins/` or project `.hotsheet2/plugins/`) with no fork and no
recompile. So there is exactly one loader and one plugin shape; "first-party" is a
provenance/trust label (§ trust gate), not a separate code path.

**The loader lives in core** (`plugins`, [04](04-core-server-cli.md) §4.1) and reads
a search path: **bundled built-ins → `${HOTSHEET_HOME:-~/.hotsheet2}/plugins/` (machine) → project
`.hotsheet2/plugins/`**. Both binaries load the same registry, which is what lets a
headless CLI set up a project for a plugin the user dropped in.

> **Project directory (HS2-4V38T2).** Only code-bearing packages are discovered from a
> project's `.hotsheet2/plugins/` ([38](38-plugin-protocol.md) §38.7.1). Each one needs this
> machine's approval of its digest for that checkout, and it can never shadow a built-in,
> first-party or machine-installed id. AI-tool data plugins there are reported and not
> loaded, and `default_dirs()` stays machine-only. Which runtime consumers load project
> packages is pending the CHOICE on HS2-4V38T2.

**Path safety at load (HS2-80JHZD).** A manifest `id` names the plugin's install
directory, so it must be 1-64 lowercase ASCII letters, digits, or hyphens, starting with
a letter or digit (`[a-z0-9][a-z0-9-]{0,63}`). The loader also refuses any declared write
target that is absolute or climbs out with `..`. A plugin that breaks either rule fails
to load: `plugin install` reports the error, and discovery skips it. `plugin remove <id>`
checks the same id rule before touching the filesystem and exits non-zero on a bad id.

**Skipped plugins are reported (HS2-YJCPD5).** Discovery never drops a plugin silently.
Any directory with a `manifest.toml` that fails to load (a refused id or write target, a
malformed manifest, a missing template file) is reported with its directory and load
error. `hotsheet plugin list` keeps its stdout table and prints one
`warning: skipped plugin <dir>: <reason>` line per skipped directory on stderr. The
authenticated `GET /plugins/status` route returns `{ "skipped": [{ "path", "reason" }] }`
for the server's search path, read fresh on every request. The web client does not show
this list yet (HS2-WGAAF0).

**Duplicate ids are reported (HS2-TVRJPB).** Only one plugin loads per id. Built-ins
(`claude`, `codex`, `antigravity`, `opencode`) win first, then search directories in
order, then the plugin directory path within one directory. Every losing plugin
directory is reported through the same skipped list, with the reason
`duplicate plugin id "<id>": the built-in plugin wins` or
`duplicate plugin id "<id>": the plugin at <winning dir> wins`.

**Trust gate (mandatory, not optional).** A manifest is inert data, but what it
_writes_ is a supply-chain surface: a plugin's instruction template steers an agent,
and its launch command _executes_. So:

- **Install-time consent** shows exactly what a plugin will write and what it will
  launch, and its **provenance** (first-party / signed / unsigned third-party).
- **`hotsheet plugin verify`** runs the §5.10 conformance suite against a plugin
  (against `hs-fake-agent`) — the acceptance test a third-party plugin must pass,
  since we can't gate someone else's plugin in our CI.
- Subprocess behavior runs under the boundary in [38](38-plugin-protocol.md) §38.7; a
  manifest-only plugin can _write_ but never _executes host code_.

CLI surface: `hotsheet plugin list | info <id> | install <path|url> | verify <id> |
remove <id> | trust <id>`, and `hotsheet setup <tool|--detect>` (§5.1a). For a
code-bearing plugin ([38](38-plugin-protocol.md)) `install` is the consent that records its
approval, `list`/`info` show its trust state, `verify` starts it over both transports, and
`trust` re-approves it after its files change (HS2-XY0VTN).

> **Trust gate built (HS2-93, partial).** `hotsheet-cli plugin verify` checks a plugin
> structurally — the MCP `format` is known, and every declared **write target stays
> inside the project** (no `..`/absolute escape, enforced in the setup writer too, so a
> plugin can't be tricked into writing outside the project). `plugin info` / `install`
> **disclose what a plugin writes + launches** (plus provenance: first-party vs
> unsigned third-party) and `install` requires confirmation (`--yes` to skip). The
> subprocess trust gate also checks approved code-bearing packages before spawn
> ([38](38-plugin-protocol.md), HS2-XY0VTN). Claude and Codex drives still live in
> `hotsheet-aitools` pending HS2-8Q4K4S. The `hs-fake-agent` conformance half of
> `verify` for AI tools is tracked by HS2-64.

### Local CLI compatibility inventory

Run `hotsheet-cli ai-tools --compatibility --json` on the maintainer machine after installing
or upgrading a supported CLI. The report lists each bundled plugin's interactive launch and
model arguments, drive and session-push declarations, and setup targets. The launcher and
this inventory use the same executable resolver, so the reported observation depends on
Hot Sheet's `PATH`. The command probes the resolved launch and drive executables for their
version in a temporary directory with an isolated home and an allowlisted environment. It
reports a version token or probe status and discards the CLI's raw output.

A `previously_verified` status refers to the exact recorded version and the capabilities
named in `launch_evidence`. `newer_than_verified`, `older_than_verified`, and `no_evidence`
indicate that the installed version needs a functional check. Providers with no recorded
launch evidence remain visible. The inventory does not launch a model turn or authenticate.
CI tests the inventory with isolated fixture executables; follow the real launch procedure in
HS2-W42KWS to refresh OpenCode evidence, and record the exact version, date, capabilities, and
ticket that demonstrate the observation. Treat another CLI or release as verified only after
exercising the declared capability in a synthetic project and dedicated test account.

The report also checks each declared capability's command-line words against the installed
CLI's own help (HS2-4PJNHM). `declared_flags` lists one row per capability that depends on a
flag or subcommand: `launch`, `launch_model`, `launch_effort`, `launch_prompt`, `drive`,
`drive_model`, `drive_resume`, `model_catalog`, `usage_query`, `auth_status`, and
`session_push`. Each row is `documented`, `deprecated` (the help line or its description calls
the word deprecated), `undocumented` (the flag or subcommand is absent, so a release removed
or renamed it), or `help_unavailable`. A subcommand must appear in the top-level help, and
flags after it must appear in that subcommand's help. Help is read from stdout and stderr in
the same isolated probe as the version check, and only the manifest's own words reach the
report. `next_action` names each failing capability and word. The check reports drift and
never blocks a launch. CI runs accepted and incompatible fixture CLIs for all four bundled
tools through this report.

`scripts/ai-cli-matrix.mjs` is the opt-in real-version matrix. It combines the inventory,
the catalog diagnostics, the offline installed-setup verifier, and, only with `--live`,
headless turns. The live turns use the ignored `hotsheet-ai-drive` test `ai_cli_live_matrix`
and spend one short turn per row with each CLI's existing sign-in in a synthetic Git
checkout with its own Hot Sheet home. They cover the default model, an explicit model and
effort, a resumed session, and the same turn through the approved packaged `hs-ai-drive`
plugin. A transport the plugin does not serve reports `not_routed`. Terminal launch and
session push are reported as not automated (HS2-M1Y5GV). See the
[manual procedure](manual-test-plan.md#ai-cli-compatibility-matrix-hs2-4pjnhm) and the
recorded runs in HS2-4PJNHM.

HS2-4PJNHM records native MCP setup evidence from synthetic projects. Claude Code 2.1.332
selected the absolute local override with a minimal launch `PATH`. Codex 0.172.0 listed
the portable entry and its synthetic tool from a project-scoped ephemeral thread. OpenCode
2.4.1 normalized the direct and nested entries and reported the server connected after
peer readiness. Antigravity 1.5.19 verified the setup writer and its documented CLI flags.
HS2-S34DSE tracks Antigravity runtime workspace discovery.

### Provider-owned model discovery and defaults

Drivable plugin manifests declare model labels, effort levels, defaults, live-session
selection capabilities, and interactive-launch argument templates. A drive can also
expose the optional `RuntimeModelCatalogSource` capability. Generic hosts query that
capability without branching on a provider id: runtime ids, ordering, effort choices,
and an advertised default are authoritative, while manifest labels remain stable for
known ids. A valid manifest default (then the first live model) is the fallback when the
runtime does not advertise one.

Unsupported or unavailable providers use the complete manifest catalog. Successful and
failed runtime lookups are cached per plugin id and runtime version; a version change
invalidates the old result, while a transient version-probe failure retains the last good
catalog. `GET /ai-tools?refresh=true` explicitly retries same-version discovery, retaining
the last good catalog if that refresh fails. The web client uses that refresh path when
loading AI settings, and `hotsheet-cli ai-tools --json` uses the same capability/merge
core. Neither client maintains provider/model tables. Model catalogs are suggestions rather
than allowlists: settings, Drive overrides, command overrides, live conversations, and headless CLI settings may
name a nonblank model id that discovery did not return. Known models retain their model-specific
effort validation; an unlisted model may use an effort value already declared by that provider.
In the web client's Settings, Drive, and command-editor menus, `Other…` opens a focused exact-id dialog instead of
permanently occupying the main layout with a second model field. The selected custom id appears as
an ephemeral choice and is removed as soon as a catalog model is selected.
AI defaults are **per project** (HS2-SW5S13): `GET`/`PUT /checkouts/{reference}/ai-settings`
(the web client's Project Settings → AI tools panel, routed there by the project bridge) and
`hotsheet-cli ai-settings get|set` store a project's choice under `ai.defaults` in its
machine-local `<project>/.hotsheet2/settings.local.json`, because the installed providers and
models differ per machine. A project without its own choice inherits the machine-wide fallback,
still served by the unscoped `GET`/`PUT /ai-settings` and `hotsheet-cli ai-settings get|set
--global` from the global Hot Sheet 2 settings file, and then the discovered default tool. Every
saved value is validated against the installed providers; if its primary is unavailable, the
first installed backup is selected on read when one exists.

**Ordered automatic-tool preference (HS2-RWA8V6).** The stored
`ai.defaults.tool` is an ordered array: the first id is the default for
interactive Drive, shells, and chat; subsequent ids are backups for automatic
ticket grouping, sync repair, and new default AI chats (below). Existing settings with a single string
remain readable. Every settings update, including a provider model or permission
change, writes the array. Project Settings → AI tools and repeatable
`hotsheet-cli ai-settings set --tool <id> [--tool <backup-id>…]` edit the order;
the API retains a scalar `tool` for the primary and exposes `fallback_tools`
for compatibility with existing clients. Uninstalled saved backups remain in
storage for a later reinstall, but are skipped while unavailable. Automatic
grouping tries the order within one bounded turn window and logs which
candidate succeeded or that all failed, without copying ticket content.
The Add to Group › Automatic menu action follows the same order in the client
(HS2-G86TV3, [35-ticket-groups.md](35-ticket-groups.md)).
**Default AI chats start on a backup (HS2-1D2JED).** A new drawer AI chat the person did not
point at a provider (no Option-click choice, no Drive provider choice) is created with
`POST /drive/connections` `tool: "default"`. The server walks the saved order, each provider
with its own saved model, effort, and permission mode, and skips a provider that is not installed
or whose machine capacity record is Limited, until its reset passes or a later turn recovers it;
Degraded and Unknown providers are tried, since a launch a person started is how recovery is
confirmed. A provider whose connection cannot be prepared is passed over for the next. When every
provider is Limited the default starts anyway, since the reading may be stale. The reply is the
connection with a `launch` outcome (`skipped`: tool, reason `limited` or `failed`, reset time;
`all_limited`). A named provider never falls back, and resuming a session needs its own tool.
The client names the chat tab from the provider that started and shows one toast naming the
backup and why the default was skipped ("Started on Codex. Claude Code is at its usage limit
until 3:40 PM."), or "Every AI tool looks limited. Started Claude Code anyway; it may stop at
its limit." A default AI shell does the same (HS2-3NE8RA): `POST /terminals` `connect: "default"`
(never with `command` or `shell_command`) walks the order of the project containing `cwd`, each
provider with its own saved model and effort, and the terminal reply carries the started `tool`
and the same `launch` outcome; the client names the tab from that tool ("Claude 1") and shows the
same toast. The CLI
`launch`, `trigger` and `work` commands take the same order when their tool argument is omitted
(HS2-XYX602, [13](13-drive-transport-interface.md) §13.13).

**Drive and refused first turns move to the next provider (HS2-E0QB55).** These follow HS2-1D2JED's
answered CHOICE 2 and CHOICE 3. Both read the checkout's launch availability (below) once, when they
need it; nothing polls.

- **Drive.** Drive with no provider override walks the saved order and passes over a provider that
  reads Limited. For each provider it prefers that provider's idle message-capable terminal, then
  its Drive chat. The default keeps its earlier choice: any message-capable terminal, busy or not,
  then its Drive chat. A step that cannot start moves on to the next. When every provider reads
  Limited, the default is used anyway (CHOICE 7). The toast is the default-launch toast. A Drive
  provider override is the person's pick and never falls back. The sidebar's Drive button names
  the walk's first step before the press, and its tooltip says which providers it passes over and
  why (HS2-99S0ME; [06-clients.md](06-clients.md)).
- **Refused first turns.** The first turn of a new default chat, or of a new Drive chat Drive
  started with no override, may end in a typed limit that the transport showed was refused before
  any work. The client then claims the stream's `done` event before it shows as a failure. It
  sends the same message, unchanged, to the next provider that does not read Limited and was not
  tried yet: a new chat that replaces the original empty tab, or for Drive that provider's idle
  terminal or Drive chat. One toast ("Started on Codex. Claude Code is at its usage limit.") says
  why. The moved turn is watched the same way.
- **When nothing moves.** A limit after work, any other failure, or no provider left shows the
  failure with the Continue offer below.
- **Recovery.** The original provider stays a named pick, and once it no longer reads Limited, the
  walk tries it first again.
- **The refusal signal.** The turn stream's `done` event carries `provider_limit` (`kind`
  `rate_limit` or `usage_limit`, `resets_at_ms`, `refused_before_execution`), with no provider text.
  `refused_before_execution` is true only when the transport shows the turn did no work:
  - **Claude** (`claude-channel`, stream-json): the stream shows every piece of work. A turn did
    work when, before the typed limit, it had assistant text, thinking, or `tool_use` (from the main
    agent or a sub-agent), a `user` tool result, a background-task record, or a result with output
    tokens. The limit record's own text is the provider's message, not work. Hook records are not
    work: hooks run on every prompt submission, whichever provider then takes it.
  - **Codex** (`codex-app-server`, HS2-1V5KRJ): a failed `turn/completed` whose `turn.error`
    `codexErrorInfo` is `usageLimitExceeded` or `rateLimitExceeded` is a limit (`error_type`
    `usage_limit_exceeded` or `rate_limit_exceeded`). When the completion carries no info, the
    turn's last `error` notification with `willRetry: false` supplies it. The turn did work when any
    routed notification showed an item other than the prompt's `userMessage` or a `hookPrompt`
    (agent message, reasoning, command, file change, MCP or other tool call; unknown item types
    count as work), an item delta, a plan or diff update, or token usage with output tokens. The
    completed turn's `items` are checked the same way. No live limit could be captured; the shapes
    follow the app-server schema that codex-cli 0.177.0 generates.
  - **ACP (OpenCode)** (HS2-1V5KRJ): a turn did work when any of its `session/update`s was an
    agent message or thought chunk, a tool call or tool call update, a plan, or an unknown kind.
    Session bookkeeping (a replayed user chunk, command, mode and config-option lists, session
    info including OpenCode's retry status, usage) is not work. OpenCode's typed prompt error is
    a limit (HS2-MJZ2QV): `data.errorName` `provider.rate-limit` is `rate_limit_exceeded`, and its
    quota types (`provider.quota`, `provider.free-limit`, `provider.go-active`, `provider.go-limit`,
    `provider.budget-limit`, `provider.model-budget-limit`, `provider.chatgpt-limit`,
    `provider.chatgpt-workspace-limit`) are `usage_limit_exceeded`. A turn that ends without a
    prompt answer while OpenCode's `opencode/retry` status names a limit carries that limit. No reset
    time is read: `retryAfterMs` and `nextRetryAt` time the retry (HS2-4VY9PW).
  - **Spawn tools.** A typed `error_type` limit (a spawn tool's structured failure line) is
    reported with `refused_before_execution: false`. A one-shot spawn tool's print output cannot
    show that no tool ran, so it never reports a refusal.
  - **Command delivery.** Command delivery's backup continuation (HS2-3WZT3W) reads the same flag,
    so a Claude command turn refused before work now continues on the next provider too.

**Continue with the next available provider (HS2-NAR3Y0).** `GET
/checkouts/{reference}/ai/launch-availability` lists the checkout's saved order (installed providers
only, default first), each with the machine capacity reading default launches use: `available`,
`limited` (with `until_ms`), `degraded`, or `unknown`. A limited reading whose reset has passed no
longer reads Limited. Recording a capacity signal that changes a tool's reading sends a host
`tool_capacity` change event (latest-only; its id is the tool), so a client reads the order again
only then; a usage signal that only adds cost sends nothing. A driven chat turn that fails with a
structured provider limit (Claude's assistant failure, no error type) now records that limit too,
with its plausible reset time. The client uses the reading this way:

- **Offer.** A chat whose provider reads Limited shows **Continue with <next>** on its Conversation
  Unavailable banner. A terminal's limit halt (a typed `rate_limit`, `rate_limit_exceeded` or
  `usage_limit_exceeded` halt) shows it in the halt popup while the tool still reads Limited.
  "Next" is the first provider in the saved order that is not the blocked one and does not read
  Limited; Degraded and Unknown count. With none, there is no action.
- **Continue.** Continue opens a new session on that provider, never automatically. A chat gets a
  new chat seeded with the transcript, the same seed as the provider switch (HS2-PRBGRB). A
  terminal gets a new AI shell, seeded as described below (HS2-7NSYRN). The original chat or
  terminal stays as it is.
- **Terminal seed (HS2-7NSYRN).** The client opens the new shell with `POST /terminals`
  `continue_from: <halted terminal id>`. The server reads the halted terminal's conversation from
  the tool's own session record, as its hooks reported it: the Claude transcript its follow reads,
  or the Codex rollout under the reported `CODEX_HOME`. It reads through the host's tool-neutral
  `hotsheet_aitools::session_conversation` registry, which `hotsheet-ai-drive` fills. Only prose
  is read: the person's prompts and the agent's text replies. Tool calls, tool outputs, reasoning,
  injected instructions, meta and subagent records are never read. The newest turns that fit
  (24,000 characters in all, each turn cut to 4,000) are framed as context only, with the chat
  seed's wording and a line naming how many earlier turns were left out. The framed text is held
  as the new terminal's first message and delivered through its session-push `message` adapter
  once the tool is ready, on the readiness events of an automation rule's ticket terminal prompt
  (HS2-NEHY0F). It is never persisted or logged. The reply's `seed` is `{status: "seeded" |
"unseeded", source_tool?, turns, omitted_turns, reason?}`. `reason` is `no_session_record`,
  `transcript_unavailable`, `transcript_empty` or `target_cannot_receive` (the new tool declares
  no `[session_push]`). An unseeded shell opens anyway, and the toast says why.
- **Recovery.** Retrying the original chat is never blocked. Once the provider reads Available
  again (its reset passed, a later turn succeeded, or a recovery signal arrived), the offer hides,
  and so does the failure of a chat that failed while its provider read Limited.

Sync-repair launches follow the same order (HS2-ZX9CKC): the server and the
headless CLI start the first configured, installed and allowed tool not already
tried for the current stall. A launch that fails moves on to the next candidate
at once; a session that ends with a typed usage limit is retried with the next
untried candidate on a later sync pass, and the stall record keeps the tools
already attempted so none is started twice.

In Project Settings → AI tools the **Backup AI Providers** section lists
the backups as list rows in the order tried (HS2-83KTJF):

- Each row reorders by drag or Option/Alt+Shift+Arrow.
- Rows are a selectable settings list (HS2-ZXPBRX, HS2-JK2XD0): click,
  Cmd/Ctrl-click and Shift-click select, and no row has its own "…". Right-click,
  Shift+F10 or the context-menu key, and the workspace toolbar's "…" ("More
  Actions for Selected Backup Providers"), open one selection menu with
  **Remove**, or **Remove N Backup Providers** for several, saved in one write.
  Removed backups leave the selection.
- There are no Up or Down buttons. The Default AI Provider select changes the
  default.

The workspace toolbar's **Add Backup Provider…** pill ("Backup Provider…" when
compact, HS2-ZXPBRX) opens a dialog listing the installed providers that are
neither the default nor a backup, one chosen at a time (HS2-CKEHAW):

- **Add Provider** appends the chosen provider to the end of the order.
- Cancel and Escape save nothing.
- Focus returns to the pill, or to the first row when nothing is left to add.
- The pill stays, disabled with the reason as its tooltip, while every installed
  provider is already used.
- The section header is an inline `ListHeader`, its title aligned with the
  section's text (HS2-Z9X9YQ, KF-D9Q0QY).

Each provider also keeps **its own default model and effort** (HS2-EK24KF). The saved value's
optional `providers` map (`{ "<tool>": { "model": …, "effort": … } }`) records one entry per
provider; the top-level `tool`/`model`/`effort` stay the default provider's choice and its entry
mirrors them. A provider without an entry falls back to its manifest default model and effort.
Saving validates every entry for an installed provider (an invalid one is rejected with
`provider '<tool>': …`), keeps the entries of providers that are not installed on this machine so
reinstalling restores them, and drops invalid stored entries on read. Switching the default
provider carries that provider's own entry to the top level and keeps the outgoing default's
choice as its entry, so switching back restores it. Project Settings → AI tools shows the
default-provider Select and then one Model/Effort pair per installed provider; the CLI's
`hotsheet-cli ai-settings set-provider --tool <id> [--model <id>] [--effort <level>] [--global]`
saves one provider's entry without changing the default.

The bundled Codex manifest therefore remains a useful offline fallback, while a reachable
Codex app-server supplies its current paginated `model/list` catalog at runtime.

Run `hotsheet-cli ai-tools --catalog-diagnostics --json` to observe one fresh
probe of each detected capability that supports stage diagnostics (HS2-YYDTGS).
It reports the selected catalog source and typed outcomes with elapsed
milliseconds for the executable version, process launch, initialize exchange,
model listing, and owned child cleanup. Skipped stages have `null` elapsed
time. The report contains tool IDs and stage metadata only. The probe uses the
ordinary private workspace, supervised child, and request deadlines.
`HOTSHEET_AI_TOOL_PROBES=off` returns `probes_disabled` without launching a child.

OpenCode declares its installed-runtime catalog command (`opencode models`). Antigravity
uses the [documented `agy models` output](https://www.antigravity.google/docs/cli/headless/)
only when the first `agy` on `PATH` is a regular native executable at the
[default agent CLI install location](https://www.antigravity.google/docs/cli/install/):
`~/.local/bin/agy` on macOS/Linux or the user-local `agy/bin/agy.exe` on Windows.
The read-only path and file-format check precedes even `agy --version`, so an IDE
launcher, script, or symlink leaves the bundled catalog in use (HS2-V8VPW1). One
symlinked script is recognized on macOS and Linux: the Homebrew `antigravity-cli` cask
links `<prefix>/bin/agy` to
`<prefix>/Caskroom/antigravity-cli/<version>/.homebrew-command-wrappers/agy`, a two-line
script that only `exec`s the cask's native `antigravity` binary beside it with
`AGY_CLI_DISABLE_AUTO_UPDATE="true"`. When that layout, script and native binary all
match exactly (read without running anything), discovery probes the wrapper, so the
cask's environment applies (HS2-1W3FKC). Another cask, an altered wrapper or a
non-native target keeps the bundled catalog. Every Antigravity model id already names
its reasoning effort and agy rejects `--effort` beside one, so neither the bundled nor
the runtime catalog offers effort levels for it. A
custom native CLI install can be trusted explicitly by setting
`HOTSHEET_ANTIGRAVITY_CLI_DIR` to the absolute directory containing `agy` (or
`agy.exe` on Windows). Discovery then probes that file directly, even if an IDE
launcher appears first on `PATH`. The trusted file must still be a regular,
executable native binary; an invalid path or script leaves the bundled catalog
in use. Changing or removing the trusted directory invalidates the live model
cache (HS2-6FVRZS). The exact model-id input remains available for other models.
Setting `HOTSHEET_AI_TOOL_PROBES=off` disables every runtime catalog probe: discovery
still detects installed tools on `PATH`, but every provider keeps its bundled catalog
and no tool is executed. Any other value, or no value, leaves probing on. The Rust test
environment forces it off so tests never run the developer's installed tools
(HS2-7W3D7V).
Every probe (`--version`, the model catalog, the Codex catalog app-server,
`usage_query_args` and `auth_status_args`) runs in a fresh private empty directory made for that scan or query
and removed afterwards, never in a hosted ticket store or the caller's directory
(HS2-BNDRYP). `agy models` starts every MCP server registered at Antigravity's user scope
(`~/.gemini/config/mcp_config.json`) in its working directory, even signed out. A
leftover HS1 `hotsheet-channel` entry there wrote `.hotsheet/mcp.log` and `channel-port*`
into a newly hosted store, which then failed the HS1 backup readiness check. If the
directory cannot be made, discovery keeps the bundled catalogs and runs nothing. The store
ignore rules deliberately do not list `.hotsheet/`: Hot Sheet does not run tools there, and
`.hotsheet/` is the HS1 project marker that migration detects.
A probe running in that directory also gets `CLAUDE_CODE_TMPDIR` set to it unless the
caller set it, so Claude Code's per-run scratch tree lands inside the directory and is
removed with it rather than accumulating under Claude's own temp root (HS2-Q6MEYE). The
host's tool version check runs in such a directory as well.
The provenance review (HS2-3VHPFR, 2026-10-08) found no documented offline check
strong enough to prove an installed `agy` is the agent CLI across supported platforms.
Google's current [Unix installer](https://antigravity.google/cli/install.sh) and
[Windows installer](https://antigravity.google/cli/install.ps1) verify an HTTPS release archive checksum
during installation but publish no signed manifest or durable local receipt, and the CLI
can self-update. A displayed macOS signing Team ID alone identifies a developer, not this
CLI; the inspected local binary did not pass strict signature verification. Discovery
therefore keeps the native default-install guard and offline manifest fallback
unless the user explicitly trusts a custom install directory, without trusting
a mutable release checksum or an unverified signing field.
OpenCode applies a selected model through ACP `session/set_config_option`; Antigravity passes
the selected model and effort through its declared `--model`/`--effort` spawn flags.
Bundled provider manifests also describe offline fallback catalogs. The Claude manifest
tracks the CLI aliases (including `fable`) and advertises its supported effort levels so
settings, Drive, conversations, and interactive terminal launches expose the same choices
even though the channel transport does not provide a live model-catalog endpoint.
Connection creation accepts optional model/effort selections. A live turn may override
them only when the descriptor advertises `change_model` and/or `change_effort`. Interactive
AI terminals use the same plugin declarations to expand model/effort launch arguments. Each
expanded value remains one literal process argument, so spaces, quotes, dollar signs, and shell
metacharacters in a manually entered model id are never reparsed as shell syntax.

## 5.12 Cross-references

- Storage concurrency the claim primitive protects: [02-ticket-storage.md](02-ticket-storage.md) §2.7
- The core that hosts the plugin registry + settings model: [04-core-server-cli.md](04-core-server-cli.md) §4.1, §4.9
- Clients that render permission prompts / busy state / plugin preferences: [06-clients.md](06-clients.md)
- AI-tool integration testing (fake agent, conformance gate, drift layer): [12-code-organization-and-testing.md](12-code-organization-and-testing.md) §12.7.7

### Driven failure diagnostics (HS2-AZVE3P)

Driven adapters preserve provider failure messages through terminal turn events and client
connection state. Codex retryable error notifications keep the turn running; success and
interruption clear the pending diagnostic. See [Drive transport](13-drive-transport-interface.md)
and [Clients](06-clients.md) for protocol and user feedback.
