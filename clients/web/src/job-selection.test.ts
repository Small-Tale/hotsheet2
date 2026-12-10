import { describe, expect, it } from 'vitest';

import type { JobView } from './api';
import { findSelectedJob } from './job-selection';
import type { JobsResourceState } from './jobs-resource';
import { demoJob } from './ux-demo/jobs-fixtures';

const state = (jobs: JobView[], selected?: string): JobsResourceState => ({
  loading: false,
  details: Object.fromEntries(jobs.map((job) => [job.id, { outputOpen: job.id === selected }])),
  page: { checkout_id: 'demo-checkout', epoch: 'e', cursor: 1, jobs, unreadable: [] },
  selected,
});

describe('HS2-XNTFMT findSelectedJob', () => {
  const one = demoJob({ id: '01M6FXNGCHPJB35XDTCDS5VSA1', title: 'One' });
  const two = demoJob({ id: '01M6FXNGCHPJB35XDTCDS5VSA2', title: 'Two' });

  it('finds nothing without a selection, a page, or a listed Job', () => {
    expect(findSelectedJob({})).toBeUndefined();
    expect(findSelectedJob({ a: state([one]) })).toBeUndefined();
    expect(findSelectedJob({ a: { loading: true, details: {}, selected: one.id } })).toBeUndefined();
    expect(findSelectedJob({ a: state([one], 'missing') })).toBeUndefined();
  });

  it('returns the project, the row group and the selected Job details', () => {
    expect(findSelectedJob({ a: state([one, two], two.id) })).toEqual({
      projectId: 'a',
      group: { lead: two, members: [two], key: `job:${two.id}` },
      details: { outputOpen: true },
    });
  });

  it('prefers the current project when two hold a selection', () => {
    const states = { a: state([one], one.id), b: state([two], two.id) };
    expect(findSelectedJob(states, 'b')?.projectId).toBe('b');
    expect(findSelectedJob(states, 'a')?.projectId).toBe('a');
    expect(findSelectedJob(states, 'c')?.projectId).toBe('a');
  });
});
