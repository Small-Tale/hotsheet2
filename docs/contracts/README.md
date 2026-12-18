# Client transport contracts

`v1/openapi.yaml` describes the server-owned HTTP surface. The JSON Schemas in the
same directory describe each `/ws/sync` text frame and the `/ws/poll` response.
The OpenAPI file inventories all 426 current server router paths and their HTTP methods,
with request and response DTO schemas, status codes, query parameters, and media
types (HS2-11BVBS). Run `npm run contract:sync` from `clients/web` after changing
the router. A newly discovered operation is marked `route-only` until its wire
contract is modeled.

The committed `openapi.yaml` is exactly what `contract:sync` writes (HS2-ZVB932).
Prettier is its only line wrapper (`proseWrap: always` for `docs/contracts/**/*.yaml`),
so hand edits to descriptions stay canonical after `npm run format`.
`node scripts/check-openapi-routes.mjs` and the web unit suite fail when a sync
would change the file, or when the path count above differs from the file.
These are transport contracts: authorization, Git writes, claim decisions, and
permission policy remain on the server. A client may own a temporary draft or
optimistic display, but it must reconcile with the returned server ticket.

The authenticated `/compatibility` response supplies inclusive `protocol.min`
and `protocol.max` values. A client must check that its supported protocol range
overlaps the server's before making writes. `application_version` and revision
strings are diagnostics, not equality gates. A server may add optional object
members or new event kinds within a compatible protocol range; clients must
ignore unknown members and kinds. Removing a required field, changing its type,
or changing the meaning of an existing field requires a protocol range change.

`/ws/sync` sends future events only. `/ws/poll` without `since` returns the
current cursor without backlog; use that cursor for later polls. With `since`,
events have greater cursors. Cursors belong to one server process and are not
durable ticket identifiers. After `overflow: true`, rebuild the relevant client
projection from the list API and then resume polling from the returned cursor.
Events without a cursor are ephemeral and cannot be replayed. When a socket
disconnects, the client should use a full refresh or the long-poll replay path
before trusting a local projection.

This contract is checked against the server routes and representative server
responses in the repository test suite, including the Workers view and integration
strategy report from a seeded coordination pool (HS2-3KNAPN). The Rust wire DTOs in
`crates/hotsheet-ticketing/src/wire.rs`, the server route handlers, and current
tests remain authoritative if this documentation is found to disagree with
the shipped implementation.

The [portable client-state fixtures](v1/client-state/README.md) pin client-owned
collection, selection, history, stale-response, and replay transitions in
versioned JSON. The web runner executes them against shipped client modules;
SwiftUI and Android can use the same inputs and expected outputs.

## Checkout and store identifiers

Use `store_id` for a local Git store’s path-derived routing ID and `checkout_id`
for the registered checkout’s path identity (HS2-P44XGX). Clients continue to use
the field names in each v1 schema.

| Canonical term | Identity                                                                                      | Current v1 spellings                                                                                                                                                                            |
| -------------- | --------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `store_id`     | The first 16 hex characters of the Git store root’s path hash.                                | `/stores/{store_id}` uses this value. For a Git ticket, `ResolvedTicket.store` and `ResolvedTicket.connection_id` carry it. A linked Git source exposes it as `TicketSource.connection_id`.     |
| `checkout_id`  | One registered canonical checkout path, identified by its folder name and a 12-hex path hash. | A checkout record exposes `Checkout.id`. In a checkout-qualified ticket reference, `ProjectTicketRef.project_id` names that checkout and forms the first part of `@checkout/connection:native`. |

A checkout can link multiple sources and a Git store can serve multiple checkouts.
Use the selected checkout’s `connection_id` and the provider’s `native_id` to
route a ticket. For a hosted issue provider, `connection_id` identifies that
provider connection. The v1 change-event field `store` can also carry it.

`Checkout.store_instance_ids` maps Git source connection IDs to their separate
persistent store identities. In coordination worker-pool state, `source_id` is the
full SHA-256 of the Git store’s canonical root and keys the pool’s source match.

## Change-event kinds and long-poll limits

`change-event.schema.json` owns the change-event vocabulary (HS2-BMG3CP): its
`$defs/known_kind` lists every `kind` the server emits on `/ws/sync` and
`/ws/poll`, and `kind` stays open, so a client ignores a kind it does not know.
The server mirrors the list in `crates/hotsheet-server/src/change_contract.rs`
and the web client in `clients/web/src/change-stream-protocol.ts`, which types
`ChangeEvent.kind`. The same two modules own the `/ws/poll` default and maximum
wait that OpenAPI documents. Tests in both pin the mirrors to the contract, and
a server test fails if a kind the source emits is missing from it, so a new kind
is added to the schema, the server list and the client list in one change.

## GET reads that reconcile state

The OpenAPI descriptions identify the live state, live history, permission rules,
Rulesync updates, and advisory claim reads that may reconcile server state. Use
these authenticated reads on demand. Limit speculative prefetch to reads without
these effects, and bypass client or intermediary caches when requesting a current
response. If a transient transport failure requires a retry, use bounded backoff.
Each repeated read can run reconciliation again. Follow the change stream for
newer live state when it is available. See [HTTP safe-method semantics](https://www.rfc-editor.org/rfc/rfc9110.html#section-9.2.1).
