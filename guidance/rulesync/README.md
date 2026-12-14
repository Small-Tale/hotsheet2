# Opt-in Rulesync guidance

Hot Sheet's built-in writer is the default. It ships pinned offline snapshots and
requires no Rulesync installation. Choose Rulesync when this project should select
and update reusable rules independently. The validated CLI version is **38.0.0**.

For Hot Sheet-managed selection from a pinned source, use Settings → Project guidance or
the headless path below. `register` resolves a full commit and caches the selected
source's rule bodies, so later apply and setup do not fetch the source again:

```sh
hotsheet-cli guidance --project . register --ref <tag-or-commit>
hotsheet-cli guidance --project . list
hotsheet-cli guidance --project . select --source ai-playbook --rule <rule-name>
hotsheet-cli guidance --project . owner rulesync
hotsheet-cli guidance --project . apply
```

Repeat `--rule` or add `--skill` to select more entries. This path materializes
`.rulesync/rules/.curated` and `.hotsheet2/rulesync.generated.jsonc`, then invokes
Rulesync. Hot Sheet's bundled managed sections (for example launched-session sandbox
recovery) that no selected rule carries are written there as
`hotsheet-bundled-<section>.md`, so Rulesync projects receive the same bundled guidance
as built-in ones; selecting a rule with the same section marker supersedes the bundled
copy (HS2-6FSJCV). Review the generated `AGENTS.md` before committing because Rulesync owns
the whole file. The example configuration and migration steps below remain useful
when a project manages Rulesync inputs directly rather than through the picker.

The committed [example configuration](rulesync.jsonc) selects all available rules from
ai-playbook's `main` branch. Its committed [lockfile](rulesync.lock) pins the exact
reviewed commit (`093e812b…`) and all rule artifact hashes. Frozen installs do
not advance that pin.
Copy both files to the consuming project's root.
To select only some rules, replace `rules: ["*"]` with, for example:

```json
"rules": ["hotsheet-ticket-driven-work", "hotsheet-testing-philosophy"]
```

Available names and section versions are listed in
[ai-playbook](https://github.com/Small-Tale/ai-playbook). The `agentsmd` target writes
the canonical `AGENTS.md`; `CLAUDE.md` imports it with `@AGENTS.md`. Leave the Claude
target out of this configuration so the reusable bodies have one output owner.
In a fresh project create `CLAUDE.md` containing that import. Preserve existing
Claude-local text beside its import in an existing project.

Hot Sheet 2's committed `project-selection.json` selects twelve rules
(HS2-JQAWX6): the four general Hot Sheet rules, the Hot Sheet workflow,
conventions as code, customer data hygiene, Git commit and push, and the four
UI judgment rules (`ui-composition`, `ui-evaluation`, `kerf-ui-usage`,
`kerf-ui-interaction-defaults`). HS2-S2FZFM had cut the selection to six to
fit Codex's default 32,768-byte project instruction budget, which dropped
binding workflow and UI contracts. The installed Hot Sheet skill keeps queue
orchestration and command recipes. The local Rulesync rule keeps binding
project deviations and points to task skills, installed Kerf guidance, and
project docs.

The other rules stay unselected on purpose. Lint configs and the root check
enforce `typescript-lint-and-format` and `rust-lint-and-format`. The local rule
condenses `test-operations`, `playwright-operations`,
`web-client-organization`, `kerf-ui-upgrades` and `kerf-ui-catalog-demos`, and
policy tests pin them. `deployment-scripts`, `release-scripts`,
`gitgist-release-notes` and `project-bootstrap` do not apply until HS2-BYXA4V
sets up distribution.

It also selects three playbook skills (HS2-DKSN1H): `ui-ux-review`,
`security-review` and `feature-health`. A skill costs only its description
until it is invoked, so skills do not count against the instruction budget.
`technical-changelog` and `prep-major-release` wait for HS2-BYXA4V. The
installed `analyze-code-quality`, `check-code-hygiene` and
`check-requirements-against-code` are Hot Sheet 2 variants, not the playbook
copies.

Generated `AGENTS.md` now exceeds Codex's default budget, so each Codex
checkout must set `project_doc_max_bytes` above the ceiling in
`scripts/instruction-policy.test.mjs` (40,000 bytes) in its git-excluded
`.codex/config.toml`; HS2-TJQFNS has Hot Sheet setup write it. Claude Code
has no such cap. `scripts/check-rulesync-generation.mjs` checks exact output
bytes.
The public example still selects every available rule to exercise the frozen
source lock; its selection is not this repository's runtime selection.

## Choose the writer first

From the consuming project, with its ticket store initialized:

```sh
hotsheet-cli -C <ticket-store> setup --guidance-owner rulesync --project .
```

This writes `.hotsheet2/guidance-owner.json` with schema version 1 and owner
`rulesync`. Commit it. It changes ownership only; existing instructions are left
intact. Every setup path, including server project-open refresh and disabled-tool
cleanup, then leaves instruction files untouched. Hot Sheet still maintains its
MCP config, hooks, and skills. `setup --diagnose` identifies instruction artifacts
as managed by Rulesync. An invalid owner marker fails safely instead of reverting
to the built-in writer. Missing markers and explicit `builtin` use the default.

## Fresh project

Copy the example config and lock, create the native Claude import if using Claude,
and add project guidance under `.rulesync/rules/project.md`:

```markdown
---
root: true
targets: ['*']
---

## Project specifics

The commands, architecture, and conventions for this project belong here.
```

Run the chosen tool's ordinary Hot Sheet setup to maintain its integrations, then:

```sh
npx --yes rulesync@38.0.0 install --frozen
npx --yes rulesync@38.0.0 generate --dry-run
npx --yes rulesync@38.0.0 generate
npx --yes rulesync@38.0.0 generate --check
```

Commit the configuration, lock, local rule sources, ownership marker, and generated
instruction files. Ignore `.rulesync/rules/.curated/`; it is a cache reconstructed
from the lock. Keep the local inputs outside `.curated/`.

## Migrate an existing Hot Sheet-managed project

Rulesync generates the whole `AGENTS.md` file. Hot Sheet saves unmarked local
guidance and nested project specifics into a Rulesync input when ownership changes:

1. Select Rulesync ownership before generation, so a background Hot Sheet refresh
   cannot compete. Back up both current instruction files, for example under
   `.hotsheet2/guidance-backup/`, and retain the backups until the result is reviewed.
2. Review `.rulesync/rules/project-local.md`, created by the ownership switch with
   the root frontmatter. It contains unmarked `AGENTS.md` prose and the contents of
   nested `hotsheet:specifics` blocks; the switch stops if that file already differs
   or a managed marker is incomplete. Project guidance lists local rule names and
   paths separately from pinned source rules. Keep Claude-only local guidance in `CLAUDE.md`
   beside its import. If a managed block was customized, retain those edits as local
   policy or use a reviewed same-name override as below. The reusable Hot Sheet
   blocks come from the selected ai-playbook source.
3. Copy the example configuration and lock. Change the selection if desired and run
   plain `install` once to update the lock's selection at its existing pinned ref.
   Run `generate --dry-run` and review the proposed result against the backups.
4. Generate, then verify each selected reusable section occurs once, every local
   policy and specific remains, and `CLAUDE.md` has one import. Run Hot Sheet
   `setup --refresh`; the generated instruction bytes must remain unchanged.

This remains an explicit migration review. The ownership command preserves prose
outside managed sections and nested project specifics automatically; it cannot decide
whether edits inside an old managed block are local customizations or obsolete prose.
The switch and a changed Hot Sheet Rulesync apply queue a deduplicated Up Next task
for an AI worker to consolidate `AGENTS.md` and `project-local.md` after review
(HS2-34S102). A completed task does not block a new task after a later rule change.
Direct `rulesync` updates are noticed when Hot Sheet next checks standalone
Rulesync status; the review task is then queued in the linked ticket source.
When no writable source is linked, Project guidance shows a pending-review notice.
Linking or selecting a ticket source retries the review ticket immediately;
`check-rulesync-updates` remains the headless retry. A failed ticket write leaves
the fingerprint pending without interrupting source registration (HS2-C9FC2K).

## Install, update, and customize

```sh
npx --yes rulesync@38.0.0 install
npx --yes rulesync@38.0.0 install --outdated
npx --yes rulesync@38.0.0 install --update
npx --yes rulesync@38.0.0 generate
```

Plain install reuses the locked revision; changing rule selection updates that
selection at the same locked ref. `--frozen` rejects an uncovered selection.
`--outdated` is read-only: it compares the lock with the declared `main` branch.
Hot Sheet exposes that standalone lock state without changing it through
`hotsheet-cli guidance --project . check-rulesync-updates` and the Project
guidance Settings tab. The check requires an installed Rulesync 38.0.0 binary;
missing or unsupported binaries and unresolved sources are `unknown`. Its
binary version is shown separately from each source's current, outdated, or
unlocked lock state. Hot Sheet-managed pins remain a separate update channel.
Use outdated followed by update to advance the committed lock, then review the
resolved commit, source changes, and generated diffs before committing them.
The committed example uses Rulesync 38.0.0 with `ref: "main"` and a frozen lock.
That version's Git transport rejects a raw SHA on the first install and mishandles
annotated release tags.

Projects that run Rulesync 47.0.0 directly can use an annotated release tag as the
Git source `ref` (HS2-1RDS2F). Run `rulesync install` once and verify the lock's
`resolvedRef` is the peeled commit you reviewed. Generate the instructions and
commit them with the configuration and lock. In a fresh checkout, use
`rulesync install --frozen` and `rulesync generate --check` to reproduce and verify
the locked guidance. A raw commit SHA still fails as the initial Git `ref` in
47.0.0. See the [Rulesync Git source lockfile guide](https://rulesync.dyoshikawa.com/guide/declarative-sources.html#lockfile).

For an override, copy a curated rule to the same filename directly under
`.rulesync/rules/` and edit that local source. Local same-name rules take precedence
and survive source updates. To return to upstream behavior, remove that local
override, install, and generate. Do not edit `.curated/`: locked installs restore it.
Project-specific additions should usually use a distinct local rule name, so they
continue receiving upstream improvements.

## Return to built-in management

Stop Rulesync generation in local scripts or CI first. Back up the current outputs
and local inputs. Rebuild `AGENTS.md` from the reviewed project-local guidance only,
including any local edits made since migration; omit Rulesync's reusable Hot Sheet
outputs so the built-in writer can install them once. Keep the native Claude import.
Then run:

```sh
hotsheet-cli -C <ticket-store> setup --guidance-owner builtin --project .
hotsheet-cli -C <ticket-store> setup claude --project .
hotsheet-cli -C <ticket-store> setup codex --project .
hotsheet-cli -C <ticket-store> setup --refresh --project .
```

Run only the tool setup commands the project uses. The ownership switch itself does
not delete content. Review the restored shared guidance and local policies, then
archive the Rulesync config and inputs or retain them without running generation.
Do not run both writers against the files while builtin ownership is active.

## Verification

`scripts/validate-rulesync.mjs` exercises the real pinned CLI against fresh and
existing temporary projects, selected/all rules, a frozen lock, actual Git source
updates and outdated checks, local overrides, Hot Sheet refresh, and the built-in
return. Build `hotsheet-cli`, then run from the HS2 checkout:

```sh
npx --yes --package=rulesync@38.0.0 -c 'node scripts/validate-rulesync.mjs'
```

This optional acceptance check uses public network access and temporary Git repos;
it does not make Rulesync a Hot Sheet runtime or build dependency. Shared planner
unit tests and CLI integration tests cover ownership, invalid markers, diagnostics,
repeated refresh, and disabled tools in the normal test suites.

Rulesync contracts: [sources and locks](https://rulesync.dyoshikawa.com/guide/declarative-sources.html),
[root rule composition](https://rulesync.dyoshikawa.com/reference/file-formats.html).
