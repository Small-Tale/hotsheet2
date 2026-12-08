import { describe, expect, it } from 'vitest';

import type { JobsResourceState } from './jobs-resource';
import { linkedTicketJobs, ticketJobIndicator, ticketJobsState } from './ticket-jobs';
import { demoJob } from './ux-demo/jobs-fixtures';

const ticket = { connection_id: 'provider-a', native_id: '42' };
const linked = demoJob({ ticket });
function state(jobs = [linked]): JobsResourceState {
  return {
    loading: false,
    details: { [linked.id]: { outputOpen: true } },
    page: { checkout_id: 'checkout', epoch: 'epoch', cursor: 1, jobs, unreadable: [] },
  };
}
describe('HS2-4VK4BN qualified ticket Jobs', () => {
  it('requires both provider and native id, and ignores unlinked Jobs', () => {
    const page = state([
      linked,
      demoJob({ ticket: { ...ticket, connection_id: 'provider-b' } }),
      demoJob({ ticket: { ...ticket, native_id: '43' } }),
      demoJob({ ticket: null }),
    ]);
    expect(linkedTicketJobs(page, ticket)).toEqual([linked]);
    expect(linkedTicketJobs(page, { ...ticket, native_id: 'missing' })).toEqual([]);
    expect(linkedTicketJobs(undefined, ticket)).toEqual([]);
  });
  it('keeps header expansion in the shared hosting resource and handles removal/refill', () => {
    const source = state();
    expect(ticketJobsState(source, ticket)?.details[linked.id]).toBe(source.details[linked.id]);
    expect(ticketJobsState(state([]), ticket)).toBeUndefined();
    expect(ticketJobsState(source, ticket)?.page?.jobs).toEqual([linked]);
  });
  it('never mixes the caller-selected hosts with equal ticket ids', () => {
    const other = demoJob({ ...linked, id: '01M6FXNGCHPJB35XDTCDS5VSN9', title: 'Other host Job' });
    expect(linkedTicketJobs(state(), ticket).map((job) => job.id)).toEqual([linked.id]);
    expect(linkedTicketJobs(state([other]), ticket).map((job) => job.id)).toEqual([other.id]);
  });
  it('counts all linked Jobs but leads with active work then newest terminal state', () => {
    const failed = demoJob({
      ...linked,
      id: '01M6FXNGCHPJB35XDTCDS5VSN8',
      title: 'Failed check',
      created_ms: linked.created_ms + 1,
      status: 'failed',
      liveness: 'finished',
    });
    expect(ticketJobIndicator([linked, failed])).toMatchObject({
      count: 2,
      tone: 'brand',
      value: linked.progress?.fraction,
    });
    expect(ticketJobIndicator([linked, failed])?.label).toContain('Failed check, Failed');
    expect(ticketJobIndicator([failed])).toMatchObject({ count: 1, tone: 'danger' });
    expect(ticketJobIndicator([])).toBeUndefined();
    expect(ticketJobIndicator([demoJob({ liveness: 'stalled', progress: null })])?.value).toBe(0);
  });
});
