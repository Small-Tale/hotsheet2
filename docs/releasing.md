# Public beta releases

The first 2.0 beta uses public GitHub prerelease downloads in
`Small-Tale/hotsheet2` (HS2-BYXA4V). HS2-7MGYJQ owns the release command,
HS2-5PEWKJ owns exact-candidate platform admission, and HS2-Y17V12 owns native
packages and acceptance. These share one candidate and its final packaged bytes.

Preparation tooling is implemented; native distribution acceptance remains
partial. Apple signing uses the existing local Small Tale, Inc. Developer ID
Application identity, team `5S45RN2WP9`. Windows signing is not ready. An approved
public checksum-signing fingerprint is also required in `release.json` before
release preparation can tag or upload anything. Never copy private signing
material into this file or GitHub merely to enable this workflow.

## Version and source identity

`release.json` is the canonical source version. Run `npm run release:version:check`
to compare the root, web, migrator, Rust workspace and desktop manifests and
locks. `node scripts/release-version.mjs --write` synchronizes them without
resolving or upgrading dependencies. Review and commit generated changes together.

`npm run release:beta` selects the next `X.Y.Z-beta.N` tag, considering local and
remote tags. It tags the exact published main commit without changing source
versions or the changelog. Artifact preparation stamps the exact beta SemVer into
an isolated linked worktree, then restores the original source bytes. Rust
executables, including the guidance host, report that version. The build records
the full source SHA; the server embeds it through `HOT_SHEET_BUILD_REVISION`.

Apple short versions use `X.Y.Z`; its numeric build version is
`major.minor.(patch * 1000 + iteration)`, with beta iterations 1–998 and stable
iteration 999. NSIS keeps the beta SemVer for upgrade comparison and gets a
numeric fourth file-version component through build metadata. Linux keeps SemVer.
These mappings follow [Apple bundle-version requirements](https://developer.apple.com/documentation/bundleresources/information-property-list/cfbundleversion)
and [Tauri's installer configuration](https://v2.tauri.app/reference/config/).

## Build packages once

Use a clean linked artifact worktree at the candidate SHA, with the pinned Node
dependencies installed at the root, `clients/web`, and `migrator`. On this Mac,
invoke Node/npm through the configured login shell. Native build dependencies
match the corresponding target in `.github/workflows/platforms.yml`.

Load the existing Apple signing environment through its normal local mechanism
(for example `op run --env-file <existing-signing-env> -- ...`). Required names
are `APPLE_SIGNING_IDENTITY`, `APPLE_API_KEY`, `APPLE_API_ISSUER`, and
`APPLE_API_KEY_PATH`. The identity must be Small Tale's Developer ID Application
certificate. Windows preparation requires the approved
`windowsCertificateThumbprint` in `release.json`; an unsigned installer cannot
substitute. No Windows signer has been selected yet.

```sh
npm run release:artifacts -- --version 2.0.0-beta.1 --sha <full-candidate-sha> --output <new-output-directory> --dry-run
npm run release:artifacts -- --version 2.0.0-beta.1 --sha <full-candidate-sha> --output <new-output-directory>
```

The output must be outside the source worktree. Existing output is preserved.
The command reuses desktop resource preparation, builds the native shell and
installer, and produces three files for the host target:

| Target                 | Installer                                   | Headless archive |
| ---------------------- | ------------------------------------------- | ---------------- |
| macOS arm64            | Developer ID signed, notarized, stapled DMG | ZIP              |
| Windows x86_64 / arm64 | Authenticode signed NSIS EXE                | ZIP              |
| Linux x86_64 / arm64   | AppImage                                    | tar.gz           |

Names contain the exact version and target. Each target also gets a license
inventory. The headless archive contains `runtime/bin` with Node, server, CLI,
MCP and migrator executables; provider packages live under
`runtime/share/hotsheet2/ticket-sources`, and the packaged `ai_drive` plugin under
`runtime/share/hotsheet2/ai-drives` (HS2-FDNC72), and the packaged `notifier` plugin
under `runtime/share/hotsheet2/notifiers` (HS2-4JVJEV), and the packaged
`claim_backend` bridge under `runtime/share/hotsheet2/claim-backends` (HS2-EPAEFN). Keep the sibling `migrator` and `plugins`
directories. Add `runtime/bin` to PATH so the migrator uses the bundled Node.

Use an official standalone Node runtime. `HOTSHEET_DESKTOP_NODE` can select it;
`HOTSHEET_DESKTOP_NODE_LICENSE` can select its accompanying LICENSE notice.
The inventory includes locked Rust and shipped production npm packages and
their available notices. It explicitly lists missing notices/licenses and
requires review of native-library distribution obligations. Generating an
inventory is not legal or native-install acceptance.

`build-record.json` records final hashes and only checks actually performed.
Apple app and headless executable verification passes the exact team and
Developer ID requirement inline to `codesign`; a failed requirement aborts
preparation (HS2-5KDGMJ).
Clean install, upgrade, complete sidecar flow, license review, Linux baseline,
and clean-account checks remain pending until witnessed. Preserve the prepared
bytes for those checks; do not rebuild for each linked ticket. A failed build
retains its output and restores owned version stamps. Concurrent source edits
are preserved and require manual reconciliation.

## Assemble and review the final set

Complete the [manual release acceptance](manual-test-plan.md#public-beta-package-acceptance-hs2-y17v12)
for each target. Put the fifteen final installer/archive/license files in a new
assembly directory. Keep build records and detailed evidence separately.
Create a reviewed JSON object keyed by the five target ids, carrying each
target's `source_sha`, `version`, `checks`, and durable `evidence` references.
Use its build record's verification object as the starting point; never turn
pending fields into passed without the named witness.

```sh
npm run release:assemble -- --directory <assembly-directory> --version 2.0.0-beta.1 --sha <full-candidate-sha> --verification <reviewed-evidence.json>
```

This requires the approved `checksumSigningFingerprint` and its existing GPG
signer. It exports only the public key, writes the source-bound manifest,
hashes the final signed bytes, signs `SHA256SUMS`, and verifies the signature
in an isolated keyring against the approved primary fingerprint. It neither
tags nor publishes. A partially assembled directory is retained; inspect it
and use a new assembly directory rather than overwriting prior signed output.

## Release and resume

Start from a clean `main` checkout whose HEAD exactly matches `origin/main`.
Prepare reviewed notes with the pinned gitgist config and
`docs/release-notes-template.md`, or supply `--notes <reviewed-file>`.
Interactive drafting uses a single-executable `VISUAL`/`EDITOR`; otherwise the
command prints the draft's location for review and rerun. Provider failure falls
back to deterministic Git notes. Nonempty reviewed notes become the annotated
tag message and GitHub release body.

```sh
npm run release:beta -- --notes <reviewed-notes.md> --dry-run
npm run release:beta -- --notes <reviewed-notes.md> --platform-run <run-id> --assets <assembly-directory>
```

Stable `npm run release -- --version X.Y.Z --notes <reviewed-notes.md> ...`
updates all versions, carries curated Unreleased content into the dated
changelog entry, commits, verifies, and uses the protected main push path.
Its resulting commit is the candidate to build and test before resuming.
The command retains state in the Git directory across gate waits, interrupted
commits, tag pushes and draft uploads. Resume with the same mode, version and
notes. Only exact saved release-owned preparation bytes may resume dirty;
unrelated edits, changed source, replacement tags and differing assets refuse.
`--test-plan <reviewed.json>` supplies a plan when the configured strategy
requires one. `--skip-checks` never waives mandatory gates.

Before tagging, the command requires a successful **Platforms** run for the
exact SHA and current attempt: all five core jobs, five desktop jobs, twenty
browser shards and five merged reports. It reads every API page and rechecks
the attempt. Missing proof gives the exact dispatch/resume command without
creating a tag. Ordinary main CI and an ancestor's platform run do not qualify.

After verified tagging, the command stages the already-built files in a GitHub
draft. The tag-triggered Release workflow calls the complete Platforms workflow.
Its separate publisher has no checkout, build or package-manager step. It
downloads and hashes all nineteen final files, verifies native acceptance and
the checksum signature, rechecks the draft and tag, then makes the draft public.
Beta releases remain prereleases. It never rebuilds or overwrites published
assets. Missing/incomplete draft uploads fail closed: resume local preparation,
then rerun that same Release workflow. Platform failures use the existing
HS2-C6P32J reporting path.

The pre-tag exact-SHA gate and post-tag full workflow are explicit release
policy. Reuse an existing qualifying pre-tag run and one prepared native asset
set across all release tickets; do not substitute ordinary CI or repeat local
builds per umbrella ticket. During a CI outage, local preparation can continue,
but the actual hosted release gate remains blocked.
