# Ticketing source guide

[`ops.rs`](ops.rs) contains ticket-file operations. [`store.rs`](store.rs) owns
file-store transactions and persistence. [`provider.rs`](provider.rs) defines
the ticket-provider boundary. The server owns the lifetime of a chat drive and
calls the ticketing crate to release its claims.

## Trace startup chat claim recovery

The [AI chat drive requirements](../../../docs/05-ai-tool-plugins.md) describe
the durable `live_drives` catalog and when claims end (HS2-VFXEF4, HS2-P03SZJ).

1. Follow `spawn_orphaned_drive_claim_cleanup` from
   [server startup](../../hotsheet-server/src/main.rs) into
   [the recovery task](../../hotsheet-server/src/routes/terminals/launch.rs).
   It takes last-run entries from [the drive manager](../../hotsheet-server/src/client_drive.rs)
   and starts recovery in the background. The task opens each affected store.
   [The drive connection route](../../hotsheet-server/src/routes/permissions.rs)
   waits for the matching worker's recovery when reattaching it. The listener and
   unrelated drives can proceed while that recovery waits.
2. In [`ops.rs`](ops.rs), `release_startup_worker_claims` scans the store once and
   limits recovery to claims from before startup by workers in the catalog.
   When a claim has an attempt ID, the scan passes it to the implementation
   shared with `release_automatic`. That implementation rereads the ticket
   inside `with_ticket_transaction` and checks the worker and attempt again
   before changing a held claim. A new attempt taken by the same worker after
   the scan survives that check. Legacy local claims use their observed claim
   fields and history to protect the release.
3. For a local claim, the transaction applies the existing provenance checks
   before writing the release. For a shared Git-ref claim, follow
   [`claim_release.rs`](claim_release.rs) and
   [the Git-ref requirements](../../../docs/36-resource-claims.md#3614-the-git-ref-backend-and-ticket-claims-across-machines-hs2-wjf0d8).
   `project_automatic_release` clears the ticket's claim from a confirmed backend
   receipt only while that same attempt still matches. Reserved or unverified
   releases keep a recovery record for a later startup.

For example, change the eligibility of old attempts in
`release_startup_worker_claims`. Keep the transactional attempt check in the
shared automatic release. If a change affects when a drive can reattach, follow
`wait_for_orphaned_drive` from the connection route to the drive manager.

## Verify the change

- [Ticketing test](ops.rs) `hs2_p03szj_startup_recovery_keeps_new_and_unrelated_attempts`
  replaces an observed attempt after the scan and checks that the new attempt survives.
- [Server process test](../../hotsheet-server/tests/concurrent_start.rs)
  `hs2_p03szj_listener_serves_while_orphaned_drive_release_waits` holds an orphan
  store's mutation lock, checks that `/health` answers, and then lets the old claim clear.
- [Drive manager test](../../hotsheet-server/src/client_drive.rs)
  `drives_left_open_by_a_previous_run_are_reported_once` checks the same-worker
  wait and retention of the old catalog record through an unrelated drive write.

```bash
cargo nextest run -p hotsheet-ticketing --lib --retries 0 \
  -E 'test(=ops::tests::hs2_p03szj_startup_recovery_keeps_new_and_unrelated_attempts)'
cargo nextest run -p hotsheet-server --test concurrent_start --retries 0 \
  -E 'test(=hs2_p03szj_listener_serves_while_orphaned_drive_release_waits)'
cargo nextest run -p hotsheet-server --lib --retries 0 \
  -E 'test(=client_drive::tests::drives_left_open_by_a_previous_run_are_reported_once)'
```
