# Public beta releases

The first 2.0 beta uses public GitHub prerelease downloads in
`Small-Tale/hotsheet2` (HS2-BYXA4V). HS2-7MGYJQ owns the release command,
HS2-5PEWKJ owns exact-candidate platform admission, and HS2-Y17V12 owns native
packages and acceptance. These share one candidate and its final packaged bytes.

Preparation tooling is implemented; native distribution acceptance remains
partial. Apple signing uses the existing local Small Tale, Inc. Developer ID
Application identity, team `5S45RN2WP9`. Never copy private signing material into
`release.json` or GitHub merely to enable this workflow.

## 2.0 beta release set (HS2-Y17V12 decision, 2026-12-31)

| Decision           | Beta behavior                                                                                                 |
| ------------------ | ------------------------------------------------------------------------------------------------------------- |
| Windows            | Not distributed. `release.json` `targets` lists `macos-arm64`, `linux-x86_64` and `linux-arm64` only.         |
| Linux checksums    | Plain SHA-256 in `SHA256SUMS`. No checksum-signing key, `SHA256SUMS.asc` or public-key asset.                 |
| macOS notarization | Build now, notarize later: `release:artifacts` signs; the maintainer runs `release:notarize` at release time. |

`release.json` `targets` is the distributed set. The artifact builder, assembly,
release command and tag-triggered publisher all read it and refuse any other
target. Windows rejoins by adding `windows-x86_64` and `windows-arm64` once an
approved `windowsCertificateThumbprint` exists. The pre-tag **Platforms**
admission still tests all five targets; that is test coverage, not distribution.
macOS x86_64 is not a supported target. A beta release has eleven assets: nine
installer/headless/license files, `release-manifest.json` and `SHA256SUMS`.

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

A signed macOS build needs only `APPLE_SIGNING_IDENTITY`, set to Small Tale's
Developer ID Application identity in the login keychain. Notarization
credentials are not needed until [notarization](#notarize-the-macos-candidate-maintainer).
Windows is outside the beta set; the builder refuses it before any work.

```sh
npm run release:artifacts -- --version 2.0.0-beta.1 --sha <full-candidate-sha> --output <new-output-directory> --dry-run
APPLE_SIGNING_IDENTITY='<APPLE_RELEASE_IDENTITY from scripts/release-native.mjs>' \
  npm run release:artifacts -- --version 2.0.0-beta.1 --sha <full-candidate-sha> --output <new-output-directory>
```

`--unsigned` builds a macOS local verification candidate with no signing step,
ignoring any ambient `APPLE_*` variables. It checks layout, names, versions and
archive contents. Its build record says `signing: unsigned`, and it cannot be
notarized or assembled, because `developer_id` stays pending. Linux builds are
unsigned by design and record `signing: none`.

The output must be outside the source worktree. Existing output is preserved.
The command reuses desktop resource preparation, builds the native shell and
installer, and produces three files for the host target:

| Target                 | Installer                                | Headless archive |
| ---------------------- | ---------------------------------------- | ---------------- |
| macOS arm64            | Developer ID signed DMG, notarized later | ZIP              |
| Linux x86_64 / arm64   | AppImage                                 | tar.gz           |
| Windows x86_64 / arm64 | Not in the beta (Authenticode NSIS EXE)  | ZIP              |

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

### Linux packages on native runners (HS2-4AE0ZY)

The producing Mac cannot build the Linux targets. The **Linux release
artifacts** workflow (`.github/workflows/linux-release-artifacts.yml`) builds
them on native `linux-x86_64` and `linux-arm64` runners, the same runners as the
Platforms matrix. It can only be dispatched by hand. It has read-only contents
permission, receives no secrets, restores no cache, and never creates a tag or
release or publishes anything. Its only output is workflow artifacts, kept for 14 days.
`scripts/release-workflow.test.mjs` pins this.

Each job checks out the exact candidate SHA without persisted credentials,
creates a detached linked worktree, installs the `clients/web` and `migrator`
dependencies, and runs the same `npm run release:artifacts` with setup-node's
official standalone Node as the bundled runtime. It then re-verifies the bytes
from the output alone:

- the three expected names are present;
- `build-record.json` matches the SHA, version and target, with `signing: none`;
- the extracted tar.gz `release-build.json` matches, and `hotsheet-cli`, `-server`, `-mcp` and `-migrate` report the exact version;
- `SHA256SUMS` over the three files matches the build record.

It writes `runner-evidence.json` with the runner image, the runner's glibc and
the highest `GLIBC_` symbol version the shipped ELF files require (headless
`runtime/bin` and the extracted AppImage `usr`). Use that value as the Linux
baseline evidence for the `supported_baseline` check.

```sh
gh workflow run linux-release-artifacts.yml --ref main -f version=2.0.0-beta.1 -f sha=<full-candidate-sha>
gh run watch <run-id> -i 120
gh run download <run-id> --dir <new-linux-download-directory>
cd <new-linux-download-directory>/linux-release-linux-x86_64 && sha256sum -c SHA256SUMS   # shasum -a 256 -c on macOS
cd ../linux-release-linux-arm64 && sha256sum -c SHA256SUMS
```

Each `linux-release-<target>` artifact holds the AppImage, the headless tar.gz,
the license inventory, `build-record.json`, `runner-evidence.json` and a
per-target `SHA256SUMS`. Copy only the three `hotsheet2-<version>-<target>*`
files per target into the assembly directory. Keep the build records and runner
evidence with the acceptance evidence. The per-target `SHA256SUMS` is only for
checking the download; assembly writes the release `SHA256SUMS`. Native Linux
acceptance (clean install, upgrade, sidecar flow, licenses, baseline) is still
witnessed on these downloaded bytes. Never rebuild them per check.

## Notarize the macOS candidate (maintainer)

Notarization runs on the producing Mac at release time. It needs the
maintainer's App Store Connect API key, held in 1Password. Run it on the signed
output directory from `release:artifacts`, before acceptance and assembly.
Stapling rewrites the DMG, so any hash taken earlier is stale; assembly
recomputes `SHA256SUMS` from the final bytes.

`npm run release:notarize` checks that the recorded bytes are unchanged and
verifies the DMG signature. It submits the DMG with `notarytool --wait` and
requires `Accepted`, then staples, validates and runs a Gatekeeper `spctl`
assessment. It submits the headless ZIP the same way (a ZIP cannot be stapled).
It then re-hashes the assets and updates `build-record.json`: the submission
ids, and `notarized`/`stapled` passed. Credentials are never recorded. A
rejected submission leaves the record unchanged.

Replace every `<...>` placeholder. None of them is a real value.

**Option A — 1Password at submission time.** Put references, not values, in a
local environment file outside the repository, for example
`<local-notary-env-file>`:

```sh
APPLE_API_KEY=op://<vault>/<item>/<key-id-field>
APPLE_API_ISSUER=op://<vault>/<item>/<issuer-id-field>
APPLE_API_KEY_PATH=<absolute-path-to-AuthKey_KEYID.p8>
```

If the `.p8` key lives only in 1Password, download it first to a private file
and remove it afterward:

```sh
op document get '<p8-document-name>' --vault '<vault>' --out-file '<absolute-path-to-AuthKey_KEYID.p8>'
chmod 600 '<absolute-path-to-AuthKey_KEYID.p8>'
op run --env-file='<local-notary-env-file>' -- npm run release:notarize -- --output '<signed-output-directory>'
rm -P '<absolute-path-to-AuthKey_KEYID.p8>'
```

The command refuses unresolved `op://` values, so it must run under `op run`.

**Option B — a notarytool keychain profile.** Store the credentials once in the
login keychain. This prompts for nothing further and keeps no file:

```sh
op run --env-file='<local-notary-env-file>' -- sh -c 'xcrun notarytool store-credentials "<profile-name>" --key "$APPLE_API_KEY_PATH" --key-id "$APPLE_API_KEY" --issuer "$APPLE_API_ISSUER"'
npm run release:notarize -- --output '<signed-output-directory>' --keychain-profile '<profile-name>'
```

**Manual equivalent and independent check.** These are the same steps the
command runs. Use them to re-verify, or if the script is unavailable. If you
notarize by hand, record the submission ids in the reviewed evidence yourself.

```sh
cd '<signed-output-directory>'
codesign --verify --strict --verbose=2 hotsheet2-<version>-macos-arm64.dmg
xcrun notarytool submit hotsheet2-<version>-macos-arm64.dmg --keychain-profile '<profile-name>' --wait
xcrun stapler staple hotsheet2-<version>-macos-arm64.dmg
xcrun stapler validate hotsheet2-<version>-macos-arm64.dmg
spctl --assess --type open --context context:primary-signature --verbose hotsheet2-<version>-macos-arm64.dmg
xcrun notarytool submit hotsheet2-<version>-macos-arm64-headless.zip --keychain-profile '<profile-name>' --wait
# On rejection, read Apple's log before changing anything:
xcrun notarytool log <submission-id> --keychain-profile '<profile-name>'
shasum -a 256 hotsheet2-<version>-macos-arm64*
```

After a fresh download on a clean account, mount the DMG and check the app:
`spctl --assess --type execute --verbose '/Volumes/<volume>/Hot Sheet 2.app'`.
It should report `source=Notarized Developer ID`.

## Assemble and review the final set

Complete the [manual release acceptance](manual-test-plan.md#public-beta-package-acceptance-hs2-y17v12)
for each configured target. Put the nine final installer/archive/license files
(three per beta target) in a new assembly directory. Keep build records and detailed evidence separately.
Create a reviewed JSON object keyed by the configured target ids, carrying each
target's `source_sha`, `version`, `checks`, and durable `evidence` references.
Use its build record's verification object as the starting point; never turn
pending fields into passed without the named witness.

```sh
npm run release:assemble -- --directory <assembly-directory> --version 2.0.0-beta.1 --sha <full-candidate-sha> --verification <reviewed-evidence.json>
```

It writes the source-bound manifest and a plain SHA-256 `SHA256SUMS` over the
final bytes and the manifest, then re-verifies the set. Anyone can check a
download with `shasum -a 256 -c SHA256SUMS` (macOS) or `sha256sum -c SHA256SUMS`
(Linux). It neither tags nor publishes. A partially assembled directory is retained; inspect it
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
Its separate publisher has no checkout, build, package-manager or subprocess
step. It reads the candidate's `release.json` targets, downloads and hashes every
final file (eleven for the beta), verifies native acceptance and `SHA256SUMS`,
rechecks the draft and tag, then makes the draft public.
Beta releases remain prereleases. It never rebuilds or overwrites published
assets. Missing/incomplete draft uploads fail closed: resume local preparation,
then rerun that same Release workflow. Platform failures use the existing
HS2-C6P32J reporting path.

The pre-tag exact-SHA gate and post-tag full workflow are explicit release
policy. Reuse an existing qualifying pre-tag run and one prepared native asset
set across all release tickets; do not substitute ordinary CI or repeat local
builds per umbrella ticket. During a CI outage, local preparation can continue,
but the actual hosted release gate remains blocked.
