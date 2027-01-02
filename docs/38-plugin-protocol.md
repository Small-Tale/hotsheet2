# 38. Out-of-process plugin protocol

Status: **Decided (design)** — HS2-XE0ZVB, 2026-11-27. Implementation is tracked by the
`plugin-runtime` tickets listed in §38.14.

## 38.1 Why

Hot Sheet's plugins must be real plugins: loaded at runtime, with no recompile, and
written by people outside this repository (maintainer, 2026-11-27, HS2-FR0PAE).

- **What loads at runtime today:** manifest-only AI-tool plugins, which are data
  ([05](05-ai-tool-plugins.md) §5.11).
- **What is compiled into the host:**
  - tool-specific drives (Claude channel, Codex app-server) in `hotsheet-aitools`;
  - the GitHub, GitLab and Jira ticket sources in `hotsheet-extsync`;
  - the built-in notifiers in `hotsheet-notify`.
- **Existing subprocess plugins:** external notifiers and external claim backends.
  They use a one-shot protocol: one process per call, one JSON envelope on stdin,
  and the last JSON line on stdout. There is no handshake.
- **Deadline:** third-party ticket sources are expected around 2026-12-27.

This document defines one protocol for every code-bearing plugin. Rust has no stable
ABI, so a "loadable plugin" is a **separate executable** that the host starts and
speaks to over this protocol, never a `.dylib`.

## 38.2 Decisions at a glance

| Topic              | Decision                                                                                                                                                                                                                                          |
| ------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Contract language  | Protobuf (`crates/hotsheet-plugin-protocol/proto/hotsheet/plugin/v1/`) is the single source of truth. Generated Rust is checked in and byte-checked; `protoc` is vendored, never assumed.                                                         |
| Transports         | JSON-RPC 2.0 as newline-delimited JSON over stdio (always supported) and length-prefixed protobuf frames over stdio (negotiated, high-performance). Benchmark: [plugin-transport-benchmark-2026-11-27](plugin-transport-benchmark-2026-11-27.md). |
| gRPC               | Not a host transport. Revisit only for networked or remote plugins.                                                                                                                                                                               |
| Process model      | One long-lived process per plugin per host process, multiplexing connections. Requests may be in flight concurrently.                                                                                                                             |
| Capabilities       | `ticket_source` first; `ai_drive` and `notifier` next. Claim backends, remote-change and file viewers adopt it later.                                                                                                                             |
| Trust              | Directory digest, stored approval, and a re-check before every spawn, unified across all plugin kinds. No OS sandbox in v1.                                                                                                                       |
| WASM               | Dropped from scope; there is no pure-compute plugin need. Reopen with a concrete use.                                                                                                                                                             |
| Markdown/Git store | Stays in core (§38.12).                                                                                                                                                                                                                           |

## 38.3 Package layout and manifest

A plugin is a directory `${HOTSHEET_HOME:-~/.hotsheet2}/plugins/<id>/`. The id rule is
the existing one: `[a-z0-9][a-z0-9-]{0,63}`. First-party plugins ship in the
Hot Sheet install under `<install>/plugins/<id>/` and are loaded by the same loader.
Built-in ids win collisions, as they do today.

```toml
# manifest.toml
id = "github"
display_name = "GitHub Issues"
version = "1.0.0"
protocol = { min = 1, max = 1 }          # plugin protocol versions it speaks
capabilities = ["ticket_source"]

[executable]
program = "bin/hs-plugin-github"         # relative to the plugin directory
args = []
# Optional per-platform overrides, keyed by `<os>-<arch>` as Rust names them
# (std::env::consts: macos-aarch64, linux-x86_64, windows-x86_64):
[executable.targets]
"windows-x86_64" = "bin/hs-plugin-github.exe"

[[settings]]                              # typed, as in notifier/claim-backend manifests
key = "api_base"
label = "API base URL"
type = "string"
required = false

[[settings]]
key = "token"
label = "Access token"
type = "secret"                           # stored in the OS keychain; sent only in-protocol
required = true
```

- **Program resolution.** A relative `program` must exist inside the plugin directory
  and is never looked up on `PATH`. The executable bit is preserved on install.
- **Manifest-only AI-tool plugins are unchanged.** A manifest without
  `[executable]` stays a data plugin; `[executable]` plus `capabilities` makes it
  code-bearing.
- **Loader fix.** The loader must copy subdirectories and binary files on install;
  today `from_fs_dir` drops them.
- **Compatibility.** The legacy `notifiers/` and `claim-backends/` directories keep
  loading through their one-shot protocol for one release. Each load prints a
  deprecation warning that names this document.

## 38.4 Contract

- **Location.** The protobuf files live in
  `crates/hotsheet-plugin-protocol/proto/hotsheet/plugin/v1/`. Generated Rust (prost types
  plus pbjson canonical-JSON impls) is checked in under `src/gen/`; regenerate with
  `cargo run -p hotsheet-plugin-protocol --features regen --bin hotsheet-plugin-protocol-regen`,
  and `tests/regen.rs` fails when it is stale (HS2-XY0VTN). The files are:
  - `envelope.proto`: frames, handshake, errors, cancellation, logs;
  - `diagnostics.proto`: the `diagnostics` transport-check capability (§38.11);
  - `ticket_source.proto`;
  - `ai_drive.proto`;
  - `notifier.proto`;
  - `claim_backend.proto`: the `claim_backend` capability (§38.10.1);
  - `host.proto`: calls a plugin makes into the host.
- **Methods.** Each capability is a protobuf `service`, and each RPC is a method named
  `<capability>.<Method>`, for example `ticket_source.Get`. Streaming responses are
  server-streaming RPCs. Client-streaming RPCs are not used; uploads are chunked
  unary calls (§38.8).
- **Versioning.**
  - The protocol major version (`v1`) changes only for breaking changes.
  - Fields are added compatibly, following proto3 rules.
  - Optional methods are guarded by capability features declared in the handshake.
  - Unknown fields are ignored.
  - An unknown method returns `unsupported`.

## 38.5 Transports and framing

Both transports run over the plugin's **stdin/stdout**. These rules apply to both:

- stdout carries protocol data only.
- stderr is the plugin's log. The host captures it, rate-limits it, redacts secrets
  from it, and records it in `tracing` under the plugin id (HS2-C5XDRN):
  - Each line keeps its first 500 bytes; the rest of the line is read and discarded,
    never buffered.
  - Logging allows a burst of 100 lines, then 20 lines per second per process. The next
    logged line reports how many were dropped.
  - Redaction removes the secret values the host sent that process (Configure
    credentials and CompleteAuth input of 4 bytes or more) and credential shapes such as
    `Bearer …`, `token=…` and `password: …`. It applies before a line is logged, kept,
    or quoted. `$/log` messages are redacted the same way.
  - The last 20 redacted lines are quoted in errors about the process, such as a failed
    handshake or a crash. A secret the plugin obtains on its own is redacted only when
    it matches a credential shape.

### JSON-RPC 2.0 (always supported)

- **Framing.** One JSON object per line (`\n`), UTF-8, with no `Content-Length` headers.
  This matches the existing ACP, Codex and MCP code in the workspace.
- **Payloads.** `params` and `result` are the **canonical proto3 JSON mapping** of the
  request and response messages. `bytes` fields are base64, and 64-bit integers are
  strings.
- **Streams.** A streaming response is a sequence of notifications
  `{"method":"$/stream","params":{"id":<request id>,"item":{...}}}`, followed by
  the ordinary response that ends the stream.

### Protobuf frames (negotiated)

- **Framing.** Each frame is a 4-byte little-endian length followed by an encoded
  `Frame` message.
- **The `Frame` message.** It is a `oneof` of `Request{id, method, payload}`,
  `Response{id, payload | error}`, `StreamItem{id, payload}`, `Cancel{id}` and
  `Log{level, message}`. The payload is the encoded request or response message.
- **Size limits.** A frame may be at most 64 MiB. Larger data is chunked (§38.8).

### Handshake

The handshake is always JSON:

1. The host writes
   `{"jsonrpc":"2.0","id":0,"method":"$/hello","params":{"protocol_versions":[1],"transports":["protobuf","json"],"host":{"name":"hotsheet","version":"…"},"plugin_id":"github","data_dir":"…"}}`.
2. The plugin answers with
   `{"protocol_version":1,"transport":"protobuf","plugin":{"version":"1.0.0"},"capabilities":[{"name":"ticket_source","features":["notes","attachments","watch", …]}]}`.
3. If it chose `protobuf`, both sides switch to frames immediately after that line.
   A plugin that only speaks JSON simply picks `json`.

The host refuses the plugin, and reports the reason, if:

- there is no common protocol version;
- the declared capabilities differ from the manifest's;
- the handshake doesn't arrive within 10 seconds.

### Calls in both directions

- Either side may send requests. Plugin-to-host methods are defined in `host.proto`:
  - `host.StoreCredential`, used when a refreshed OAuth or app token must be written back;
  - `host.EmitChange`, used to push changes when a remote reports them;
  - `host.Progress`, for long operations.
- The generated callback contract exists. Host dispatch and connection-scoped credential
  storage remain part of HS2-5P32MR.
- Request ids are per-direction integers.
- Responses may arrive out of order, and the host keeps several requests in flight.

### Cancellation and deadlines

- Every request carries `deadline_ms` in its envelope metadata. The defaults are
  30 seconds for unary calls and none for streams.
- `$/cancel` (JSON) or `Cancel` (protobuf) asks the plugin to stop. The host stops
  waiting at the deadline either way.

### Errors

Errors carry one structured `PluginError{code, message, retry_after_seconds?, stale, capability}`.
The codes map onto the host's error types; for ticket sources, that is `ProviderError`:

| Code                | Meaning                                                                             | Host mapping                                |
| ------------------- | ----------------------------------------------------------------------------------- | ------------------------------------------- |
| `not_found`         | object does not exist                                                               | `NotFound`                                  |
| `unsupported`       | capability or method not implemented                                                | `Unsupported{capability}`                   |
| `authentication`    | credential missing, expired or refused                                              | `Authentication`                            |
| `conflict`          | stale concurrency token or competing write; `stale=true` replaces the magic strings | `Conflict`                                  |
| `not_in_trash`      | the source ticket is outside Trash, with its canonical status in `message`          | `Operation(NotInTrash(status))`             |
| `rate_limited`      | remote throttled; `retry_after_seconds` set                                         | `RateLimited`                               |
| `invalid_argument`  | bad input, including an unparseable native id                                       | `InvalidNativeId`/`Operation`               |
| `invalid_native_id` | recognized DeleteAttachment input field, with the value omitted                     | `InvalidNativeId` from the original request |
| `unavailable`       | remote or plugin temporarily unreachable (retryable)                                | transport-unavailable error (HS2-2YAM7F)    |
| `internal`          | plugin bug                                                                          | `Operation`                                 |

On the JSON transport the error is the JSON-RPC `error` object. Its `code` is
`-32000`, and `data` holds the `PluginError`.

## 38.6 Process lifecycle

- **Spawn.** The host spawns a plugin lazily, on first use, from the resolved
  executable:
  - the working directory is the plugin's data directory;
  - the environment is cleared except for an allowlist: `PATH`, `HOME`, `USER`,
    `LANG`/`LC_*`, `TMPDIR`, proxy variables, `SSL_CERT_*`, and the
    `HOTSHEET_PLUGIN_DATA_DIR` variable, plus the host-owned
    `HOTSHEET_PROVIDER_RATE_LIMIT_HOME` path used only by first-party GitHub cooldowns
    (HS2-4EHXXD);
  - a plugin that declares `notifier` also keeps the session variables speech and
    desktop notifiers need: `DISPLAY`, `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`,
    `XDG_RUNTIME_DIR`, `COMSPEC` and `PATHEXT` (`NOTIFIER_SESSION_ENV`, HS2-4JVJEV);
  - a coverage-instrumented host also preserves `LLVM_PROFILE_FILE` when set, so
    instrumented child profiles reach the test collector (HS2-FT4M8G);
  - on Windows the process is placed in a Job Object, and on Unix in its own
    process group.
- **One process per plugin per host process.** The CLI and server each run their own
  copy.
  - Every ticket-source call names its `connection_id`.
  - Connection settings and credentials are sent by `ticket_source.Configure` before
    first use, and again after a change or credential rotation.
  - Plugins keep their own state only in `HOTSHEET_PLUGIN_DATA_DIR`
    (`${HOTSHEET_HOME}/plugin-data/<id>/`) and must tolerate concurrent instances
    there, using file locks. The first-party GitHub adapter's host/token cooldown is
    machine-owned shared state at the explicit rate-limit home above, not plugin-owned state.
- **Idle exit.** A plugin with no in-flight work and no open stream for 10 minutes is
  shut down. The host checks idleness on events, not on a polling timer.
- **Shutdown.** Shutdown is ordered:
  1. the host sends `$/shutdown` (2-second grace);
  2. it closes stdin;
  3. it sends TERM;
  4. it sends KILL.
     This reuses `procio::stop_process`.
- **Crash isolation.**
  - When the process exits or the stream breaks, every in-flight call fails with
    `unavailable` and open streams end.
  - The next call respawns the plugin, with exponential backoff (1 s doubling to 60 s).
  - Five crashes within 10 minutes open a circuit: affected connections report
    `disabled` with the plugin's last stderr lines, until the user re-enables them or
    the plugin's digest changes.
- **Built (HS2-XY0VTN).** `hotsheet-plugin-host` implements this section and §38.7:
  `PluginHost::call`/`stream`, status and `wait_for_status`, `reset`, `stop`. Its tests
  drive the `hs-plugin-diagnostics` test plugin through every transition above.
- **One supervisor.** The `hotsheet-plugin-host` crate owns the supervisor (spawn,
  handshake, multiplexing, backoff and shutdown) for every capability. It replaces the
  duplicated notifier and claim-backend runners and the two near-identical JSON-RPC
  engines in `hotsheet-aitools`.

## 38.7 Trust, consent and secrets

- **Digest gate for every plugin kind.**
  - Approval stores `plugin_digest` (SHA-256 of the whole directory, from
    `hotsheet-ticketing/src/plugin_digest.rs`) in
    `${HOTSHEET_HOME}/plugins/approvals.json`.
  - The digest is re-checked before every spawn; a mismatch refuses to start.
  - Re-trust is explicit: `hotsheet-cli plugin trust <id>` or the REST equivalent.
  - Approval records exactly the digest consent showed (HS2-CVX05G). `plugin trust`
    approves the shown digest, as `POST /plugins/{id}/trust` does with its reviewed
    `digest`. `plugin install` refuses a source that no longer has the shown digest and
    checks the copy before it replaces an earlier install. Files changed while the
    prompt waits are refused with "changed after it was shown … nothing was trusted",
    and nothing is installed or trusted.
  - The host resolves the approved executable to an absolute path before
    changing the child's working directory and applying its environment
    (HS2-KCYTG1).
  - This extends to AI-tool plugins, which have no gate today.
- **Consent.** Before approval, consent shows:
  - the executable path and digest;
  - the capabilities;
  - the declared settings and secrets;
  - the provenance: first-party, third-party signed by an author key (with its
    fingerprint and expiry), or third-party (unsigned);
  - for a third-party package, a `signer:` line: new signer (consent pins it),
    matches the pinned key, changed from the pinned key, or refused and why
    (§38.7.2, HS2-A14SKY).
- **Packaged first-party ticket sources.** The server selects an executable only
  when its bytes match a machine approval. Discovering resources in the desktop
  app or standalone install does not grant consent (HS2-2RZVFF).
- **Signing.** Third-party packages may carry an author signature, verified at
  consent and pinned on first consent; unsigned packages stay allowed and are
  labelled (§38.7.2, HS2-A14SKY).
- **Secrets.** Secrets stay in the OS keychain (`KeyRegistry`/`SecretStore`).
  - They are sent only inside protocol messages: `Configure`, or a per-call credential
    field. Never in argv or the environment.
  - Plugins must not persist secrets. A plugin that refreshes a token returns it
    through `host.StoreCredential`.
  - Debug and log output redact secret fields.
- **No OS sandbox in v1.** A plugin runs with the user's privileges, like any program
  the user installs. The consent text says so. OS sandboxing (macOS sandbox profiles,
  Linux landlock/seccomp, Windows AppContainer) is a follow-up.

The authenticated host management API lists code-bearing packages and their
CLI-equivalent disclosure at `GET /plugins`, with a `signature` object per
package (§38.7.2). `POST /plugins/{id}/trust` takes the reviewed SHA-256
`digest` and returns a conflict if the bytes changed; its optional
`accept_new_signer: true` is the explicit re-consent to a changed signer.
`POST /plugins/{id}/verify` reports both-transport checks using isolated
credential-free probes, and `POST /plugins/{id}/reset-circuit` clears an open
circuit and its backoff. Each listed package also reports `attached`: one
entry per checkout-attached revision running on the server's supervisor, with
its pinned digest and process state. Reset-circuit also clears those
revisions, and no other package's (HS2-PGJQQY). The `code_plugins_changed` event carries no plugin or
configuration data. Local clients use the existing replay cursor and fetch
the current list on receipt. The login’s host-access grant is rechecked for
event delivery (HS2-2RZVFF).

## 38.7.1 Project-scoped packages (HS2-4V38T2)

A project may carry code-bearing packages under `<project>/.hotsheet2/plugins/<id>/`.
Such a package arrives with a clone, so it is a collaborator's code that the person never
installed.

- **Discovery.** `hotsheet_plugin_host::project::discover` reads only that directory. It
  never merges project packages into machine discovery.
- **Refusals.** Discovery refuses each of these and reports it with a reason:
  - the `.hotsheet2` or `plugins` directory is a symbolic link or not a directory;
  - a package directory is a symbolic link, or resolves outside the project;
  - the package holds any symbolic link, or its program resolves outside the package;
  - the manifest is malformed, or its id does not match the directory name;
  - the manifest is an AI-tool data plugin (no `[executable]`).
- **Precedence.** A project package can never shadow an existing id. Built-in AI-tool ids
  and first-party code ids (`github`, `gitlab`, `jira`, `ai-drive`, `notifiers`,
  `claim-backends`) win first. Ids installed under `${HOTSHEET_HOME}` win next, from
  `plugins/`, `notifiers/` and `claim-backends/`. A shadowing package is reported as
  `shadows …` and cannot be registered or trusted.
- **Consent.**
  - Approval is per machine, for one checkout, bound to the digest. It is stored in
    `${HOTSHEET_HOME}/plugins/project-approvals.json`, keyed by the canonical project
    directory and the id, and never in the repository.
  - A machine approval of the same id or bytes never satisfies it, and approving one
    checkout never trusts another.
  - The disclosure labels the package `project-provided`, names its directory, and says
    it is a collaborator's unsigned code that the person did not install.
  - Approval records exactly the reviewed digest (HS2-CVX05G).
- **Spawn.** `PluginHost::register_project(project, id)` registers under the key
  `project_plugin_key` and grants nothing.
  - Before every spawn, the host rechecks that the package holds only real files and that
    its digest matches the project approval. A collaborator's change therefore refuses to
    start until it is trusted again.
  - The package's data directory is
    `${HOTSHEET_HOME}/plugin-data/projects/<checkout-id>/<id>`.
- **Headless CLI.** `hotsheet-cli plugin list --project <dir>` lists project packages.
  The other commands take the same `--project <dir>` flag:
  - `plugin info <id>`;
  - `plugin trust <id> [--yes]`;
  - `plugin verify <id>`, which runs the same capability conformance over both transports;
  - `plugin untrust <id>`.
- **Not yet wired.** No runtime consumer loads a project package yet. Ticket sources,
  notifiers, claim backends and AI drives load none, pending the capability and
  consent-scope CHOICE on HS2-4V38T2 (follow-up HS2-4ZTPJP).

## 38.7.2 Author signatures (HS2-A14SKY)

Maintainer decision (2026-12-31): author keys, no registry; the signer is pinned on
first consent (trust on first use); unsigned packages are allowed and labelled; key
expiry plus local revocation. Scope: machine-installed code-bearing packages
(`${HOTSHEET_HOME}/plugins/<id>/`). Project-scoped packages (§38.7.1) are still labelled
unsigned and are not checked for a signature yet (HS2-A3ZKQ9).

- **Crypto.** Ed25519 through the workspace's existing `ring` 0.17 (docs/09 §9.18).
  Fingerprints are `ed25519:` plus the lowercase hex SHA-256 of the 32-byte public key.
- **Author keys.** `hotsheet-cli plugin key generate --out <file> [--expires <RFC 3339 |
YYYY-MM-DD>]` writes a `hotsheet-plugin-key/v1` JSON file: the PKCS#8 document, the
  public key and the optional expiry. It has owner-only permissions and an existing
  file is never overwritten. Hot Sheet never stores author keys and never puts them in
  the OS keychain. `hotsheet-cli plugin sign <dir> --key <file>` writes the signature
  and refuses an expired key.
- **Signature file.** `hotsheet-plugin.sig` at the package root, strict JSON (unknown
  fields are refused): `format` (`hotsheet-plugin-signature/v1`), `algorithm`
  (`ed25519`), `public_key` (base64), `plugin_id`, `plugin_version`, `signed_at` and the
  optional `key_expires_at` (RFC 3339), `files`, and `signature` (base64, 64 bytes).
  `files` lists every package file except the signature file itself as `{path, size,
sha256}`. Paths are relative and `/`-separated, with no empty, `.` or `..` component
  and no control character. The list is strictly ascending by path bytes, so a
  duplicate or out-of-order list is malformed. `manifest.toml` must be listed. Symbolic
  links are never signed.
- **Signed payload.** The canonical UTF-8 statement, one line each, in this order:
  - `format hotsheet-plugin-signature/v1`
  - `algorithm ed25519`
  - `public-key <base64>`
  - `plugin-id <id>`
  - `plugin-version <version>`
  - `signed-at <time>`
  - `key-expires-at <time | none>`
  - `files <count>`
  - then one `<sha256> <size> <path>` line per file, in list order.

  Each line ends in `\n`. The first line separates this statement from any other
  signed data.

- **Verification.**
  - The verifier parses the file and rebuilds the statement from the listed entries,
    then checks the Ed25519 signature.
  - It then compares the list with the package's files. Files are read once by
    `plugin_snapshot` (`hotsheet-ticketing/src/plugin_digest.rs`), which returns the
    approval digest and every file's own SHA-256 from the same read. The approved
    digest is therefore exactly the set of bytes whose signature was checked.
  - Each refusal is named: a malformed file; a signature that does not verify;
    `manifest.toml` changed; a file changed, added or removed; a signature for another
    plugin id or version; or an expired key (expired now, or expired before
    `signed_at`).
  - Verification writes nothing, so repeating it gives the same answer.
- **Pinning.** `approvals.json` keeps schema 1 with additive fields. An approvals file
  from before signing reads as unsigned approvals.
  - `pins` records the signer (fingerprint, public key, expiry) per plugin id. Pins
    survive `plugin remove`.
  - Each approval also records `signer`.
  - The first consent to a signed package pins its key.
  - A later package signed by another key, or no longer signed, is refused until the
    person re-consents explicitly: `--accept-new-signer` on `plugin install` and
    `plugin trust`, or `accept_new_signer: true` on `POST /plugins/{id}/trust`.
    Re-consent replaces the pin, or drops it for an unsigned package.
  - The expiry that applies to a pinned key is the earliest one it has declared to
    this machine, so re-signing cannot extend a key's life.
  - `plugin install` checks the signer of the staged copy before it replaces an
    earlier install, so a refused update leaves the installed package and its
    approval intact.
- **Revocation and expiry.** `hotsheet-cli plugin key revoke <fingerprint>` records the
  key in `revoked_keys`. It is idempotent and reports when the key was already revoked.
  `plugin key list [--json]` shows pins and revocations.
  - Consent, install and trust refuse a revoked or expired key. Re-consent cannot
    accept one.
  - Every spawn check (`TrustStore::check`) refuses one as well. When the digest
    matches, the signature file is the one consent verified, so the spawn check reads
    only the approval's recorded signer and does not hash the package twice.
  - A remote revocation list waits for a registry.
- **Headless parity.** `hotsheet-cli plugin verify-signature <dir> [--json]` reports
  the same review consent shows, and fails when consent would refuse. The JSON has
  `state`, `fingerprint`, `key_expires_at`, `signed_at`, `pinned`, `provenance`,
  `detail` and `refusal`. `plugin list` shows `signer`, `expired` or `revoked` in its
  trust column.
- **REST.** `GET /plugins` adds `signature` with the same fields: `state` (`unsigned`,
  `new_signer`, `pinned`, `signer_changed`, `invalid`, `expired`, `revoked` or
  `unavailable`), `fingerprint`, `key_expires_at`, `signed_at`, `pinned` and `detail`.
  `trust` gains `signer_refused` for approved bytes whose key is revoked or expired.
  Trust and verify refusals use these codes:

  | Refusal                | Status | Code                       |
  | ---------------------- | ------ | -------------------------- |
  | Changed signer         | 409    | `plugin_signer_changed`    |
  | Invalid signature      | 422    | `plugin_signature_invalid` |
  | Revoked or expired key | 403    | `plugin_signer_refused`    |

  No web client surface consumes these fields yet.

## 38.8 Capability: `ticket_source`

The IDL in
`crates/hotsheet-plugin-protocol/proto/hotsheet/plugin/v1/ticket_source.proto`
generates the same types and method descriptors for JSON-RPC and framed protobuf.
Rust hosts use `PluginHost::call_ticket_source` and `stream_ticket_source` with
those descriptors. For configured operations, `configure_ticket_source` returns a
`TicketSourceSession` tied to the process that acknowledged the connection's
configuration and rejects requests scoped to any other connection. A closed
process returns an unavailable error from that session.
The caller can configure a new process and resume a read or watch from its saved
cursor. The session does not replay writes. Replacing a connection's settings
or credentials requires retiring its process before creating the new session.
The host's `RuntimeTicketProvider` implements core provider reads and mutations
against that session, including note edits, advisory claims and chunked attachment
transfers. It resolves connection scope before returning provider data and translates
stale writes and unsupported operations into the existing provider errors. The
registry still uses its legacy provider constructors pending HS2-5P32MR integration.
Group batching and atomic Not Working reports remain unavailable through this adapter.

The [ticket-source plugin kit](../crates/hotsheet-ticket-source-sdk/README.md)
provides typed Rust dispatch, a synthetic example and the reserved account-free
fixture for installed `plugin verify` (HS2-0M14YS). The same generated contract
is available to plugins using either stdio transport.

A plugin returns provider-owned ticket fields. The host derives qualified ids,
pending local writes, standing project guidance and other project-local overlay
data. Patch fields with set and clear states use a typed change object: omission
keeps the field, `set` stores its value (including an empty string where valid)
and `clear` removes it. Watch and page cursors and concurrency tokens are opaque.
The webhook request preserves the exact body and repeated header values for
provider verification. Decode errors for these typed payloads omit input values.

Milestones and due dates (HS2-F8SSG1, [38 Milestones](38-milestones.md)) follow the
same rules. Tickets, create drafts and update patches carry an optional milestone id
and a `YYYY-MM-DD` `due_on`. The query filters carry `milestone_ids`, `has_milestone`,
`due_before` and `due_milestone_ids`; an absent `milestone_ids` leaves milestones
unfiltered, while a present empty list matches nothing. A source advertises the
`milestones` and `due_dates` features to accept these writes. The host refuses such a
write to a package without the feature before any request, because an older package
would ignore the unknown protobuf fields. The first-party GitHub, GitLab and Jira
packages advertise neither, matching the built-in providers. `Summary` also reports
`remote_active`, the active tickets whose live claim is held on another host.

Configuration replaces in-memory settings and resolved credentials for one
connection. For a watch, send the last applied event's opaque cursor after a
disconnect. Attachment chunks carry their byte offsets. Both streams end with
an empty reply on success or a structured error on failure.

Providers advertising `query_stream` in `Describe` can answer `QueryStream`.
It applies the same filters and limit as `Query`, emits one `TicketSourceTicket`
per frame in result order, and finishes with `Empty`. `Query` remains available
for callers and plugins using the unary contract. The standalone HTTP list uses
the native provider when the approved package lacks streamed query support.

Providers advertising `query_after` can serve bounded checkout pages through
`QueryAfter`. The host passes the shared ordering key, opaque provider resume
value, and row limit. It rejects an oversized reply, then merges accepted rows
with the other checkout sources. Packages without this feature keep the native
checkout read path. With a Jira outbox the host supplies the pending projection
on top of a package that declares write-behind. Packages without that capability
use the native provider for the underlying read.

The standalone GitHub, GitLab and Jira Create route selects an approved
package when its description advertises `create`. The host prepares the
validated draft and mutation context. Older packages use the native create
path. The route returns a dispatched runtime error directly, including a
Jira detail readback error after Jira accepted the creation.

The standalone and checkout Close routes select an approved package that
advertises `close`. The host resolves duplicate references and applies the
normal AI completion rules before the mutation. A package without Close uses
the native route. Errors from a dispatched close return to the caller directly.

Qualified duplicate targets use `ResolveNativeId` on an approved package
advertising `resolve_native_id` (HS2-42343N). The provider reads the supplied
spelling and returns the canonical reference in that connection. The host
checks the connection and requires GitHub or GitLab issue numbers to match
after parsing, so `0042` can resolve to `42` in the same repository. Jira can
return its canonical issue key for a provider-recognized alias. Without the
feature, the host selects the native read before dispatch. Missing, invalid
and unrelated targets are refused before the duplicate write. Ordinary
`Get` and mutation replies retain exact identity validation.

Standalone and checkout ticket details use `GetResolved` on approved packages
advertising `get_resolved` (HS2-9MMH5N). It returns the full ticket under its
canonical native ID in the requested connection. The host applies the same
numeric identity checks as duplicate-target resolution and accepts canonical
Jira keys supplied by the configured provider. Checkout probing retains the
typed invalid-ID and missing-ticket behavior. Older packages use the native
detail path. The host applies queued Jira edits to the canonical issue returned
by a successful read. When the provider is unavailable, a pending issue can
still be read by its canonical key using the durable base snapshot.

Packages advertising `update_timing` in `Describe` can accept the same request
through `UpdateTimed`. A successful response includes the qualified ticket and
the provider's read, token check, write, acknowledgement, and queue durations in
nanoseconds. The host converts them to the existing HTTP `Server-Timing` phases
and measures total time itself. `Update` keeps its original reply. Older packages
use native routing for normal HTTP field edits when timing is unavailable.
For a compound field update and note append, the host requires
`compound_note_append` alongside `update_timing` and `notes`. It dispatches `UpdateTimed` followed by
`AddNote`. Both calls use the same qualified provider and preserve native
mutation order. The fixed invalid-feedback-target diagnostic is safe to
return to the HTTP caller. Other provider conflict details remain redacted.

The provider-scoped assignment route selects an approved package advertising
`assignment` and dispatches `Assign`. The native fallback applies when a
package lacks the capability. Unsupported provider operations surface directly.
An approved package can advertise `assign_current_user` in `Describe` for the
separate `AssignCurrentUser` method. The feature can be present even when
arbitrary `Assign` is unavailable. Older packages use native routing.

An approved package advertising `restore` in `Describe` receives the
provider-scoped and checkout-scoped Restore requests. The host keeps the
checkout qualification and decodes the typed wrong-state refusal. Older
packages use the native route.

An approved first-party package advertising `purge_trashed` and `query_stream`
receives manual checkout Empty Trash work. The host lists Deleted tickets
through its qualified provider and calls `PurgeTrashed` for each match. The
provider verifies Trash membership before any deletion. The host preserves
the retained reason and stops that source after a rate limit. It selects
native fallback before issuing any deletion to a package missing either
feature. The startup and periodic retention sweeps use the same selection.
The host considers linked, enabled sources and applies the longest retention
period from their registered checkouts.

A first-party package can advertise `attachment_read` with its attachment
capability. Checkout downloads read metadata and use `GetAttachment` against
the same qualified source for a visible attachment. The original selector
distinguishes original bytes from the provider's current rendition. The host
validates contiguous chunks up to one MiB and serves the existing HTTP Range
response. Packages without the feature use the native route before any
attachment bytes are requested.

A separate `attachment_upload` feature selects the staged checkout write.
The host validates filename and evidence metadata before opening the qualified
provider. `BeginAttachmentUpload`, contiguous one-MiB-or-smaller chunks and
`CommitAttachmentUpload` run through one configured session. The provider
uploads only a complete stage. The checkout route selects the native fallback
before starting an upload when an older package lacks the feature. Errors
after dispatch return through the selected route.

The standalone attachment copy route selects each connection independently
(HS2-ZGKCGK). The source package needs `get_resolved` and `attachment_read`.
The destination package needs `resolve_native_id` and `attachment_upload`.
The host uses the verified canonical references on the same configured providers
for reading and staging. It refuses cropped input before streaming bytes or
staging a write and creates the copied file without the source batch, actor,
or evidence purpose. Each older package can fall back to its native provider
before dispatch.

Hosted ticket copy and move choose an approved source and destination while the
operation lock is held (HS2-W5ZBNH). The source package provides resolved detail
and attachment reads where the connection supports attachments. A move also uses
the connection's existing retirement operation, including Jira's label-only
Trash. The destination package provides create and staged attachment uploads
where applicable. The host uses the canonical source ID for these provider
operations and preserves the source spelling supplied in the original transfer
provenance. An older package without the required capabilities falls back to the
native route before dispatch. A failed retirement returns the destination so the
caller can retry with the same operation ID.

Packages with `attachment_delete` can advertise `attachment_delete_ids` for
checkout deletion. `DeleteAttachment` reports `invalid_native_id` with only
the affected `native_id` or `attachment_id` field when validation fails. The
host constructs the public error from the original caller input. The native
provider remains the fallback before deletion for packages without that
feature. Missing or hidden attachments keep the existing not-found response.

Packages with `attachment_crop` can advertise `attachment_markup` for
checkout markup writes. `SetAttachmentMarkup` sends the expected attachment
revision, the replacement annotation batch, and the optional crop. The
provider checks the current revision and returns the qualified ticket with
the resulting attachment revision. Fixed revision and validation diagnostics
cross the process boundary. The native provider handles older packages
before any write. A conflict or failure after dispatch returns to the caller.

A machine-installed third-party connection records the approved package digest
and uses a linked checkout for read admission (HS2-WTHN4K). The host validates the
package and settings before resolving credential references. It confirms the link
and enabled record around the read. See
[Machine-installed ticket sources](16-external-sync-interface.md#machine-installed-ticket-sources-hs2-wthn4k)
for the headless lifecycle.

For the first-party sources, the host projects only the provider's endpoint and
identity settings and supported GitHub attachment settings into `Configure`.
Setting values are JSON-encoded strings. The resolved token uses the `credential`
secret field. Saved key references and webhook settings stay in the host.

This mirrors `TicketProvider` (`crates/hotsheet-ticketing/src/provider.rs`), so the
host-side adapter is a thin `TicketProvider` implementation that forwards each call.
Provider-neutral machinery stays in the host:

- routing by `(connection_id, native_id)`;
- the registry and copy/move with provenance;
- the outbox and write-behind;
- the overlay and change events;
- credentials.

| Method                                                                                                                                                                                                     | Mirrors                            | Notes                                                                                              |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------- | -------------------------------------------------------------------------------------------------- |
| `Configure{connection, settings, credential}`                                                                                                                                                              | `live_provider(connection, token)` | Idempotent; re-sent on change                                                                      |
| `Describe{connection_id}` → descriptor                                                                                                                                                                     | `descriptor()`                     | Capabilities and `query_fields`; replaces per-kind host matches                                    |
| `ParseNativeId{connection_id, input}`                                                                                                                                                                      | `extsync::native_id`               | Accepts URLs and short forms                                                                       |
| `Query`, `QueryPage{cursor, limit}`, `QueryAfter{after, resume, limit}`, `Summary`                                                                                                                         | same                               | `QueryAfter` keeps the shared checkout order                                                       |
| `Get`, `Create{ctx, draft}`, `Update{native_id, now, patch}`, `Close`, `Assign`                                                                                                                            | same                               | `ctx.generated_id` is the idempotency key; `patch.expected_token` drives `conflict`                |
| `AddNote`, `EditNote`, `DeleteNote` (with metadata)                                                                                                                                                        | same                               | Note-trailer encoding stays a shared helper in the SDK                                             |
| `ClaimNext`, `Release`, `Renew`, `AdvisoryClaims`, `AppendAdvisoryClaimEvent`                                                                                                                              | same                               | Feature-gated                                                                                      |
| `GetAttachment{native_id, attachment_id, original}` → stream of `Chunk{offset, bytes}` (1 MiB)                                                                                                             | `attachment_bytes`                 | Streaming download                                                                                 |
| `BeginAttachmentUpload` → `upload_id`; `UploadChunk`; `CommitAttachmentUpload`                                                                                                                             | `add_attachment`                   | Chunked upload; 100 MiB cap preserved                                                              |
| `SetAttachmentMarkup`, `DeleteAttachment`, `Restore`, `PurgeTrashed`, `GroupDirectory`, `SetGroupOfMembers`, `AiFeedbackRecords`, `RateAiContent`, `ReportNotWorking`, `FindTransfer`, `AssignCurrentUser` | same                               | Feature-gated; default `unsupported`                                                               |
| `Watch{connection_id, cursor}` → stream of `ChangeEvent{native_id, kind, cursor}`                                                                                                                          | new (`watch` capability)           | Host resumes with the last cursor; replaces fixed host polling                                     |
| `HandleWebhook{connection_id, headers, body}` → changed ids                                                                                                                                                | `github_webhooks.rs` logic         | Host owns the HTTP endpoint `/webhooks/plugins/{connection_id}`; the plugin verifies the signature |
| `Connect` / `BeginAuth` / `CompleteAuth`                                                                                                                                                                   | connect and device flows           | Interactive and device sign-in steps return prompts the host renders, headless or in the client    |

- **Provider-kind branching moves into these methods.** Today the host has matches on
  the provider name outside `extsync`; HS2-5P32MR removes them by moving each behind a
  method above. The affected places are:
  - the GitHub endpoint registry;
  - webhook setup;
  - the connect commands;
  - `accounts.rs` host keys;
  - `native_id.rs`;
  - display names.
- **The client contract does not change.** The web client already reads
  `ProviderDescriptor` capabilities. HS2-Y8GQEW removes its remaining provider-name
  comparisons.

### Grouped and atomic writes (HS2-9953F3)

A source enables these methods by listing the feature in `Describe`. The host
refuses an unadvertised call with `unsupported` before it reaches the plugin.
GitHub, GitLab and Jira do not advertise them; HS2-PQ4A2C owns their native
group mapping. `atomic_batch` is never advertised because no method batches
arbitrary writes.

- **`groups`.** `GroupDirectory` lists every grouped ticket of the connection
  with its stored group value and whether it is outside Trash (`live`). Native
  ids keep the provider's spelling (`42`, `PROJ-7`) and appear once.
  `SetGroupOfMembers` receives that directory, the value key to move and the
  new value; omitting `to` ungroups. The plugin rewrites every matching member
  as one mutation or none. It replies with each rewritten ticket and the number
  of live members matched. The host refuses a reply that names a ticket on
  another connection, a ticket outside the group, a ticket twice, or a group
  other than `to`. A connection has no project registry, so groups are named
  by id. The server's `/providers/{connection}/groups` routes and
  `hotsheet-cli provider-groups` share one workflow.
- **`not_working_report`.** The host stages each evidence file with
  `BeginAttachmentUpload` and `UploadChunk`, then sends one `ReportNotWorking`
  that names the staged uploads. All calls go to the same process generation.
  The plugin commits the note, evidence and reopening together or not at all.
  It never commits staged evidence through `CommitAttachmentUpload`. Staged
  uploads belong to the process. A restart discards them, and a report that
  names a missing upload fails. A failed report leaves the ticket unchanged.
  The caller generates the note and evidence ids. When a retried report carries
  a note id that is already applied, the plugin answers with the current ticket
  and does not apply the report again.

## 38.9 Capability: `ai_drive`

This mirrors `Drive`/`TurnHandle` (`crates/hotsheet-aitools/src/drive.rs`):

| Method                                                                  | Notes                                                          |
| ----------------------------------------------------------------------- | -------------------------------------------------------------- |
| `Info`, `ModelCatalog`                                                  |                                                                |
| `Run{target, content, cwd, model, effort, env}` → stream of `TurnEvent` | `Output`, `PermissionAsked`, `Usage`, `NativeActivity`, `Done` |
| `AnswerPermission{connection_id, request_id, decision}`                 | The host keeps the shared permission bridge and vault          |
| `Interrupt{turn_id}`                                                    |                                                                |

- **The host keeps:** PTYs and terminals, the permission bridge, metrics storage,
  sessions and jobs.
- **The plugin owns** the tool-specific client: the Claude stream-json channel, the
  Codex app-server protocol, and the readers of the tool's transcript, rollout and status
  line. The host keeps the file watchers that wake those readers (HS2-K6GW4E).
- **ACP and the generic spawn drive** are standard protocol shapes and stay as host
  transports that manifest-only plugins select. The per-piece decision and its reasoning
  are in [05](05-ai-tool-plugins.md) §5.5 (HS2-8Q4K4S).
- **Built (HS2-8Q4K4S, stage 1).** `ai_drive.proto` defines these methods:
  - **`Info{drive}`** returns `{transport, supports_interrupt}`.
  - **`Run`** streams `started`, then the turn's events, then exactly one `finished`
    item (`{done, session_id, session_cost_usd}`) or `failed` item. `failed` carries a
    typed launch failure and whether the connection was registered.
  - **`Interrupt{connection_id}`** requests a Stop while the stream continues.
    Cancelling `Run` abandons the turn and interrupts it.
  - **Inputs.** The AI-tool manifest's `[drive]` declaration travels as data in each
    request, together with the launch inputs and the environment a host-launched tool
    would inherit. `AiDriveRunRequest` and `AiDriveEnv` never print values in debug
    output.
  - **Plugin side.** `hs-ai-drive` serves the built-in transports. Since HS2-45SNE9 it is
    built from the first-party crate `hotsheet-ai-drive`, together with the Claude and
    Codex drive code.
  - **Host side.** `hotsheet_aitools::ai_drive_plugin::run_plugin_trigger` drives it.
    Conformance against `hs-fake-agent` (spawn and scripted Claude stream-json) runs
    over both transports in `crates/hotsheet-ai-drive/tests/ai_drive_plugin.rs`.
  - **Route activation (HS2-FDNC72).** The first-party package `ai-drive` ships beside
    the ticket sources: `share/hotsheet2/ai-drives/ai-drive/` in a headless prefix and
    `ai-drives/ai-drive/` among the desktop resources. Discovery grants no consent.
    `claude-channel` turns of the CLI (`trigger`, `work`) and of the server's driven
    turns route through it only while its bytes match a machine approval. Every other
    turn, and a package that is missing or changed, keeps the native drive; the details
    are in [05](05-ai-tool-plugins.md) §5.5. `plugin verify` runs an `ai_drive`
    conformance check that needs no account: `Info` must describe the spawn and
    claude-channel declarations, and a turn whose tool does not exist must stream
    exactly one launch failure (kind `launch`, I/O kind `NotFound`, nothing registered).
  - **Approvals (HS2-MP8ZRQ).** `Run` carries `permission_bridge` (the host has one),
    `permission_timeout_ms` and the host's `machine_home`. The plugin streams
    `permission_request{request_id, tool, action, agent}` for each approval its tool
    raises. It streams `permission_withdrawn{request_id}` when the tool stops waiting.
    A request can come before `started`. The host decides with its shared bridge,
    scoped to its own project and connection, and answers with
    `AnswerPermission{connection_id, request_id, decision}`. `decision` is `allow` or
    `deny`, and anything else denies. The reply's `found` is false once the plugin
    withdrew the request or the turn ended. Codex `app-server` turns route through the
    package from this stage, and ACP keeps the native drive. The details are in
    [05](05-ai-tool-plugins.md) §5.5.
  - **Usage and transcript readers (HS2-K6GW4E).** Five unary methods read a tool's own
    session files for the host's usage follows. Each call is stateless: the host sends
    its cursor, and for a rollout its reader state, and gets typed results back.
    - `ReadClaudeTranscript{path, offset, sidechain}` returns the assistant usage rows
      and main-chain user rows after `offset`. Each assistant row carries its counters,
      the zero-default pricing counters and the strict cache categories, with no
      content. The reply also carries the next cursor and whether the file restarted.
    - `ListClaudeSubagents{transcript}` returns the session's background subagent
      transcripts.
    - `ReadCodexRollout{path, session, live_after_unix_nanos, offset, state}` returns
      the typed rollout signals and the next cursor and state. The signals are a halt
      with its error type, a resume, response usage, a context reading, an asked
      question, user input and activity.
    - `ReadCodexThreadLinks{paths}` returns, for each path in order, whether its first
      record is complete, the thread id it names (when the file is that thread's rollout)
      and the `parent_thread_id` of a subagent's rollout (HS2-R3Y8Z7). It reads nothing
      past the first record.
    - `ParseClaudeStatusLine{input, observed_at_ms}` returns the host's typed limit and
      context report as JSON, or nothing.

    A file error comes back as `{io_kind, message}`. `AiDriveStatusLine` never prints its
    input in debug output. The host keeps the file watchers, pricing, metrics storage
    and attribution. The details are in [05](05-ai-tool-plugins.md) §5.5.

## 38.10 Capability: `notifier`

- **Methods.** `notifier.proto` defines two (HS2-MSZSQ8):
  - `Describe` returns the notifiers a package serves. Each has an id, capabilities and
    typed settings ([32](32-notifier-plugins.md) §32.3). These come from the plugin, not
    the manifest.
  - `Deliver{notifier_id, channel_id, settings, message}` returns `{message_id?}` or a
    typed `failure{message, retryable}`. A refused delivery is a reply, not a
    `PluginError`. Settings are JSON-encoded values with secrets resolved, and `message`
    is the host-rendered message.
- **Secrets.** The host sends a delivery with `PluginHost::call_with_secrets`, so the
  secret-typed setting values are redacted from that process's log (§38.5).
- **Built-ins move.** The first-party `hs-notifier` executable serves every built-in
  notifier with the in-process code. Rendering, rules, the dispatcher and the delivery
  log stay in the host. The per-piece decision, its reasoning and the stages are in
  [32](32-notifier-plugins.md) §32.6.1.
- **Built (stage 1).** Conformance over both transports compares the plugin path with
  in-process delivery in `crates/hotsheet-notifiers/tests/notifier_plugin.rs`.
- **Route activation (HS2-4JVJEV).** `hs-notifier` ships as the first-party package
  `notifiers`:
  - `share/hotsheet2/notifiers/notifiers/` in a headless prefix;
  - `notifiers/notifiers/` among the desktop resources.

  Discovery grants no consent. The built-ins deliver through the package only while its
  bytes match a machine approval and it describes the notifier. A package that is
  missing, changed or not answering keeps the in-process notifier.
  [32](32-notifier-plugins.md) §32.6.1 has the details. `plugin verify` runs an
  account-free `notifier` check:
  - `Describe` lists at least one notifier, each with an id, a name and a format;
  - a `Deliver` to an unserved notifier is refused (`not_found`, or a non-retryable
    failure), so nothing is sent.

- **Host boundary (HS2-PT5ZYX).** The built-in clients, `hs-notifier` and the
  `notifiers` manifest live in the first-party crate `hotsheet-notifiers`. Its
  `install()` registers them with `hotsheet-notify`'s generic built-in registry, which
  keeps the native fallback. The HS2-WXBD02 policy
  `crates/hotsheet-notify/tests/host_boundary.rs` keeps the notify host free of provider
  crates and modules. It exempts the Ably and GitHub remote-change adapters by name
  until a remote-change capability exists (§38.2, HS2-XRF6N7).
- **Third-party packages (HS2-V9TA0W).** A code-bearing package in
  `${HOTSHEET_HOME}/plugins/<id>/` that declares `notifier` loads into the notifier
  registry, headless and in the server, only while its bytes match the machine approval.
  It is registered pinned to the approved digest under its own key,
  `installed-notifier:<id>@<digest>` (`PluginHost::register_installed_package`,
  `installed_package_key`), apart from packaged, management and ticket-source
  registrations of the same id. Every delivery re-checks the approval first. The package
  approval replaces the legacy per-channel `plugin_digest` approval for its channels.
  Built-ins win id collisions, and a package wins over a legacy directory of the same id.
  Loading a legacy `notifiers/<dir>/` warns once per directory per process (§38.3). The
  author upgrade path and the `hs-example-notifier` sample are in
  [32](32-notifier-plugins.md) §32.6.2.

## 38.10.1 Capability: `claim_backend`

A claim backend plugin is a resource-claim backend ([36](36-resource-claims.md) §36.16).
The plugin owns atomic acquire, the fencing counter and the backend clock. The host keeps
everything a plugin must never see, and every rule:

- it mints the renewal token and sends only its SHA-256 digest;
- it holds the metadata key;
- it validates every claim it is sent;
- it withdraws an unanswered or refused grant (HS2-Q9HWQC);
- it runs the provisional offline fallback (HS2-NYXQ3Y);
- it re-checks the plugin's approval before each call.

- **Methods (HS2-DRMG92).** `claim_backend.proto` defines eight:
  - `Acquire`, `Renew` and `Release` reply with a claim;
  - `Get` replies with the live claim, or none;
  - `List` covers one namespace;
  - `Namespaces` lists every namespace the backend keeps state for;
  - `VerifyFencing`;
  - `Wait`, a server-streaming call. It may stream `parked` once the plugin's push signal
    is registered, and it ends with exactly one `outcome` (`free`, or the `holder`). The
    host ends an abandoned wait with `$/cancel`, and the plugin stops waiting.

  Every request carries a `ClaimBackendContext`:
  - the backend id and the configuration id;
  - the resolved settings, secrets included. The host sends them with
    `call_with_secrets` or `stream_with_secrets`, so the secret values are redacted from
    the plugin's log, and the context's debug output names only setting keys.

- **Refusals are replies.** A refused operation is a reply with `failure{code, message,
holder?}`, using the §36.16 codes. A protocol error is never a refusal, because it means
  no answer was read: a crash, a deadline or a broken stream. The host then treats the
  operation as possibly applied, as it does for a one-shot run with no result line.
- **Built (stage 1).** The first-party `hs-claim-backend` executable (`hotsheet-claim-backends`
  since HS2-4B8S1X)
  serves v1 `claim-backends/<id>/` directories over this capability. It is a bridge: each
  request's `legacy` field names the approved v1 command, and the bridge runs it once with
  the same one-shot exchange code the host runs in process. The v1 plugin therefore reads
  the identical envelope.
  - **Host side.** `external::supervised_backend_with` builds the same `ExternalBackend`
    over a `PluginHost` exchange instead of the in-process runner. Only the transport
    differs; every host rule above is shared.
  - **Conformance.** `crates/hotsheet-claim-backends/tests/external_plugin/plugin_route.rs`
    runs the bridge under the real supervisor over JSON-RPC and protobuf. It checks:
    - the §36.16 conformance suite;
    - byte-equal v1 envelopes and equal answers against the in-process path;
    - one blocking `wait` invocation woken by a release;
    - a cancelled wait stopping the v1 process through `$/cancel`;
    - refused and unanswered grants withdrawn;
    - a v1 timeout reported by the bridge;
    - a killed bridge failing closed, then respawning, with earlier claims still renewing;
    - an edited v1 directory refused without running;
    - secrets only on the v1 plugin's stdin;
    - provisional promotion.
- **Route activation (HS2-EPAEFN).** `hs-claim-backend` ships as the first-party package
  `claim-backends` (`crates/hotsheet-claim-backends/bundled/claim-backends/manifest.toml`,
  `.exe` targets for both Windows architectures):
  - `share/hotsheet2/claim-backends/claim-backends/` in a headless prefix and under
    `runtime/` in the release archive;
  - `Resources/claim-backends/claim-backends/` in the desktop app, signed on macOS; the
    bridge passes `HOTSHEET_DESKTOP_CLAIM_BACKENDS` to the server.

  Discovery grants no consent. Approve it with `hotsheet-cli plugin install
<prefix>/share/hotsheet2/claim-backends/claim-backends --yes` or the server's
  `POST /plugins/claim-backends/trust`. `external::backend_for`, which every CLI, MCP and
  server claim path reaches through `config::backend_for`, admits each operation before
  sending it: the package's manifest and executable are in place, its bytes match the
  approval and the bridge completes its handshake. Otherwise the v1 command runs in
  process. Nothing is sent before admission, so a fallback never runs an operation twice;
  a bridge that dies after admission is an operation with no answer (fail closed,
  withdrawal), as above. A crashing bridge's restart backoff therefore sends the next
  operations in process.
  - **Supervisors.** A CLI or MCP backend owns a supervisor for the package beside its
    executable, stopped when the backend drops. The server registers the package on its
    lifetime supervisor, lists it in `GET /plugins`, and installs it as the route of every
    backend built for its machine home (`external::install_lifetime_route`, held weakly).
  - **v1 environment (decision, CHOICE on HS2-EPAEFN).** A v1 command under the bridge
    reads the host's environment exactly as it does in process: the packaged
    `claim-backends` bridge alone (id `claim-backends`, capability `claim_backend` only)
    inherits the host's whole environment (`inherits_host_environment`) instead of the
    allowlist, and it removes the three variables the supervisor sets for itself
    (`HOTSHEET_PLUGIN_ID`, `HOTSHEET_PLUGIN_DATA_DIR`,
    `HOTSHEET_PROVIDER_RATE_LIMIT_HOME`) before a v1 run. Its working directory is the
    bridge's data directory rather than the caller's. Third-party `claim_backend` packages
    keep the allowlist.
  - **v1 run trees (Unix).** The bridge starts a watchdog, itself with
    `--hotsheet-watch-v1-runs`, in a process group of its own and joined by a lifeline
    pipe. Each v1 run's group is registered before its output is read and removed before
    its leader is reaped. When the lifeline closes (the bridge exited or was killed) the
    watchdog kills every group still registered; when its input closes the bridge ends
    them itself. A bridge that cannot start its watchdog refuses to serve, so the
    operation runs in process. Windows already ends the trees through their kill-on-close
    job objects.
  - **`plugin verify`.** An account-free `claim_backend` check over both transports:
    `Acquire`, `Get`, `Namespaces`, `VerifyFencing` and a `Wait` without a configuration
    context are refused with `invalid_argument` (never a claim or an outcome), and the
    plugin is still running afterwards.
  - **v1 deprecation.** Loading a `claim-backends/<id>/` directory logs one warning per
    directory per process naming this document (§38.3); the CLI shows it on stderr.

- **Host boundary (HS2-4B8S1X).** The host crate `hotsheet-resource-claims` starts no
  claim-backend process. Everything that does lives in the first-party crate
  `crates/hotsheet-claim-backends`:
  - the v1 runner (`runner.rs`: one process tree per run, `LiveRunner` and the bridge's
    `BridgeRunner`);
  - the Unix watchdog (`run_guard.rs`);
  - the `hs-claim-backend` executable;
  - `bundled/claim-backends/manifest.toml`.

  The host keeps the envelope encoding (`one_shot`), `LegacyBridge` with an injected
  runner, every host rule and the route. The in-process fallback above is unchanged: the
  CLI, server and MCP entry points call `hotsheet_claim_backends::install()`, which
  registers `LiveRunner` with `external::install_native_runner`. A program that installs
  none fails each in-process run to start (no answer, nothing ran).
  `crates/hotsheet-resource-claims/tests/host_boundary.rs` pins all of this:
  - the host reaches no plugin crate and links `hotsheet-process-journal` only through the
    supervisor;
  - only the CLI, server and MCP link the plugin crate, each calling `install()`;
  - the host has no binary or bundled manifest, and its production code names no
    process-spawning API.

- **Third-party packages (HS2-SC7B2V).** A code-bearing package in
  `${HOTSHEET_HOME}/plugins/<id>/` that declares `claim_backend` can be the backend itself,
  with no v1 command.
  - **`Describe`.** `claim_backend.Describe(Empty)` returns what a v1 manifest declared:
    - a display name and description;
    - `guarantee` (`exclusive_with_fencing` or `advisory_only`);
    - `wait` (`none` or `blocking`);
    - optional `max_metadata_entries`, `max_metadata_bytes` and `max_lease_seconds`;
    - typed `settings` (`string`, `secret` or `choice`, with `required`, `choices` and
      `default`; a secret takes no default).

    Hot Sheet's own bounds cap the plugin's, and a description that breaks the v1
    manifest rules is refused. The packaged bridge answers `unsupported`.

  - **Selection.** An `external` configuration names the package explicitly:
    `hotsheet-cli resource backend add <name> --kind external --setting package=<id>`. A
    configuration takes `plugin=<id>` (a v1 directory) or `package=<id>`, never both.
    Hot Sheet never infers a package from a v1 directory of the same id, because moving
    one configuration between two implementations would split its claim state. To
    upgrade, add a new configuration and rebind its namespaces and sources.
  - **Trust and consent.** Adding the configuration never approves the package. It
    requires the machine approval that `hotsheet-cli plugin install`, `plugin trust` or
    `POST /plugins/{id}/trust` recorded after the disclosure above, and refuses with
    `plugin_not_approved` otherwise. The package must sit at its canonical
    `plugins/<id>` path, hold real files only and name a program inside the package.
    The id `claim-backends` and the built-in kinds are reserved. The package is
    registered pinned to the approved digest under `installed-claim_backend:<id>@<digest>`
    (`PluginHost::register_installed_package`, HS2-V9TA0W), apart from the packaged
    bridge. Every operation re-checks the approval first: a changed or revoked package
    stops and never receives the operation. Only an unanswered operation is withdrawn,
    as before.
  - **Host rules.** Every operation runs through the same `ExternalBackend` as a v1
    directory, over the supervisor with no `legacy` command. Token digests, the metadata
    key, claim validation, withdrawal and the provisional fallback are therefore
    unchanged. Settings and secrets resolve as for a v1 plugin: secrets come from the OS
    credential store (`resource backend secret`) and are redacted from the plugin log.
    A third-party package keeps the §38.6 environment allowlist.
  - **Supervisors.** The server runs the package on its lifetime supervisor, retires a
    superseded revision when the approval moves, and clears it with `reset-circuit`.
    CLI and MCP backends own a supervisor that stops when the backend drops. Concurrent
    processes must keep acquire atomic through the backend's own storage.
  - **Example.** `hs-example-claim-backend` with `example/claim-backend/manifest.toml` in
    the plugin kit (`crates/hotsheet-ticket-source-sdk`, README "Claim-backend sample").
    It keeps claims in a locked file in its data directory.
  - **Tests.**
    - `crates/hotsheet-resource-claims/tests/installed_package.rs` runs the docs/36 §36.16
      conformance suite against the sample over JSON-RPC and protobuf. It also covers an
      unapproved package, a change before the build and between operations, revocation,
      a missing executable, a misplaced id, a symbolic link, reserved ids, `plugin` plus
      `package`, and atomic acquire across two supervisors.
    - `src/external/package.rs` unit tests cover malformed descriptions.
    - `crates/hotsheet-cli/tests/plugin_code_bearing/installed_claim_backends.rs` covers
      the headless lifecycle across CLI processes, including redaction.
    - `crates/hotsheet-server/tests/claim_backend_route.rs` covers the lifetime
      supervisor.

- **Remaining.**
  - Removing the v1 `claim-backends/` directories and the in-process fallback after the
    one-release deprecation window (§38.3): HS2-2KPKRD.

## 38.11 Conformance and SDK

- **Conformance suite.**
  - Each capability has a suite in a `hotsheet-plugin-conformance` crate, modelled on
    `hotsheet-resource-claims`'s `conformance::run`.
  - It runs against any installed plugin over **both** transports, so a plugin
    declaring protobuf must also pass on JSON when asked.
  - `hotsheet-cli plugin verify <id>` runs it, along with the structural checks.
  - The first-party GitHub, GitLab and Jira plugins must pass it in CI against fakes.
- **SDK.**
  - `hotsheet-plugin-sdk`, a Rust crate, provides the handshake, both transports,
    dispatch to a typed service trait, the stream helpers and the note-trailer helper.
  - Authors in other languages generate message types from the `.proto` files; the
    JSON transport needs no generated code at all.
  - HS2-0M14YS publishes the author guide and an example plugin.

## 38.12 What stays in core

The **Markdown/Git ticket store** stays in core. It is Hot Sheet's native store, not an
adapter to someone else's system. Offline and headless operation, merge, claims,
indexes and the migrator depend on it directly, and a plugin boundary would add a
process hop to every local read without adding extensibility.

Shared machinery also stays in the host:

- credentials;
- the outbox;
- events;
- the plugin supervisor;
- terminals and the permission bridge.

## 38.13 Workspace layout

| Crate                                                 | Role                                                                                                                             |
| ----------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------- |
| `hotsheet-plugin-protocol`                            | `.proto` files, checked-in generated types, framing and handshake; no async runtime                                              |
| `hotsheet-plugin-host`                                | code-bearing manifest, trust gate, supervisor and capability client adapters (kept out of the 18k-line loader crate, HS2-XY0VTN) |
| `hotsheet-plugins`                                    | AI-tool plugin loader (existing); installs code-bearing plugins with their binaries                                              |
| `hotsheet-plugin-sdk`                                 | plugin-author helpers (used by first-party plugins too)                                                                          |
| `hotsheet-plugin-conformance`                         | per-capability conformance suites                                                                                                |
| `plugins/<id>/` crates (e.g. `plugins/github-source`) | first-party plugin executables, built and shipped beside the CLI and server                                                      |

**Path of first-party plugin crates (HS2-45SNE9).** The first-party `ai_drive` crate is
`crates/hotsheet-ai-drive`, not `plugins/ai-drive`. The workspace tooling maps Rust crates
under `crates/`: release versioning (`scripts/release-version.mjs`), the local gate planner
and the source policies. `plugins/` holds the declarative AI-tool manifests that
`hotsheet-plugins` embeds. The crate builds `hs-ai-drive` and holds
`bundled/ai-drive/manifest.toml`. The host binaries link it for the native fallback, and
the HS2-WXBD02 policy keeps `hotsheet-aitools` free of it. The first-party `notifier`
crate is `crates/hotsheet-notifiers` for the same reason (HS2-PT5ZYX). It builds
`hs-notifier` and holds `bundled/notifiers/manifest.toml`, and the policy keeps
`hotsheet-notify` free of it. The first-party `claim_backend` crate is
`crates/hotsheet-claim-backends` (HS2-4B8S1X). It builds `hs-claim-backend`, holds
`bundled/claim-backends/manifest.toml` and the v1 process runner, and its policy keeps
`hotsheet-resource-claims` free of it.

During extraction (HS2-5P32MR), `hotsheet-extsync` builds the three first-party
ticket-source binaries and holds the matching `bundled/<id>/manifest.toml` files.
Desktop preparation stages them under the app resource directory at
`ticket-sources/<id>/manifest.toml` and `ticket-sources/<id>/bin/`. The executable
is resolved relative to its manifest, with `.exe` overrides for both Windows
architectures. The macOS app's bridge matches its own installed module and bundled
Node paths before handing the resource path to the snapshotted server. The server
registers the three known manifests and retains digest approval for each executable.

To assemble the standalone artifact from a matching release build, run these from
the checkout root. The staging directory must be new and its parent must exist.

```sh
cargo build --release -p hotsheet-cli -p hotsheet-server -p hotsheet-extsync -p hotsheet-ai-drive -p hotsheet-notifiers -p hotsheet-claim-backends --bins
node scripts/stage-headless.mjs target/release /path/to/new-install-prefix
```

The relocatable prefix contains `bin/hotsheet-cli`, `bin/hotsheet-server`, and
`share/hotsheet2/ticket-sources/<id>/` with each plugin's manifest and executable.
It also contains `share/hotsheet2/ai-drives/ai-drive/`, the packaged `ai_drive`
plugin (§38.9, HS2-FDNC72), which needs `-p hotsheet-ai-drive` in the build above, and
`share/hotsheet2/notifiers/notifiers/`, the packaged `notifier` plugin (§38.10,
HS2-4JVJEV), which needs `-p hotsheet-notifiers` (HS2-PT5ZYX), and
`share/hotsheet2/claim-backends/claim-backends/`, the packaged `claim_backend` bridge
(§38.10.1, HS2-EPAEFN), which needs `-p hotsheet-claim-backends` (HS2-4B8S1X).
The server finds that resource tree from the real path to its executable. To verify
a staged provider explicitly, run `hotsheet-cli plugin install <provider-directory>`
and then `hotsheet-cli plugin verify <id>` using the CLI in the prefix. Installation
uses the existing executable disclosure and approval. Configured CLI provider
commands select the bundled executable only when its digest matches that approval.
Without a matching approval or runnable package, they use the native provider.
The desktop and standalone server use the same approval and one server-lifetime
supervisor for opted-in first-party provider reads and writes. A settings or
credential change retires the old process before a new operation is admitted.
Already admitted work is pinned to its original generation and any interrupted
operation returns an error. The server stops its supervised processes on shutdown
(HS2-2RZVFF). Installed GitHub collection reads fetch current upstream data
on each request. Native GitHub providers retain their list cache and share the
machine-wide rate-limit cooldown with installed providers.
Checkout navigation totals and completion-day counts use the approved package
when it advertises `summary`. Older packages use the native summary routine.
Counts are source-wide, independent of the ticket-page filter, and omitted when
the caller disables them (HS2-5P32MR). Duplicate backlinks scan approved
provider ticket collections when streamed reads are available. The host
resolves the target and qualifies the returned links.
GitHub App renewal and its selected-source rechecks happen in the host before that
process receives the access token. Jira's configured pending-write outbox uses
its native provider path. For an authenticated GitHub issue webhook, the host
passes the original selected-source proof to its approved detail resolver.
It verifies the delivered revision and owns deduplication and publication
after the reread (HS2-5P32MR).
Server-hosted orchestration detail uses the same supervisor and digest
approval for its selected checkout source. It requires resolved-detail
support and uses native detail before dispatch when that capability is
unavailable. It checks the connection and canonical native ID before it
returns the ticket.
Hosted target lists use the `query_page` feature announced by Describe over the
existing QueryPage method. The host passes the provider cursor and filters
through and rejects a response above the requested row limit. Older packages
use the same native cursor before the query is sent (HS2-5P32MR).
Hosted operation recovery uses the `find_transfer` feature announced by
Describe over the existing FindTransfer method. The host sends the original
operation ID to the selected source. The qualified result, empty result and
typed error keep their existing contract. A package without the feature uses
the native path before dispatch (HS2-5P32MR).
Hosted create uses the same admitted binding for FindTransfer and Create,
selected by the `find_transfer` feature and the existing create capability.
The Create draft carries the original operation ID and qualified source. A
package failure after dispatch returns through the normal hosted refusal path,
and the caller reconciles through FindTransfer (HS2-5P32MR).
Hosted update uses the `resolve_native_id` feature and the existing update
capability. The host verifies the qualified connection and equivalence of
numeric ticket IDs after ResolveNativeId, then sends Update with the canonical
ID and original expected token through the same binding (HS2-5P32MR).
The server also supervises checkout-attached third-party reads (HS2-GGZB37):

- **Separate registration.** Each attached package revision registers under its
  own key, the manifest id plus the pinned digest. It never replaces a packaged
  source with the same manifest id, nor another pinned revision of that id.
  Reads of one revision share one process.
- **Pinned digest.** Every read still checks the exact link, the enabled record,
  the pinned digest and the current approval, before and after the call.
- **Conflicting revision.** A revision whose bytes or approval no longer match
  its pin is refused, and its process ends.
- **Rotation.** A changed credential value replaces the process before the read
  uses the new configuration.
- **Detach.** A detached revision's process ends at the next checkout read.
  Re-attaching starts a new one.

The CLI and MCP keep a per-command process for these reads.

`hotsheet-extsync` shrinks to the shared helpers the first-party source plugins use,
or is folded into them. The policy test from HS2-WXBD02 then pins that host crates
carry no tool- or provider-specific code.

## 38.14 Implementation tickets

- HS2-XY0VTN: protocol crate, supervisor, both transports, trust gate, and the loader fix for binaries and subdirectories.
- HS2-5P32MR: `ticket_source` capability, with the GitHub, GitLab and Jira plugins moved out.
- HS2-0M14YS: SDK, author guide, example plugin, and conformance through `plugin verify`.
- HS2-8Q4K4S: `ai_drive` capability, with tool-specific drives moved out.
- HS2-MSZSQ8: `notifier` capability and migration of external notifiers; staged as
  HS2-4JVJEV (route), HS2-V9TA0W (third-party packages) and HS2-PT5ZYX (host boundary).
- HS2-WXBD02: policy test that host crates carry no tool- or provider-specific code.
- Follow-ups filed by HS2-XE0ZVB:
  - code signing for third-party plugins (HS2-A14SKY, built: §38.7.2);
  - OS sandboxing of plugin processes (HS2-SA5KGZ);
  - moving claim backends onto this protocol (HS2-DRMG92; staged as HS2-EPAEFN route,
    HS2-SC7B2V third-party packages (built) and HS2-4B8S1X host boundary, §38.10.1);
  - project-scoped plugin directories, `.hotsheet2/plugins/` (HS2-4V38T2).
