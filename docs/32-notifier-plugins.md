# 32 — Notifier Plugins

**Status:** Shipped. The core contract, the `speak`, `ntfy`, and `email` built-ins,
external plugins, rules, the server router, REST administration, and the headless CLI
shipped in HS2-R5HTZN. The `webhook`, `slack`, `teams`, and `twilio` built-ins shipped in
HS2-97ZHMM. App Settings → Notifications in the web client shipped in HS2-DPBJJA (§32.9.1).
The `notifier` plugin contract and the first-party `hs-notifier` executable are built
but not yet routed (HS2-MSZSQ8, §32.6.1).

Hot Sheet raises events that a person may need to hear about when they are not
looking at the app: a ticket finished or became blocked, an AI asked for feedback or
permission, a project's AI work stopped (HS2-2MM07G), a periodic digest is ready
(HS2-D33WPH). A **notifier** is a plugin that delivers such an event to somewhere
outside the app: the computer's voice, a phone, an inbox. Notifiers are a plugin type
separate from AI-tool plugins ([05](05-ai-tool-plugins.md)). In-app toasts and OS
notifications remain the client's job ([06](06-clients.md), HS2-ZP869N).

The implementation is the `hotsheet-notify` host crate, with the first-party notifier
clients in `hotsheet-notifiers` (§32.6.1, HS2-PT5ZYX). The server and `hotsheet-cli` both
drive it, so every channel can be set up, tested, and used headless.

## 32.1 Concepts

| Term     | Meaning                                                                                                 |
| -------- | ------------------------------------------------------------------------------------------------------- |
| Message  | A provider-neutral notification: event kind, title, Markdown body, severity, routing facts, attachments |
| Notifier | A plugin: a capability descriptor, a typed settings schema, and a delivery function                     |
| Channel  | A configured notifier instance with its settings, for example "my phone" (`ntfy`, topic `x`)            |
| Rule     | Routes matching events to one or more channels                                                          |
| Delivery | One channel's attempt to send one message, recorded in the delivery log                                 |

## 32.2 Messages and events

A message carries:

- **`event`**: one of `ticket.status_changed`, `ticket.feedback_needed`,
  `ticket.blocked`, `permission.requested`, `notification`, `digest`, `project.stopped`,
  `job.finished`, `job.failed`, `coordination.starving_ticket`, `test`, or `notifications.held` (a channel's summary of held deliveries, HS2-CFMSP2);
- **`title`** and a CommonMark **`body`**;
- **`severity`**: `info` < `success` < `warning` < `error`;
- the **project** (a checkout id, store id, or project path), the project's display
  name, and the store;
- **ticket facts** (slug, status, previous status, category, priority, tags). Rules
  filter on these;
- an optional **click URL**, **attachments** (name, MIME type, bytes), and a
  **dedupe key**.

## 32.3 Capabilities and settings

Every notifier publishes a descriptor (`GET /notifiers`, `hotsheet-cli notify notifiers`):

- **Body formats** it accepts: `markdown`, `html`, `plain`.
- **Byte limits** for the title and the rendered body. A title limit of 0 means there is
  no separate title field.
- **Attachments**: maximum count, per-file bytes, total bytes, and image-only.
- **Priority**: the notifier maps severity to its own priority scale.
- **Click URL**: the notifier can attach a link outside the body.
- **Audio**: the output is spoken.
- **Settings schema**: typed fields (`string`, `list`, `number`, `bool`, `choice`,
  `secret`) with labels, defaults, help, and required flags. A client renders its form
  from this schema without knowing the notifier.

`secret` settings never hold a value. The configuration stores
`{"secret": "<key name>"}`, and the value lives in the machine key registry (OS
credential store, [04](04-core-server-cli.md#471-secure-provider-keys)). It is
resolved only for the duration of one delivery. A `HOTSHEET_API_KEY_<NAME>` environment
variable overrides the value, as for provider keys. Because a credential is stored after
its channel exists, a channel may be saved with a required credential still missing.
Delivery then fails and names the `notify channel secret` command, and `channel add`
prints that command.

## 32.4 Rendering and degradation

Before delivery, each message is rendered for the channel's capabilities:

1. **Format.** Markdown is passed through when accepted. Otherwise it is converted to
   HTML (with raw HTML neutralized, because ticket text may be quoted) or to readable
   plain text that keeps list structure and shows link URLs in parentheses. Email also
   gets a plain-text alternative.
2. **Title.** A notifier without a title field gets the title as the first line of the
   body (spoken as "Title. Body").
3. **Links.** Without a click-URL field, the URL becomes an "Open in Hot Sheet" link in
   the body. Audio drops URLs entirely: a named link speaks only its name, and an
   autolink or a bare URL in the title or body says nothing (HS2-XQ67GR).
4. **Attachments.** Files that exceed the count, size, total, or image-only limits are
   dropped. The body then says "N attachments omitted: names", so the reader knows.
5. **Truncation.** Text over a byte limit is cut on a UTF-8 boundary and ends with
   "… (truncated)". HTML is truncated from its Markdown source, so tags stay balanced.

The delivery record notes `truncated` and `omitted_attachments`.

## 32.5 Configuration

`${HOTSHEET_HOME}/notifications.json` is machine-local and holds no secrets:

```json
{
  "version": 1,
  "channels": [
    {
      "id": "phone",
      "notifier": "ntfy",
      "label": "My phone",
      "enabled": true,
      "settings": { "topic": "hs-7f3k", "token": { "secret": "notify-phone-token" } }
    }
  ],
  "rules": [
    {
      "id": "attention",
      "events": ["ticket.feedback_needed", "permission.requested"],
      "channels": ["phone"],
      "filter": { "min_severity": "warning" },
      "cooldown_seconds": 600
    }
  ]
}
```

- Channel and rule ids are lowercase letters, digits, `-`, and `_`.
- A rule matches when it is enabled, names the event, and its filter passes. All of the
  filter's lists are optional:
  - `projects` matches the project, the store id, or any checkout linked to the store,
    so one checkout id covers its ticket, permission, and project events;
  - `tags` matches any one tag;
  - `statuses` matches the new status;
  - `categories` and `priorities` match the ticket's values;
  - `min_severity` sets the lowest severity that passes;
  - `text` matches a case-insensitive substring of the ticket slug, title, or a tag;
  - `views` lists saved views as `{"checkout": "<checkout id>", "view": "<view id>"}` and
    matches a ticket in any one of them (HS2-G8NXNC, below).
- Any ticket filter, including `text` and `views`, requires ticket facts.
- **Saved-view filters (HS2-G8NXNC).** The process that notices a ticket change (the
  server router, or a serverless `hotsheet-cli` or `hotsheet-mcp` write) looks up each
  view an enabled rule names among the checkouts linked to the ticket's store, tests the
  ticket against the view's query (`hotsheet_ticketing::saved_views`), and records the
  views it is in on the message's ticket facts. A view that was deleted, or a checkout that
  is not linked to the store, contains nothing. The query language is the web client's:
  - `AND`, `OR`, `NOT`, and parentheses, with implicit `AND`. Without any of them the
    plain words form one phrase, as in the search bar; with an operator, each word is a
    term.
  - `group:` (one group by name, without regard to case or spacing; quote a name with
    spaces) and `has:group` (HS2-44W3TP).
  - `tag:`, `is:` (`up-next`, `active`, `needs-review`, `open`, `closed`, `duplicate`,
    and the statuses), `has:attachment`, `has:media-annotation`, `attachment:` with `*`
    globs, and `created|updated|completed|verified|started|archived-before|after:` dates.
  - Any other term is a case-insensitive substring of the slug, title, tags, details,
    notes, or attachment names.
  - Differences from the client: a date written without a zone is read as UTC, and
    locale-ordered dates are text. `has:`, `attachment:`, and date terms inside a Boolean
    expression are read structurally here, where the client still reads them as text
    (HS2-DE9CMP).
  - `has:commit` (HS2-VPG8XA, HS2-SR4VEK) matches when a commit subject or `Refs:` line names
    the ticket. The server router uses the checkout listing's history scan. When no live
    server owns the store, CLI and MCP writes use the same bounded matcher at the exact
    worktree root of the linked checkout named by the rule. They reuse one local history
    snapshot per needed checkout in a delivery, only if Boolean evaluation reaches the term.
    The scan reads up to 2,000 HEAD commits and 2,000 unmerged local branch and detached
    worktree commits. A missing, non-Git or unreadable checkout supplies no evidence. The
    serverless scan never fetches missing Git objects.
- A channel may set `quiet_hours` (`start` and `end` as `HH:MM`, a `time_zone`, and
  `allow_errors`, default true) and `max_per_hour`. `time_zone` is an IANA name such as
  `America/New_York`, so daylight saving changes apply automatically (HS2-9T27WQ); an
  unknown zone is refused. The name resolves against the bundled time-zone database, so
  every host applies the same rules; only the default name comes from the device's zone
  (HS2-NS1B5Q). A window without a zone uses the fixed `utc_offset` (such as
  `+09:00`, default `+00:00`), which stays supported for configs written before zones.
- `test` and `notifications.held` cannot be rule events; tests go only to the channel
  being tested, and a summary only to the channel that held the deliveries.
- Saving validates everything: unique ids, installed notifiers, settings against the
  schema, rule references, and no inline secrets. An invalid change is refused and
  nothing is written.
- Writes are atomic (temp file plus rename). Each read-modify-write holds an OS file
  lock on `.notifications.json.lock` beside the file, so concurrent CLI and server edits
  never drop each other's change (HS2-YGNDET).
- A newer `version` than this build understands is refused rather than rewritten.

## 32.6 External notifier plugins

A third party adds a notifier without changing Hot Sheet. The notifier is a directory
`${HOTSHEET_HOME}/notifiers/<id>/` with a `manifest.toml`:

```toml
id = "slack"
display_name = "Slack"
description = "Posts to a Slack channel."
command = ["notify.js"]        # run without a shell; a relative file in this directory runs from here
timeout_seconds = 30

[capabilities]
formats = ["markdown", "plain"]
max_title_bytes = 150
max_body_bytes = 3000

[capabilities.attachments]
max_count = 0

[[settings]]
key = "webhook_url"
label = "Webhook URL"
type = "secret"
required = true
```

For each delivery, Hot Sheet runs the command and writes one JSON envelope to stdin:

```json
{
  "protocol": 1,
  "notifier": "slack",
  "channel": { "id": "team" },
  "settings": { "webhook_url": "<resolved>" },
  "message": {
    "event": "ticket.blocked",
    "severity": "warning",
    "title": "…",
    "body": "…",
    "format": "markdown",
    "plain_alternative": null,
    "url": null,
    "attachments": [{ "name": "a.png", "content_type": "image/png", "bytes": "<base64>" }],
    "project": "…",
    "project_name": "…",
    "ticket": { "slug": "HS2-…" },
    "truncated": false,
    "omitted_attachments": 0
  }
}
```

The plugin prints a result line on stdout, either `{"ok": true, "id": "<optional>"}` or
`{"ok": false, "error": "…", "retryable": false}`. Earlier stdout lines are ignored, so
logging is safe. Exiting without a result line is a retryable failure, and the stderr
tail is reported. A plugin that outlives its timeout is killed.

- Resolved credentials travel only on stdin, never in argv or the environment. A notifier
  process starts with a cleared environment plus a short allowlist (`PATH`, `HOME`, user,
  locale, temp, proxy, certificate, and the session variables speech and desktop notifiers
  need), so no `HOTSHEET_*` variable or other credential of the server or CLI reaches it
  (HS2-VK4W6F).
- Built-in ids (`speak`, `ntfy`, `email`) win a collision.
- **Deprecated (HS2-V9TA0W).** This one-shot format keeps loading for one more release,
  with a warning on each load. Its upgrade path is a notifier package (§32.6.2).
- A plugin directory that fails to load is listed in `load_errors` and does not hide
  the others.
- **Approval (HS2-208RB1).** Creating a channel that names an external plugin approves
  the plugin as it is then: the channel records a SHA-256 digest of every file in the
  plugin directory (`plugin_digest`). Before each delivery, Hot Sheet recomputes the
  digest. If any file was added, removed, renamed, or edited, or the channel has no
  approval, the delivery fails without running the plugin. The error names
  `hotsheet-cli notify channel trust <id>`.
- Re-adding a channel keeps its approval, so a scripted, idempotent `channel add` never
  re-trusts changed code. Only `channel trust` (or `POST
/notification-channels/{id}/trust`) approves the current content. `notify config`
  marks channels whose plugin changed. Built-in notifiers need no approval.

### 32.6.1 Notifiers on the shared plugin protocol (HS2-MSZSQ8)

Notifiers are moving onto the one plugin protocol for code-bearing plugins
([38](38-plugin-protocol.md) §38.10). The work is staged so that users see no change
until a stage is verified.

**What stays in the host.** These pieces are the same for every notifier, so they stay
in `hotsheet-notify`:

- the `Message` model and event kinds;
- capability-driven rendering and degradation (§32.4);
- channel, rule and router configuration and its validation (§32.5);
- secret resolution from the key registry;
- the dispatcher: quiet hours, hourly limits, cooldowns, retries with backoff and held
  summaries (§32.7);
- the delivery log, privacy rules and the CLI and REST workflows (§32.9);
- the supervisor and its trust gate, in `hotsheet-plugin-host`.

**What moves.** Each notifier's provider-specific client moves behind the `notifier`
capability: the HTTP APIs, SMTP and speech. The built-ins become one first-party plugin
executable, `hs-notifier`, which serves all seven with the same code the host runs today.
This follows the `ai_drive` pattern ([05](05-ai-tool-plugins.md) §5.5). It also removes
provider-specific behavior from the host crates (HS2-FR0PAE, HS2-WXBD02). One package
means one approval and one process. Legacy external notifiers in `notifiers/` keep their
one-shot protocol (§32.6) for one release. Code-bearing packages that declare
`capabilities = ["notifier"]` are their upgrade path.

**Contract.** `notifier.proto` defines two methods:

- **`notifier.Describe`** returns each notifier the package serves: its id, names,
  capabilities and typed settings, in the shapes of §32.3.
- **`notifier.Deliver`** takes `{notifier_id, channel_id, settings, message}`, where
  `message` is the already rendered message. Each setting value is JSON-encoded, with
  defaults applied and secrets resolved. The reply is `{message_id?}`, or a typed
  `failure{message, retryable}`.

A refused delivery is therefore a reply rather than a protocol error, and the
dispatcher's retry decision and error text are the notifier's own. Protocol failures are
reported as `notifier plugin <id>: …`:

- a crash, a deadline, an unavailable process, a cancellation, a rate limit or an
  internal plugin error is retryable;
- a refused or malformed request is permanent.

A delivery's deadline is 330 seconds. A channel whose `timeout_seconds` setting is
longer gets that timeout plus 30 seconds.

Resolved credentials travel only in the `Deliver` request. The host registers the
secret-typed values with that process's log redaction before it sends the request
(`PluginHost::call_with_secrets`, docs/38 §38.5). The request's `Debug` output names the
setting keys only, never their values or the message text.

**Built (stage 1).** The contract is in place, along with `hs-notifier` and both sides
in `hotsheet_notify::notifier_plugin`: `NotifierHandler` serves the plugin side, and
`PluginNotifier` with `describe` is the host side. Conformance runs `hs-notifier` under
the real supervisor over JSON-RPC and protobuf, in `crates/hotsheet-notifiers/tests/notifier_plugin.rs`.
It compares the plugin path with the in-process built-ins:

- the advertised descriptors;
- the exact webhook and ntfy requests, including the HMAC signature and attachment bytes;
- the provider id;
- the error text and retry decision for 5xx, 4xx and invalid settings;
- a package changed after approval, which is refused;
- the dispatcher's retry flow.

**Built (stage 2, HS2-4JVJEV): route activation and packaging.**

- **Package.** `hs-notifier` ships as the first-party package `notifiers`. It is a
  manifest (`crates/hotsheet-notifiers/bundled/notifiers/manifest.toml`, capability
  `notifier`, `.exe` targets for both Windows architectures) beside its executable. The
  package is staged in three places:
  - `share/hotsheet2/notifiers/notifiers/` in a headless prefix
    (`scripts/stage-headless.mjs`);
  - the same path under `runtime/` in the release headless archive;
  - `Resources/notifiers/notifiers/` in the desktop app, signed with the other packaged
    executables on macOS.

  The macOS bridge passes `HOTSHEET_DESKTOP_NOTIFIERS` the way it passes the ticket
  sources.

- **Consent.** Discovery grants nothing. The built-ins use the package only while its
  directory matches a machine approval. That is the same digest approval as the
  packaged ticket sources and `ai-drive` (docs/38 §38.7). Approve it headlessly with
  `hotsheet-cli plugin install <prefix>/share/hotsheet2/notifiers/notifiers`, or with
  the server's `POST /plugins/notifiers/trust`. `GET /plugins` lists the package as
  packaged first-party.
- **Routing.** Each built-in in `Registry::live` is a `RoutedNotifier` around the native
  notifier. Its descriptor and digest are the native ones. Listings, channel validation
  and approvals therefore see `source: built_in` and do not change. Before each delivery,
  `NotifierRoute::admit` checks four things:
  - the package's manifest and executable are in place;
  - its bytes match the approval at that moment;
  - it answers `Describe`;
  - `Describe` lists that notifier.

  If all hold, `Deliver` runs in `hs-notifier`. Otherwise the native in-process notifier
  delivers, and a debug diagnostic says why. Nothing is sent before admission, so a
  fallback can never deliver twice. Once admitted, the reply is the outcome. A protocol
  failure is retryable, and the next attempt admits again.

- **Supervisors.**
  - CLI commands (`notify send`, `notify channel test`, the serverless watchers and the
    starvation notices) run a supervisor of their own registry, stopped when the
    registry drops.
  - The server uses its lifetime supervisor, shared with the ticket sources and
    `ai-drive`. The notification router, channel tests and held summaries all go through
    it. `stop_code_plugins` stops it on shutdown.
- **Session environment.** A plugin that declares `notifier` also inherits the session
  variables speech and desktop notifiers need, through
  `hotsheet_plugin_host::NOTIFIER_SESSION_ENV`:
  - `DISPLAY`, `WAYLAND_DISPLAY`, `DBUS_SESSION_BUS_ADDRESS` and `XDG_RUNTIME_DIR`;
  - Windows' `COMSPEC` and `PATHEXT`.

  `hs-notifier` then applies the notifier allowlist above to the programs it starts. Every
  other plugin keeps the docs/38 §38.6 list.

- **`plugin verify`.** An account-free notifier conformance check runs over both
  transports:
  - `Describe` must list at least one notifier, each with an id, a name and a format;
  - a `Deliver` to a notifier the plugin does not serve must be refused, with
    `not_found` or a non-retryable failure, so nothing is sent.
- **No user-visible change.** Delivery text, provider requests, provider ids, retries,
  quiet hours, rate limits and the delivery log are the same on either path. Secrets
  reach the plugin only in `Deliver`, under `call_with_secrets` redaction.

**Built (stage 3, HS2-PT5ZYX): the host boundary.**

- **Crate split.** The seven provider clients, `hs-notifier` and the packaged manifest
  moved to the first-party crate `crates/hotsheet-notifiers`, following
  `hotsheet-ai-drive` (docs/38 §38.13). That covers `speak`, `ntfy`, `email` (with
  the SMTP client), `webhook`, `slack`, `teams` and `twilio`. The manifest is
  `bundled/notifiers/manifest.toml`. Packaging builds `-p hotsheet-notifiers`, and the
  staged layout and binary name are the same.
- **What stays in the host.** `hotsheet-notify` keeps everything listed above, plus
  the generic HTTP transport and the plugin side `NotifierHandler`, which serves any
  registry.
- **Registration.** The host's built-in registry is generic:
  `hotsheet_notify::registry::register_builtin(id, factory)` keeps the first factory
  for each id, in registration order. `hotsheet_notifiers::install()` registers the
  seven in the former listing order. These call it at startup:
  - the CLI, server and MCP executables;
  - every server built through `AppState::with_index`;
  - `hs-notifier`.

  `Registry::live`, `live_routed` and `builtin_only` list exactly the registered
  built-ins. The native fallback and the `RoutedNotifier` admission above are
  unchanged.

- **Policy (HS2-WXBD02).** `crates/hotsheet-notify/tests/host_boundary.rs` checks that:
  - `hotsheet-notify` reaches no provider crate (`hotsheet-notifiers`, the other
    plugin crates, `lettre`) through any dependency kind;
  - only the CLI, server and MCP link `hotsheet-notifiers`, and each of their entry
    points calls `install()`;
  - no notify module, binary or bundled manifest is named for a provider;
  - provider-named items are capped per file, and the caps only decrease.
- **Remote-change exemption.** The inbound Ably and GitHub remote-change adapters
  (`src/remote_change/ably.rs`, `github.rs`, [37](37-remote-change-notifications.md))
  stay in `hotsheet-notify`. docs/38 §38.2 defers a remote-change capability. The
  policy pins both by name, and HS2-XRF6N7 moves them once that capability exists.
- **No user-visible change.** Listings, channel validation, delivery, the delivery log,
  retries, quiet hours and rate limits are the same headless and through the server.

**Built (HS2-V9TA0W): third-party packages.** §32.6.2 below.

### 32.6.2 Third-party notifier packages (HS2-V9TA0W)

A third party now ships a notifier as a code-bearing plugin package
([38](38-plugin-protocol.md) §38.3) that declares `capabilities = ["notifier"]`. It is the
upgrade path for the legacy one-shot directories of §32.6.

**Loading.** `hotsheet_notify::notifier_plugin::InstalledNotifiers` loads the packages in
`${HOTSHEET_HOME}/plugins/`, following the installed ticket sources (HS2-WTHN4K). The same
rules apply headless (CLI and MCP) and in the server. A package is loaded only when all of
these hold:

- it sits at its own canonical `plugins/<id>` path and holds real files only, with no
  symbolic links;
- its manifest declares `notifier` and names a program inside the package;
- its id is not `notifiers`, the packaged first-party id that §32.6.1's route owns;
- its current bytes match the machine approval (docs/38 §38.7).

Discovery grants nothing. A package copied into the directory without approval is reported
in `load_errors` (`notify notifiers` prints `warning: notifier package '<id>': … not
approved …`) and never starts. The supervisor starts an approved package, and the notifiers
come from its `notifier.Describe`. A package that cannot load adds one `load_errors` entry
and hides no other notifier.

**Pinned revision.** The package is registered pinned to the approved digest under its own
key, `installed-notifier:<id>@<digest>` (`PluginHost::register_installed_package`). So it
never replaces, and is never replaced by, a packaged, management (`GET /plugins`, `plugin
verify`) or checkout-attached ticket-source registration of the same id. Every delivery
re-checks the approval first. A package changed or revoked since the registry loaded fails
that delivery permanently with the `hotsheet-cli plugin trust <id>` remedy, and its running
process is stopped, never sent the request.

**Supervisors.**

- CLI and MCP registries own a supervisor that stops when the registry drops.
- The server runs packages on its lifetime supervisor. A revision whose approval moved on
  or whose package left is retired at the next registry load.
- `POST /plugins/{id}/reset-circuit` also clears the package's notifier revisions.

**Consent: package approval, not channel approval.** The machine package approval
(`plugin install`, `plugin trust`, `POST /plugins/{id}/trust`) is the one consent a package
notifier needs. A package notifier reports no channel content digest, so its channels
record no `plugin_digest`, and HS2-208RB1's channel approval does not apply.

The two gates check the same thing, the exact bytes that run, and the package gate is
stricter. It shows the executable, capabilities, settings and digest before approval. It
re-checks before every start and every delivery. It is the same gate as every other plugin
kind. Re-approving a package therefore re-approves all of its channels at once. A legacy
directory keeps its per-channel approval for as long as it loads.

**Ids and listings.**

- Built-in ids win collisions, as before.
- A package's notifier wins over a legacy directory of the same id. The legacy one is
  ignored with an "already provided" load error. So an author who ships a package with
  the old id upgrades existing channels in place, once the package is approved.
- Package notifiers are listed with `source: {"kind": "external", "dir": "<package dir>"}`.

**Legacy deprecation.** Loading a legacy `notifiers/<dir>/` logs one warning per directory
per process. The CLI shows it on stderr: "notifier plugin '<id>' uses the deprecated
one-shot format … it keeps loading for one more release. Move it to a notifier plugin
package: docs/38-plugin-protocol.md and docs/32-notifier-plugins.md §32.6.2". Legacy
directories keep working unchanged.

**Upgrade path for authors.** The legacy manifest's `id`, `display_name`, `description`,
`capabilities` and `settings` move into the plugin's `Describe` reply. One package may serve
several notifiers. The package `manifest.toml` names the package: an id, a version, the
protocol range, `capabilities = ["notifier"]` and `[executable]`. The legacy
`timeout_seconds` becomes the plugin's own provider timeout. The host's deadline is
330 seconds, or a channel's `timeout_seconds` plus 30 when that is longer.

| Legacy envelope (stdin)                    | `notifier.Deliver` request                |
| ------------------------------------------ | ----------------------------------------- |
| `notifier`                                 | `notifierId`                              |
| `channel.id`                               | `channelId`                               |
| `settings.<key>` (JSON value)              | `settings.<key>`: the JSON value, as text |
| `message.event`, `severity`                | `message.event`, `message.severity`       |
| `message.title`, `body`, `format`          | `message.title`, `body`, `format`         |
| `message.plain_alternative`, `url`         | `message.plainAlternative`, `url`         |
| `message.attachments[].bytes` (base64)     | `message.attachments[].data` (base64)     |
| `message.project`, `project_name`          | `message.project`, `projectName`          |
| `message.ticket`                           | `message.ticket` (identifiers only)       |
| `message.truncated`, `omitted_attachments` | `message.truncated`, `omittedAttachments` |

| Legacy result line (stdout)                      | `notifier.Deliver` reply                           |
| ------------------------------------------------ | -------------------------------------------------- |
| `{"ok": true, "id": "<id>"}`                     | `{"messageId": "<id>"}`                            |
| `{"ok": false, "error": "…", "retryable": true}` | `{"failure": {"message": "…", "retryable": true}}` |
| no result line (crash)                           | the process exits; the host retries the delivery   |

The JSON-RPC transport is enough. A plugin reads one JSON object per line on stdin and
answers on stdout (docs/38 §38.5):

1. It answers the host's `$/hello` with
   `{"protocol_version":1,"transport":"json","plugin":{"version":"1.0.0"},"capabilities":[{"name":"notifier"}]}`.
2. It answers `{"jsonrpc":"2.0","id":1,"method":"notifier.Describe","params":{}}` with
   `{"jsonrpc":"2.0","id":1,"result":{"notifiers":[{"id":"my-notifier","displayName":"…","capabilities":{"formats":["plain"],"maxBodyBytes":"2000"},"settings":[…]}]}}`.
   64-bit integers are strings in canonical proto3 JSON.
3. For each `notifier.Deliver` it answers with `{"jsonrpc":"2.0","id":<id>,"result":{"messageId":"…"}}`,
   or a `failure`.

A delivery to an id the plugin does not serve must be refused with `not_found` or a
non-retryable failure. Credentials arrive only in `Deliver` settings. The plugin must not
write them to stdout, its log, argv or its data directory. The host redacts the secret
values it sent from the plugin's stderr and `$/log` lines.

**Example.** The plugin kit has a runnable sample: `hs-example-notifier` with
`example/notifier/manifest.toml` (`crates/hotsheet-ticket-source-sdk`, see its
README). It serves `example-log`, which appends each message to `deliveries.jsonl` in its
data directory. Install, verify and use it headlessly:

```sh
cargo build -p hotsheet-ticket-source-sdk --bin hs-example-notifier
mkdir notifier-sample
cp crates/hotsheet-ticket-source-sdk/example/notifier/manifest.toml notifier-sample/
cp target/debug/hs-example-notifier notifier-sample/
hotsheet-cli plugin install ./notifier-sample      # shows the disclosure, asks for consent
hotsheet-cli plugin verify example-notifier        # notifier conformance over JSON and protobuf
hotsheet-cli notify channel add log --notifier example-log
hotsheet-cli notify channel test log
```

`plugin verify` runs the account-free notifier conformance (§32.6.1) against any installed
package.

**Tests.**

- `crates/hotsheet-notify/tests/installed_notifiers.rs` runs the sample over both transports.
  It covers approved delivery, an unapproved package, bytes changed before load and
  between load and delivery, a revoked approval, a missing executable beside a working
  package, and malicious manifests (an id naming another directory, a symbolic link, the
  reserved packaged id). It also covers id collisions and revision retirement on a shared
  supervisor.
- `crates/hotsheet-cli/tests/plugin_code_bearing/installed_notifiers.rs` covers the headless
  lifecycle: an unapproved copy is reported and never runs; then install, verify, a
  channel test with its secret redacted from the plugin log at the default and debug log
  levels, refusal after a change, re-trust, and the legacy warning.
- `crates/hotsheet-server/tests/notifier_route.rs` covers the server: the package is listed
  unapproved, reaches `GET /notifiers` only after `POST /plugins/{id}/trust`, delivers a
  channel test on the lifetime supervisor, and is refused after a change.

## 32.7 Dispatch

- **Matching.** Every enabled rule that matches contributes its channels. Each enabled
  channel receives a message once, even when several rules match. An explicit send or
  test goes to one channel whatever its rules or enabled flag.
- **Quiet hours and rate limits (HS2-4JG95G).** Inside a channel's quiet window, a
  rule-routed delivery is recorded as `suppressed` with the reason; error-severity
  messages still go out while `allow_errors` holds. Past `max_per_hour` deliveries in
  the last hour, a delivery is `suppressed` with the reason. The count reads the
  delivery log, so the limit survives restarts. Tests and explicit sends bypass both.
  Such deliveries are logged with `held: true`; a cooldown repeat is not.
- **Held summaries (HS2-CFMSP2).** Once a channel is no longer holding (its quiet window
  has ended and it is under `max_per_hour`), it receives one `notifications.held` message
  for everything held since its last summary: "4 notifications were held", then a line
  per event kind with its count and up to ten ticket slugs, and the reasons. The log keeps
  identifiers only, so the summary names no ticket titles. Each dispatch flushes first, so
  the summary arrives before the next message (this covers serverless CLI and MCP writes),
  and the server also flushes every minute. The summary is logged like any delivery and
  is the watermark for the next one, so it survives restarts. It does not count toward
  `max_per_hour`. A failed summary is logged and not resent. Without a delivery log (a
  host with no machine home) nothing is kept to summarize.
  **Process coordination (HS2-MFD44D):** one process reserves a summary before calling
  its notifier. A concurrent flush skips the busy reservation; ordinary writes continue,
  including a ticket write synchronously triggered by a custom notifier. The private
  journal entry records the exact held delivery IDs, so a new hold arriving during a
  send remains pending for the next summary. Reservation persistence is synced before
  transport; a lock, journal or reservation error prevents that summary from being sent.
  After process exit, the next flush records an unresolved reservation as failed with
  an explicit unknown/interrupted outcome and does not resend it, even if its channel
  was disabled or removed. This is at-most-once summary admission, not a guarantee of
  exactly-once provider delivery: an interrupted send may or may not have reached the
  provider. Bounded transport retries retain their existing semantics. Legacy delivery
  records remain readable; tagged private reservation entries are not public delivery
  records. Process-shared journal locks serialize append/compaction, retaining any
  reservation needed by a retained held/final record and every unresolved reservation.
  All active dispatchers must use the updated implementation; an older running binary
  does not participate in these locks.
- **Cooldown.** With a dedupe key and `cooldown_seconds > 0`, a repeat to the same
  channel inside the window is recorded as `suppressed` and not sent. Only successful
  deliveries start a cooldown: a failed delivery (exhausted retries, a refusal, a
  missing credential) leaves the next event free to send (HS2-3EZ1GR). With a delivery
  log, the log is the single source of truth, so the cooldown survives a server restart
  and separate CLI runs. Before any transport work a delivery appends a private
  `cooldown_claim` line under the journal lock; its final record (same id) resolves it.
  While a claim is unresolved, another process dispatching the same key is suppressed,
  so a server and a serverless CLI run racing one key send it once. A claim whose
  process died stops suppressing after the longer of the window and two minutes.
  Without a usable log, the process's memory applies the same rules. The cooldown reads
  the dispatcher's injected clock.
- **Retry.** Retryable failures (network, timeouts, HTTP 408/425/429/5xx, SMTP
  transient codes, plugin crashes) are retried after 2 s and 8 s. Permanent failures
  (bad settings, rejected credentials, other 4xx, a plugin's `retryable: false`) are
  not retried. A missing credential or uninstalled notifier fails without sending.
- **Delivery log.** `${HOTSHEET_HOME}/notification-deliveries.jsonl` keeps one record
  per delivery:
  - ids, time, event, channel, notifier, and rule;
  - outcome, attempts, the error, and the provider message id;
  - project and ticket slug, truncation, and omitted attachments;
  - a 64-bit hash of the dedupe key.

  It never holds a title, body, recipient, or attachment. A failure names a recipient by
  position ("recipient 2 of 3"), and any e-mail address or phone number in an error,
  including one a provider echoed back, is written as `[address]` or `[number]`
  (HS2-KXT6T5). A line written before that is redacted the same way whenever the log
  is read or listed, and compaction rewrites it redacted (HS2-5YSTV3). Past 1,000
  lines it is compacted to the newest 500.

## 32.8 Server event sources

The server's notification router subscribes to the change bus that already carries
every server write and every store-watcher change, including CLI and MCP writes while
the server runs. It routes each event on a blocking worker, so a slow channel never
delays the bus:

| Bus event                              | Notification event                                                                                                                                |
| -------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| ticket `created`/`updated`/`changed`/… | `ticket.status_changed`, `ticket.feedback_needed`, `ticket.blocked`, each only on the transition into that state                                  |
| `permission_asked`                     | `permission.requested` (warning; dedupe per request)                                                                                              |
| `notification` (`POST /notifications`) | `notification`: first line as title, the rest as body, severity and dedupe key carried                                                            |
| `jobs_changed` (Job watcher)           | `job.finished` on a move into `succeeded` except configured program Jobs; `job.failed` on a move into `failed` or `lost` (HS2-FCBYC8, HS2-YT619Z) |
| router minute tick + `digest.schedule` | `digest`: a project's activity digest for its due window, only when the window had activity (HS2-0JTWR2, docs/15)                                 |

The bus carries ids, not before/after states. Transitions are found by comparing the
changed ticket with a snapshot that is seeded from each store's index when the router
starts, before it reads the bus. The first change in a store hosted after startup only
records its baseline. An event with no enabled rule is dropped before any ticket is
read.

**Without a server (HS2-8VAXXA).** When no live server hosts a store, a
`hotsheet-cli` ticket write delivers its own ticket transitions. A live server is one with
an `instances` record for that store root and a live PID. The shared observer in
`hotsheet-notify` snapshots the store's index before the command, diffs it after, and
builds messages with the same `hotsheet_notify::transitions` the server router uses.
It uses the canonical cache path from `hotsheet-index` and the native PID probe
from `hotsheet-process-journal` (HS2-N9JZEB). When a server does host the store,
the CLI stays quiet and the server's watcher routes the write, so nothing is sent twice.
Read-only commands are not watched. A delivery failure is reported on stderr and never
fails the ticket command. `project.stopped` needs the server's timers. The serverless
`hotsheet-mcp --path` backend wraps its writes with the same watch (HS2-FYZ5S9): a
checkout-scoped or provider-qualified tool call is watched once, on the store it resolves
to. A checkout-wide claim watches each candidate store and delivers the winning
store's transition after a successful claim. MCP reads are never watched. The
server router covers MCP shims that proxy a server.
Ticket, permission, and project events carry the checkout ids linked to their store,
and a linked checkout's alias is the project name in the message (HS2-4JG95G).

**Job outcomes (HS2-FCBYC8).** The Job watcher's `jobs_changed` names only the checkout,
so the router keeps each Job's last status per checkout and compares the checkout's
Jobs with it. The first look at a checkout records a baseline and sends nothing, so
startup and a newly added rule never replay old outcomes. A Job created and finished
between two looks is still announced. A Job announces at most once, and a cancellation
(asked for by a person) announces nothing. Configured program Jobs (owned kind
`project-command`, HS2-YT619Z) announce only failure or loss. The shared observer applies
that rule whether a server or a headless observer sends the outcome. The message carries the Job's title, outcome
and duration (`succeeded after 4m 12s`), the checkout as its project, and the checkout's
alias as the project name. It never carries feed lines, steps or the producer's outcome
summary, which may hold local output. Severity is `success` or `error`; the dedupe key is
`job:<id>:<status>`.

**Job outcomes without a server (HS2-N60FGT).** The server router and the producers
that run without it share one observer, `hotsheet_notify::jobs`, so the messages are
identical. When no live server is registered in the machine home's `instances`:

- A one-shot `hotsheet-cli job` command records the baseline before it runs and announces
  what changed after it. That covers `job finish`, the end of `job run`, and a `lost` that a
  reconciling read recorded.
- The machine's Job monitor (HS2-5TC1GQ) compares on every step. It keeps its baseline
  silently while a server runs or no rule wants Job events, so neither a server that stops
  nor a newly added rule replays old outcomes.

Every observer, the server included, first claims an outcome with an exclusive marker,
`notification-job-outcomes/<checkout-component>/<job>.<status>` under the machine home.
The component follows the exact identity binding in [Jobs §33.7](33-jobs.md#337-core-crate-as-shipped-hs2-gchx8v)
(HS2-V9JF3Z). Claim cleanup leaves the long-ID binding intact, and a conflicting
binding suppresses the ambiguous notification. That way a
monitor and a `job finish`, or a server and a monitor, never both send it. Claims of Jobs
that left the store are dropped. A delivery problem is reported on stderr and never
fails the Job command. With neither a server nor a monitor running, a lease that expires
unobserved is announced only when the next Job command or the next server records it as
`lost`; no extra producer watches for it.

**Strict worker starvation (HS2-JXQJKR).** The live assignment authority's
`coordination next` observation claims a `coordination.starving_ticket` event when a
ready ticket remains unmatched by current live idle workers for the project fairness
delay ([05](05-ai-tool-plugins.md), Worker preferences). The authority persists the
attempt in the episode ledger before routing the warning through the same notifier
dispatcher, outside the pool lock. It is the sole event producer with or without a
running server. The message carries the checkout and store, ticket slug and elapsed
unmatched time, with an episode-specific dedupe key. Ordinary rule filters use the
exact selected ticket's current status, category, priority, tags, title and linked
saved-view memberships. The headline and body use the slug and elapsed time. The
authority records `routed`, `no_route`, `delivery_failed`, or `retryable` (a failure
before dispatch). That last state can retry on a later authority `next` invocation,
with at most one attempt per wait. A config repair is not itself a timed retry; the
next invocation uses the current configuration. A restart during an `attempting` state
records `uncertain` instead of replaying a possibly delivered event. Status reads
never announce it. A resolved episode followed by a newly unmatched observation may
announce again after the delay.

`digest` (HS2-D33WPH) is reserved for that producer. Until it ships, scripts and agents
can raise any event with `hotsheet-cli notify send --event <kind>`.

### 32.8.1 Project stopped or stalled (HS2-2MM07G)

The router raises `project.stopped` for each hosted store from ticket **claims**. Every
AI session that follows the Hot Sheet workflow claims the ticket it works on, renews the
lease during long work, and releases it when it stops, whatever its tool or transport.

- **Active.** At least one ticket in the store holds a live claim: a worker and an
  unexpired lease.
- **Stopped (finished).** The last claim was released, and no new claim appeared within
  a 120-second grace. The grace exists so that a worker moving to its next ticket is not
  reported. The message reads "Hot Sheet project _name_ has stopped working on tickets",
  has severity `warning`, and lists the tickets completed during the active period: a
  ticket counts by its completion time, so a later write to a ticket finished before the
  period does not list it (HS2-4ZDTFB).
- **Stalled (stuck).** A claim's lease expired without renewal, so its session stopped
  renewing: it crashed, hung, or halted. The report waits until no live claim remains in
  the store. It then reads "Hot Sheet project _name_ has stalled", has severity `error`,
  and names each expired claim's ticket and worker.

Each active period is reported once; its dedupe key is the store plus the period's
start. A check runs before each new claim is recorded, so a period whose grace already
ended is reported rather than continued. The tracker is seeded from each store's index
when the router starts. It runs with or without a rule, because it also feeds the live
state (§32.8.3); messages are sent only when an enabled rule names `project.stopped`.
Grace and lease deadlines are one event-driven server timer per store; no request polls.
Sessions that never claim tickets produce no signal. The router reads a ticket when it
routes the change, so a claim whose work and release were all written before its
`claimed` change was routed is read already released. That claim is taken from the
ticket's own claim history and still opens (and ends) an active period (HS2-04NWYT).

Two stuck signals cover sessions that still hold claims (HS2-P57XHV):

- **May be stuck (idle).** Claims are held but nothing progressed for the idle window
  (default 30 minutes). Progress is an `activity` or `turn_event` for the store, a ticket
  write that changes its notes, status, phase, title, or details (creating a ticket is
  such a write, HS2-JTTQMY; notes and details compare by content, so an in-place note
  edit or a same-length rewrite counts, HS2-93AD2X), or a newly recorded model response in the store: a Claude
  terminal session's own or one of its background subagents', a Codex terminal's, or a
  driven turn's (HS2-PPZQX9). A Claude subagent hook from any session also counts: its
  start, its stop, or one of its tool calls, reported for the checkout containing the
  session's directory (HS2-X0ZSZ8, `docs/05`). A claim renewal is not
  progress, so a session that keeps renewing while doing nothing is still reported. The
  message reads "Hot Sheet project _name_ may be stuck", has severity `warning`, and names
  the held claims. Each idle episode is reported once, and progress re-arms it.
- **Halted.** When a terminal reports a halt (`terminal_halted`, for example a model at
  capacity), the router looks up the terminal's worker id. That is the id its session claims
  with. Every store where that worker holds a live claim gets "Hot Sheet project _name_: an
  AI session halted", with severity `error`, the ticket, the worker, and the halt reason.

Set the windows with `hotsheet-cli notify project-timing [--grace-seconds S]
[--idle-minutes M]` or `PUT /notification-project-timing`. `--idle-minutes 0` disables idle
detection. They are stored as `project_activity` in `notifications.json`. Recorded
responses count as progress because terminal usage is now recorded as each response
finishes, not when the turn ends (HS2-W2GNTT), and background subagents' transcripts are
followed too (HS2-JW6N67). A session that mostly waits on background agents therefore keeps
progressing (HS2-PPZQX9). A Claude session started outside a Hot Sheet terminal has no
followed transcript. Its installed subagent hooks report instead, so its background agents
also keep the store Active (HS2-X0ZSZ8). Token counts themselves never decide anything.

These state words (Active, Stopped, May be stuck, Stalled, Halted) are also the vocabulary of the
glance surfaces (standby, sidebars, and Stats), which add **Waiting on you**; see
[34-glance-surfaces.md](34-glance-surfaces.md) §34.2 (design only, HS2-3AA1N7).

For example, to push to a phone when any project stops:

```sh
hotsheet-cli notify channel add phone --notifier ntfy --set topic=hs-7f3k
hotsheet-cli notify rule add stopped --event project.stopped --channel phone
```

### 32.8.2 Click-through links (HS2-04J8WS)

Routed messages link to their project and ticket in the client's deep-link form (docs/06,
"Project and ticket deep links"): `<origin>/?project=<id-or-path>&ticket=<slug>`, URL-encoded.

- **Origin.** The origin is `link_base` from `notifications.json`, set with
  `hotsheet-cli notify link-base <URL>` or `PUT /notification-link-base`. Use a LAN or
  public origin when notifications are read on another device. Unset, links use the local
  client's origin recorded in `${HOTSHEET_HOME}/client.json`. With neither, messages carry
  no link.
- **Project.** The project is a linked checkout id when one exists. Otherwise it is the
  store root or project path, which the client also resolves.
- **Placement.** Notifiers with a click field (ntfy `Click`, the Slack button, the Teams
  action, the webhook `url`) carry the link there; others append an Open in Hot Sheet link
  to the body. Spoken output drops it.
- Desktop `hotsheet://` URL handling is pending (HS2-J181T9, docs/06).

### 32.8.3 Live state for glance surfaces (HS2-JTTQMY)

The server keeps one live snapshot per hosted store for the glance surfaces designed on
HS2-CT5EWR: standby, the project and grid sidebars, the stats Right now section, and the
away digest. Its state word comes from the same claim tracker as §32.8.1, so a client and a
notification always agree. The tracker therefore runs whether or not a rule names
`project.stopped`; only its messages wait for a rule.

**State word** (`state`), most urgent first:

| Word             | When                                                                                                                                                             |
| ---------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `halted`         | A worker that holds a live claim reported a halt. It clears when that session resumes, progresses on its claim, or loses its claims.                             |
| `stalled`        | No live claim remains and a lease expired unrenewed. It stays until a new claim starts the next active period or progress arrives after the expiry (HS2-PPZQX9). |
| `may_be_stuck`   | Claims are held and nothing progressed for the idle window.                                                                                                      |
| `waiting_on_you` | A Started ticket waits on an unanswered feedback request; review state and tickets in other columns never count (HS2-JGW031).                                    |
| `active`         | An active period is open, including the release grace, or an AI session worked here without a claim since the last period ended, within the grace (HS2-PPZQX9).  |
| `stopped`        | Nothing else applies.                                                                                                                                            |

`activity.word` carries the tracker's word alone, without Waiting on you.

The word and the last progress shown beside it never disagree (HS2-PPZQX9). Progress after a
stalled lease expired means work goes on, so the store stops reading Stalled. An AI
session working while no period is open (an `activity` or `turn_event`, or a recorded response,
a background agent's included) reads Active until the release grace after it passes, then
Stopped; a ticket write alone moves last progress but never reads Active, so a person's edit
does not. That work does not open a period, so it raises no `project.stopped` report; the one-shot reports above are
unchanged, so a stall already reported stays reported. One event-driven timer re-reads the word
when that grace ends. Glance surfaces that combine several stores pair the word with the last
progress of the stores that show it, never with a busier store's
([34-glance-surfaces.md](34-glance-surfaces.md) §34.6, §34.7).

**Values.** Times are Unix milliseconds, `null` when unknown.

- `activity`: period start, stop time, last progress (the idle detector's definition, so
  claim renewals do not count), the idle deadline, stalled claims, halts, and stuck
  `causes` (§32.8.4).
- `claims`: each live claim's ticket, worker, phase, claim time, lease expiry, and ETA. A
  client computes the ETA overrun locally.
- `workers`: `live` counts distinct workers with a live claim. `expected` comes from the
  coordination worker plan when one exists (HS2-BHPPAS): the unexpired worker sessions registered
  in the `hotsheet-cli coordination` pool of any registered checkout linked to the store whose
  `source_id` is this store (`<git-common-dir>/hotsheet-coordination/state.json`, read on each
  rebuild), united with the live claimants, so a planned worker that never claimed reads as missing.
  Without a plan it counts the workers that held a claim in the current or stalled period. A
  worker that registers without claiming appears at the next rebuild, at most the minute rebuild
  later; clients still never poll.
- `waiting`: the count, plus up to 20 tickets with their reason (`feedback` or `review`).
- Queue runway (the ready Up Next count and an ETA-based estimate) was removed (HS2-5A83MR).
  Clients ignore a `runway` member that an older server still sends.
- `rates.tokens`: tokens per minute averages tokens in plus out over the last 5 whole
  minutes, the current one included. It reads the store's usage JSONL
  ([14](14-metrics-interface.md)) incrementally. Terminal AI sessions record into their
  project's store, not the machine server's bootstrap store, and touch that store's live
  state (HS2-B4EQ87). Claude terminals record each assistant response at its own time as
  it completes, not once at turn end, so a long autonomous turn moves the rate while it
  runs (HS2-SSMDQ1). The snapshot carries the per-minute buckets for the last 8 minutes
  (the rate still averages only the last 5; HS2-G3FYYM), so the gauge decays without another
  read. `bucket_ms` and `buckets` carry the same tokens per fixed 10-second wall-clock bucket
  for the last 8 minutes, empty buckets left out, for the sidebar AI graph (HS2-2W0XBE); an
  older server omits them. `hours` carries 12 dense UTC-hour token buckets ending with the current hour
  (HS2-TRZGT3), built from the same tail, for the Stats projects sparkline; an older server omits it.
- `rates.tickets_updated`: one time per distinct ticket whose last progress write is within
  60 minutes. A new ticket counts. Claim renewals do not.
- Each rate has a rolling 24-hour peak (`peak_per_minute`, `peak_per_hour`) that its gauge
  scales to (HS2-7CS5A4; it was 30 days). The peak is the maximum over the last 24 whole
  UTC hours, the current one included, so a burst stops setting the scale a day later.
  Peaks are per-hour maxima in the store's gitignored, machine-local
  `metrics/local/live-peaks.json`, which keeps only the period's hours. A book from before
  HS2-7CS5A4 holds per-day maxima and is ignored. The first read backfills the token peak
  from today's and yesterday's usage JSONL.

- `ci`: main CI status (HS2-M8HHEA, §32.8.5), the newest shown run a linked checkout reported,
  or `status: unavailable` with every other member `null` when none can be shown.
- `ci_runs` (HS2-D3JJ49): every shown run of the linked checkouts, the newest per branch and
  workflow, newest first, at most 8. A run that cannot be verified is never listed.
- `instance_id` (HS2-23AEMM): the store's stable identity from `hotsheet-store.json`, shared by every
  clone of a Git store, so clients count one store hosted on two machines once. Omitted for legacy
  metadata without one.

**Delivery.** Each change to a snapshot is pushed as one `live_state` change event whose
`live` member is the whole snapshot. It reaches every client on the existing WebSocket or
long-poll stream and replays by cursor. A rebuild follows a ticket write, activity, a turn,
a usage record, a halt or resume, a terminal prompt opening or closing, or a tracker deadline (lease expiry, grace end, idle
window). The server also rebuilds every hosted store once a minute, even when nothing
happened, so a quiet project's rates visibly decay to zero (HS2-MHW3SX). That is a server
timer; clients still never poll. Rebuilds within 250 ms share one. An unchanged snapshot is
not pushed, and a last-progress move under 15 seconds alone does not push. `epoch_ms`
(server start) and `revision` order snapshots across restarts: a restarted server raises its
epoch above the one its predecessor recorded and continues each store's revision above the
recorded one, so a clock that stepped back cannot reorder them. Clients compute ages and
decaying rates from the timestamps. A display timer may re-render, but it never requests.

**Restarts (HS2-MHW3SX).** The inputs that otherwise live only in server memory are kept per
store in the gitignored, machine-local `metrics/local/live-state.json`, beside the peak book,
and restored best effort when the store is seeded. The record (`version` 1) holds the
tracker's state (claims as last seen, the period start, release grace start, completed
tickets, expired leases, last progress, whether the idle episode was reported, the last
period's outcome, halts with their cause detail, the per-ticket progress times, and the
period's workers), each ticket's progress fingerprint with when it was seen (the newest
5,000), and the last `epoch_ms` and `revision`. A record from before HS2-5A83MR may still hold
`eta_samples`; it loads and they are dropped. It is
rewritten atomically after a rebuild only when its content changed. Terminal prompts are not
kept; they are read again from hook state.

- **Claims.** The index wins. A recorded claim the index no longer holds was released while
  the server was down, so the release grace starts at startup. A recorded claim whose lease
  lapsed meanwhile reads Stalled and is reported once, as if the server had seen it lapse.
- **Tickets updated.** Recorded progress times survive. For tickets the index shows written
  in the last hour, the server also reads the ticket's own record (its latest note, its
  completion, verification, or close time, or its creation) and adds it when it is newer, so
  edits made while the server was down count, and a missing or unreadable record still
  recovers most of the rate. Title edits leave no such trace.
- **First edit after a restart.** The recorded fingerprints are the baseline, so the first
  edit is progress and a renewal is not. For a ticket without one, a content write
  (`created`, `updated`, `closed`, `moved`) is progress, and a claim-only or watcher-observed
  write (`claimed`, `renewed`, `released`, `assigned`, `changed`) is progress only when the
  ticket's own record shows progress in the last 2 minutes. Fingerprints use a stable
  FNV-1a hash so they stay valid across builds.
- An unreadable record or one of another version is ignored, and the store starts as before
  from its index alone. Token rates need no record: they are re-read from the usage JSONL.

**Reads.** `GET /live-state` returns every hosted store, and `GET /stores/{store_id}/live-state`
returns one. Clients read them only when a stream connects, reconnects, or overflows. The
headless form is `hotsheet-cli live-state [--all]`, which prints the selected store's
snapshot (or every hosted store's) from the local server. The tracker lives in the server,
so there is no serverless form.

The web client keeps the snapshots in `clients/web/src/live-state.ts`
(`createLiveStateStore`). Its pure helpers (`tokensPerMinute`, `ticketsUpdatedPerHour`,
`progressAgeMs`, `etaOverrunMs`, `gaugeFraction`, `aggregateLiveStates`, `pausedUntilMs`,
`awaitingInputCauses`) give glance surfaces their numbers. The all-projects gauges scale to the
sum of the stores' peaks, and the workspace grid sidebar's project gauges share that scale
(HS2-VFQM4D).

### 32.8.4 Stuck causes (HS2-EGKKA0)

`activity.causes` says why a worker that holds a live claim in the store is not moving, using
only what the AI tools report. Each cause has `kind`, `worker`, `terminal` (the Hot Sheet
terminal to open, `null` when unknown), and `since_ms`. Usage-limit pauses come first, then
prompts, each oldest first. A cause never changes the state word, so notifications and clients
keep one vocabulary; a glance surface shows the cause in place of the word it refines
([34](34-glance-surfaces.md) §34.2).

**Usage-limit pause** (`usage_limit`). A terminal halt (§32.8.1) whose tool error type is a
usage or rate limit: Claude's `StopFailure` `rate_limit`, or a Codex rollout's
`usage_limit_exceeded` ([05](05-ai-tool-plugins.md), halted sessions). Neither tool sends a
structured reset time, so `resets_at_ms` is read from the halt message when its instant or
time zone can be resolved (HS2-Z28AD3):

| Form                                                  | Example                                       |
| ----------------------------------------------------- | --------------------------------------------- |
| Claude's legacy pipe and Unix time                    | `Claude AI usage limit reached\|1794023400`   |
| An RFC 3339 instant                                   | `try again at 2026-11-07T03:10:00Z`           |
| A relative time after "reset(s) in" or "try again in" | `resets in 2h 15m`, `try again in 45 minutes` |
| A time of day that names UTC or GMT                   | `resets 3pm (UTC)`                            |
| A time of day with an IANA zone                       | `resets 3pm (America/Los_Angeles)`            |
| A time of day in the host's discoverable local zone   | `try again at 3:10 PM`                        |

A time of day must end its clause: the message or sentence ends, or a new line or a separator
(`·`, `∙`, `•`, `|`) starts the next part, so `resets 3pm (UTC) or later` is not a stated reset.
Zone abbreviations such as `PST` and offsets such as `UTC+2` are not resolved.

An unknown zone, an undiscoverable local zone, or a daylight-saving gap or repeated local
hour yields `resets_at_ms: null`: the reset is unknown, never guessed. A
reset more than 5 minutes before the halt or more than 8 days after it is also unknown. The
cause ends with its halt: the session resumes or prompts again, it progresses on its claim,
or it loses its claims. A reset time passing does not end it, because the session still
waits for a new prompt.

**Awaiting input** (`awaiting_input`). The terminal's session waits for the user at a prompt
its hooks reported. `prompt` is `question` for an `AskUserQuestion` the terminal reported
(`POST /terminals/{id}/question`) and not yet answered, and `permission` for a pending
bridged permission request (`POST /permissions/ask`) whose connection is the session id the
terminal's AI session reported. Prompts are not read from terminal output, so a tool without
these hooks reports no prompt cause. The router re-reads the prompts after each
`terminal_question`, `permission_asked`, `permission_resolved`, or `terminal_ai_connection`
event, with one terminal list per event. The cause ends when the question is answered or
withdrawn, the permission is resolved or its hook disconnects, or the session ends. A prompt
belongs to its terminal's worker, so it shows in every store where that worker holds a live
claim, including a claim made after the prompt opened.

### 32.8.5 Main CI status (HS2-M8HHEA, HS2-D3JJ49)

The server has no CI source of its own and never polls one. The tool that already watches CI
reports each run it learns about: `scripts/ci-gate.mjs status`, an integrator waiting in
`final_testing`, or a user's hook for any CI that can run a command. No inbound exposure or
public URL is needed, and the source is independent of the ticket provider.

- **Report.** `POST /checkouts/{reference}/ci-status` (authenticated like every local route)
  takes `status` (`queued`, `in_progress`, `success`, `failure`, or `cancelled`) and optional
  `branch`, `sha` (7 to 64 hex characters), `run_url` (http or https), `workflow`,
  `started_at_ms`, and `finished_at_ms` (finished runs only, not before the start). The server
  stamps `reported_at_ms`. The headless form is `hotsheet-cli ci report`, with one flag per
  member (`--status`, `--branch`, `--sha`, `--run-url`, `--workflow`, `--started-at-ms`,
  `--finished-at-ms`) and `--checkout <ref>`; without `--checkout` it reports for the checkout
  of the current directory that links the selected store.
- **Order.** One run is kept per checkout id, branch, and workflow (HS2-D3JJ49), at most 8 per
  checkout; past that the oldest is dropped. A report missing the branch or workflow is its own
  pair. A report whose run started before the stored run of its pair is stale, and so is a
  non-terminal report of the same run (same `sha` and `workflow`) after a terminal one; a stale
  report leaves the stored run unchanged and answers `applied: false`. Without both start times
  the later report wins. The answer also names the stored run and the hosted stores linked to the
  checkout.
- **Live state.** Each store's `ci_runs` lists every shown run among its linked checkouts: the
  newest per branch and workflow across checkouts, by start time and then report time, newest
  first, at most 8, each with its reporting `checkout`. `ci` is the first of them, or
  `unavailable`. An applied report rebuilds every linked hosted store's snapshot, so it reaches
  clients as the usual `live_state` event; nothing is pushed for a stale one.
- **Persistence.** Runs are kept in the machine-local `<machine home>/ci-status.json`
  (`version` 2: a list of runs per checkout, each with its verification) and read again after a
  restart. A `version` 1 file (one run per checkout, from before HS2-D3JJ49) is migrated on load:
  each run becomes a one-run list and active runs are hidden until a watch confirms them. A `version` 2
  active row with a legacy report-only deadline also stays hidden. The next write saves `version` 2.
  An unreadable file or one of another version is ignored, and the stores start as `unavailable`.
  The activity digest's Main CI section (HS2-JK134R, [15](15-activity-narration-interface.md)
  §15.4.1) reads the finished `main`/`master` runs here: the server from memory, and
  `hotsheet-cli digest` from this file, read-only.
- **Reporters (HS2-W4BC5Q).** `node scripts/ci-gate.mjs status`, which integrators run while
  a ticket waits in `final_testing`, reports the branch's newest full `CI` run (any status:
  queued, running, passed, failed, or cancelled; GitHub conclusions such as `timed_out` count
  as failed) through `hotsheet-cli ci report` before it reads coverage. It is best effort: with
  no local server or no `gh`, nothing is reported and the gate's output and exit status are
  unchanged. The script itself reports only when it runs; a run it reports while queued or running
  is followed to its end as below.
- **Following a reported run (HS2-CC7TCB).** Every reporter reports a run when it learns of it, so
  a run reported queued or running stayed that way when nobody reported its end, and the chip
  counted "running" for hours after the run failed. The server now hands such a run to the GitHub
  Actions watch Job (HS2-3R9V0R, [33](33-jobs.md) §33.9), which the machine's Job monitor follows to
  its end; the server still never polls.
  - **Where.** The hand-off is in the route, not in `ci-gate.mjs`: every reporter, including
    `hotsheet-cli ci report` (the headless path) and a user's hook, reaches the route, and only the
    server holds the result.
  - **When.** An applied `queued` or `in_progress` report whose `run_url` is a GitHub Actions run
    page (`https://github.com/<owner>/<repo>/actions/runs/<id>`, or the same on the host of
    `HOTSHEET_GITHUB_API_URL`), with a full 40-character `sha`, a `branch`, and a `workflow`. The
    watch's target is that commit, workflow, and branch, in the page's repository. A retained watch
    with a verdict other than green is watched again (`rewatch_ci`, a re-run); a green commit is not
    followed again.
  - **How.** The server makes sure the Job monitor runs (HS2-VVHVF0), then a server thread waits on
    the Job store's file changes. On a verdict it records the finished run through the same
    record-and-push path as a report: green as `success`, red as `failure`, a cancelled covering run
    as `cancelled`. The report carries the run's head commit, its page, and its `created_at` and
    `updated_at` as start and finish (the same start `ci-gate.mjs` reports, so the finished run
    replaces the in-flight report of the same run; for the reported commit's own run, a later start
    the reporter gave is kept so the verdict is never refused as older). A superseded commit, an unknown commit, a lost
    observer, or a stopped watch names no finished run: the run becomes unverifiable (below).
  - **Bounds.** A run is followed for 6 hours after its report, GitHub Actions' default job timeout;
    then the follower asks the watch to stop watching. A restarted server follows again the stored
    runs still in flight that were reported within that time.
  - **Re-check after a restart (HS2-7PSBHQ).** A stored run still in flight that was reported
    before that window (its follower never started: an older server, no token then, or a server
    stopped for the whole run) is re-checked once when the server starts. A retained watch of the
    same target with a verdict records that verdict at once; otherwise the watch is ensured again and
    followed for at most 15 minutes, enough for the monitor's first observations of a run that ended
    long ago. The server still never polls. HS2-D3JJ49: the run is hidden while it is re-checked,
    and shown again only when the watch reads it at the provider. With no token, no monitor, or
    another CI's run, nothing is re-checked, and the run stays hidden.
  - **Not followed.** Another CI's URL, a run without the fields above, a run this server already
    follows (`follow: following`; `ensure_ci_watch` also keeps one Job per target across processes),
    no GitHub token (`GH_TOKEN`, `GITHUB_TOKEN`, or a successful `gh auth token`, checked at most
    every 15 minutes and never read; `follow: no_token`), or a server that starts no Job monitor
    (`follow: off`, every test build). The run is still stored, and shown for the report's trust
    window (below).
  - The answer's `follow` says which applied: `started`, `following`, `none`, `no_token`, or `off`.
- **Verification (HS2-D3JJ49).** The maintainer's rule: a run that really cannot be verified shows
  nothing, while a temporary network or service problem does not hide it. Each stored run carries
  `verification`, decided by one pure transition function (`CiRun::verify`):
  - **verified**: the watch observed the reported run id at its provider, or the run finished. Starting
    a watch still leaves the report hidden until its first successful observation.
  - **transient**: a previously verified run's watch hit a network error, a server error, or a rate
    limit (the watch Job's `watch: retrying`), or its monitor was lost. The last known status stays
    shown while the Job monitor retries with bounded backoff. A first failed observation leaves a
    run hidden. The server follower wakes on Job-store changes.
  - **unverifiable**: there is no observation for an active run, the server cannot follow it (another
    CI, no GitHub token, no Job monitor), or its watch ended without a finished run (404, a superseded
    commit, or the follow window closing). An active report without a usable watch stays hidden from
    the moment it arrives. On restart, a run reported more than 2 hours ago needs a fresh check.
  - Live state omits unverifiable runs from the sidebar and Stats. The record stays stored until a
    newer report replaces it or it is cleared. The existing `verify_by_ms` response member is `null`
    on the current server. Clients preserve their prior deadline behavior for older servers.
- **Clearing runs (HS2-7PSBHQ, HS2-D3JJ49).** `DELETE /checkouts/{reference}/ci-status` forgets
  runs stored for a checkout: every run, or only those matching all of `reported_at_ms`, `branch`,
  and `workflow`, so a newer report is kept. The answer names the checkout, whether it `cleared`,
  the newest run still stored (or `unavailable`), every run still stored (`runs`), and the linked
  stores, whose live state is pushed again. It is idempotent, and the next report stores a run
  again; the provider keeps the run itself. The headless form is
  `hotsheet-cli ci clear [--checkout <ref>] [--reported-at-ms <ms>] [--branch <name>] [--workflow
<name>]`, and the project sidebar's Live section offers **Clear CI Status** for each shown run
  ([34](34-glance-surfaces.md)).
- **Other CI systems.** Any CI that can run a command on the developer's machine, or a local
  watcher that learns of a run, reports it the same way, for example:
  `hotsheet-cli ci report --status success --branch main --sha <commit> --workflow <name>
--run-url <link> --started-at-ms <ms> --finished-at-ms <ms>`. Report `in_progress` when a
  run starts and the outcome when it ends; the server keeps the newest run per checkout, branch, and
  workflow. When Hot Sheet has no watcher for that provider, finished outcomes appear and active
  reports stay hidden.
- **Limit.** Status is only as fresh as the last report or watch read. The Stats Right now tile
  (HS2-E16ZEK) renders the newest shown run; the project sidebar Live section (HS2-57BYEA) renders a
  chip per run in flight and a row per shown run (HS2-D3JJ49).

## 32.9 Headless CLI and REST API

Both call the same `hotsheet_notify::admin` workflow, and every operation is
idempotent.

| CLI (`hotsheet-cli notify …`)                                                                                                                                                | REST                                                         |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------ |
| `notifiers [--json]`                                                                                                                                                         | `GET /notifiers` (with `load_errors`)                        |
| `config [--json]`                                                                                                                                                            | `GET /notification-config`                                   |
| `channel add <id> --notifier <n> [--label] [--set k=v]… [--disabled] [--quiet HH:MM-HH:MM [--quiet-zone <IANA> \| --quiet-offset +HH:MM] --quiet-errors] [--max-per-hour n]` | `PUT /notification-channels/{id}`                            |
| `channel secret <id> <field>` (prompt or piped stdin)                                                                                                                        | `PUT /notification-channels/{id}/secrets/{field}`            |
| `channel enable\|disable <id>`                                                                                                                                               | `PUT /notification-channels/{id}` with `enabled`             |
| `channel remove <id>`                                                                                                                                                        | `DELETE /notification-channels/{id}`                         |
| `channel trust <id>` (approve the external plugin as it is now)                                                                                                              | `POST /notification-channels/{id}/trust`                     |
| `channel test <id> [--json]`                                                                                                                                                 | `POST /notification-channels/{id}/test`                      |
| `rule add <id> --event … --channel … [filters incl. --text, --view] [--cooldown s]`                                                                                          | `PUT /notification-rules/{id}`                               |
| `rule remove <id>`                                                                                                                                                           | `DELETE /notification-rules/{id}`                            |
| `send --title … [--body\|--body-file] [--channel] [--event] [--attach]…`                                                                                                     | `POST /notifications` (published events route through rules) |
| `link-base [URL] [--clear]` (show, set, or clear the link origin)                                                                                                            | `PUT /notification-link-base` (`{"url": …}` or `null`)       |
| `project-timing [--grace-seconds S] [--idle-minutes M]`                                                                                                                      | `PUT /notification-project-timing`                           |
| `deliveries [--limit] [--json]`                                                                                                                                              | `GET /notification-deliveries?limit=`                        |

- `--set` values are parsed by the field's type; lists are comma-separated. A secret
  field passed to `--set` is refused, and the error names the `channel secret` command.
- Re-adding a channel with the same notifier keeps the credential references it
  already has.
- Removing a channel also removes rules left without a channel, and deletes the
  `notify-<channel>-<field>` credentials Hot Sheet stored for it.
- `send` and `channel test` exit non-zero when a delivery fails.

### 32.9.1 Web settings (HS2-DPBJJA)

App Settings → **Notifications** (Lucide `bell`) sits with the app categories, because the
configuration is machine-wide. It runs the same REST administration as the CLI. Top to
bottom, it shows:

- **Delivery options.** Link origin, "stopped after" seconds, and "stuck after" minutes,
  each saved on change.
- **Channels.** Each row has the notifier icon, the channel name, the notifier, and a
  Disabled badge. Its menu offers Send Test, Edit…, Enable or Disable, Approve Plugin (for
  an external plugin), and Remove.
- **Rules.** Each row shows the event names and a "To …" summary of channels and filters.
  Its menu offers Edit… and Remove.
- **Recent deliveries.** The last 20 records, with outcome icons and a Refresh action.

Channels and rules are one selectable settings list (HS2-Q10YY2, HS2-JK2XD0). Click,
Cmd/Ctrl-click and Shift-click select, and a Shift range runs from the channels into the
rules. Double-click edits. No row has its own "…": right-click, Shift+F10 or the
context-menu key, and the workspace toolbar's "…" ("More Actions for Selected Channels and
Rules") open one selection menu. For one row it holds that row's menu above. For several
it holds batch verbs for each kind: Send N Tests, Enable N or Disable N Channels (only the
ones it changes), Remove N Channels, and Remove N Rules. A batch makes one change per row,
keeps going past a refusal, shows one toast, and re-reads once; refusals stay on the page,
named. Rows a re-read drops leave the selection, which belongs to the app, not the open
project. The workspace toolbar carries Add Channel… and Add Rule… pills ("Channel…" and
"Rule…" when compact); Add Rule… stays disabled until a channel exists. They are two pills
until Kerf offers a pill-shaped menu trigger (KF-MN8PV8), as Settings › Commands has.

**Channel dialog.** Add Channel… and Edit… open a modal dialog whose fields are generated
from the notifier's settings schema:

- text, number, or comma-separated list inputs;
- a switch for a boolean;
- a select for a choice;
- a password input for a credential.

A choice the person makes in the open dialog stays chosen until it is saved or the dialog
closes, even when the dialog re-renders on a resize (HS2-XCZY10).

A credential input never shows a stored value ("Stored; leave empty to keep it"), and it is
written only through the secret route. Quiet hours and the hourly limit sit below. A
**Quiet Time** select offers "No quiet time" (the default for a new channel; saving removes any
window) or "Daily quiet hours", which reveals the window's times and zone, starting at 22:00 to
07:00 for a new window (HS2-WVJNYM).
**Quiet From** and **Quiet Until** are selects of every quarter hour, shown in the device's own
clock format (for example "10:00 PM" where the locale uses a 12-hour clock, "22:00" where it
uses 24 hours) and saved as `HH:MM`; a saved time off that grid, such as one set from the CLI,
stays a choice (HS2-NNC8BG). The quiet-hours **Time Zone** defaults to the device's zone, labeled "Local time zone
(America/New York)", and lists every zone the browser knows; a window saved with only a
fixed offset keeps it as a "Fixed offset" choice until another zone is picked. The CLI's
`--quiet` likewise defaults to the machine's local zone unless `--quiet-zone` or
`--quiet-offset` names one (HS2-9T27WQ).

**Rule dialog.** Choose events and channels with checkboxes; filter by ticket text, tags,
statuses, categories, priorities, and projects, a minimum severity, and a cooldown. **In
Saved Views** lists every open project's saved views ("Project · View"); checking several
matches any of them (HS2-DNQFB8). A view the rule names that no open project offers, such as
one set from the CLI for a closed project, stays listed by its `checkout/view` id, so editing
keeps or removes it deliberately. The rule summary lists categories, priorities, and views.
Saving an edited rule keeps its enabled or disabled state, as an edited channel does; a new
rule starts enabled (HS2-HKVVQQ).

**Saving and refresh.** Both dialogs submit explicitly, because the server validates the
whole channel or rule. A refusal stays in the dialog with its reason. A second Save while
one is in flight sends nothing. When the person dismissed the dialog, or opened another one,
before its save answered, the answer leaves the dialog now shown alone and a refusal is
announced as a toast instead (HS2-YAME3D). The category re-reads from the server when it
opens and after each change, and nothing polls; an older read that answers after a newer one
is ignored. A channel stays busy until every action started on it has finished (HS2-YAME3D).

## 32.10 Built-in notifiers

| Notifier  | Formats                | Limits                                                      | Settings                                                                                                   |
| --------- | ---------------------- | ----------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------- |
| `speak`   | plain (audio)          | 400-byte utterance; no title field; no attachments          | `voice`, `rate` (wpm), `command` (custom program and arguments), `timeout_seconds`                         |
| `ntfy`    | Markdown, plain        | title 250 B, message 4,096 B; one attachment ≤ 15 MiB       | `server` (default `https://ntfy.sh`), `topic` (required), `token` (secret), `priority`, `tags`             |
| `email`   | HTML + plain, mixed    | subject 200 B, body 200 KB; ≤ 10 attachments, 10 MiB total  | `to` (list, required), `from`, `smtp_host`, `smtp_port` (587), `security`, `username`, `password` (secret) |
| `webhook` | JSON (Markdown body)   | title 500 B, body 64 KB; no attachments                     | `url` (secret, required), `method` (`POST`/`PUT`), `signing_secret` (secret)                               |
| `slack`   | Slack mrkdwn           | header 150 B, section 3,000 characters; no attachments      | `webhook_url` (secret, required)                                                                           |
| `teams`   | Adaptive Card Markdown | title 250 B, body 20 KB; no attachments                     | `webhook_url` (secret, required)                                                                           |
| `twilio`  | plain (SMS)            | 1,600 B; no title field; no attachments (MMS is HS2-K57DK0) | `account_sid`, `auth_token` (secret), `from`, `to` (list), `api_base`                                      |

- **`speak`** runs `say` on macOS, `spd-say --wait` on Linux, and System.Speech through
  PowerShell on Windows, where the text is read from stdin. It never uses a shell, and
  `command` overrides the program.
- **`ntfy`** maps severity to priority when `priority` is `auto`: info and success
  become 3, warning 4, error 5. It also adds severity tags, sends `Click`, and sets
  `Markdown: yes`. With an attachment it sends a PUT with the file as the body and
  RFC 2047-encoded `Message` and `Title` headers. A public topic is readable by anyone
  who knows its name.
- **`email`** uses SMTP through rustls (`starttls`, implicit `tls`, or `none` for a
  local relay only) and sends multipart/alternative plus attachments to every
  recipient.
- **`webhook`** sends the rendered message as JSON: event, severity, title, Markdown body,
  format, url, project, ticket facts, and truncation flags. With a `signing_secret`, it
  adds `X-Hotsheet-Timestamp` and `X-Hotsheet-Signature: sha256=<hex>`, an HMAC-SHA256
  over `<timestamp>.<body>` that a receiver recomputes to verify the sender.
- **`slack`** posts Block Kit to an incoming webhook: a header, a section with the body
  converted to Slack mrkdwn (`*bold*`, `_italic_`, `<url|text>`, `•` bullets, with `&<>`
  escaped), an Open in Hot Sheet button, and a plain `text` fallback.
- **`teams`** posts one Adaptive Card 1.4 to a Teams workflow webhook. The title is
  colored by severity, the body stays Markdown, and the link becomes an Open URL action.
- **`twilio`** sends one SMS per recipient through the Messages API with HTTP basic auth.
  An `MG…` sender is used as a messaging service. If some recipients received the
  message and others failed, the failure is permanent, so a retry never re-texts the
  recipients who already got it.

## 32.11 Privacy and security

- Credentials stay in the OS-backed key registry and appear in configuration only as
  key names. REST never returns them.
- The delivery log records shapes, not content (see Customer Data Hygiene in
  `AGENTS.md`).
- A notification goes only where the user configured it. Ticket titles and blocked
  reasons are part of the message, so a channel to a shared destination shares them.
- Email HTML neutralizes raw HTML from ticket text.
- A request's `Debug` output never shows a credential (HS2-CQNE4E). Header names stay
  visible, but the values of `Authorization`, cookie, and signature headers, and of any
  header whose name contains a token, key, auth, or secret word, print `<redacted>`. The
  URL keeps only its scheme and host, because Slack, Teams, and webhook URLs are
  themselves secrets. The body prints as a byte count. A transport failure such as DNS,
  TLS, or a refused connection is reported without the URL. The bytes sent are
  unchanged.

## 32.12 Status and follow-ups

| Item                                                                        | Status  | Ticket     |
| --------------------------------------------------------------------------- | ------- | ---------- |
| Contract, rendering, built-ins, external plugins, rules, router, CLI, REST  | Shipped | HS2-R5HTZN |
| Web settings for channels and rules                                         | Shipped | HS2-DPBJJA |
| Webhook, Slack, Teams, SMS notifiers                                        | Shipped | HS2-97ZHMM |
| MMS image attachments through Twilio                                        | Planned | HS2-K57DK0 |
| External plugin digest trust gate                                           | Shipped | HS2-208RB1 |
| Text, checkout, quiet-hour, and rate-limit filters                          | Shipped | HS2-4JG95G |
| Saved-view rules                                                            | Shipped | HS2-G8NXNC |
| Batched summaries of held messages                                          | Shipped | HS2-CFMSP2 |
| Choosing saved views, categories, and priorities in the web rule dialog     | Shipped | HS2-DNQFB8 |
| Click-through links                                                         | Shipped | HS2-04J8WS |
| Configuration write lock                                                    | Shipped | HS2-YGNDET |
| Transitions without a running server (CLI)                                  | Shipped | HS2-8VAXXA |
| Transitions from serverless MCP writes                                      | Shipped | HS2-FYZ5S9 |
| `digest` producer                                                           | Planned | HS2-D33WPH |
| `project.stopped` producer (claims: finished and stalled)                   | Shipped | HS2-2MM07G |
| `job.finished` and `job.failed` from the server's Job watcher               | Shipped | HS2-FCBYC8 |
| Job outcomes without a running server (CLI and Job monitor)                 | Shipped | HS2-N60FGT |
| Idle-while-claimed and halted-session signals; configurable windows         | Shipped | HS2-P57XHV |
| Main CI status in the live state, reported locally                          | Shipped | HS2-M8HHEA |
| Credentials redacted from request `Debug` and transport errors              | Shipped | HS2-CQNE4E |
| `notifier` plugin contract, `hs-notifier`, conformance over both transports | Built   | HS2-MSZSQ8 |
| Built-in channels delivered through the approved `notifiers` package        | Planned | HS2-4JVJEV |
| Third-party notifier packages, legacy deprecation, author upgrade path      | Built   | HS2-V9TA0W |
| Built-in clients moved out of the host crate; notify-host policy            | Built   | HS2-PT5ZYX |
