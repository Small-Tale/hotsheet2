# Web client source

## Remote Jobs

The web client shows Jobs in the List, the Started column, the Workers view, and
linked ticket summaries. A remote tab reads and controls Jobs through its own
project API. The [Jobs client requirements](../../../docs/33-jobs.md#list-and-started-column-client-hs2-jr20nm)
cover visibility, capabilities, and failure recovery.

### Follow Cancel to the host

1. [`job-inspector.tsx`](components/job-inspector.tsx) renders the available
   controls. [`wireJobs`](interactions/jobs.ts) resolves the selected Job and its
   browser project, then calls `resource.act(id, 'cancel')`.
2. [`createProjectJobs`](project-jobs.ts) owns one resource per browser project
   and selects that project's API. [`createJobsResource`](jobs-resource.ts)
   checks the Job's capability and uses the browser project ID for list, feed,
   and action requests. [`Api.cancelJob`](api.ts) sends the checkout-scoped POST.
3. [`project-bridge.ts`](project-bridge.ts) calls
   [`remoteCheckoutPath`](remote-projects/identity.ts) for remote checkout paths.
   The bridge replaces the browser project ID with the host's native checkout
   ID and returns 403 when the path names another identity.
4. [`cancel_job`](../../../crates/hotsheet-server/src/routes/jobs.rs) resolves
   the checkout, records the cancellation request, and coordinates with the
   producer. The resource refreshes its snapshot after the action.

### Find a stale list after a host update

[`project-change-streams.ts`](features/project-change-streams.ts) forwards
changes and resyncs to the project's Jobs owner. `applyEvents` in
[`jobs-resource.ts`](jobs-resource.ts) requires `event.store` to name the
native checkout for `jobs_changed` and refreshes on a fresh cursor. `refresh` rejects a page whose
`checkout_id` differs from the native ID and keeps the last valid page. When
investigating a 403, start with the request path at `remoteCheckoutPath`. When
a request succeeds and the list stays stale, check `event.store`, the
cursor, and `page.checkout_id` at the resource. Two hosts can have the same native
checkout ID, so keep the resource map keyed by the browser project ID.

### Pick the tests

- [`project-jobs.test.ts`](project-jobs.test.ts) tests outgoing browser IDs,
  native pages and events, and isolation when two hosts share a native ID.
- [`jobs-resource.test.ts`](jobs-resource.test.ts) covers event and cursor
  filtering, snapshot rejection and recovery, and bounded output reads.
- [`remote-jobs.spec.ts`](../tests/remote-jobs.spec.ts) loads a remote tab's Jobs
  in the real Started column, applies a host progress event, and retries a
  failed read. It uses a synthetic store and a scoped bridge fixture.
