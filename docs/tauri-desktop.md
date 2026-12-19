# Hot Sheet 2 desktop build and macOS signing

HS2-5R706Q adds a macOS Tauri 2 host for the production Kerf web client. The app
bundles its web files, local bridge, Node runtime, Rust server and CLI binaries,
and HS1 migration assets. It does not load Vite at runtime. The bridge listens
only on an ephemeral loopback port, keeps the server credential outside web
content, and exits when the app closes. The standalone Rust server and its work
continue after the window closes.

Desktop projects and device preferences survive changes to the ephemeral bridge
port (HS2-RKZKX7). Before the client starts, the release shell restores Hot Sheet's
localStorage keys from private per-key records in the native app-data directory
under `browser-preferences-v1`, then saves subsequent changes through its local
bridge. An explicit `HOTSHEET_DESKTOP_STORAGE_DIRECTORY` overrides that directory
for isolated native verification (an empty or whitespace-only value counts as unset,
HS2-15ZN8E, and in the Node local host HS2-1VF50T); use an absolute path and an isolated
`HOTSHEET_HOME` with a synthetic application identifier. Separate app-data directories remain isolated; simultaneous bridges save
unrelated keys independently. Ordinary browser and development sessions retain
their existing origin-scoped storage. Credentials remain owned by the server.

A same-origin reload keeps a newer local value the bridge has not yet acknowledged
(HS2-E8RK5S). The origin journals each unacknowledged key with a digest, never the value,
of the bridge value it replaced. If the reload's snapshot still holds that replaced value,
the local value stays and is sent again. If the bridge holds anything else, the snapshot
applies: for example, a newer value another window saved, or a tombstone. A relaunch on a
new origin has no journal and restores the snapshot as before.

Values visible in an older origin are imported when no desktop record exists.
WebKit origins abandoned by earlier random-port launches cannot be enumerated
from JavaScript, so previously forgotten projects may need to be reopened once.
Staged ticket-composer and Not working attachment bytes also survive the port change
(HS2-791W19). The desktop client sends them to the bridge, which stores each one as a single
private `<sha256 key>.draft` record under `draft-files-v2` in the same directory: a 4-byte
metadata length, the metadata JSON, then the bytes. A save writes a temporary and renames it
over the record, so a reader gets the complete old record or the complete new one, never old
metadata with new bytes. The directory is 0700 and records are 0600. Saves must declare a
`Content-Length` (browsers always do for a File) and are refused with 411 otherwise, so every
accepted save joins its key's queue on arrival and a later removal cannot be overtaken. Uploads
keep the server's 100 MiB attachment limit. Keys stay scoped by draft kind, project, and draft
file id; removing, discarding, or submitting a draft deletes its record.

Every bridge process that shares the directory records which draft keys it owns in
`draft-files-v1/ownership-v1.sqlite` (HS2-K17CD0). The index's write transaction is the
cross-process lock: the operating system releases it when a process dies, so no stale lock is
guessed at, and a waiting request retries briefly without blocking the bridge. A bridge owns a key
before any of its bytes exist or are read: a save owns it when the request arrives (so a held
upload is already owned) and again when it publishes the record, a restore owns it before
reading, and a removal stops owning it only after the record is gone. Session and other preference
saves commit inside the same transaction. An owner lives in its bridge process and the desktop
shell that launched it; it ends only when the operating system reports that neither process
exists, never after a timeout, so a window whose bridge is being relaunched stays protected.
Temporary files name their writer's process. The index is versioned: an index of another
version, an unknown shape or a corrupt file blocks every collection and fails new draft saves
(the staged file stays attached with the recovery warning), while restores, removals and
preference saves continue. The shared collection lifecycle and its fail-closed census are
described in [clients](06-clients.md).

An older app build from before draft ownership (HS2-791W19 up to HS2-K17CD0) does not register
its keys, so its records are kept apart (HS2-ZK9RAG). Such a build reads and writes records only
under `draft-files-v1` and lists only preference records, while ownership-aware builds save to
`draft-files-v2`. A newer build still restores a `draft-files-v1` record (a `draft-files-v2`
record of the same key wins) and a removal clears both, but no collection ever lists or deletes
anything in `draft-files-v1`, and that build's unnamed temporaries there do not block one.
Because an older build can never read or hold a `draft-files-v2` record, a collection can never
take a draft such a build is using, even when it runs at the same time and no saved session
names the draft. Records an older build left behind stay until a draft action removes them
(HS2-JYDKCP). A draft staged by a newer build is not readable by an older build launched later;
that build treats it like any missing record. The ownership
index stays at `draft-files-v1/ownership-v1.sqlite` so every ownership-aware build shares it.

Unreferenced records are collected (HS2-RR4PMF). Once per page load, after project restore, the
client asks its bridge to collect; the request carries nothing, and the bridge decides from its
own app data inside the ownership transaction. A record is kept while any saved project session
references its attachment id or any owner whose bridge or shell process may still run holds its
key. This covers a record left by a forgotten project, an overwritten or corrupt session (a
corrupt one blocks collection until it is valid again), or an app that quit between staging and
its session save. An unreferenced record is first marked; a later collection at least 24 hours
after the mark that proves it unreferenced again deletes it, and any save or restore in between
clears the mark. Every doubt described above deletes nothing. A temporary left by a crashed
writer blocks that run and is then cleared, so the next run can proceed. The same collection
runs headless against an explicitly named preference directory:
`<bundled node> dist-host/local-host.mjs --collect-desktop-draft-files <app data>/browser-preferences-v1`
prints the result as JSON and exits 0 when it collected, 1 when it aborted and 2 for a missing
directory. It never accepts a list of live keys.

A failed recovery copy never silently drops a staged file. If a save fails (for example a full
disk), the file stays attached with its bytes in memory, the composer or Not working dialog
shows a recovery warning that names the affected files, and the next change retries the save.
The warning clears only when every current recovery failure is resolved. If one copy is missing or cannot be read at relaunch, the others restore, the dialog says how many
could not, and their removable references stay in the draft for the next reopen. Create and
Submit remain disabled, including direct form submissions, until every unsaved or unrestored
file recovers or is explicitly removed. Cancel discards the current draft. Successful submission
cleans only the submitted origin references; delayed staging, restore, close-animation or
submission responses cannot overwrite a later project draft or Not working target. Ordinary browser sessions keep these bytes in origin-scoped IndexedDB with
the same per-file failure handling. Files staged by an earlier build in a now-abandoned
origin's IndexedDB cannot be recovered.
Controlled desktop window close and application quit first capture the current local
recovery state and drain pending preference/draft strings through ordinary requests
(HS2-E0H7S0). The window and its bridge remain alive until the exact current request
is acknowledged successfully. Editor capture is synchronous and independent of server
saves: the latest queued, in-flight or failed edit retains its scheduled destination
and merge base. A local quota/unavailable-storage failure prevents successful close;
a durable recovery copy permits close even while an older server save remains held.
Linked-reader copies restore when the same qualified ticket/field is reopened.
Native recovery may carry an optional validated `pendingIntent.predecessor`: only
when the observed server value exactly matches that older submitted value may the
newest edit rebase over it, including an explicit revert to the original base.
Unrelated remote changes still use the ordinary merge/conflict policy. Identical
pagehide copies retain this evidence; legacy records and ordinary equal-base
clearing retain their behavior. Older clients do not interpret this native intent
marker and cannot guarantee recovery of such pending/reverted edits.
Successful server saves clean up only their captured qualified recovery destination.
Details and note Markdown compare exactly, including whitespace; only fields whose
submitted values are normalized use trimmed equality. An older save cannot clear a
new selection's copy or a newer whitespace-only Markdown edit during native drain.
Repeated close/quit requests coalesce. A failed capture,
write, acknowledgement, or 30-second deadline leaves the app open and reports that
local changes could not be saved; resolve the failure and try closing again. Old
acknowledgements cannot finish a newer attempt. The native acknowledgement is scoped
to the main webview and this launch's exact loopback origin. No broad remote IPC
capability is enabled. Browser pagehide still uses ordered small keepalive retries.
This controlled-close handshake does not guarantee recovery after an OS crash or
force termination, and does not change attachment-file ownership or collection.
`npm run desktop:storage:test` checks the rebuilt production client and bridge
across fresh origins and reloads in Chromium and WebKit using synthetic projects and
synthetic draft attachment bytes.

## Local bridge supervision (HS2-37Y34R)

The release shell watches its Node local bridge. If the bridge exits while the app is
running (a crash or a kill), the shell starts a replacement on the same loopback port and
reloads the window. The same port keeps the window's origin, so the close capability, the
navigation rules and origin-scoped browser state stay valid. Each bridge start retires a
crashed predecessor's host snapshot and rewrites client discovery, so `client.json` names
the live bridge again.

Recovery attempts are budgeted (`src-tauri/src/bridge_supervisor.rs`): up to three quick retries
within a minute, after 0.5, 2 and 5 seconds, then one retry every 30 seconds. While only slow
retries remain, the window title reads "Hot Sheet 2 — local bridge stopped, retrying (quit and
reopen to restart now)". A successful reload restores the normal title. A replacement that
comes up on another origin is stopped and counts as a failed attempt. If navigation fails after
the replacement starts, the next attempt reuses it while it is alive (HS2-J12PXA). If it
has exited, the supervisor starts another before attempting navigation. Quitting cancels
pending retries. Debug builds load Vite and have no bridge to supervise.

The supervision policy has unit tests. The same-port relaunch was checked against the real
local host: after a forced kill, a relaunch on the same port served the app again, with the
same origin, in under 200 ms, and both snapshots were retired. The window reload and title
notice inside the packaged app are a manual check (`docs/manual-test-plan.md`).

## Web APIs the desktop webview does not provide

The desktop shell runs the web client in the platform webview (WKWebView on macOS)
through wry 0.57. These standard browser APIs do nothing there, so client source must
not use them (HS2-ECT6FE):

| API                                                                    | Why                                                                                         | Use instead                                                                 |
| ---------------------------------------------------------------------- | ------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| `alert`, `confirm`, `prompt` (bare, `window.`, `globalThis.`, `self.`) | wry's WKWebView UI delegate implements no JavaScript dialog panel, only the file-open panel | The shared `ConfirmationDialog` (HS2-6S1346), in-app input dialogs, or undo |
| `window.open`, `open` (outside `src/open-external.ts`)                 | wry creates no new window; the shell answers every new-window request itself (HS2-0A7FWS)   | `openExternal()` in `src/open-external.ts`                                  |

ESLint enforces the list for `clients/web/src` (`no-alert`, `no-restricted-globals`,
`no-restricted-properties`). `src/eslint-policy.test.ts` proves every form is rejected,
allows no `no-alert` suppression, and allows the one `window.open` only in
`src/open-external.ts`.

**Links and new windows (HS2-0A7FWS).** The shell's new-window handler sends every
http(s) and mailto target, including `target="_blank"` links and `openExternal()`, to the
system browser or mail client through `tauri-plugin-opener`, and opens no second webview;
a blank popup (`about:blank`) is refused. Its navigation handler keeps the main webview on
the app's own origin and sends any other http(s) or mailto navigation to the system browser.
Because a desktop `openExternal()` returns no window, callers that pre-open a sized popup
(the GitHub device flow) open the real URL directly once it is known. The routing decisions
are unit-tested in `src-tauri/src/external_links.rs`.

`window.print` is supported (Tauri routes it to its native print command), and the
Notification API goes through `tauri-plugin-notification`. Tauri runtime behavior is checked
by the `Platforms` workflow's tauri targets, not by local browser tests.

## Build locally

Install Xcode command line tools, Rust, and Node 22. From the repository root,
install the web and migrator dependencies:

```sh
cd clients/web && npm ci
cd ../../migrator && npm ci
cd ../clients/web && npm run desktop:build -- --no-sign
```

The unsigned app is at
`clients/web/src-tauri/target/release/bundle/macos/Hot Sheet 2.app` from the
repository root. `npm run desktop:dev` starts the Vite client for iteration;
`npm run desktop:build` packages the production client. The build copies the
current machine's Node executable and release Rust binaries into Tauri sidecars,
so build separately for Apple Silicon and Intel. Do not commit the generated
`src-tauri/binaries/`, `src-tauri/resources/`, or `src-tauri/target/` contents.
The Node sidecar must be a standalone executable; the build rejects a Node
installation that links to package-manager libraries. The 1Password shortcut
selects Node from the configured login shell. For a direct build, set
`HOTSHEET_DESKTOP_NODE` to a standalone Node executable when npm uses another
installation. The signed Node sidecar uses the macOS JIT entitlement in
`src-tauri/Entitlements.plist` so V8 can start under the hardened runtime.
The staged migrator contains its installed production packages only; development
tools such as esbuild, Rollup, and fsevents must not enter the signed app.

For a macOS Developer ID build, `desktop:build` uses `APPLE_SIGNING_IDENTITY` to sign the
staged GitHub, GitLab, and Jira executables with hardened runtime and a secure timestamp
before Tauri seals the app (HS2-SM36RV). The provider approval digest covers the signed
package bytes. Use `desktop:build -- --no-sign` for an unsigned development bundle.

If the signing variables are `op://` references in the repository-root `.env`,
install and sign in to the 1Password CLI, then run `npm run op:desktop:build`
from `clients/web`. The shortcut resolves those references only for the build
process and invokes `desktop:build`. `APPLE_API_KEY_PATH` must resolve to a
filesystem path to a readable `.p8` key, not the key's contents.

An unsigned local app can trigger a macOS Keychain approval for the server's
credential master when opening a project with a ticket store. Use a development
signing identity for repeatable local verification, and use Developer ID signing
before distributing the app. The first approved read may migrate legacy items;
subsequent launches should use the same signing identity.

## Sign for direct download

1. In Keychain Access, create a certificate signing request. In your Apple
   Developer account, create a **Developer ID Application** certificate under
   Certificates, IDs & Profiles, then download and install its `.cer` in the
   login keychain. Apple limits creation of this certificate to the account
   holder. Confirm the installed identity with
   `security find-identity -v -p codesigning`.
2. In App Store Connect, open **Users and Access → Integrations**, create a team
   API key with Developer access, and download its `.p8` private key. Keep it
   outside this repository and restrict its file permissions. Record its Key ID
   and the Issuer ID shown on that page.
3. In the build shell, set `APPLE_SIGNING_IDENTITY` to the installed Developer ID
   Application identity, `APPLE_API_KEY` to the Key ID, `APPLE_API_ISSUER` to the
   Issuer ID, and `APPLE_API_KEY_PATH` to the private key file's local path.
   These values belong in the shell or a secure credential manager, never in a
   committed file or a command argument. Run `npm run desktop:build` from
   `clients/web`. Tauri signs the app and bundled sidecars, submits it for
   notarization, and staples the result when Apple accepts it.
4. From `clients/web`, verify the app, notarization ticket, and Gatekeeper
   assessment. Test a fresh download on another Mac before publishing it.

   ```sh
   codesign --verify --deep --strict --verbose=2 "src-tauri/target/release/bundle/macos/Hot Sheet 2.app"
   xcrun stapler validate "src-tauri/target/release/bundle/macos/Hot Sheet 2.app"
   spctl --assess --type execute --verbose "src-tauri/target/release/bundle/macos/Hot Sheet 2.app"
   ```

The Tauri identifier is `com.smalltale.hotsheet2`. Signing and notarization
require an active paid Apple Developer Program membership. This repository
does not store the certificate, API key, or notarization credentials.

See the [Tauri macOS signing guide](https://v2.tauri.app/distribute/sign/macos/)
and [Apple's Developer ID certificate guide](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/)
for the current account screens and credential requirements.

### Unattended backend smoke tests (HS2-SFVWN5)

After staging the desktop resources, `npm run desktop:test` checks the staged bridge
and runtime using capability-verified synthetic debug server/CLI backends. It does
not open the operating-system credential store. `npm run desktop:test:native` is an
explicit, optional native integration test of the staged release backends; run it
only when native credential access is available. Production packaging retains
native credentials and never includes the synthetic backend.
