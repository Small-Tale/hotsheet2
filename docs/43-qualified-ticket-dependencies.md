# 43. Qualified ticket dependencies

**Status:** Design only (HS2-AXH4VJ). The shipped blocker editor and
`blocked_by` contract still operate within one authoritative source.

## Decision and first rollout

Add a qualified relationship for tickets in different sources of the same
project. Start with a Git-owned ticket and a different admitted local Git
source linked to that project. Keep existing same-source blocker fields and
manual blocked reasons. [Orchestration readiness](26-orchestration-projects.md#2615-prerequisites-and-readiness-hs2-42tara)
already expresses cross-project ordering and required gates without writing
relationships into target tickets. Use that workflow for cross-project
dispatch. Durable cross-project blocker writes wait for verified project
bindings and equivalent graph and permission guarantees.

A blocker makes a prerequisite visible on a ticket. It does not turn a
follow-up into a prerequisite, remove a person's blocked reason, or let a
worker start on unconfirmed external state. [Provider capabilities](16-external-sync-interface.md#164-host-contract-and-capabilities)
still govern native dependency features such as issue links. A provider with
only native dependency support does not thereby support this Hot Sheet
relationship.

## Record and authority

The source ticket owns its outgoing blockers. Preserve its existing
`blocked_by` list of native IDs. In an activated format, add a separate
`qualified_blocked_by` list of existing `ProjectTicketRef` objects
(`project_id`, `connection_id`, `native_id`), as used by
[`follow_ups`](17-ticket-file-format.md#172-frontmatter-fields).
Continue to read former files unchanged. An older reader, writer or merge
driver must refuse an activated layout it cannot preserve, using the existing
[format compatibility contract](19-format-compatibility.md).

Resolve the reference through the exact linked project and its provider.
The durable key is the qualified native identity. A slug or a mutable remote
label can serve as display text. A confirmed alias or second link to the same
store must resolve to the same graph node, preventing alias-based duplicates
or self-edges. A relink that changes provider identity cannot inherit the
relationship silently. The source provider persists the relation only if it
advertises read and write support for qualified blockers. The target provider
stays authoritative for its own ticket and its observable status.

The first rollout needs a checkout-aware host path that can resolve both
admitted local Git sources. Older providers keep their existing capabilities.
A hostless command without that authority reports that the operation is
unavailable and preserves every stored relationship it cannot safely change.

## Validate, merge and read

Apply the source token and authorization checks at the edit boundary. Resolve
and authorize the source and proposed targets. A bounded walk from every
proposed target follows both native blockers and qualified blockers where
their sources can be verified. Deduplicate canonical visited nodes. Refuse a
self-edge, a reachable cycle, or an incomplete walk. Unknown credentials,
an unavailable connection, incomplete reads, and stale source or graph
observations are unavailable evidence. A failed addition leaves the previous
list intact. A caller can remove an exact stored edge even when its target
can no longer be read.

Before persisting an accepted addition, validate the source version and
the graph evidence used by the walk. Concurrent local relationship writes
need a shared admission boundary or an equivalent revision check and retry
that prevents two successful additions from each observing the other's older
snapshot. This check covers the graph available to the deciding authority.
Independent Git histories can still introduce a cycle when later combined.

Use a pure three-way set merge over canonical stored reference tuples.
Independent additions survive once each. Removing an edge present in the
base on either side keeps it removed. The merge driver preserves these
records without contacting the source hosts. If a valid merge exposes a
cycle or an unverifiable source at read time, report the affected
relationships as unresolved. Keep the underlying authored edges so someone
can decide which one to remove. A missing, stale, inaccessible, or cyclic
dependency can never be presented as confirmed finished. Reads disclose only
the target evidence the caller is allowed to see.

## Headless and Inspector parity

The CLI, HTTP and MCP expose the same qualified add/remove operation,
capability and typed refusals. All four entry points, including the Inspector,
use the same source mutation and validation path. Keep existing native
blocker edits separate from qualified ones so an older API caller cannot
replace fields it cannot represent. The Inspector uses the existing
Ticket Reference Picker, offers only authorized supported sources, and
displays the qualified identity and available status. A refused edit leaves
the last confirmed controls and rows intact.

HS2-6XYJPX owns the first local Git rollout. Its verification covers
old-format reads and rejected writes, alias collisions, two-source cycles,
concurrent additions, merged-cycle reporting, denied and unavailable targets,
removing a missing target, and CLI/API/MCP/Inspector parity with synthetic
projects. Native external-provider dependency mapping and durable cross-project
writes are separate decisions. The cross-project plan remains the supported
place to express required CI, deployment, or review gates.
