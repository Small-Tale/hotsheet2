# 10. Assignment & Human-in-the-Loop Collaboration

> **Status: Core data model + write path shipped (HS2-20).** Addresses the
> maintainer's note (2026-08-19): _"need to think about ticket assignment/claiming in
> a distributed setting and tickets that humans need to be assigned to / in the loop
> for. On teams we might want the specific attention of one or more people to either
> directly do work or to provide feedback. Need to figure out how that works with
> git-based tickets."_ Tracked: HS2-20.
>
> **Built:** the `assignees` / `review_requests` frontmatter fields (§10.2), the
> committed **`people.json` roster** (`hotsheet-ticketing::roster`), the semantic
> **union merge** of review requests by their own ULID (`merge.rs::merge_reviews`),
> the **`ops::assign`** write (set assignees + union review requests), an
> **`assignee` query filter** (CLI/`ops`/MCP file-scan path), and the CLI surface —
> `hotsheet-cli assign <slug> --to <email> [--clear] [--review <email>:<kind>]
[--remove-review <email|request-id>]` (HS2-GWT24J) and
> `hotsheet-cli people list|add`.
>
> **Now also built:** the index `assignees`/`reviews` **facet tables** so
> `assignee` + `review_requested` filter index-side too (HS2-89/HS2-T84F9F), and the
> **"assigned to me" / "needs my review" / "I requested" derived views** via the
> `me` sentinel — `assignee=me`, `review_requested=me`, and `review_by=me` resolve to
> the store's git `user.email` in the CLI, server, and MCP. New review requests record
> `requested_by`; older files remain readable without it (HS2-TCDTCH/HS2-NZT80R).
> **Now also built (HS2-NZT80R):** authenticated default/store/checkout-scoped assignment
> endpoints, assignment-specific live events, recipient-addressed notification records,
> and `people seed-github` using the server-side/keychain GitHub token. GitHub profiles
> without a public email are reported and skipped rather than fabricating git identities.
> Native display and next-sync desktop presentation remain client work.

## 10.1 Two different "who's on this?" concepts — keep them separate

HS1 has exactly one mechanism (`claim/lease`) and it is about **machine workers**
draining a pool. Teams need a **second, orthogonal** mechanism about **people**.
Conflating them is the trap.

|                  | **Claim / lease** (machines)                        | **Assignment** (humans)                                 |
| ---------------- | --------------------------------------------------- | ------------------------------------------------------- |
| Who              | An AI worker / agent process                        | A named person                                          |
| Purpose          | Prevent two workers doing the same ticket right now | Direct a person's attention to do work or give feedback |
| Lifetime         | Seconds–minutes, **expiring** (auto-reclaimed)      | Durable until the person acts / it's cleared            |
| Storage          | `claim_*` frontmatter, ephemeral                    | `assignees` / `review_requests` frontmatter, shared     |
| Distributed role | Coordination correctness                            | Team workflow / notification                            |

A ticket can have both at once: assigned to _Dana_ (human) while an _agent_ holds a
live claim doing the mechanical part. They don't contend.

## 10.2 The data model (shared, in the ticket file)

Two frontmatter fields, both **Tier A shared** ([02](02-ticket-storage.md) §2.11)
so every teammate sees them and they sync + merge automatically:

```yaml
assignees: [dana@example.com, alex@example.com] # people expected to do the work
review_requests: # people whose input is wanted
  - { who: dana@example.com, kind: feedback, by: 01J9ZK…req-ulid, at: 2026-08-19T…, requested_by: alex@example.com }
  - { who: sam@example.com, kind: review, by: 01J9ZK…req-ulid, at: 2026-08-19T…, requested_by: alex@example.com }
```

- **`assignees`** — a set of person identities expected to _do_ the ticket.
- **`review_requests`** — a set of "I need this person in the loop" asks, each with
  a **kind**: `feedback` (weigh in), `review` (approve/verify), or `fyi` (awareness).
  `requested_by` is the requesting person's git email. Each request carries its own
  ULID `by`, so requests **merge by set-union** exactly
  like notes — two people adding a reviewer never conflict.
- **Clearing a review request is explicit (HS2-GWT24J).** "Durable until the person
  acts / it's cleared" (§10.1): no Hot Sheet write is defined as the person's answer.
  A note may be addressed to anyone, and a status change says nothing about whose
  input was given. So nothing clears a request implicitly. The person, the requester
  or anyone else removes it once it has been answered:
  - CLI: `hotsheet-cli assign <slug> --remove-review <email|request-id>`, and
    `provider-assign --remove-review`;
  - HTTP: `remove_reviews` on `POST …/assign` and on the provider assign route;
  - MCP: `remove_reviews` on `hotsheet_assign`;
  - Git provider: `assign_changes`.

  An email removes every request for that person, and a request id removes one.
  Removals apply before additions in the same call, a selector that matches nothing
  is a no-op, and a provider without review requests refuses by capability
  (`review_request_remove`). The removal syncs through the merge's base-relative
  delete (docs/17 `review_requests`, HS2-3154K8): it stays removed on every clone,
  and a request another clone added concurrently survives.

- **Person identity = the git identity (email)** (decided, 2026-08-19), mapped to a
  friendly name via a **committed `people.json` in the store** — so `dana@example.com`
  renders as "Dana", and because the roster is committed it **syncs to the whole
  team** automatically; concurrent roster edits on two clones merge by email through
  the store's roster merge driver ([02](02-ticket-storage.md) §2.7, HS2-WWH6Q3). Using the git identity means assignment is meaningful across
  clones and needs no separate accounts system (a chartered non-goal —
  [00](00-vision-and-principles.md) §0.3).

Assignment maps naturally onto HS1's existing `FEEDBACK NEEDED:` note convention
(the worklist already uses it) — `review_requests[kind=feedback]` is the
structured, assignable version of that.

## 10.3 How a person is "gotten" (attention / notification)

Because tickets are just git, "notifying" is layered:

1. **In-app surfacing (always):** derived views off the index —
   **"Assigned to me"**, **"Needs my feedback / review"**, **"I requested"** —
   scoped to the current user's identity. This works with zero extra
   infrastructure; the index already has the fields.
2. **Live push (when connected):** a client attached to a server that owns the
   project gets a WebSocket event when it's newly assigned/requested — the same bus
   that carries index changes ([04](04-core-server-cli.md) §4.3).
3. **Cross-device / offline (later):** for a teammate not currently connected, the
   attention rides the **sync engine** ([02](02-ticket-storage.md) §2.12) — the
   assignment is committed + pushed, and their Hot Sheet picks it up on next
   fetch and raises a local/desktop (or, later, iOS push) notification. No central
   server required; the git remote is the delivery channel.

So the _record_ of "you're wanted" is always in git (durable, offline-safe); the
_alerting_ is best-effort on top (live when connected, on-sync otherwise).

## 10.4 Distributed claiming (machines) — restated for this setting

The claim/lease primitive ([05](05-ai-tool-plugins.md) §5.7) already handles the
machine side, and on git storage the **claim state is persisted to ticket
frontmatter** so it's visible across the team while remaining expiring/ephemeral.
Frontmatter alone is synced every cycle and merged newest-first, so on its own it does
not stop two machines claiming one ticket between syncs. A store whose data source is
bound to a `git_ref` claim backend takes each claim through a Git-ref compare-and-swap
on the shared remote first, so exactly one machine wins
([36](36-resource-claims.md) §36.14, HS2-WJF0D8). On a store without one, the worker
whose claim a sync gave to another machine is told once, through a live terminal, its
next `hotsheet-cli` command or its next MCP call, and the Release recorded for it reads
`reason: lost_after_sync` (HS2-0M383C).
A losing AI actor's later work-progress update is refused from that durable history even
after the once-only notice was acknowledged, until a fresh claim (HS2-NMZX5D).

**Provider tickets (HS2-3SJ8JX, partial).** A GitHub, GitLab or Jira connection bound to a
claim backend configuration (`resource source bind <connection> --backend <id>`) gets process
claims keyed by the qualified `(connection_id, native_id)`. Any backend kind can serve them:
local, Git-ref, Upstash or external. Nothing is written to the provider, so provider user
assignment stays a separate concept (§10.1). Holder fields are keyed:

- the worker is stored as `hmac-sha256:`;
- the display label is stored as `enc:v1:`, and is decrypted only where the configuration's key is present.

A claim granted while the backend was unreachable is _provisional_: it is never reported as
exclusive, and it blocks automatic handoff. If it loses on reconnect, it becomes a recorded
_conflict_ until the worker releases it. An unbound connection is refused with an explicit
`unsupported` error. Jira's advisory markers (HS2-BPKM76) stay as they are.

Shipped surfaces:

- the CLI: `claim|renew|release <native-id> --connection <id>` and `resource source status <connection> <native-id>`;
- the shared workflow `hotsheet_resource_claims::ticket_claims` ([36](36-resource-claims.md) §36.18);
- the server's checkout-qualified `process-claim` routes and MCP `hotsheet_claim`,
  `hotsheet_renew` and `hotsheet_release` with `connection` (HS2-JZ7RG9). A claim this machine
  held that another holder took is pushed to the losing session's terminal, or returned once to
  an MCP worker through `/claim-conflicts`;
- the CLI's `claim-next --connection <id>` and `claim-run <native-id> --connection <id>`
  (HS2-GSAA65). `claim-next` selects from the provider's own Up Next (GitHub's label, a Jira
  source's per-source label) and skips tickets another holder has; a source without an Up Next
  selector (GitLab) is refused as `unsupported`. `claim-run` guards a command only with a
  confirmed exclusive claim, never a provisional one;
- the web list, column and detail views (HS2-T0ENZG): a provider ticket's process claim fills
  the same claim fields and indicators as a Markdown ticket's claim, including the provisional
  and lost states.

Not yet shipped:

- provider `claim-next` through the server and MCP (HS2-NQF2X6).

Two refinements for the
distributed/team case:

- **Human assignment can scope machine claiming.** A `claim-next` can be filtered to
  "tickets assigned to me / my team / unassigned," so a person's agents drain that
  person's queue — assignment becomes an input to worker selection, not a competitor
  to it. **Shipped (HS2-NHEJ10):** `claim-next --assignee <email|me>` or
  `--unassigned` on the CLI, `assignee` / `unassigned` on MCP `hotsheet_claim_next`
  and in the `POST /claim-next` and `POST /checkouts/{reference}/claim-next` bodies.
  `me` is the store's (or, for a checkout, the project's) git `user.email`, as for
  `ls --assignee me`; an unresolvable `me` or both filters at once is refused (CLI
  error, HTTP 400). Matching is exact. The scope applies inside the claim transaction
  and to every source of a checkout queue, so a ticket reassigned away is never
  claimed. Without an assignment filter claim-next takes every otherwise eligible ticket.
  The project's shared milestone focus also applies to work admission (HS2-P3JFZW,
  HS2-T5E0XX, [38](38-milestones.md)). Dispatchers use the focused queue and explicit
  excluded count, recheck the current focus at reservation, and identify prerequisites
  outside scope. Workers recheck on accepting an offered assignment; an existing accepted
  handoff can finish after the selection changes. **My team**
  is not built: the roster has no team concept yet (HS2-N9A7BH).
- **A human assignment is not a lease.** It does not block a machine worker or
  expire; it's a durable "this person owns the outcome." The write-conflict guard
  (which protects against two _simultaneous editors_) still applies regardless of
  who's assigned.
- **Assignment writes take the same guard (HS2-6PDA6C).** `POST …/assign` (the
  default, store, checkout and provider routes) and MCP `hotsheet_assign` accept an
  optional `expected_token`, the ticket's `updated_at` as the caller read it. Because
  the assignee list is replaced as a whole, two people adding different assignees
  from the same read would otherwise drop the first addition silently. A stale token
  is refused with the typed `ticket_changed` 409 before anything is replaced or
  removed, including review removals. The Git store compares it under the ticket
  transaction; the provider route compares it on a fresh read. Omitting it keeps the
  last-writer behavior, as `PATCH` does.

## 10.5 Decisions & remaining questions (HS2-20)

**Resolved (maintainer, 2026-08-19):**

- **Identity + roster.** Git email is the key; the display roster is a **committed
  `people.json` in the store**, so it syncs to the team (§10.2).
- **UX.** **One "People…" control** sets assignees _and_ adds review requests (each
  with a work/feedback/review/fyi kind) — not two separate controls.
- **Review vs. `blocked_by`.** Review requests stay **soft** (attention only); use
  `blocked_by` for hard ordering. A review never hard-blocks a ticket.

**Still open (smaller):**

- **Client presentation.** The shared People control, identity-derived views, and
  on-sync/native attention UX are tracked by HS2-CRW5CP.
- **Notification transport off-server.** In-app + on-sync desktop notifications are
  clear; the iOS-push path is deferred to HS2-ZSRHYA ([08](08-distributed-and-remote.md) O5).

GitHub collaborator seeding for `people.json` shipped in HS2-NZT80R; git identity
continues to work without it.

## 10.6 Cross-references

- The `assignees` / `review_requests` fields + shared/local tiering: [02](02-ticket-storage.md) §2.5, §2.11
- **Close reasons** — the other collaboration-motivated field (why a shared ticket
  was closed: completed / not_planned / duplicate / obsolete / works_as_designed): [02](02-ticket-storage.md) §2.6a
- Machine claim/lease: [05-ai-tool-plugins.md](05-ai-tool-plugins.md) §5.7
- Attention delivery via sync + push: [02](02-ticket-storage.md) §2.12, [08-distributed-and-remote.md](08-distributed-and-remote.md)
