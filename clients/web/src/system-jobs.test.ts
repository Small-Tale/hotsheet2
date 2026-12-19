import { describe, expect, it } from 'vitest';

import type { JobsResourceState } from './jobs-resource';
import { remoteProjectId } from './remote-projects/identity';
import { systemJobColumns } from './system-jobs';
import { demoJob } from './ux-demo/jobs-fixtures';

const a = '01M6FXNGCHPJB35XDTCDS5VSN5';
const b = '01M6FXNGCHPJB35XDTCDS5VSN6';
const page = (title: string): JobsResourceState => ({
  loading: false,
  details: {},
  page: { checkout_id: 'same', epoch: 'epoch', cursor: 1, jobs: [demoJob({ title })], unreadable: [] },
});
describe('HS2-3Y8HQF mounted System Job columns', () => {
  it('groups hosts by identity, preserving identical native checkout and Job ids', () => {
    const first = remoteProjectId(a, 'same'),
      second = remoteProjectId(b, 'same');
    const states = { [first]: page('First host'), [second]: page('Second host'), local: page('Local') };
    const columns = systemJobColumns(
      [
        { id: 'local', name: 'Local' },
        { id: first, name: 'Shared', remoteHost: 'Same name' },
        { id: second, name: 'Shared', remoteHost: 'Same name' },
      ],
      states,
      () => 42,
    );
    expect(columns.map((column) => column.id)).toEqual(['local', a, b]);
    expect(columns[1]?.projects[0]).toMatchObject({ projectId: first, now: 42 });
    expect(columns[1]?.projects[0]?.state).toBe(states[first]);
    expect(columns[2]?.projects[0]?.state.page?.jobs[0]?.title).toBe('Second host');
  });
  it('keeps multiple checkouts on one host and handles close then reopen', () => {
    const projects = [
      { id: remoteProjectId(a, 'one'), name: 'One', remoteHost: 'Studio' },
      { id: remoteProjectId(a, 'two'), name: 'Two', remoteHost: 'Studio' },
    ];
    expect(systemJobColumns(projects, {}, () => 0)).toHaveLength(1);
    expect(systemJobColumns(projects, {}, () => 0)[0]?.projects).toHaveLength(2);
    expect(systemJobColumns([], {}, () => 0)).toEqual([]);
    expect(systemJobColumns(projects.slice(1), {}, () => 0)[0]?.projects[0]?.name).toBe('Two');
  });
  it('preserves loading, errors and empty states without inventing successful reads', () => {
    const failed = { loading: false, error: 'Synthetic offline host', details: {} };
    const columns = systemJobColumns(
      [
        { id: 'loading', name: 'Loading' },
        { id: 'failed', name: 'Failed' },
        { id: 'empty', name: 'Empty' },
      ],
      { failed, empty: { ...page('Empty'), page: { ...page('Empty').page!, jobs: [] } } },
      () => 0,
    );
    expect(columns[0]?.projects[0]?.state.loading).toBe(true);
    expect(columns[0]?.projects[1]?.state).toBe(failed);
    expect(columns[0]?.projects[2]?.state.page?.jobs).toEqual([]);
  });
});
