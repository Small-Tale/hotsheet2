# 16. Pluggable Ticket-Provider Interface

> **Status: Shipped core provider interface.** Hot Sheet's Git-backed files
> remain the default and fullest-featured provider. GitHub Issues, GitLab Issues,
> and Jira can hold the authoritative ticket records directly (HS2-ZVZP80,
> HS2-A90JRH, HS2-JAXS4Z). Capabilities vary by provider (§16.4). §16.1 describes
> shipped runtime-loaded operations, including GitHub webhook issue rereads,
> and the remaining migration verification (HS2-5P32MR).
> This supersedes the sync-first design (HS2-CARMDM).

## 16.1 Product rule

Teams should not have to adopt and reconcile a second issue tracker just to use Hot
Sheet's worklist, clients, CLI, MCP tools, or AI workflows. All those surfaces operate
on a normalized ticket API. A project connects one or more ticket providers:

- **`git` (default):** the current Markdown/frontmatter files, git history, semantic
  merges, offline writes, and git-native coordination.
- **`github`:** GitHub Issues is authoritative; issue numbers, labels, assignees,
  comments, and close state are read and written in GitHub.
- **`gitlab` / `jira`:** the corresponding tracker is authoritative using the same
  host contract and provider-specific mapping.

No external-provider connection implicitly creates a git ticket store. A project/code
repository may connect to multiple ticket systems—for example GitHub Issues for public
bugs, Jira for company planning, and a local git provider for private scratch work.

The runtime migration (HS2-5P32MR) uses separate GitHub, GitLab and Jira executables.
Their first-party dispatcher (HS2-PJQ0MQ, HS2-5P32MR) scopes configured provider
instances by connection ID. It forwards reads, edits, notes, claims, trash, and
attachment operations to the existing provider APIs. Capabilities and query fields
reflect the provider calls behind those RPCs. Uploads stage contiguous chunks
until commit and discard an incomplete stage without calling the provider.
Desktop preparation stages the three executables and manifests under the app's
`ticket-sources` resources. The macOS bridge discovers that directory from the
running app bundle and passes it to the server it launches. The standalone package
stages the same manifest and executable pairs beside the CLI and server. In either
layout the server registers the three manifests under the normal digest-approval
policy. Configured CLI commands in a standalone prefix use the packaged runtime
when its exact bytes have explicit digest approval. A missing package or approval
uses the native provider. The standalone server also uses approved GitHub, GitLab,
and Jira packages for provider ticket details and collections. Each read opens its
own process so a subsequent request can adopt a changed endpoint or credential.
The host refreshes GitHub App credentials and rechecks the selected connection
before starting that process. Collection tickets cross the protocol as individual
items, preserving the list filter, row bound, and truncation indicator. A package
without streamed collections uses the native list. Bounded checkout lists use
installed keyset reads when the package advertises them. The host continues to
merge sources and owns the outward continuation cursor. The host also owns the
Jira outbox and pending projection. An approved Jira runtime declaring
write-behind supplies the underlying reads, with native fallback for older
packages. Approved GitHub, GitLab and Jira packages advertising Create also
handle normal ticket creation after the host validates the request and selects
the connection. GitHub App refresh completes in the host first. Jira creation
is immediate with the outbox enabled. A dispatched error, including a Jira
readback error after an accepted write, returns to the caller directly.
An approved package advertising Close also handles the standalone and checkout
close routes. The host resolves duplicate references and checks AI completion
confidence and remote commits before dispatch. Older packages use native close.
Approved packages reporting update timing handle ordinary field-only PATCH
requests. Packages advertising compound note appends can also write a note after the field
update in the same HTTP request. The host keeps the existing `Server-Timing`
phases, qualified stale-token conflict, and feedback-target validation. A
stale field update stops before the note write. A failure after dispatch is
returned to the caller without replaying the mutation through the native path.
Older packages and existing-note edits use the native update route.
The provider-scoped assignment route uses an approved package advertising
assignment. Changing and clearing assignees preserve each provider's roster
identity and response. Older packages use the native route. Unsupported
review requests and provider-specific assignment limits remain explicit.
The credential-user assignment route uses its own advertised support. It can
dispatch to an approved GitLab package even though arbitrary assignee edits
are unsupported there. The GitLab source preserves other assignees, avoids a
write if the credential user is already assigned, and refuses an incomplete
numeric roster. Earlier packages use the native credential-user route.
The provider-scoped and checkout-scoped Trash Restore routes use exact
approved packages that advertise Restore. They preserve native prior status
and provider tags. An active ticket receives the same typed refusal without
an upstream mutation. Older packages use native Restore.
Manual checkout Empty Trash uses an approved first-party package when it
advertises both streamed queries and permanent Trash deletion. The host
keeps the same purged, retained and unavailable report and the provider
rechecks each issue’s status before deletion. Older packages use native
deletion. The scheduled retention sweep still uses the native route.
Checkout attachment downloads by ID or filename and original-media reads can
use an approved first-party package advertising attachment streaming. The
same qualified source supplies metadata and bytes, with the host retaining
visibility checks and HTTP Range handling. Earlier packages use the native
read path.
The server authenticates GitHub webhook deliveries against the bound source.
Its authoritative issue reread uses the exact approved package when it
supports the detail route, with native detail as the pre-dispatch fallback.
Signature validation, source rechecks, deduplication and event publication
remain in the server. Jira (`X-Hub-Signature` HMAC) and GitLab (`X-Gitlab-Token`)
deliveries use the same reread and event path (HS2-J3N1TR); see
[04](04-core-server-cli.md) for setup.
Server-hosted orchestration reads ticket detail through the exact approved
first-party package when it supports resolved detail. The host checks the
checkout's selected source before admission and verifies the returned ticket
identity. Target lists can use an approved package advertising cursor pages.
The same cursor remains usable if package approval changes. The host preserves
filters and rejects a reply larger than the requested page. Operation lookup can
use the exact approved package advertising FindTransfer, keeping the original
operation ID and source provenance. Hosted creates use one admitted package
for the lookup and write when it advertises FindTransfer and supports Create.
Hosted updates resolve an accepted ticket ID on the admitted package and
preserve the expected concurrency token in the Update call. The native provider
handles operations whose package is unapproved or lacks the required capability
(HS2-5P32MR).
The shared first-party adapter projects saved connection metadata into the runtime
configuration and accepts the token resolved by the host. It keeps key references
and webhook configuration in the host and preserves the connection's qualified ID.

## 16.2 Provider identity and ticket references

A configured provider connection has a stable project-scoped id and a discoverable
locator:

```jsonc
{
  "id": "github-main",
  "provider": "github",
  "locator": "small-tale/hotsheet2",
  "name": "GitHub issues",
  "default": true,
  "settings": { "credential": { "secret": "github-small-tale" } },
}
```

The durable identity of a ticket is **`(connection_id, native_id)`**. Hot Sheet also
returns a stable, displayable reference such as `github-main#482` or `jira-eng:ENG-42`.
The git provider continues to expose its existing short slugs (`HS2-ABC123`) and
ULIDs. Providers must resolve their own references; the host must not assume every
tracker uses ULIDs, globally unique slugs, or file paths.

Cross-ticket fields such as `blocked_by` carry qualified references whenever the
target belongs to another connection. A project registry makes connection ids and
locators discoverable to clients and agents.

## 16.3 Normalized model, not a lowest-common-denominator schema

The host exposes one normalized `Ticket`, `TicketDraft`, `TicketPatch`, `Note`, and
`TicketQuery` vocabulary. Providers map native records to that vocabulary and retain
provider-native metadata needed for lossless updates (for example GitHub node ids,
Jira transition ids, ETags, or cursors). The normalized model includes the Hot Sheet
workflow concepts used across clients and automation: title/details, open/closed
outcome, status, category, priority, tags, Up Next, assignment/review, dependencies,
notes, attachments, timestamps, and coordination.

This is not permission to emulate unsupported fields in an invisible second ticket
store. A provider must do one of the following, declared per capability:

1. map the concept to an ordinary native field;
2. store it through an explicit provider-native extension configured by the team
   (labels, Jira custom fields, a namespaced issue-body block, etc.);
3. report it unsupported/read-only.

Clients and automation degrade deliberately based on capabilities. They do not show a
successful control whose result cannot be persisted by the authoritative provider.
Explicit follow-up relations (HS2-2Z11A5) use qualified
`@project/connection:native` identities. A Git source persists its outgoing links;
external source providers currently report relation writes unsupported. A follow-up
target may live in any connected source, including an external provider.

## 16.4 Host contract and capabilities

`hotsheet-ticketing` owns the provider-neutral domain contract. A provider supplies
identity, capabilities, mapping, and CRUD/query behavior; clients never call provider
APIs directly.

```rust
trait TicketProvider {
    fn descriptor(&self) -> ProviderDescriptor;
    fn capabilities(&self) -> ProviderCapabilities;

    fn query_page(&self, query: &TicketQuery, cursor: Option<&str>, limit: usize)
        -> Result<ProviderTicketPage>;
    fn summary(&self, now: &str, day_starts: &[String]) -> Result<ProviderTicketSummary>;
    fn get(&self, id: &NativeTicketId) -> Result<Ticket>;
    fn create(&self, draft: &TicketDraft) -> Result<Ticket>;
    fn update(&self, id: &NativeTicketId, patch: &TicketPatch) -> Result<Ticket>;
    fn add_note(&self, id: &NativeTicketId, note: &NoteDraft) -> Result<Note>;
    fn edit_note(&self, id: &NativeTicketId, note_id: &str, text: &str) -> Result<Ticket>;
    fn delete_note(&self, id: &NativeTicketId, note_id: &str) -> Result<Ticket>;

    // Optional operations are guarded by capabilities.
    fn claim(&self, id: &NativeTicketId, claim: &ClaimRequest) -> Result<Claim>;
    fn watch(&self, cursor: Option<&Cursor>) -> Result<ChangeStream>;
}
```

Capabilities are structured rather than a single “supported” flag. At minimum they
cover create/update/delete, searchable/filterable fields, note create/edit/delete, attachments,
assignment/review, dependencies, Up Next, close reasons, claims/leases, atomic batch,
atomic Not Working report,
offline mutation, history, watch/webhooks, and provider-side idempotency. A
conformance suite verifies both implemented behavior and honest rejection of absent
capabilities.

Capabilities added after that list, each defaulting to `false` in a stored descriptor
that predates it:

- `note_kind_edit`: a note's kind (regular/activity/feedback) can change after creation.
- `note_response_link`: a note can record which earlier note it answers.
- `note_confidence`: a note can carry a structured completion confidence score
  (HS2-DWTJ43); providers without Hot Sheet note metadata reject a score.
- `ai_feedback`: structured, revisable AI ratings and provider-scoped feedback retrieval.
- `write_behind`: field edits can be queued durably through
  `POST /providers/{connection_id}/tickets/queued` (§16.4 Jira write-behind below).
- `native_store` (HS2-ADTBCY): the source is Hot Sheet's own Markdown/Git store, read and
  written directly with leases, store identity, and repository maintenance. Every
  connection-backed provider, built in or installed, reports `false`. Clients branch on
  this flag, never on the `provider` string. The web client (HS2-Y8GQEW) reads it for Git
  rows and icons, started phases, follow-up links, worker coverage and the local-first
  refresh, and refreshes the outbox for every source whose effective `write_behind` is
  true. Against a remote server older than HS2-ADTBCY, which omits the flag, the client
  treats the `git` provider as the native store at one parse boundary
  (`clients/web/src/new-ticket-source.ts`).

**Provider identity in core code (HS2-ADTBCY).** Records keep `provider` as the string
they always stored and sent. Rust code never compares that string to a provider name: it
asks `ProviderIdentity` (`provider_kind()`, `is_native_store()`, `is_external_provider()`)
or matches a `ProviderKind` (`Git`, `GitHub`, `GitLab`, `Jira`, `Other`), whose capability
methods (`api_base_setting_key`, `default_host`, `label`) replace per-provider string
branches. Unknown providers, such as installed sources, parse as `Other` and get only
generic behavior. `crates/hotsheet-ticketing/src/provider_kind.rs` is the one production
place that spells the names; `crates/hotsheet-ticketing/tests/provider_kind_policy.rs`
enforces it.

**Effective `write_behind` (HS2-50WV61).** A source's own descriptor says only that it
can project queued edits; the server accepts them only with its durable outbox
(`HOTSHEET_JIRA_WRITE_BEHIND=1`). `GET /providers`, `GET /checkouts/{reference}/providers`
and MCP `hotsheet_providers` therefore report `write_behind: true` only when the source
declares it and the outbox is configured, and the serverless `hotsheet-cli providers`
(with or without `--linked`) always reports `false` because that process has no outbox.
The coordination `source_support` report (CLI `coordination snapshot` and `workers`,
`GET /checkouts/{reference}/workers`, MCP `hotsheet_workers`) has no host context, so it
always reports `write_behind: false`; `/providers` is the one place for the effective value
(HS2-15RTJ9).
Clients queue edits only when the reported flag is `true`; the queued route keeps its
409 `write_behind_unavailable` refusal for a client that raced a configuration change.

### Ticket groups (HS2-PDSHNN, HS2-9KZSD4)

`groups` (default `false` when a stored descriptor predates it) means tickets carry the
optional `group` id and the connection lists, ungroups, and merges groups
([02](02-ticket-storage.md) §2.7.1). Group names live in the project's group registry,
not in any provider, so one group can later span Markdown/Git tickets and external
issues at once; a connection on its own accepts ids only. The Markdown/Git provider reports `groups: true`.
A runtime ticket-source plugin reports `groups: true` only when its `Describe` lists the
feature; its group directory and group rewrites keep the plugin's native ids, qualified by
the connection ([38](38-plugin-protocol.md) §38.8, HS2-9953F3).
GitHub, GitLab, and Jira store groups through an `hs-group:<id>` label when the
connection turns it on (HS2-PQ4A2C, below); with it off, the default, they report
`groups: false`: a create or update that carries
`group` (a name or an explicit clear) and the provider's group routes fail with
`provider connection '<id>' does not support 'groups'` before any request reaches the
tracker, their tickets read as ungrouped (`group: null`), and the `group` / `has_group`
list filters are answered for them as for any ungrouped ticket. A queued write-behind
edit cannot carry `group`. A cross-provider copy drops the group when the destination
lacks the capability, and carries only an id, never a legacy name.

**Groups on GitHub, GitLab, and Jira through `hs-group:<id>` labels (HS2-PQ4A2C).**
None of the trackers has a field that means "Hot Sheet group", so an issue names its
group with one label, `hs-group:<id>`, whose id is the project group registry's
(HS2-9KZSD4). The name stays in the registry, so a rename touches no tracker. The
maintainer's decisions (2026-11-12): one `hs-group:` prefix on all three providers; read
the first label when an issue has several; Hot Sheet never adds a second one; no
automatic label cleanup.

- **Setting.** The connection's `settings.group_labels`, `true` or `false` (absent is
  off; any other value is refused before anything is written). Set it in a client through
  `POST /checkouts/{ref}/provider-connections` settings, or headlessly with
  `hotsheet github-connect <owner/repo> ... --group-labels on|off` or
  `hotsheet provider-connect gitlab|jira ... --group-labels on|off`. A reconnect without
  the flag keeps the current choice. The plugin host forwards the setting to the source
  process, which then lists the `groups` feature and serves `GroupDirectory` and
  `SetGroupOfMembers` ([38](38-plugin-protocol.md) §38.8).
- **Off** keeps the earlier behavior exactly: an `hs-group:` label someone added by hand
  is an ordinary tag.
- **Reading.** The first `hs-group:` label, in the issue's label order, whose suffix is a
  group id names the ticket's group; a malformed suffix names nothing. No `hs-group:`
  label is ever a tag. The source reports `groups: true` and `group` among its
  `query_fields`; the `group` / `has_group` filters run over the projected rows.
- **Writing.** Create and update accept a group id; a name is refused with
  `group_registry_required` on a connection route, and a checkout route resolves it
  through the project registry first (creating the group as for a Git source), so one
  name is one group across every source of the project. A group change removes every
  `hs-group:` label of the issue and adds the new one in the same write. Every other write
  (tags, Up Next, status, close, Trash, Restore) keeps the issue's `hs-group:` labels
  exactly, so a Trash ticket returns to its group on Restore. Unused repository or site
  label definitions are never deleted. Unlike a Markdown/Git ticket, a group change
  advances the issue's `updated_at`, because the tracker stamps every write.
- **Group routes.** `GET /providers/{connection}/groups` lists every issue's group,
  Trash included but not counted (one full issue walk: no tracker filters labels by
  prefix). Ungroup and merge rewrite one issue at a time; each member is re-read first
  and skipped when it already left the group, and the update carries that read's
  concurrency token. The trackers have no batch write, so a failure stops the walk and a
  rerun finishes it. Rename is a registry write ([35](35-ticket-groups.md)). A checkout's
  own group list and workflows still count only its Git sources' members (HS2-BXFSJK).
- **Live verification** against real GitHub, GitLab and Jira test projects needs
  credentials and is HS2-WZG0NK; the client form's switch is HS2-W9XVSZ.

### Milestone links and due dates (HS2-A820C1)

`milestones` and `due_dates` (each default `false` when a stored descriptor predates it)
mean tickets carry, change and are filtered by a project milestone id, and carry their own
`due_on` ([02](02-ticket-storage.md) §2.7.2, [38](38-milestones.md) §38.5). The
Markdown/Git provider reports both. GitHub, GitLab and Jira report neither until
HS2-6BKPP6: a create or update carrying `milestone` (an id or an explicit clear) fails with
`provider connection '<id>' does not support 'milestones'`, and one carrying `due_on` with
`... 'due_dates'`, before any request reaches the tracker; their tickets read with neither,
and the `milestone` / `has_milestone` / `due_before` list filters are answered for them as
for unlinked tickets. A queued write-behind edit cannot carry either. A cross-provider copy
or move carries each only to a destination with the capability, and otherwise drops it and
names it in the outcome's `dropped_fields`.

**Initial status on create (HS2-3B895S).** A create may ask for Not Started, Started,
or Backlog; the server refuses any other status with a 400. Local Git keeps it, and GitHub
and GitLab write the same `status:started` or `status:backlog` label that update writes,
so it reads back unchanged. Jira creates every issue in the workflow's initial status and
maps no transitions, so it accepts only Not Started. A Started or Backlog create fails
with `provider connection '<id>' does not support 'initial workflow status'` (409) before
any request reaches Jira. It never silently creates a Not Started issue. The installed
Jira package reports the same capability name through the plugin host.

**Up Next on GitLab (HS2-K9H38S).** GitHub maps Up Next to its provider-owned `up-next`
label (below) and Jira to a per-source label (HS2-W95F5Z, below). GitLab reports
`up_next: false`: a create or update that asks to queue a ticket fails with
`provider connection '<id>' does not support 'up_next'` before any request reaches the
tracker, instead of succeeding and reading back unqueued. Clearing Up Next
(`up_next: false`) is accepted because it is the only state its tickets hold, so undo and
full-field patches keep working. An AI command ticket created in such a source is created
without Up Next rather than failing the run.
The web client follows the capability, never the provider name (HS2-Y32T8A): for a
ticket whose source reports `up_next: false`, the row and card star, the inspector and
reader star, the ticket menu's Toggle Up Next, the toolbar's selected-ticket toggle and
its overflow entry, and the new-ticket composer's star stay in place but disabled, with
the reason ("<source> tickets do not support Up Next.") as their tooltip; a source that
later reports `up_next: true` (HS2-13R2AS) enables them with no client change. A bulk
Up Next request that reaches the client anyway is refused locally with the same reason.

**Up Next on Jira through a per-source label (HS2-W95F5Z).** Jira has no Up Next field, so
each Jira source names one label that queues an issue: the connection's
`settings.up_next_label`, default `up-next`, the same name as GitHub (the maintainer's
choice on HS2-W95F5Z). It is set when the source is connected: in a client through
`POST /checkouts/{ref}/provider-connections` settings, or headlessly with
`hotsheet provider-connect jira <KEY> ... --up-next-label <label>`. A headless reconnect
without the flag keeps the label the source already has, and naming `up-next` resets it.
The descriptor validates the label before anything is written: it cannot be empty, contain
whitespace, exceed 255 characters, or be the Trash label. Jira labels are shared across a
site, so a team that already uses `up-next` for its own meaning picks another label.

- **Reading.** An issue is Up Next when it carries the label (compared without regard to
  case, as JQL does) and its Hot Sheet status is open: a done or Trash issue with the label
  is not. The label is never a tag. An Up Next query, including the bounded paged and
  keyset reads, pushes `labels = "<label>"` and `statusCategory != 3` into JQL; the exact
  client-side filter still decides.
- **Writing.** Queueing a ticket (create or update) adds the label; clearing removes every
  spelling of it; an edit that leaves Up Next alone keeps the label exactly as the issue
  spells it, including a tag edit whose tags omit it. A done issue is never newly queued,
  matching GitHub. Trash keeps the label so Restore returns the ticket exactly as it was.
  Queued write-behind edits still carry only title, details, category, priority, and tags;
  an Up Next change goes through the direct update.
- **Reporting.** Jira sources report `capabilities.up_next: true` with `up_next` among the
  `query_fields`, and the coordination source support report names each source's
  `up_next_label` (GitHub `up-next`, Jira the configured label). Up Next eligibility alone
  does not make a Jira source covered: it also needs a bound claim backend (HS2-3SJ8JX)
  and a live verified webhook delivery (HS2-J3N1TR); see the coverage definition in
  [05](05-ai-tool-plugins.md) (HS2-SFQ7C0).

The maintainer decision on HS2-9KZSD4 settles the mapping direction below: an external
ticket references a group by an `hs-group:<id>` label whose id is the project
registry's, so a rename touches no tracker. HS2-PQ4A2C ships that label mapping behind
the per-connection setting described above.

#### Native mapping investigation (HS2-TEN9X5)

Historical record: the investigation below preceded the `hs-group:<id>` decision. Each candidate mapping reuses a native
concept that teams already give their own meaning, so none is safe to turn on by
default; the tracker stays authoritative and nothing is mirrored into Git.

| Provider | Candidate                              | Fit                                                       | Risk                                                                                                               |
| -------- | -------------------------------------- | --------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| GitHub   | Milestone                              | One per issue, unique title per repository, native filter | Milestones usually mean a release or due date; grouping would overwrite that                                       |
| GitHub   | Reserved label prefix (`group:<name>`) | Works on every plan, visible in the tracker               | An issue can carry several such labels, names are limited to 50 characters, and each group adds a repository label |
| GitHub   | Projects single-select field           | Exactly one value per item                                | Needs a project, extra token scopes, and GraphQL; issues outside the project cannot be grouped                     |
| GitLab   | Scoped label (`group::<name>`)         | Mutually exclusive by design on tiers with scoped labels  | Exclusivity is not enforced on the free tier; adds project labels                                                  |
| GitLab   | Milestone or epic                      | One per issue                                             | Same planning-meaning conflict as GitHub; epics need a paid tier                                                   |
| Jira     | Parent epic                            | One per issue, native board grouping                      | Epics are work items with their own workflow, and creating one per group changes the project's backlog             |
| Jira     | Label or component                     | Simple                                                    | Labels cannot contain spaces; an issue can carry several                                                           |

The recommended direction is an explicit per-connection setting that names the
mapping (off by default), with the reserved label for GitHub and the scoped label
for GitLab as the first candidates, because they add information without replacing
an existing field. A ticket that carries several mapped labels would read as the
first in name order and report a warning. Enabling any mapping needs a maintainer
decision on that setting and provider live tests against the safe test repositories.

### Advisory process claims (HS2-BPKM76)

`claims` continues to mean an exclusive provider lease; GitHub, GitLab, and Jira
report `claims: false`. The separate `advisory_claims` capability means a provider
can store and fully reconcile best-effort worker/operation/expiry markers. Jira
Cloud uses one issue entity property per immutable claim, renewal, or release
event under `hotsheet.advisory.v1.*`. Property keys order claim before renewal
by expiry and release last; the full qualified ticket, worker, operation id,
and expiry are in the JSON property value. Readers list all issue property keys
and fetch each matching value, refusing a malformed value, key mismatch, or a
listing above 1,000 keys. Release is terminal for its operation. Overlapping live
operations or damaged metadata stop automatic handoff. A 60-second expiry skew
allowance avoids early takeover. These properties are invisible to Jira comments;
Jira Browse and Edit issue permissions are required. A Jira connection without
those permissions returns an explicit provider error.
New Jira Claim operations use `v2:<13-digit-issued-ms>:<16–80-character nonce>`
IDs and `hotsheet.advisory.v2.*` properties (HS2-0QEPRW). The issue time cannot
be more than 60 seconds ahead of the checked clock. An exact Claim retry or
offline replay may arrive later while its expiry remains future and within the
24-hour operation horizon. Claim and Renew expiry cannot exceed issue time plus
24 hours. Renew and Release reuse the exact operation ID. A complete reader
validates the key, JSON body, qualified identity, worker, ID and expiry bound
before treating an event past that 24-hour horizon plus 60 seconds as inert.
Missing or invalid Jira `Date`, or a local clock more than 60 seconds from it,
fails closed for v2. A delayed same-ID PUT after that horizon cannot revive a
v2 claim. Jira's provider clock
must remain within that bound; an untrusted or rolled-back clock stops v2 reads.
Within the bound, reconciliation uses the earlier observed clock so a Jira Date
ahead of the machine clock cannot expire a legacy v1 claim early.
Deletion eligibility starts only after 24 hours plus two 60-second skew windows,
so a bounded clock rollback still leaves every late v2 event inert.
HS2-HTYZAG prunes exact v2 property keys only on a write, after a complete
validated read and reconciliation, when their issued time is at least 24 hours
plus two 60-second skew windows behind the checked clock. It deletes one key at
a time and re-reads before the new write. A partial DELETE, concurrent 404, or
readback failure aborts the write; the next attempt can retry because remaining
or delayed v2 events are inert. Ordinary GET remains read-only. At 1,000 total
issue properties, a new write is refused unless safe pruning frees a slot.
Concurrent Jira writers have no compare-and-set for property creation; if they
cross the bound, subsequent reads fail closed for operator recovery. This is a
throughput bound, not unlimited storage: Claim+Release once per hour retains
about 50 event keys in the 24-hour-plus-two-minute window; once per minute
needs about 2,884 keys and exceeds the 1,000-key limit even with pruning.
HS2-63669G chose to retain **all** v1 Claim, Renew and Release markers. They
remain strictly reconciled, new v1 Claims are refused, and exact legacy retries
and owned Release remain available. If their floor alone exhausts the reader,
automatic dispatch stops for manual handling; pruning never erases v1 proof.

GitHub and GitLab report `advisory_claims: false` until a non-notifying metadata
transport is implemented. Hidden Markdown comments would still notify subscribers,
and dynamic issue labels would require repository-wide label creation. Both
providers reject advisory writes explicitly. Their native user assignment remains
separate from process claims. `POST /providers/{connection_id}/tickets/{id}/assign-current`
resolves Jira's credential account through `/myself`, or GitHub's and GitLab's
through `/user`, then uses the provider's native assignee endpoint. GitLab reads
all existing numeric assignee IDs before adding the credential ID, and refuses
to write if any existing ID is missing from the response; its non-conditional
whole-array update remains best effort. Headless
`provider-assign <connection> <id> --me` uses the same provider operation.

The checkout-qualified `GET` and `POST`
`/checkouts/{checkout}/providers/{connection_id}/tickets/{id}/advisory-claim`
validate that the exact Jira source is linked. POST accepts `worker`,
`operation_id`, and a tagged `kind` (`claim` or `renew` with `expires_unix_ms`,
or `release`). `provisional: true` admits only a Claim into a machine-local
SQLite ledger while offline. The response marks it provisional and
`automatic_handoff_safe: false`; local intent never establishes remote ownership.
Each GET rechecks that ticket's remote properties and replays at most 16 queued
intents after reconnect. A restart reuses the same operation id and reads remote
state before retrying, so a timeout after a successful write does not mint a
second claim. Conflicts become `needs_attention`; expired intents never publish.
The ledger bounds pending and total rows, rejects changed retries, and prunes
settled rows after the seven-day retry window. `provider-advisory-claim` is the
headless equivalent and uses the same ledger path. A future external automatic
handoff consumer must require a remote-verified, non-provisional, conflict-free
response; no external automatic handoff consumer is shipped yet.

When routing human feedback, the server prefers a single verified Jira advisory
worker only while the same checkout link and configured provider own the read
(HS2-ZKT5SB). If either changes while Jira is responding, routing uses the
existing no-claim fallback. This read does not replay provisional claim writes.

The status also exposes `pending_operations` with each local operation's
`queued`, `confirmed`, `needs_attention`, or `expired` state; the original
`pending_operation_ids` remains for older clients. The shipped MCP status/event
tools require checkout, connection, and native ticket id, and serverless MCP
returns an explicit unsupported error for external advisory claims (HS2-2MZWZT).
The web inspector and reader show remote conflicts, provisional intent, and
needs-attention state separately from Git's exclusive live claim. Actions use
a stable browser-session worker and retry a claim under the same operation id
and expiry after an uncertain response. Selected-ticket reads refresh on
selection, explicit Refresh, and project detail refreshes without board-row
polling. A successful remote or provisional write, and each changed provisional
reconciliation, emits a replayable `advisory_claim_changed` event (HS2-WHW46N).
Its `store`, `id`, and `slug` identify the checkout, connection, and native ticket;
the payload contains no worker or provider text. An already open notice for that
qualified ticket re-reads once, and stream reconnect rechecks the selected notice
without fixed polling. Failed remote reads clear the displayed projection and present
automatic handoff as unsafe. Provider transport failures and upstream 5xx responses
return a typed `provider_unavailable` 503, while malformed or conflicting remote
metadata remains a 409. Only that typed `provider_unavailable` answer from the local
server offers **Claim Provisionally** in the web inspector and reader (HS2-315TEM).
The claim posts `provisional: true` to the same ledger, reuses the saved v2 operation id
and expiry on retry or reload, and renders as pending with automatic handoff paused
until replay confirms it. Malformed or conflicting metadata, authentication, rate
limits, and a local server that cannot be reached stay fail-closed with no claim action.

The host owns multi-provider routing, aggregation, normalized validation,
server/API/MCP presentation, caching, credential resolution, and capability-aware
errors. Providers own remote calls, opaque native page cursors, bounded page retrieval,
streaming count summaries, native mapping, concurrency tokens, rate-limit interpretation,
and provider-specific durable metadata. The built-in compatibility fallback may materialize
a provider query, but GitHub, GitLab, and Jira implement the bounded contract directly.
The [write-behind plan](25-write-behind-sync-plan.md) now includes an opt-in Jira
field-edit admission route. `HOTSHEET_JIRA_WRITE_BEHIND=1` enables
`POST /providers/{connection_id}/tickets/queued` for Jira connections. Its JSON body
is `{ "operations": [{ "operation_id": "stable-key", "native_id": "KEY-1",
"patch": { "title": "New title" } }] }`; the response is HTTP 202 with one
`{ operation_id, state: "queued", ticket }` item per operation. Each ticket carries
`pending_operation_ids`; it remains provisional while those IDs are present. The
batch is accepted in one durable SQLite transaction; identical retries return the
same intent, changed retries fail with 409, and a full queue returns 429. The route
accepts Jira title, details, category, priority, and tags only. Direct provider and
checkout reads overlay accepted edits before search, sort, and keyset paging. The
existing PATCH endpoints remain synchronous. With the opt-in flag set, a bounded
server worker dispatches up to four ready Jira edits at a time, one per ticket, and
reconciles remote state before retrying. `GET /providers/{connection_id}/outbox`
reports recent operations as `queued`, `sending`, `rate_limited`,
`needs_attention`, `confirmed`, or `discarded`, with attempts, retry time, last
error, and overwritten remote values for review. `POST` on an operation's
`/outbox/{operation_id}` path retries an attention state; `DELETE` discards local
intent after a remote readback, or confirms it if Jira already applied the edit.
The web client uses this route for supported Jira field edits and shows the
pending count and operation state in ticket rows and the inspector. A 202 response
still means durable local acceptance, not Jira confirmation.
Successful direct-provider and checkout-scoped external ticket PATCH responses expose
redacted `Server-Timing` phases: `provider_read` (remote version fetch),
`provider_token` (concurrency comparison), `provider_write` (remote mutation),
`provider_ack` (response decoding or readback), `provider_queue` (zero until a durable
queue exists), and `provider_total` (host handling). Only numeric durations are sent;
credentials, URLs, ticket content, and native identities are absent (HS2-ZHN7XS).

## 16.5 Default git provider

The existing implementation is extracted behind `TicketProvider` as the built-in
`git` provider without changing its on-disk format or weakening its guarantees:

- Markdown/YAML ticket files remain human-readable and directly editable.
- Git remains authoritative for that provider; SQLite remains a rebuildable cache.
- semantic merges, store sync, cross-store copy/move, offline writes, and git-native
  claims remain git-provider capabilities;
- Not Working stages evidence payloads and publishes the ticket metadata/status rename
  last, so readers observe either the completed ticket or the whole reopened report;
- existing CLI flags and `.hotsheet2/store` links keep working as shorthand for one
  default git connection.

This compatibility requirement makes the abstraction an extraction, not a rewrite of
the working storage engine.

## 16.6 External authoritative providers

GitHub/GitLab/Jira providers read and mutate their native tracker directly. Local
SQLite may cache normalized records and cursors for speed/offline viewing, but it is
never an independent source of truth and can be discarded. Project configuration and
machine-local credentials are not a ticket repository.

Writes use provider concurrency controls where available (ETag/version/update token)
and return a typed conflict when the remote changed. The Git provider compares the
token with the ticket read under the store's ticket transaction, so of two writers
holding the same token exactly one succeeds and the other gets that conflict
(HS2-W3JD5K). The GitHub, GitLab and Jira adapters compare it with a fresh read just
before an unconditional write, which leaves a short window for a remote edit. Rate
limits, auth failures, temporary unavailability, and unsupported transitions remain
distinguishable errors. GitHub, GitLab, and Jira share one HTTP failure classifier:
404 and 410 are not found, provider-specific 403 rules distinguish authentication from
rate limiting, 429 is rate limited, and 5xx or a transport failure is unavailable.
Malformed JSON remains a conflict because retrying cannot make damaged provider data safe
(HS2-2YAM7F).
The server preserves those transient classifications for HTTP clients: rate limits are
`429` with `code: "provider_rate_limited"` and a numeric `Retry-After`, while temporary
unavailability is `503` with `code: "provider_unavailable"` and carries `Retry-After`
when the provider supplied one. The web API client retries a coded provider rate limit
once after the requested delay, capped at the shared 30-second bounded-backoff ceiling;
it does not automatically retry a 503 because a failed mutation's write outcome may be
ambiguous (HS2-P6VGDC).
Offline writes are allowed only for providers that can durably queue and safely
replay idempotent mutations; otherwise external tickets are read-only while offline.

Provider-native ids and URLs remain visible so users can move naturally between Hot
Sheet and their organization's tracker.

## 16.7 Aggregation and routing

Queries can target one connection or aggregate all connections in a project. The host
fans out, normalizes, applies capability-aware filters, and returns a stable page with
qualified ids. Mutations always route to exactly one connection. New tickets use the
explicit connection or the project's configured default; ambiguity is an error. A requested source names one linked connection by its connection id; a locator
names it only when exactly one linked connection has that locator, and a locator two connections
share is refused as `ambiguous_source`, naming them (HS2-TTPF14).
An unqualified id is resolved against local git sources first. A remote provider is asked only
when the id has that provider's native shape, checked offline from the linked source without
building a client or reading a credential (`hotsheet_extsync::unqualified_native_id`,
HS2-FXGKBD):

- GitHub and GitLab: an issue number (`42`), `#42`, or `<locator>#42` for the source's own
  repository or project. Each is probed as `42`.
- Jira: `<KEY>-<number>`, where the key is the source's project key (its locator).
- Any other provider: probed with the id unchanged.

The check reads the checkout link's locator, so every link must carry its connection's own
locator. Linking a source (`PUT /checkouts/{reference}/sources/{id}`, `hotsheet checkout
add-source`, or registering/opening a project with sources) is refused when the link's
locator differs from the connection record's, compared ASCII case-insensitively
(HS2-KXEVTG). A connection edit rewrites every link's locator (HS2-RCBKA3), so the two stay
equal.

A git slug or ULID therefore never makes a synchronous third-party network call inside a
local request. A source whose shape cannot represent the id simply does not hold it. A source
that fails to answer (auth, rate limit, network) surfaces its error only when no other source
owns the id. Id-shape errors name the provider that raised them (HS2-GKERTK). Qualified ids
(`<connection>:<native>`) go straight to their source, unaffected by this check.
Checkout lists tolerate an unavailable external source: they return available tickets
with a partial-data warning instead of failing the entire collection. A paged list
never turns that failure into the end of the source (HS2-EN7JHZ): the page names the
source in `source_errors` and leaves it out of `counts`, and its `next_cursor` keeps the
source unexhausted at its own position, behind the rest of the traversal if the other
sources moved on. The next page reads it again from there, so its rows arrive on a later
page (possibly behind the global sort position, never skipped or repeated), and the walk
reports `next_cursor: null` only after every source answered. A page that could emit
nothing while it waits only on unavailable sources ends the walk, still naming them, so
a client that pages to the end cannot spin on an outage. The web client
begins a mixed-source project's first ticket load with a `source=git` checkout
page alongside the full page. That local-only read skips provider construction and
keychain access, so local tickets and partial counts can appear while the OS waits for
an external credential; the full page replaces them when it resolves. The local cursor
only pages local sources and is not reused for the full merge. Startup restores the
saved workspace session before exposing the partial view and does not replay it over
subsequent user changes when the full page arrives.
The live GitHub
adapter shares a ten-second issue-list snapshot across summary and board reads. Later
refreshes request only issues updated since the prior GitHub response's `Date` (overlapping
the last second), then merge them by issue number. If that header is absent, the newest
cached issue update supplies the cursor. It performs a full walk every 15 minutes
to remove externally deleted issues, and invalidates the snapshot after successful writes.
After a GitHub rate-limit response, Hot Sheet records one absolute deadline per API host
and token hash under `${HOTSHEET_HOME}/provider-rate-limits/github/`. Server connections,
first-party ticket-source plugin processes, transfer registries, token-authenticated account
reads, the GitHub Actions watcher, and later CLI processes consult that same deadline before
network access. The document contains only a version and deadline; the filename is a one-way
host/token digest. Separate tokens remain independent, an expired deadline is removed, and a
damaged or unwritable advisory file fails open. `Retry-After` or the reset time sets the wait,
with 60 seconds when neither is supplied. OAuth device polling before a token exists keeps its
protocol-owned interval and `slow_down` behavior. These bounded read states reduce duplicate
and sustained requests without changing GitHub's authority for tickets (HS2-190BAS,
HS2-F9NSAJ, HS2-4EHXXD).

Cross-provider operations are explicit compositions, not background synchronization
and not assumed atomic transactions. Copying a ticket asks the destination provider
to create a mapped draft. Moving creates at the destination and closes the source only
after creation succeeds; rollback/partial failure is surfaced explicitly.

Every transfer carries a stable operation id plus the source's qualified reference.
The destination provider records that provenance using a native idempotency facility
or a namespaced metadata marker. Retrying the same operation—including from another
collaborator—resolves the already-created destination ticket instead of creating a
duplicate. The destination looks the operation up fresh, never in a cached issue list, and
a write whose answer is lost drops that cache, so a retry after a create that GitHub applied
but whose response never arrived finds that issue (HS2-CCCC4S). This metadata supports deduplication and traceability; it does not establish
an ongoing mirror relationship.

## 16.8 Auth, loading, and trust

Credentials live in the shipped OS-keychain registry and settings contain only secret
references. The server owns provider credentials; clients and MCP callers receive no
tokens. Providers other than the native Markdown/Git store are `ticket_source` plugins:
separate executables speaking the versioned out-of-process protocol in
[38](38-plugin-protocol.md) §38.8, loaded and trusted like every other plugin. The
first-party GitHub, GitLab and Jira sources move out of `hotsheet-extsync` into such
plugins (HS2-5P32MR).

**GitHub device sign-in and attachment copy routes.** These authenticated server routes
(loopback secret, `X-Hotsheet-Secret`) keep tokens inside the server process:

| Method   | Path                                            | Request                                                                                        | Response                                                                                                                                                                                           |
| -------- | ----------------------------------------------- | ---------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `POST`   | `/github-auth/device`                           | `{web_base?}` (default `https://github.com`; must map to a configured GitHub App client id)    | `202` `{session_id, user_code, verification_uri, expires_in}`; the server polls GitHub in the background. `400` unknown web base, `502` GitHub error                                               |
| `GET`    | `/github-auth/device/{session_id}`              | —                                                                                              | Long-polls while pending, then `200` a status tagged by `state`: `pending`, `authorized` (`credential_reference`), `denied`, `expired`, `cancelled`, or `error` (`message`); `404` unknown session |
| `DELETE` | `/github-auth/device/{session_id}`              | —                                                                                              | `204`; the session becomes `cancelled`                                                                                                                                                             |
| `GET`    | `/github-auth/device/{session_id}/repositories` | —                                                                                              | `200` `{repositories, installations, install_url}` for the authorized app; `409` until sign-in completes                                                                                           |
| `POST`   | `/provider-attachments/copy`                    | `{source: {connection_id, native_id, attachment_id}, destination: {connection_id, native_id}}` | `201` the destination ticket with the copied attachment (new id, no batch, crop dropped); `404` unknown attachment; `409` provider failure or a cropped source attachment                          |

The authorized credential is stored in the keychain registry under the returned
`credential_reference`; clients then link it to a connection without ever holding the
token. Attachment copy is a user-initiated copy (§16.9), not synchronization.

### 16.8.1 Serverless MCP hosted reads (HS2-A4VJZX design)

**Selected boundary (maintainer review, HS2-A4VJZX):** a trusted,
machine-local read broker owns credential resolution and the provider request. The
AI-tool-hosted MCP process receives normalized ticket rows, cursor data, and
`source_errors`; it never receives a provider access or refresh token, an OS-keychain
master, or the server's general `X-Hotsheet-Secret`. Reuse the server's provider and
page-merge code rather than adding a second provider implementation. `--project`
already routes MCP reads through the machine server. Pure `--path`/`CoreBackend`
needs a separately provisioned broker connection for hosted sources; spawning a
credential-bearing helper from inside the AI tool's sandbox does not establish a
trusted boundary.

The broker accepts only checkout-scoped list/detail reads for configured sources.
Its authorization is a separate, short-lived, read-only capability bound to the
checkout identity and allowed operations, never the current general server bearer.
The trusted host launcher provisions and renews that capability; the MCP process
cannot mint it or exchange it for a broader credential. The broker validates the
requested connection against the checkout's links and applies the same filters,
sort, page limits, and `provider:{connection_id}` cursor source keys as the server.
Keep capability lifetime no longer than five minutes and revoke it when the broker
session ends. HS2-TVWKMS owns the longer-term opaque-reference resolver and TTL
strategy; neither that resolver nor this broker grants a raw token to MCP. The
precise launcher and read-capability protocol are implementation work for
HS2-RW4HNH; today's server bearer is not a substitute.

Credential resolution runs only in the trusted broker process. A headless read
must fail promptly and explicitly if the OS store is locked, denies access, or
would require an interactive prompt; it must not wait for a prompt inside the MCP
process. Platform tests must establish this behavior on macOS and the other
supported credential stores. Do not assume an AI-tool sandbox can reach a native
keychain, or that a child process escapes the sandbox. The broker may use a
pre-authorized host process, but must not weaken the encrypted-envelope or
explicit environment-fallback rules in §4.7.1.

If no trusted broker is available, a capability is expired, or one source's
credential or provider read fails, return the available Git rows and a named
`source_errors` entry for every omitted `provider:{connection_id}`. Mark the
result partial in both paged and unpaged MCP shapes. Do not silently return a
Git-only result that appears complete. Preserve the shared cursor codec and source
set validation so a cursor can move between the brokered and server reads; report
an invalid or changed source set explicitly rather than skipping rows.

| Threat or failure                                                                 | Required control and observable result                                                                                                                                                |
| --------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Write-capable provider token reaches the AI process, tool output, logs, or a dump | Resolve and use credentials only in the trusted broker; return rows and sanitized errors, never tokens. Keep token lifetime and in-memory copies minimal and zeroize where practical. |
| General server bearer enables writes from an MCP read path                        | Use a distinct read-only, checkout-scoped capability with a short TTL; reject write routes and arbitrary connection ids.                                                              |
| Stolen, replayed, or stale read capability                                        | Bind to the checkout and operations, expire within five minutes, revoke on session end, and reject expired or mismatched requests. Avoid logging capability values.                   |
| OS-keychain prompt or sandbox denial stalls headless work                         | Resolve only in the host broker with a bounded, noninteractive failure path; return named `source_errors` and partial Git results. Verify on each supported platform.                 |
| Provider outage or malformed response hides a hosted source                       | Isolate each source failure, sanitize the diagnostic, and preserve other sources' rows with an explicit partial marker.                                                               |
| Different merge, filter, or cursor semantics omit or duplicate rows               | Share provider and page-merge implementation and test server/broker cursor interchange, source failures, and source-set changes with synthetic data.                                  |

Before shipping, test missing, forged, expired, and wrong-checkout capabilities;
unauthorized methods and connection ids; locked/denied credential stores without
prompt hangs; provider failures; and both read shapes with Git-plus-hosted sources.
Assert that no credential, capability, or customer content appears in MCP output,
errors, or diagnostics. No customer data is needed for these tests.

## 16.9 No automatic cross-provider mirroring

Hot Sheet does **not** continuously mirror a ticket between two authoritative
providers. In a multi-user team, independent workers can observe and replicate the
same remote update before either one's asynchronous git commit arrives; retained
external numbers help deduplicate some creations but do not solve ordering, partial
failure, comment replay, conflicting edits, or split-brain ownership. A reliable
two-way mirror would become a distributed system of its own.

Use direct provider access for ongoing work. Use the explicit idempotent copy/move
operations in §16.7 for one-time transfer or migration. After a copy, the two tickets
are independent unless the user explicitly moves or copies again. Existing
`external` frontmatter from the superseded sync design is not part of the required
git ticket schema; an importer may consume it as migration provenance.

## 16.10 Testing requirements

- One provider-neutral contract suite runs against every provider fixture.
- The git provider retains its real-temp-repo unit/integration/E2E coverage.
- External providers use deterministic API fakes for mapping, pagination, rate-limit,
  concurrency, retry, and capability tests plus opt-in credential-gated live tests.
- Server/CLI/MCP E2E must run the same user flows against at least the git provider
  and a non-git reference provider.
- Aggregation gets transition/adversarial tests for partial outage, duplicate native
  ids in different connections, pagination, retries, and idempotent cross-provider
  copy/move under concurrent attempts.

## 16.11 Build plan

- **HS2-QJ5TCT:** revise and approve the provider architecture (this document).
- **HS2-ZVZP80:** extract the core `TicketProvider` contract, adapt the current git
  implementation, and add routing, aggregation, capabilities, and conformance.
- **HS2-JAXS4Z:** implement direct authoritative GitHub Issues as the reference
  external provider.
- **HS2-0RK4YC:** implement GitLab Issues and Jira against the proven contract.
- **HS2-A90JRH:** implement explicit idempotent cross-provider copy/move.
- **HS2-VFXFFP:** add provider-connection and capability-aware client UX. All
  core/CLI/server/provider behavior must be independently testable first.

Built in the foundation: provider-neutral string identities and qualified references;
structured capabilities and typed provider errors; deterministic git connection ids;
`TicketProvider` plus the default `GitProvider` adapter; project connection config
validation (non-secret settings only); partial-failure aggregation; provider identity
on ticket wire rows; `hotsheet-cli providers`, `hotsheet_providers` MCP, `GET
/providers`, and provider-scoped git REST routes. The completed provider increments
are summarized below.

Built in the transfer increment: `copy_between`/`move_between` preserve normalized
content, notes, assignment, and review requests; reject dependencies that lack an
explicit mapping and fields unsupported by the destination; and store
`transfer_operation_id` plus the qualified `transferred_from` reference. Deterministic
destination and note ids make retries converge. Hosted requests on one server
share an operation lock for the same operation ID (HS2-A9YR51). A git destination also
looks the operation id up and creates the ticket inside one store transaction, so
concurrent creates through any provider instance or process make one ticket, and writes
the operation id and origin in the creating write itself (HS2-D8N1AD). Each request
checks its selected providers and credentials after acquiring the lock. A move chooses
how to retire its source before copying (HS2-DAG8P8): a provider that can
close (git, GitHub, GitLab) closes the source as Obsolete; one that cannot (Jira) moves it
to Trash with a Deleted status update, which for Jira is the label-only Trash of
HS2-73Z1R8 and never a workflow transition; a provider that can do neither is refused
before any destination exists, with a message to copy instead. The operation lock spans
the copy and the source step. Move reports the already-created destination if retiring
the source fails and tells the caller to retry with the same operation id, which reuses
that destination and repeats only the idempotent close or Trash step.
Every copied or moved destination starts as Not Started and outside Up Next; workflow
state belongs to the destination project and is never inherited from the source.
When the destination is Git, each source attachment ID that is already a valid ULID
is preserved. For an incompatible ID, such as a Jira numeric ID, the transfer derives
a stable destination ULID so replay returns the same attachment (HS2-QXAJ94). Reads
still address the source attachment under its original provider ID.
The provider-neutral routes are `POST /provider-transfers/copy|move`; CLI and MCP expose
`provider-copy|move` equivalents. The older git-store copy/move surfaces retain their
same-ULID/tombstone compatibility semantics.

Built in the GitHub reference-provider increment: `hotsheet-extsync` maps GitHub issue
numbers/URLs, body/state/state-reason, configured `category:`/`priority:`/`status:`
labels, a provider-owned `up-next` label for active queued issues, ordinary labels,
assignees, and comments directly to the normalized contract. The queue label survives
unrelated edits and is removed when an issue closes; queued-only reads use that label.
It paginates while excluding pull requests, sends incremental `since` queries, exposes
webhook invalidation payload parsing for authoritative re-read, checks opaque optimistic-concurrency
tokens, and maps authentication/rate-limit/conflict failures to typed provider errors.
Unsupported claims, dependencies, review requests, and query
dimensions are declared or rejected rather than discarded. Attachments are supported only
through a configured assets repository (below).

HS2-SGQ183 adds a source-bound, HMAC-authenticated GitHub ingress and idempotent
key-reference setup; the host re-reads the exact issue and publishes a cursor-bearing
invalidation through its bounded event ring. An external HTTPS callback must still be
configured and verified as described in [04](04-core-server-cli.md). GitHub, GitLab and
Jira keep static `watch:false` (HS2-FG7ZMF) because configuration alone cannot
prove an external callback is installed and reachable. The server reports GitHub
`watch:true` only after a successful signed delivery in its current process and
while the current source remains linked, enabled, and keyed with the verified value.
Rotating the value under the same key reference requires a new verified delivery.
Static metadata descriptors
are constructed from validated configuration without creating a live adapter or resolving
credentials; the server checks its machine key before advertising verified watch support.
Coordination support reports do not equate implemented native reads with remote availability or native
claim authority. HS2-BPKM76 owns the absent native claim/release evidence; HS2-3ETJ26 remains
the umbrella for actual external coordination.

**GitHub attachments through an assets repository (HS2-HSA64D).** GitHub has no
issue-attachment API usable by app or personal tokens (its `user-attachments` upload is a
browser-only flow), so, like the original Hot Sheet GitHub plugin, the provider commits each
file to a configured **assets repository** through the Contents API and links it from one
issue comment. The connection settings keep the original plugin's keys:
`attachment_repo` (`owner/repo`), `attachment_folder` (default `hotsheet-attachments`), and
`attachment_branch` (default `main`). The web GitHub connection form accepts the optional
assets repository plus its folder and branch, and shows whether one is configured;
clearing the repository turns them off. The headless path is `github-connect
--attachment-repo/--attachment-folder/--attachment-branch/--no-attachments`, and a
reconnect without them keeps the repository. The provider reports `attachments: true` only
when `attachment_repo` is set; otherwise an upload fails with an explicit capability error.
The configured GitHub App also needs **Contents: read and write** permission on the assets
repository, and its installation must include that repository. The first-party app
requires both the app permission and installation access; selecting an assets repository alone
does not establish either. If Contents permission is added to an app registration, each
installation owner must approve the new permission. Without sufficient access, GitHub
rejects the Contents API write with `Resource not accessible by integration`; the upload
error explains this requirement and names the assets repository.

- **Upload:** `PUT /repos/{assets}/contents/{folder}/{attachment-id}-{safe-name}` on the
  branch (the plugin's `[A-Za-z0-9._-]` sanitizer). The attachment id keeps the path unique
  and makes a retry address the same file; an existing file is reused.
- **Link comment:** `![name](url)` for images and `[name](url)` otherwise, where the URL is
  the permanent `raw.githubusercontent.com/{assets}/{branch}/{path}` form on github.com (not
  the short-lived `download_url`) and the file page's `/raw/` form on GitHub Enterprise. The
  comment ends with a hidden `<!-- hotsheet-attachment:<id> {…} -->` marker carrying the
  filename, path, repository, branch, blob sha, and batch/purpose/actor metadata. A retried
  upload finds the marker and changes nothing.
- **Projection:** marker comments become the ticket's `attachments` (created at the comment
  time) and are not repeated as notes. Ordinary comments, including ones with similar text,
  stay notes. Like notes, attachments appear on detail reads, not list pages.
- **Reading:** `attachment_bytes` reads the blob (`git/blobs/{sha}`) through the
  authenticated API, so the checkout attachment route serves private assets repositories
  to the browser without exposing a token or a short-lived signed URL.
- **Crop and markup (HS2-KGC823):** with an assets repository, `attachment_crop` is
  true for supported still images. The provider preserves the original blob SHA,
  commits a content-addressed cropped rendition, and updates the marked comment to
  link to that rendition. The marker stores crop and original-space annotations;
  normal reads return the rendition, while `/original` returns the original bytes.
  Clearing the crop relinks the original without deleting it. The attachment's
  `revision` is a hash of the effective marker body; markup writes require that revision
  and reject a changed comment. Retrying after an upload-only failure reuses the
  rendition. A per-attachment JSON manifest under `.hotsheet-markers/` in the assets
  repository records the previous comment revision and the new marker body (HS2-X09EJ1).
  The GitHub Contents PUT uses the current manifest blob SHA, so one concurrent editor
  wins and another receives a conflict, including on initial manifest creation. Reads
  use the manifest when the comment projection is delayed; the next markup operation
  repairs an interrupted comment PATCH. A direct GitHub edit to a comment that diverges
  from both the prior and intended body is rejected rather than overwritten. Detail reads
  batch exact manifest paths on detail reads (HS2-5MFV7Q), while writes retain
  the per-manifest Contents-SHA conflict check.

**GitHub attachment detail read budget (HS2-3KA0QG).** A controlled transport with
2 ms of delay per request measured the current `get` path. These are local adapter
measurements, not live GitHub latency; each row includes the issue and comment-page
requests. The fixture uses legacy comment-only attachments, so every manifest lookup
returns 404. A present manifest has the same request count.

| Attachments | Issue + comment requests | Previous manifest requests | Previous total | Batched total | Previous elapsed |
| ----------: | -----------------------: | -------------------------: | -------------: | ------------: | ---------------: |
|           1 |                        2 |                          1 |              3 |             3 |             9 ms |
|          10 |                        2 |                         10 |             12 |             3 |            32 ms |
|         100 |                        3 |                        100 |            103 |             7 |           280 ms |

The shipped read path (HS2-5MFV7Q) requests the exact manifest paths in bounded
chunks of at most 25 GraphQL `repository.object(expression:)` aliases, reading each
`Blob.text` and rejecting `isTruncated` results. GitHub documents the
[`object` expression](https://docs.github.com/en/graphql/reference/repos),
[`Blob` fields](https://docs.github.com/en/graphql/reference/git), and
[GraphQL query limits](https://docs.github.com/en/graphql/overview/rate-limits-and-query-limits-for-the-graphql-api).
The existing per-attachment manifest remains the revision winner; batching changes
only the read transport. A missing alias uses the legacy comment. An incomplete,
truncated, denied, or partial GraphQL result falls back to the existing REST reads
for that chunk; invalid manifest JSON remains a conflict. A delayed comment PATCH
still reads the winning
manifest body; a later direct comment edit still receives the existing conflict check.
Chunking bounds query size and avoids listing every other ticket's marker in an assets
repository. A read-only GitHub.com query against a public repository returned 25 Blob
aliases in one response at a reported cost of one GraphQL point; a missing path returned
`null` without an error. Latency and fallback frequency against a designated assets
repository remain to be measured in HS2-QB6XJ4.

- **Other edits:** `attachment_edit` remains `false`. Renaming, deleting,
  re-labelling, video posters, and local file actions stay git-only and are refused
  by name (`provider connection '…' (github) does not support this operation`).
  Deleting committed files is left to the assets repository's owner.
- **Transfers:** copying or moving a ticket with attachments checks the destination's
  `attachments` capability before creating anything, so a destination without attachment
  support refuses the transfer up front instead of leaving a partial copy.

**GitLab attachments through native project uploads (HS2-ENHE8K).** GitLab has a
token-usable upload API, so a GitLab connection reports `attachments: true` and
`attachment_crop: true` with no extra setting. `attachment_edit` stays `false`.

- **Upload:** `POST /projects/:id/uploads` (multipart `file`) stores
  `{attachment-id}-{safe-name}`. The multipart boundary comes from the attachment id, so a
  retry sends identical bytes. GitLab returns a project-relative `/uploads/<secret>/<name>`
  link.
- **Link note:** one issue note renders that link (`![name](…)` for images, `[name](…)`
  otherwise) and ends with the same hidden `<!-- hotsheet-attachment:<id> {…} -->` marker
  shape as GitHub. Here the JSON carries `filename`, `secret`, `upload_name`, the upload
  `id`, and the batch, actor, purpose, crop, and annotation metadata. A retry first looks
  for the marker, so it returns the existing attachment instead of posting twice.
  - If the upload succeeds but the note fails, the retry posts one more upload and
    leaves the first one orphaned. GitLab uploads cannot be addressed by Hot Sheet id.
- **Projection:** marked non-system notes become the ticket's `attachments` (created at the
  note's time; revision = SHA-256 of the note body), not notes. A marker whose secret or
  name is not a plain upload path segment stays an ordinary note.
- **Reading:** `GET /projects/:id/uploads/:secret/:filename` (GitLab 17.4 or later, any
  project member), so private projects render without giving the browser a token. On
  an older GitLab, reads fail as `not_found`, and the error names the 17.4 requirement.
- **Crop and markup:** a crop uploads a content-addressed rendition
  (`{id}-crop-<hash>.<ext>`), points the note's visible link at it, and records
  `rendition_secret`/`rendition_name`. The marker still names the immutable original, and
  clearing the crop relinks it.
  - An annotation-only change rewrites the note without uploading.
  - Writes are checked against the expected revision, and the note is re-read just
    before `PUT …/notes/:note_id`. A note changed during the rendition upload
    conflicts instead of being overwritten.
  - GitLab note edits have no compare-and-swap, so a small window remains between that
    re-read and the write. GitHub's manifest commit does not have this window.
- **Tests:** fake-GitLab transport tests cover the multipart shape, projection, idempotent
  retry, byte reads, crop/annotate/restore/re-crop, and conflicts. The opt-in
  `gitlab_live_attachment_upload_crop_and_read` test creates, attaches, crops, restores,
  and closes one issue, and writes only with `HOTSHEET_GITLAB_LIVE_WRITE=1`. It has not
  run yet because it needs live credentials.

**Jira attachments through the native attachment API (HS2-KE18XX).** Jira stores files
itself, so a Jira connection reports `attachments: true` and `attachment_crop: true` with no
extra setting. Jira can delete an attachment but not rename it. `attachment_edit` covers
rename, delete, labels, and annotations together, so it stays `false`. Jira reports the
finer-grained `attachment_delete: true` instead (HS2-51ADSG).

- **Upload:** `POST /rest/api/3/issue/{key}/attachments` (multipart `file`,
  `X-Atlassian-Token: no-check`). Jira returns the created attachment.
- **Delete (HS2-51ADSG):** `TicketProvider::delete_attachment`, reached through the checkout
  attachment `DELETE` route for any provider that declares `attachment_delete`. The steps:
  1. `DELETE /rest/api/3/attachment/{id}` removes the file.
  2. A best-effort delete removes the attachment's crop rendition.
  3. `DELETE /rest/api/3/issue/{key}/properties/hotsheet.attachment.{id}` removes its
     metadata property.

  A rendition id and an unknown id are `not_found`. A retry after an interrupted delete
  (file gone, property left) removes the leftovers and succeeds. Providers without the
  capability keep the named refusal, and renaming stays refused.

- **Identity:** each Jira attachment projects as one Hot Sheet attachment whose `id` is the
  Jira attachment id, so files people attach in Jira itself appear too (without Hot Sheet
  metadata). `created_at` is Jira's `created`, normalized to an RFC 3339 offset.
- **Metadata:** one issue property per attachment, `hotsheet.attachment.<jira id>`, holds
  what Jira has no field for:
  - the Hot Sheet attachment id (`hotsheet_id`), so a retried or transferred add returns
    the existing file;
  - the batch, actor, and purpose;
  - the crop and annotations;
  - the current `rendition_id`.

  One property per attachment stays far below Jira's 32 KB property limit, and writes to
  different attachments cannot overwrite each other. A detail read fetches every property
  with `GET /issue/{key}?fields=attachment&properties=*all`, and only when the issue has
  attachments.

- **Reading:** `GET /rest/api/3/attachment/content/{id}?redirect=false` through the
  authenticated API. Crop renditions are never readable as attachments of their own.
- **Crop and markup:** a crop uploads a content-addressed rendition named
  `hotsheet-<jira id>-crop-<hash>.<ext>` and points the property at it. The original file
  is never changed.
  - Renditions are hidden by that name even when the property write failed, and a retry
    reuses the same rendition.
  - Re-cropping or clearing the crop deletes the replaced rendition (best effort) after
    the property moves away from it.
  - Writes are checked against the per-attachment revision (SHA-256 of the record), and the
    property is re-read before `PUT …/properties/…`. Jira properties have no
    compare-and-swap, so the same small window as GitLab remains.
- **Known gap:** if an upload succeeds but its property write fails, a retry uploads the
  file again. Jira cannot attach a client id to a file, so the first copy stays visible as
  a plain native attachment.
- **Tests:** stateful fake-Jira transport tests, a server route test, and the
  parametrized Playwright upload flow. The opt-in `jira_live_attachment_upload_crop_and_read`
  test writes to an operator-prepared issue (`HOTSHEET_JIRA_LIVE_ATTACHMENT_ISSUE`, with
  `HOTSHEET_JIRA_LIVE_WRITE=1`). It has not run yet because it needs live credentials.

GitHub has only `open`/`closed` plus a `completed`/`not_planned` close reason, so the
provider carries the rest of Hot Sheet's state on **provider-owned labels** it writes and
reads itself and never surfaces as tags (HS2-K8R3T8). `state` decides open versus closed and
a label refines it:

| Hot Sheet                                          | GitHub                                                                                              |
| -------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| Not started / Started / Backlog                    | open; `status:started` or `status:backlog` when not Not started                                     |
| Completed                                          | closed, no `status:` label                                                                          |
| Verified / Archived                                | closed + `status:verified` / `status:archived`                                                      |
| Closed as Completed / Not planned                  | `state_reason` `completed` / `not_planned`, no `closed:` label                                      |
| Closed as Duplicate / Obsolete / Works as designed | `state_reason` `not_planned` + `closed:duplicate` / `closed:obsolete` / `closed:works-as-designed`  |
| `duplicate_of`                                     | `duplicate-of:<qualified ticket reference>`                                                         |
| Deleted (Trash)                                    | closed `not_planned` + `status:deleted`, `deleted-from:<prior status>`, and `closed:<prior reason>` |

**Trash on GitHub Issues (GH-5).** GitHub has no soft delete, so Delete used to close the
issue with no marker and it read back as Completed (a Verified ticket also lost
`status:verified`). Delete now moves the issue to Hot Sheet's Trash:

- **Delete** closes the issue as `not_planned` and labels it `status:deleted`. It also writes
  `deleted-from:<status>` (`not-started`, `started`, `backlog`, `completed`, `verified`, or
  `archived`) and, for a ticket that was closed, `closed:<reason>`. Trash overwrites GitHub's
  own `state_reason`, so `closed:completed` and `closed:not-planned` exist only on trashed
  issues. Ordinary tags, category, priority, and `duplicate-of:` survive; Up Next does not.
  Repeating Delete keeps the same restore labels.
- **Reading**: a closed issue with `status:deleted` reads as `deleted` and appears only in
  Trash. A reopened issue that still carries the label is not in Trash; the stale label is
  ignored like any other closed-only label.
- **Restore** (`POST /checkouts/{id}/tickets/{ticket}/restore`,
  `POST /providers/{connection}/tickets/{id}/restore`, `hotsheet-cli provider-restore`, and
  `hotsheet_restore`) removes the Trash labels and returns the issue to its prior status, GitHub
  state, and close reason. An issue trashed without `deleted-from:` reopens as Not started.
  Restoring an issue outside Trash is a conflict.
- **Permanent deletion** (Empty Trash and the retention sweep) uses GraphQL `deleteIssue`; the
  REST API cannot delete issues. GitHub allows it only to repository admins (and to
  maintainers where the organization permits it); a GitHub App installation token is refused.
  When GitHub refuses, the issue stays closed in Trash and the response lists it under
  `retained` with a provider-neutral reason; it is never counted as purged. An issue already
  gone (410 Gone) counts as purged, and an issue outside Trash is refused before any write.
- **Retention**: a GitHub issue has no separate deletion time, so the sweep uses
  `updated_at`, which is never earlier than the deletion. It runs with the git sweep (at most
  every six hours) for every provider connection a registered checkout links, using the
  longest `trash_cleanup_days` among those checkouts.

**Trash on GitLab Issues (HS2-DBKM89).** GitLab had the same bug: Delete sent
`state_event: close` with no marker, so the ticket read back as Completed. GitLab now uses the
same Trash design, in the adapter's single-colon label convention (`category:`, `priority:`,
`status:`):

| Hot Sheet                       | GitLab                                                        |
| ------------------------------- | ------------------------------------------------------------- |
| Not started / Started / Backlog | `opened`; `status:started` or `status:backlog`                |
| Completed                       | `closed`, no `status:` label                                  |
| Deleted (Trash)                 | `closed` + `status:deleted` and `deleted-from:<prior status>` |

- **Delete** closes the issue and labels it `status:deleted` and `deleted-from:<status>`
  (`not-started`, `started`, `backlog`, or `completed`). GitLab has one closed state and the
  adapter maps no close reasons (`close_reasons: false`), so `deleted-from:completed` alone
  records that the ticket was closed before Delete; no `closed:` label is written. Ordinary
  tags, category, and priority survive, and repeating Delete keeps the same restore label. An
  issue that was already closed keeps its original `closed_at`.
- **Reading**: a closed issue with `status:deleted` reads as `deleted` and appears only in
  Trash; its `close_reason` is Completed only when it was Completed before Delete. A reopened
  issue that still carries the label is not in Trash. `deleted-from:` is never a tag.
- **Restore** (the same routes, CLI, and MCP tool as GitHub) replaces the labels with the
  prior status's labels and sends `state_event: reopen` only when that status is open, so a
  Completed ticket stays closed. An issue trashed without `deleted-from:` reopens as Not
  started, and restoring an issue outside Trash is a conflict.
- **Permanent deletion** uses `DELETE /projects/:id/issues/:iid`, which GitLab allows only to
  project Owners and instance administrators. 204 counts as purged, and so does 404 or 410
  for an issue already gone. A 403 (Maintainer or lower, or a token without the `api` scope)
  keeps the issue closed in Trash and lists it under `retained` with the provider-neutral
  reason plus GitLab's message; it is never counted as purged. A 403 carrying GitLab's
  rate-limit headers is a rate limit, not a refusal, and stops the purge run. An issue
  outside Trash is refused before any write.
- **Retention** works as for GitHub, from the issue's `updated_at`.
- **Tests:** a stateful fake GitLab (REST v4 shapes) covers every starting status, repeat
  Delete, Restore, purge by an Owner, refusals, 404/410, rate limits, expiry, and Empty Trash
  (`gitlab_trash_tests.rs`), and `crates/hotsheet-server/tests/gitlab_trash_http.rs` covers
  the checkout and connection routes, Empty Trash, and the retention sweep. The opt-in
  `gitlab_live_trash_delete_restore_and_permission_checked_purge` writes only with
  `HOTSHEET_GITLAB_LIVE_WRITE=1`. It has not run, because the repository names no always-safe
  GitLab test project.

**Trash on Jira (HS2-73Z1R8).** Jira had no Trash mapping: Delete reached the adapter as a
status change, which it refuses (`status transitions`), and Restore and permanent deletion
were refused by capability name. Jira now has a real, restorable Trash that is a single
provider-owned label and nothing else:

| Hot Sheet       | Jira                                                                     |
| --------------- | ------------------------------------------------------------------------ |
| Not started     | a `new` (To Do) category status                                          |
| Started         | an `indeterminate` (In Progress) category status                         |
| Completed       | a `done` category status                                                 |
| Deleted (Trash) | the `hotsheet-trash` label, over whatever workflow status it already had |

- **Why a label and no transition.** The adapter maps no workflow transitions (`close: false`,
  and other status edits stay `Unsupported("status transitions")`), because Jira workflows are
  project-specific. Many cannot take an issue from a done status back to the exact status it
  had, so a Delete that transitioned to Done could not promise an exact Restore. Leaving the
  workflow status alone makes Delete and Restore an exact, idempotent round trip on every
  workflow, and no `deleted-from:` marker is needed. The tradeoff: in Jira itself a trashed
  issue keeps its status and shows on boards with the visible `hotsheet-trash` label until it
  is restored or permanently deleted.
- **Delete** adds `hotsheet-trash`, which has no space or colon, so every Jira label
  configuration accepts it. Ordinary labels, issue type, and priority survive, and repeating
  Delete changes nothing.
- **Reading**: any issue carrying the label reads as `deleted` and appears only in Trash,
  never in open, Queue, or All Tickets lists, even in an open workflow status. A done issue
  keeps `close_reason` Completed in Trash. The label is never a tag. A tag edit on a trashed
  issue keeps it in Trash, and the label passed as an ordinary tag is dropped rather than
  trashing the issue. A Trash read pushes `labels = "hotsheet-trash"` into JQL.
- **Restore** (the same routes, CLI, and MCP tool as GitHub) removes the label with Jira's
  `update.labels` `remove` operation. That leaves any label another client added in the
  meantime, and the ticket returns to its unchanged workflow status. Restoring an issue
  outside Trash is a conflict.
- **Permanent deletion** uses `DELETE /rest/api/3/issue/{key}`, which needs the project's
  Delete Issues permission. 204 counts as purged, and so does 404 for an issue already gone.
  A 403 keeps the issue in Trash and lists it under `retained` with the provider-neutral reason
  plus Jira's message. `deleteSubtasks` is never set, because subtasks outside Trash must not
  be deleted with their parent. Jira's 400 for a parent with subtasks keeps it in Trash as
  retained with a reason saying it still has child tickets. A 401 fails as an authentication
  error. A 429 is a rate limit and stops the purge run, and other errors fail. An issue
  outside Trash is refused before any write.
- **Retention** works as for GitHub, from the issue's `updated`. Jira writes it with a basic
  UTC offset (`+0000`), which the shared sweep now also reads, so Jira Trash does expire.
- **Tests:** a stateful fake Jira (REST v3 shapes) covers each workflow category, repeat
  Delete, Restore, tag edits, unsupported status changes, Trash and open queries, purge,
  403/400 refusals, a 404 race, rate limits, expiry, and Empty Trash
  (`jira_trash_tests.rs`). `crates/hotsheet-server/tests/jira_trash_http.rs` covers the
  checkout and connection routes, Empty Trash, and the retention sweep. The opt-in
  `jira_live_trash_delete_restore_and_permission_checked_purge` writes only with
  `HOTSHEET_JIRA_LIVE_WRITE=1`. It has not run, because the repository names no always-safe
  Jira test project.

Every write to a closed issue re-sends its current `state_reason` and `closed:` /
`duplicate-of:` labels, because GitHub silently resets an omitted reason to `completed`;
this is what lets a Works-as-designed ticket move to Verified and stay Verified. Reopening
drops the closed-only labels so the next close starts clean, and a stale open-only or
closed-only label on the other state is ignored on read. `verified_at` is reported as the
issue's `closed_at` when the issue carries `status:verified`. Project `providers.json`
contains connection metadata and a credential reference only; CLI/server resolve the
token through the OS-key registry (or its explicit environment override). GitHub CRUD
is available through `/providers/{connection}/tickets`, provider-aware MCP targeting,
and `provider-ls|get|new|edit|close` CLI commands. No operation writes a mirrored git
ticket. GitHub has no issue-creation idempotency key, so its capability advertises
`provider_idempotency: false`; transfer provenance is still recorded and retries
resolve it, while the host coordinator serializes same-process attempts.
The opt-in live contract was validated against `Small-Tale/hotsheet2` with a
repository-scoped OS-keychain credential: create, read, comment, and close all passed.

**Note metadata on external trackers (HS2-5YNASC).** Tracker comments have no metadata
fields, so a Hot Sheet-authored comment is the note text, an optional
`Confidence: NN%` trailer paragraph, and the hidden `<!-- hotsheet-note-id:<ulid> -->`
idempotency marker (shared code: `hotsheet-extsync/src/note_trailer.rs`). On read, the
trailer becomes the note's `confidence` only when the comment carries that marker and the
trailer is the final paragraph before it, after non-empty text, matching exactly
`Confidence: <integer 0-100>%`. Ordinary human comments, prose on the same line,
out-of-range or non-integer values, and earlier paragraphs never become a score. Jira
writes the trailer as its own ADF paragraph.
New feedback requests append `<!-- hotsheet-feedback-request -->` after the
idempotency marker; replies and `No response needed` acknowledgements append
`<!-- hotsheet-response-to:<hex-encoded native comment id> -->`. Provider reads
expose the request and response link using native note IDs and retain the older
sequential rule for comments without these markers (HS2-W1ENZD).
A note written by an AI with a worker id also appends
`<!-- hotsheet-note-actor:ai:<hex-encoded worker id> -->` (HS2-Z3SBRQ), read back as the
note's `actor` (`{"role":"ai","id":...}`) only after a valid note marker, so a person's
answer to that AI's FEEDBACK NEEDED request can be pushed back to it. Only an AI author is
written or read: a person's authorship still comes from the write request, so comment text
can never make a note count as a person's. A hand-written AI marker can at most make a
comment count as an AI's and point an answer's wake-up at that worker's live session in
the same checkout. Older versions ignore the extra line; comments written before it have
no actor. Opt-in live tests (HS2-533PP8) confirm on GitHub that the author line survives
and reads back, that a person's note (including one whose text imitates the line) and a
comment carrying the line without a valid note marker never read as AI, and that a
person's answer through the checkout route reaches only the asking AI's session. The same
round trip is written for GitLab and Jira but has not yet run against them.
Reads also expose the generated note marker as `hotsheet_note_id` alongside the
provider-native `id`, allowing ticket copy to remap a request and its response
correctly after reload or an idempotent retry. An opt-in live test confirms the request
and response markers, the open-request projection, and copy remapping on GitHub, GitLab,
and Jira (HS2-WT82VP).

`latest_confidence` is bounded by the current completion cycle on every provider
(HS2-N3RMTV). A completed or verified ticket reports its newest scored note written
strictly after the latest reopen, so an old score never survives a reopen unless the next
completion reports a new one. A completing note written just before the close still
counts. The git provider reads reopens from its activity notes. The external trackers
use their native history:

- **GitHub:** issue events with `event: "reopened"`, read page by page to the end.
- **GitLab:** `resource_state_events` with `state: "reopened"`, following `x-next-page`.
- **Jira:** changelog status items whose `from` status is in the `done` category and
  whose `to` status is not. The changelog carries status ids only, so the status
  catalogue (`GET /rest/api/3/status`) supplies the categories. It is requested only when
  the changelog has a status transition. A move between two done statuses is not a reopen.

The trade-off is request cost. History is read **only on detail reads**, and only when it
can change the answer: the ticket is completed or verified _and_ at least one comment
carries a score. List and page reads never fetch comments, so they report no
`latest_confidence` for external tickets and make no extra request per ticket. A scored
detail read pays one history request, or a few when the history spans several pages.
That history is capped at 50 pages of 100 entries. Jira may add one status-catalogue
request.

Comments are paged the same way (HS2-9GS5TS), on detail reads and on the `add_note`
idempotency check:

- **GitHub:** `per_page=100&page=N` until a short page.
- **GitLab:** `x-next-page`.
- **Jira:** `startAt` up to `total`, or until a short page when `total` is absent.

A ticket with more than 100 comments therefore costs one extra request per additional 100
comments, capped at 50 pages. In exchange, its newest notes, scores, and retry markers are
never dropped.

The reopen bound is covered by fake-transport tests on every provider. Opt-in live tests
also exist in the creds-gated live tier (HS2-7D9BPK). That tier is local-only: no CI
workflow runs it and the repository holds no tracker secrets (HS2-JMPW92, the maintainer's
choice for the beta). An operator runs it with `op run --env-file=.env --` as described in
[12 §12.7.6](12-code-organization-and-testing.md#1276-fixtures--ci):

- **GitHub:** the CRUD test walks score, close, reopen, re-close (no score), then
  re-score.
- **GitLab:** `gitlab_live_reopen_bounds_latest_confidence` does the same and writes
  only with `HOTSHEET_GITLAB_LIVE_WRITE=1`.
- **Jira:** the adapter cannot transition status, so
  `jira_live_reopen_bounds_latest_confidence` reads an operator-prepared reopened issue
  (`HOTSHEET_JIRA_LIVE_REOPENED_ISSUE`, `..._EXPECTED`). The one-time opt-in helper
  `jira_live_prepare_reopened_issue` prepares that issue through the REST transitions API
  and prints both values ([12 §12.7.6](12-code-organization-and-testing.md#1276-fixtures--ci)).

| Note capability                | git                      | GitHub Issues                        | GitLab                                   | Jira                                           |
| ------------------------------ | ------------------------ | ------------------------------------ | ---------------------------------------- | ---------------------------------------------- |
| `note_confidence` (append)     | yes                      | yes, comment trailer                 | yes, trailer                             | yes, ADF paragraph                             |
| Note edit (text or confidence) | yes                      | no (`note_edit` capability off)      | no                                       | no                                             |
| Activity `summary`             | yes                      | no (falls back to the comment body)  | no                                       | no                                             |
| `latest_confidence` derivation | current completion cycle | since last `reopened` event (detail) | since last reopened state event (detail) | since last changelog exit from `done` (detail) |

| Attachment capability                                   | git              | GitHub Issues                                           | GitLab                                    | Jira                                            |
| ------------------------------------------------------- | ---------------- | ------------------------------------------------------- | ----------------------------------------- | ----------------------------------------------- |
| `attachments` (add and read)                            | yes, store files | only with `attachment_repo`; assets repo + link comment | yes, project upload + marked note (17.4+) | yes, native attachments + metadata property     |
| `attachment_edit` (rename, delete, labels, annotations) | yes              | no                                                      | no                                        | no (Jira can delete, not rename)                |
| `attachment_delete` (delete only, HS2-51ADSG)           | yes              | no                                                      | no                                        | yes, file + rendition + metadata property       |
| `attachment_crop` (reversible image crop)               | yes              | with `attachment_repo`                                  | yes, rendition upload + note rewrite      | yes, hidden rendition upload + property rewrite |

In the web dialog a new GitHub connection starts from sign-in (HS2-1JT25R): its other settings
stay hidden and **Connect** stays disabled until GitHub authorizes. **Sign in with GitHub**
opens a small GitHub window and copies the one-time code to the clipboard within the same
click. It starts the promise-backed clipboard write before opening the popup, which consumes
WebKit's transient activation (HS2-8ECJ8W). Both start before waiting for the device code.
The dialog shows the code with **Copy code**,
**Reopen GitHub**, and **Cancel**, and closes the GitHub window itself once authorization
succeeds. GitHub Enterprise has an explicit **Use GitHub Enterprise…** path that asks for the
server address before sign-in and stores `{origin}/api/v3` as the connection's API base; the
dialog no longer has an API-base field for GitHub, and editing keeps the existing base.
The typed sign-in address preserves its scheme and explicit port, including a default
port (HS2-VKNA12). Only normalized `https://github.com` selects the public default;
other origins, including `api.github.com` and public-host addresses with a port, retain
their configured identity. Host-only input defaults to HTTPS. Reject paths, credentials,
queries and fragments before opening a popup or requesting authorization.
The signed-in confirmation displays the configured authority, including an explicit
default or custom port, and keeps the ordinary public GitHub label (HS2-CG78BN).
The address hint, sign-in actions and validation message remain separated when the
dialog narrows and returns to its wide layout (HS2-338S9K).

GitHub App device authorization is the default interactive setup path. The browser starts
an authorization session and performs one blocking wait; only the user code, verification
URL, installed repository names, and an opaque credential reference cross the browser
boundary. The server owns protocol pacing (`authorization_pending` and `slow_down`), stores
access/refresh bundles in the OS credential store, refreshes expiring access tokens, and
reports expiry, denial, cancellation, revoked credentials, and SAML reauthorization
requirements. GitHub Enterprise derives its web origin from the configured `/api/v3` API
base. The web dialog has no manual credential-reference field for GitHub: sign-in supplies
the credential, and editing keeps the existing one (HS2-48GA17). A pre-registered key
(`hotsheet key set`) can still be named in `providers.json` as a headless/advanced path.
The machine server shares each managed GitHub sign-in bundle in process memory across
provider and account requests, so concurrent reads need one OS credential-store approval.
The cache is cleared when `keys.json` changes and updated when the server replaces or
deletes a credential; CLI reads continue to use the OS store directly (HS2-EG3ANE).
HS2-HWC0FS narrows that optimization to selected account
rows with a private valid credential generation. Its single ticketing-owned observation
decodes and hashes one byte image; the server checks eligibility for every hit and
before installing a result, and does not retag an overlapping result with a new
generation. Native set/delete evict rather than seed precommit cache values. Public
account metadata stays unchanged. Missing/invalid generations bypass values and denials,
including repeated identical legacy-map writes; unrelated eligible accounts are not
vetoed by an ineligible selected account. Duplicate reserved generation properties are
malformed metadata, while singly invalid optional values remain compatible but uncacheable.
This is a successful-publication/as-of contract, not native/metadata atomicity or old-map
rollback protection. Since HS2-67SP63, an account with an unfinished change is fenced.
The cache neither serves its value nor reads the backend for it; it returns
`RecoveryRequired` until `hotsheet key recover` runs. Hand restore of `keys.json` is
unsupported.
New connections need no user-chosen id: a create request with an empty `id` gets a readable
unique one (`github-small-tale-hotsheet2`, then `-2`, …), and a blank display name defaults to
the provider name ("GitHub Issues"). After sign-in the repository field is a searchable list of
every repository the app can reach, gathered across all of the user's app installations with
`Link: rel="next"` pagination (HS2-27T5WT). Editing an existing connection reloads this list
using its saved account; both the issue repository and optional attachment assets repository
offer those choices while
retaining their current values. A failed lookup leaves manual path entry available (HS2-Y5588D).

GitHub pagination targets must be absolute HTTP(S) URLs on the selected API origin
(HS2-TAG2ZP). Scheme and host casing are normalized; an explicit port remains significant,
including an explicit default port. Relative/query-only/network-path links, credentials,
fragments, whitespace/control characters, backslashes and path traversal are rejected before
another authenticated request. Ticket cursors additionally retain the configured API path
prefix (including Enterprise `/api/v3`) and the selected repository's issue-list path;
`/issues?` text inside a query value cannot grant that path scope. When GitHub returns
`/repositories/<numeric-id>/issues` inside the configured API prefix in a next link, Hot Sheet
retains its query bytes and rewrites the path to the configured repository's issue list before
returning the cursor or following it (HS2-J7GZ4J). Caller-provided cursors still require the
configured repository path. A malformed or foreign next
target fails the read explicitly rather than presenting a truncated success. Account lists
retain their 100-request bound per walk; issue aggregation and native keyset walks allow
10,000 requests per walk (up to one million issues at the native page size). Cycles and
exhausted bounds return errors. Independent page reads remain stateless, and an obsolete
keyset resume hint may restart a fresh walk at the first page.

GitHub only exposes repositories the app is
installed on, so the list response also reports each installation's account, whether it grants
`all` or `selected` repositories, and its settings page; the dialog explains a missing
repository, links to **Change access** for limited installations and to **Add another account
or organization** (the app's `installations/new` page, derived from the installations'
`app_slug`), and offers **Refresh list** after the user changes access on GitHub. With no
installation yet, **Install Hot Sheet on GitHub** links to the bundled first-party App
`hot-sheet-2`; refresh then loads the repositories granted by the new installation
(HS2-FDTJ98). The first-party public
GitHub.com Client ID (`Iv23lialgSTESydkTreA`) is bundled into development and release server
builds; it is an identifier, not a secret. `HOTSHEET_GITHUB_APP_CLIENT_ID` may override it
for development builds. The server build fails clearly if neither the override nor the
tracked `crates/hotsheet-server/github-app-client-id.txt` contains a valid GitHub App Client
ID, so an unconfigured release cannot silently ship.
The App slug is also build-validated from `crates/hotsheet-server/github-app-slug.txt`;
`HOTSHEET_GITHUB_APP_SLUG` selects a custom public App. Slugs accept only lowercase
letters, numbers, and interior hyphens. Both bundled files participate in source freshness.

The first-party app is registered for any-account installation with Device Flow enabled,
webhooks disabled, Metadata read-only, and Issues read/write. Assets-repository uploads
also require Contents read/write and installation access to the chosen repository, as
described above. Permission changes require installation owner approval.
GitHub Enterprise Server installations require a separately registered app and Client ID on
each host. Operators configure those public IDs on the server as a JSON origin map, for
example `HOTSHEET_GITHUB_ENTERPRISE_APP_CLIENT_IDS='{"https://github.example.com":"Iv…"}'`.
Configure its installation slug separately with
`HOTSHEET_GITHUB_ENTERPRISE_APP_SLUGS='{"https://github.example.com":"enterprise-app"}'`.
Origins normalize case and trailing slashes but match only the configured host. Device
authorization, token refresh, account/repository API reads and installation URLs use the
same normalized origin (HS2-K0D3TJ). Exactly `https://github.com` uses `https://api.github.com`;
other configured origins use their own `/api/v3`. An explicitly supplied port remains part
of the origin, including a default port; it is not silently collapsed. Invalid device-client
origins fail before a transport request. A missing slug mapping explains that operator setup
when no installation can supply its URL;
an existing installation-derived URL remains usable without the mapping. Public App
configuration never substitutes for a missing Enterprise App.
Existing installation grants and reachable repositories remain available if optional
App-slug metadata is absent and no fallback slug is configured; only their optional
installation link is omitted. A genuinely empty first-install state still explains
the missing operator configuration (HS2-FDTJ98).
An attempted Enterprise sign-in without an exact host entry fails before contacting GitHub
and explains how to provision it. Windows credential storage is tracked by HS2-N3R18X.

Built in the GitLab/Jira increment: both adapters use the same provider-neutral
routes and qualified identity contract without creating git-store mirrors. GitLab
maps project issue IIDs, URLs, labels, usernames, and notes; uses project-issue
pagination and incremental `updated_after` reads; and explicitly declines assignment
because its write API requires numeric provider-native user IDs. It closes an issue only as
completed: GitLab has no close reason, so a `not_planned`, `obsolete`, `works_as_designed` or
duplicate close is refused as unsupported (`close_reasons`), and the host refuses the same for
every provider that reports `close_reasons: false`. A move out of such a source closes it as
completed (HS2-28BZE5). Jira Cloud maps
issue keys, browse URLs, ADF descriptions/comments, status categories, priorities,
types, labels, and account IDs; uses enhanced JQL search with opaque page tokens; and
declines close/status transitions unless a future connection supplies an explicit
project-workflow mapping. Hot Sheet reads a Jira description as its plain text; an edit writes
the description only when it changes that text, and then as plain ADF paragraphs, so media,
mentions, links, tables and other rich nodes of that description are not kept. Delete,
Restore, moves and title, type, priority or tag edits never send the description, so they
leave the rich ADF untouched (HS2-DQTN62). Both expose opaque optimistic-concurrency tokens, typed
authentication/rate-limit failures, local date-bound filtering, server-owned
credential references, deterministic fake-transport coverage, and opt-in live drift
tests.

The first Kerf/Web Awesome client surface manages those non-secret connection
records through authenticated server CRUD routes, selects the default creation
target, aggregates or filters tickets by provider, links native qualified identity
to its provider URL, and derives enabled operations and copy/move destinations from
advertised capabilities. Provider secrets never appear in connection responses;
the UI names only a server-owned credential reference.

The headless `github-sign-in` command uses the same GitHub App Client ID selection,
device protocol, keychain bundle format, and refresh boundary as the server
(HS2-DJA052). `github-connect` creates or updates the non-secret connection
idempotently and can link a registered checkout; `providers`, `provider-ls`, and
`provider-remove` then cover listing, live reads, and permanent removal without a
server. A GitHub App credential is unwrapped before a CLI provider read and refreshed
in the keychain when near expiry. The server and CLI prepare connection registry
updates through the same validated workflow.

**Jira Cloud OAuth 2.0 (3LO) sign-in (HS2-HP35HT).** Instead of pasting an API token, a
Jira Cloud source can sign in once through Atlassian, in any browser on any device; the
server then holds only a refresh token from which it mints short-lived access tokens.

- **App registration (provider-neutral steps).** An administrator registers an OAuth 2.0
  (3LO) integration in the Atlassian developer console, adds the Jira API with the minimum
  scopes Hot Sheet uses (`read:jira-work`, `write:jira-work`, `read:jira-user`) plus
  `offline_access` for refresh tokens, and sets a callback URL. The client id and callback
  URL are passed as `--client-id`/`--redirect-uri` or `HOTSHEET_ATLASSIAN_CLIENT_ID`/
  `HOTSHEET_ATLASSIAN_REDIRECT_URI`; a client secret, when the app has one, is read only from
  an environment variable (`--client-secret-env`, default
  `HOTSHEET_ATLASSIAN_CLIENT_SECRET`), never from an argument. No Hot Sheet app is
  registered or bundled yet (HS2-A4D91M).
- **Headless path.** `hotsheet jira-sign-in [--site <url>] [--credential <ref>]` prints the
  authorization URL (`auth.atlassian.com/authorize`, `audience=api.atlassian.com`,
  `prompt=consent`, a fresh `state` and a PKCE S256 challenge), then reads the redirect URL
  (whose `state` must match) or the bare code from standard input. It exchanges the code at
  `auth.atlassian.com/oauth/token` (refusing a response without a refresh token), looks up
  `api.atlassian.com/oauth/token/accessible-resources` and picks the granted site matching
  `--site` (or the only granted site; several without `--site` are refused), and stores one
  `jira_oauth` bundle in the OS keychain behind the printed opaque credential reference,
  recording the site as the key's metadata. `hotsheet provider-connect jira <KEY>
--credential <ref>` then creates the source from that bundle: `settings.base_url` is the
  signed-in site, `settings.cloud_id` and `settings.api_base` route the API, and no email is
  needed (`--email` is refused, and a `--site` other than the signed-in one asks for a new
  sign-in).
- **Requests.** A source with `settings.cloud_id` calls
  `{api_base}/ex/jira/{cloud_id}/rest/api/3/...` (default gateway
  `https://api.atlassian.com`, which must be https) with `Authorization: Bearer`; browse links
  keep the site URL. Token reads resolve the bundle as an `oauth_refresh` grant (`docs/04`
  §4.7.1): a valid persisted access token is reused, a due one is refreshed with the rotated
  refresh token saved in one write, and a revoked or already-spent refresh token asks the
  user to sign in again.
- **Fallback.** Pasted API tokens (email + token, Basic auth) remain supported and unchanged
  for instances without 3LO, such as Jira Data Center.
- **Not yet built.** The client UI and server routes that run the same workflow
  (HS2-CT2QQ9), and live verification against a registered app (HS2-A4D91M).

**GitLab OAuth sign-in (HS2-TQJBTF).** Instead of pasting a personal access token, a GitLab
source on gitlab.com or a self-managed instance can sign in once through the instance's own
OAuth provider, in any browser on any device; the server then holds only a refresh token
from which it mints short-lived (two-hour) access tokens.

- **Application registration (provider-neutral steps).** An administrator registers an
  OAuth application on the GitLab instance (user, group or instance applications), selects
  the `api` scope (the provider creates and edits issues, notes, labels and uploads;
  `read_api` cannot write and GitLab has no narrower write scope) and sets a redirect URI.
  The application id and redirect URI are passed as `--client-id`/`--redirect-uri` or
  `HOTSHEET_GITLAB_CLIENT_ID`/`HOTSHEET_GITLAB_REDIRECT_URI`; a confidential application's
  secret is read only from an environment variable (`--client-secret-env`, default
  `HOTSHEET_GITLAB_CLIENT_SECRET`), never from an argument. No Hot Sheet application is
  registered or bundled yet (HS2-3NNH3K).
- **Headless path.** `hotsheet gitlab-sign-in [--instance <url>] [--credential <ref>]`
  (default instance `https://gitlab.com`; a self-managed instance may live under a path)
  prints `{instance}/oauth/authorize` with `response_type=code`, `scope=api`, a fresh
  `state` and a PKCE S256 challenge, then reads the redirect URL (whose `state` must match)
  or the bare code from standard input. It exchanges the code at `{instance}/oauth/token`
  (with the verifier and redirect URI; a response without a refresh token is refused),
  checks the token with `GET {instance}/api/v4/user` and stores one `gitlab_oauth` bundle
  in the OS keychain behind the printed opaque credential reference, recording the instance
  as the key's metadata. `hotsheet provider-connect gitlab <namespace/project> --credential
<ref>` then creates the source from that bundle: `settings.api_base` is the instance's API
  root and `settings.auth` is `oauth` (a different `--api-base` asks for a sign-in on that
  instance).
- **Requests.** A source with `settings.auth = "oauth"` sends `Authorization: Bearer` for
  every request, including uploads. Token reads resolve the bundle as an `oauth_refresh`
  grant (`docs/04` §4.7.1): a valid persisted access token is reused, a due one is
  refreshed 60 s before expiry with the rotated refresh token saved in one write, and a
  revoked or already-spent refresh token (`invalid_grant`) asks the user to sign in again.
  A bundle is only ever used for the API root it was signed in on.
- **Fallback.** Pasted personal, project and group access tokens remain supported and
  unchanged (`PRIVATE-TOKEN`); reconnecting a source with a pasted token drops
  `settings.auth`.
- **Not yet built.** The client UI and server routes that run the same workflow
  (HS2-DY6E7S), and live verification against a registered application (HS2-3NNH3K).

Removing a data source is permanent and user-initiated (HS2-724S9N, HS2-SM9PM8). Two
shared, idempotent workflows in `hotsheet_ticketing::connection_removal` back it:

- **Remove from this project** — `detach_source`, behind
  `DELETE /checkouts/{reference}/sources/{id}`, `hotsheet checkout remove-source`, and the
  web Ticket sources row action / edit dialog's **Remove from this project…** (confirmed
  inline). It unlinks the source from that checkout (clearing a default that named it).
  When no other checkout links the connection afterwards, its `providers.json` record is
  deleted too, because the source lived with the project. A source still shared with
  another project (attached headlessly) is kept for it, and the report lists who still uses
  it. A repeat with nothing left to do is an explicit not-found.
- **Remove everywhere** — `remove_provider_connection`, behind
  `DELETE /provider-connections/{id}` and `hotsheet provider-remove <id>`: it unlinks the
  connection from every registered checkout and drops its `providers.json` entry.
  Repeating it reports nothing left to remove and still cleans dangling checkout links
  left by older clients.
  The CLI refuses to remove the current store's own Git ticket source before altering
  its checkout links or provider registry (HS2-VVKRPP).

Neither deletes the credential: a sign-in is a machine-wide **account** that other projects
may reuse, signed out separately (see below). Ticket data stays in the provider — nothing
is mirrored locally — so no other local state names the connection. The response reports
what was removed and which account was kept.

Disabling a data source is temporary (HS2-SF6W34). A disabled connection keeps its
`providers.json` record (with `"disabled": true`; the flag is omitted when enabled), its
checkout links, and its credential, but Hot Sheet neither reads from nor writes to it:
the server refuses to build its provider before any credential or network use, merged
checkout views and counts leave it out (its tickets are simply not shown — nothing is
mirrored locally), unqualified lookups skip it, and a qualified read or any mutation fails
with an explicit "connection is disabled" error. Duplicate-backlink scans skip it rather
than reporting it inaccessible. Toggle it with `PUT /provider-connections/{id}/disabled`
(`{"disabled": bool}`), `hotsheet provider-disable|provider-enable <id>`, or the web edit
dialog's **Disable / Enable** action; the settings list badges it **Disabled**. An ordinary
connection edit preserves the flag.

Transfer admission also checks both explicit selected IDs before constructing either
side or resolving its credential (HS2-DJWTB0). Matching disabled external metadata
applies to injected replacements; unrelated disabled sources do not veto a transfer.
Hosted-only Git sources retain their local authority. A second fresh metadata check
before transfer ticket I/O also considers the constructed winner, so changing a record
from external to Git cannot exempt a stale external object. These are as-of admission
checks: a disable observed during construction can refuse the transfer but cannot undo
earlier permitted credential access, and a toggle after final admission can race an
already admitted operation. Move confirmation and operation-id retry identity remain
unchanged. The owned synthetic server fixture exercises disabled and enabled transfer
admission through the authenticated routes.

A checkout link (`TicketSource` in `checkouts.json`) copies its connection's locator.
Editing a connection's repository or project with `PATCH /provider-connections/{id}` or
its checkout-scoped twin (a project's Ticket sources edit) rewrites that copy on
every checkout that links the connection, in one locked registry write, so no linked
project keeps the old value (HS2-RCBKA3). Git links are path-derived and never change
through a connection edit. The headless `github-connect` refuses to retarget an existing
connection to another repository, so the CLI cannot create a stale copy.

### Machine-installed ticket sources (HS2-WTHN4K)

After installing and approving a code plugin with the `ticket_source` capability,
run `hotsheet-cli provider-attach-plugin <package-id> <locator> --checkout <checkout>`.
The command pins the approved package digest and creates a disabled provider
connection linked to that checkout. Repeating the same attachment preserves the
connection ID and enable state. A failed first link leaves a disabled connection
that the same command can attach again.

For a package with settings, pass `--settings <file>` with two optional JSON
objects, `settings` and `credential_refs`. Settings carry string or choice values
declared by the manifest. Secret fields take a named key reference of the form
`plugin.<package-id>.<name>`. The host resolves the exact names from the
credential store and places the values in the plugin Configure request.

Run `hotsheet-cli provider-enable <connection-id>` to include the source in
checkout reads. The checkout server merges plugins advertising `query_after` and
uses their summaries for counts. A qualified ticket detail also uses its checkout link. To read a single native ticket headlessly, use
`hotsheet-cli provider-get <connection-id> <native-id> --checkout <checkout>`.
A read needs the exact current link, an enabled connection, and the pinned package
approval. A removed, changed, or revoked package surfaces a source error without
starting the process. A changed package needs explicit approval and a new
attachment. Disable or detach with the existing provider and checkout commands.
Removing the machine package leaves project links recoverable by reinstalling
and approving the pinned revision.

### Project-owned sources, machine-wide accounts (HS2-SM9PM8)

Ticket sources are never global. A provider connection is **owned by the checkouts that
link it** in `checkouts.json`; links stay many-to-many, and each checkout keeps its own
default source (HS2-3SCH1K). `providers.json` remains the non-secret record store for those
connections, but it is not a catalog a project browses: no project is offered another
project's sources. It is machine-local, like `checkouts.json`: each machine keeps one
registry, `${HOTSHEET_HOME}/providers.json`, that the desktop app and every CLI share, and the
store never syncs it ([02](02-ticket-storage.md) §2.11.1, HS2-1M8E9D, HS2-7QPJ05). A teammate connects an external source
once per machine, as each machine already signs in to its own account.

- `GET /checkouts/{reference}/providers` lists only that checkout's linked sources, in link
  order, marked `default` by the checkout's own default source; the web client routes a
  project's `/providers` there, so the composer, capabilities, and **Project Settings →
  Ticket sources** see only the project's sources.
- `GET /checkouts/{reference}/provider-connections` returns only the connections that
  checkout links, each with `projects` (every checkout that owns it), so a source shared
  with another project says so. `POST` to the same path creates a source **owned by that
  project**: the connection record and the checkout link in one request (with
  `make_default`); a failed link removes the new record again. `PATCH …/{id}` and
  `PUT …/{id}/disabled` edit or disable it and answer 404 when the checkout does not link
  it, so a project can never touch another project's source through its own routes. The
  web bridge routes a project's `/provider-connections` calls here.
- **Project Settings → Ticket sources** offers the default-source choice, editing a
  source's details, **Disable / Enable**, and **Remove from this project**. It has no
  "Other connections on this machine" list. Attaching an existing connection to a second
  checkout is deliberately headless only: `hotsheet checkout add-source`.

What _is_ machine-wide is the **account** — the sign-in a connection uses, its credential
reference (`settings.credential.secret`) held in the OS keychain. `hotsheet_ticketing::accounts`
derives accounts from the connection records, the checkout links, and `keys.json`; they are
never stored, so there is nothing to migrate:

- `GET /accounts` / `hotsheet account list [--json]` list each account (`id` = credential
  reference, `provider`, `host`, `base_url`, account `identity`, `managed` for a Hot Sheet GitHub
  sign-in) with its sources and the projects using each. `base_url` is the endpoint a new
  source reusing the account needs — a GitHub Enterprise or self-managed GitLab `api_base`, or
  the Jira site — and is omitted for the public github.com/gitlab.com default when no
  explicit endpoint is recorded. A Hot Sheet GitHub sign-in
  (`github-app-*`) that no source uses yet is listed too; other unused keys (AI-provider keys)
  are not accounts.
  Reusing a saved GitHub account carries its complete supplied API endpoint into the new
  source unchanged, including explicit default/custom ports and custom API paths
  (HS2-WV6QCR). It does not reconstruct an API endpoint from a serialized URL origin.
  A present malformed endpoint is rejected before repository lookup or source creation;
  ordinary outer spaces may trim, but controls and internal whitespace, credentials,
  queries, fragments and backslashes are rejected before URL normalization. Missing
  endpoint metadata permits the public default only for a reported canonical github.com
  host. Unknown or nonpublic missing endpoints require another account or a new sign-in,
  rather than guessing an API path. Invalid selection clears any previous selected account.
  This clarifies the older unused-account flow (HS2-SM9PM8): an unreadable legacy sign-in
  with no site remains listed but cannot be assumed public; after a normal metadata
  refresh establishes its public endpoint identity, the same account can be reused.
  Explicit public API endpoints retain ordinary GitHub presentation; presentation does
  not discard or replace their separately transported endpoint setting.
  Account changes, back/reset and a fresh sign-in do not retain the old endpoint; editing
  still keeps the existing source endpoint. This neither rewrites account metadata nor
  reconciles valid legacy endpoints of ambiguous provenance (HS2-6H8ZY6).
- **GitHub account identity (HS2-1D350D).** Device sign-in looks up the authenticated
  `/user` login and records it as non-secret `identity` metadata in `keys.json`. A failed
  lookup does not block sign-in. Both the server and CLI device flows record this label,
  and token refreshes keep it. The new-source picker shows the login with its host; for an
  older sign-in without a saved login it shows a short credential-reference suffix so
  multiple sign-ins on the same host are distinguishable. `POST /accounts/{id}/identity`
  explicitly resolves one older managed sign-in: it reads the selected keychain item once,
  refreshes an expired token when possible, asks GitHub `/user` for the login with a bounded
  request, and persists the login as non-secret metadata. The response is `{identity}`;
  a missing credential returns 404, a non-managed credential returns 400, and an unavailable
  GitHub lookup returns an error without altering the saved label. Account listing never
  performs the GitHub lookup automatically. For several older sign-ins, the explicit
  `hotsheet account backfill-logins [--limit N]` command resolves up to five missing
  managed logins by default (range 1–10); `--after <credential-ref>` reaches later
  accounts if earlier ones fail. It persists each success and reports expired credentials
  or unavailable network without undoing other successes (HS2-5FJH64).
  Refresh and `/user` requests each use the transport's 30-second timeout; a failed
  batch exits nonzero. Repeating the command skips already labeled accounts.
- **Host of an unused sign-in (HS2-16MYXN).** The device flow (server and `github-sign-in`)
  records the sign-in's web origin as non-secret `site` metadata in `keys.json`, kept across
  token refreshes. An unused sign-in reports that site's host and, for GitHub Enterprise, its
  `/api/v3` `base_url`. A sign-in stored before sites were recorded is backfilled once from its
  keychain bundle's `web_base` by the shared `credentials_with_sites` helper behind both
  listings; one whose bundle cannot be read keeps an empty host (the picker then says
  "GitHub · sign-in <suffix>"). Creating a GitHub source (`POST
/checkouts/{reference}/provider-connections` or `POST /provider-connections`) without an
  `api_base` fills it from the reused sign-in's recorded Enterprise site, so a reused
  Enterprise account never falls back to github.com; `github-connect` already derives it from
  the bundle.
- **Historical GitHub origin inference (HS2-0HE7E4).** Saved bundle `web_base` and reused
  account `site` inference share the protocol/configuration origin normalizer in ticketing.
  Scheme/host case, surrounding whitespace and trailing slashes normalize before selecting
  the public default. Only exact normalized `https://github.com` is public; explicit ports,
  including `:443`, remain distinct and infer that origin's `/api/v3`. A known malformed
  saved origin fails source creation before connection or checkout writes. Account listing
  stays tolerant and omits an inferred endpoint for invalid historical metadata; inference
  does not rewrite saved credentials. CLI reconnect preserves its inferred-Enterprise-first,
  then existing-endpoint fallback; a public origin or raw PAT uses the existing fallback.
  Server creation preserves an explicitly supplied `api_base` before metadata inference.
  Older missing site metadata keeps the existing default/fallback behavior. Server inference
  reads metadata only, without a new keychain lookup. This does not change fresh sign-in form
  parsing (HS2-VKNA12).
- `DELETE /accounts/{id}` / `hotsheet account sign-out <id>` delete the credential. Both
  refuse (409 / non-zero exit) while any source still uses the account, naming the projects.
  An installed plugin source uses each credential its `credential_refs` names, so signing out
  of a key such a source references is refused too, naming that source (HS2-7KK57Q).
- `DELETE /accounts/{id}/sources/{connection_id}` removes an orphaned connection shown under
  that account in App Settings → Accounts (HS2-G0E8ZS). The server checks the credential
  reference and refuses (409) if any checkout links the source; a mismatched account or
  missing connection returns 404. Removing the connection keeps the sign-in, which can then
  be reused or signed out separately. The UI shows the connection ID and requires an inline
  confirmation before this action.
- `GET /accounts/{id}/github-repositories` lists the repositories a signed-in GitHub account
  can reach (refreshing its token server-side), so adding a source in another project
  reuses the sign-in and picks that project's own repository. **App Settings → Accounts**
  shows the same listing.
- **GitLab and Jira reuse (HS2-F5HNJN).** Adding a GitLab or Jira source offers that
  provider's accounts and prefills the new source from the chosen one: the credential
  reference (`id`), the Jira email (`identity`), and the GitLab API base or Jira site
  (`base_url`). The project enters its own project path or key. Headless, `hotsheet account
list` prints the same `account:` and `endpoint:` values for each account.
- **Headless GitLab and Jira sources (HS2-65KYVP).** `hotsheet provider-connect gitlab
<namespace/project>` (`--api-base` for self-managed GitLab) and `hotsheet provider-connect
jira <KEY> --site <URL> --email <addr> [--up-next-label <label>]` take `--credential <ref>`
  or `--account <id>`. An
  account fills the credential, the Jira email, and the site or API base; explicit flags
  win, and an account of another provider is refused. `--checkout <ref>` links the source
  (`--default` makes it that checkout's default). The command runs the same
  `hotsheet_extsync::connect_source` workflow as `POST
/checkouts/{reference}/provider-connections`: the provider descriptor validates the
  locator and settings before anything is written, and a failed link restores the previous
  record. It is idempotent. A repeat with the same provider, locator, and host (or the same
  `--id`) updates that record instead of adding one, and keeps its name, disabled state,
  and record default unless flags change them. The referenced credential must exist
  (keychain or `HOTSHEET_API_KEY_*`); no provider API is called while connecting.

**GitHub endpoint provenance and recovery (HS2-6H8ZY6).** A saved connection
records one fixed endpoint decision: Explicit preserves the selected full API URL,
Inferred binds an API URL to a normalized saved sign-in site, and LegacyUnknown
retains an unmarked historical endpoint. URL spelling alone never establishes
historical intent. Public GitHub inference omits `api_base`; Enterprise inference
uses its saved site and preserves valid ports. PAT and legacy credentials retain
fixed routing. A changed or unavailable saved site refuses an Inferred read;
malformed or pending provenance refuses reads and ordinary edits. Selected-source
proofs are rechecked around credential and provider I/O.

CLI `github-connect` accepts `--api-base` or `--public-api` for an explicit choice.
For a saved GitHub App site it otherwise derives an Inferred endpoint. An unmarked
legacy endpoint conflicting with that site refuses with review instructions; the
synthetic uppercase public site plus historical `/api/v3` case is covered. The web
fresh sign-in sends the same inferred intent; a reused account passes its saved
complete endpoint explicitly. Server create routes use the same typed workflow.
No account probe, credential rewrite, or automatic legacy migration occurs.

A typed create can leave an exact pending operation if its checkout link fails.
`github-recover <connection>` resumes that saved link, and `--compensate` removes
only its unchanged pending candidate. Repeating either action is safe. Authenticated
HTTP exposes the same recovery route. HTTP endpoint review first reads
`/provider-connections/{id}/endpoint-review`, then submits an explicit choice with
that exact expected snapshot; stale review and unreviewed material edits refuse
without writes. Provider and checkout publication remain separate file operations.
Project open validates stores without maintenance, admits provider links, then
hosts Git stores; a refused provider link cannot trigger Git maintenance.

**Existing installs.** Nothing is rewritten. Every pre-existing connection is owned by the
checkouts already linking it, and every credential a connection references becomes an
account. A connection left in `providers.json` with no linking checkout (a catalog-only
entry from before HS2-SM9PM8) is kept and reported under its account as used by no
project; remove it with `hotsheet provider-remove <id>` or keep it for a later
`checkout add-source`.

Headless parity: `hotsheet checkout add-source|remove-source|set-default` act on one
project's sources; `github-connect --checkout` (GitHub) and `provider-connect gitlab|jira
--checkout` (GitLab, Jira) create and link one; `account list|sign-out` manage accounts; `providers`, `provider-disable|provider-enable`, and `provider-remove`
address a connection directly.

## 16.12 Cross-references

- Git provider format and guarantees: [02-ticket-storage.md](02-ticket-storage.md)
- Index/cache behavior: [03-indexing-and-query.md](03-indexing-and-query.md)
- Server, CLI, settings, and secure keys: [04-core-server-cli.md](04-core-server-cli.md)
- Plugin loading/trust model: [05-ai-tool-plugins.md](05-ai-tool-plugins.md)
- Assignment/review semantics: [10-assignment-and-collaboration.md](10-assignment-and-collaboration.md)
