import { describe, expect, it } from 'vitest';

import type { JobView } from './api';
import { followSelectedRow, groupJobsByRun, jobGroupTitle, jobRowOf } from './job-groups';
import { defined } from './test-defined';
import { demoJob } from './ux-demo/jobs-fixtures';

const ci = (id: string, sha: string, run: string | undefined, overrides: Partial<JobView> = {}) =>
  demoJob({
    id,
    title: `CI on main for ${sha}`,
    kind: { family: 'watch', name: 'github-actions' },
    job_key: 'github:synthetic/repo:main:ci.yml',
    created_ms: 1_800_000_000_000 + Number(id.slice(-1)) * 1000,
    latest: run ? { run_id: run, run_attempt: '1', run_status: 'in_progress', current_step: 'Build' } : {},
    ...overrides,
  });
const older = '01M6FXNGCHPJB35XDTCDS5VSN1';
const newer = '01M6FXNGCHPJB35XDTCDS5VSN2';
const shape = (jobs: JobView[]) =>
  groupJobsByRun(jobs).map((group) => ({ lead: group.lead.id, members: group.members.map((job) => job.id) }));

describe('HS2-0NYXW7 CI-watch Jobs that share a run', () => {
  it('shows two commits covered by one run as one Job led by the newest commit', () => {
    const groups = groupJobsByRun([ci(older, '857dc0c', '4776'), ci(newer, '8c88cd7', '4776')]);
    expect(groups).toHaveLength(1);
    expect(groups[0]?.lead.id).toBe(newer);
    expect(groups[0]?.members.map((job) => job.id)).toEqual([newer, older]);
    expect(jobGroupTitle(defined(groups[0]))).toBe('CI on main for 8c88cd7 +1');
  });
  it('splits them when a newer run covers only the later commit', () => {
    const jobs = [ci(older, '857dc0c', '4776'), ci(newer, '8c88cd7', '4776')];
    expect(shape(jobs)).toHaveLength(1);
    jobs[1] = ci(newer, '8c88cd7', '4790');
    expect(shape(jobs)).toEqual([
      { lead: older, members: [older] },
      { lead: newer, members: [newer] },
    ]);
  });
  it('splits a member that stopped watching while the other keeps running, and rejoins equal outcomes', () => {
    const running = ci(newer, '8c88cd7', '4776');
    const stopped = ci(older, '857dc0c', '4776', { status: 'cancelled', liveness: 'finished' });
    expect(shape([stopped, running])).toHaveLength(2);
    const finished = { status: 'succeeded', liveness: 'finished' } as const;
    expect(shape([ci(older, '857dc0c', '4776', finished), ci(newer, '8c88cd7', '4776', finished)])).toEqual([
      { lead: newer, members: [newer, older] },
    ]);
  });
  it('keeps a rerun attempt, another workflow and unmatched or non-watch Jobs separate', () => {
    expect(
      shape([
        ci(older, '857dc0c', '4776'),
        ci(newer, '8c88cd7', '4776', { latest: { run_id: '4776', run_attempt: '2' } }),
      ]),
    ).toHaveLength(2);
    expect(
      shape([ci(older, '857dc0c', '4776'), ci(newer, '8c88cd7', '4776', { job_key: 'github:r:main:other.yml' })]),
    ).toHaveLength(2);
    expect(shape([ci(older, '857dc0c', undefined), ci(newer, '8c88cd7', undefined)])).toHaveLength(2);
    const reported = (id: string) => demoJob({ id, latest: { run_id: '4776', run_attempt: '1' } });
    expect(shape([reported(older), reported(newer)])).toHaveLength(2);
  });
  it('keeps list order by the first member of each group and a single Job title', () => {
    const other = demoJob({ id: '01M6FXNGCHPJB35XDTCDS5VSN9', title: 'Check synthetic workspace' });
    const groups = groupJobsByRun([other, ci(older, '857dc0c', '4776'), ci(newer, '8c88cd7', '4776')]);
    expect(groups.map((group) => jobGroupTitle(group))).toEqual([
      'Check synthetic workspace',
      'CI on main for 8c88cd7 +1',
    ]);
    expect(groupJobsByRun([])).toEqual([]);
  });
});

it('HS2-Z6R8JT groups GitHub watches awaiting the same workflow and splits a matched run', () => {
  const waiting = { status: 'waiting' } as const;
  const first = ci(older, '857dc0c', undefined, waiting);
  const second = ci(newer, '8c88cd7', undefined, waiting);
  expect(shape([first, second])).toEqual([{ lead: newer, members: [newer, older] }]);
  expect(shape([first, ci(newer, '8c88cd7', '4776', waiting)])).toHaveLength(2);
  expect(shape([first, { ...second, job_key: 'github:synthetic/repo:another:ci.yml' }])).toHaveLength(2);
  expect(shape([first, { ...second, liveness: 'stalled' }])).toHaveLength(2);
});

describe('HS2-DNG7BQ a selected merged row follows its members', () => {
  const third = '01M6FXNGCHPJB35XDTCDS5VSN3';
  const merged = () => [ci(older, '857dc0c', '4776'), ci(newer, '8c88cd7', '4776'), ci(third, 'a1b2c3d', '4776')];

  it('names a row by its merge key and its members', () => {
    const row = jobRowOf(merged(), older);
    expect(row?.members).toEqual([third, newer, older]);
    expect(row?.key).toBe(defined(groupJobsByRun(merged())[0]).key);
    expect(jobRowOf(merged(), 'missing')).toBeUndefined();
  });

  it('keeps the row selected when its lead splits out, and moves to the new lead', () => {
    const row = jobRowOf(merged(), third)!;
    // A newer run covers the lead alone: it splits out; the row keeps the other two.
    const jobs = [ci(older, '857dc0c', '4776'), ci(newer, '8c88cd7', '4776'), ci(third, 'a1b2c3d', '4790')];
    const followed = followSelectedRow(jobs, row);
    expect(followed?.selected).toBe(newer);
    expect(followed?.row.members).toEqual([newer, older]);
    expect(followed?.row.key).toBe(row.key);
  });

  it('keeps the row when another member splits out or a newer commit joins it', () => {
    const row = jobRowOf(merged(), third)!;
    const stopped = { status: 'cancelled', liveness: 'finished' } as const;
    const jobs = [ci(older, '857dc0c', '4776', stopped), ci(newer, '8c88cd7', '4776'), ci(third, 'a1b2c3d', '4776')];
    expect(followSelectedRow(jobs, row)).toEqual({ selected: third, row: { key: row.key, members: [third, newer] } });
    const fourth = '01M6FXNGCHPJB35XDTCDS5VSN4';
    const joined = followSelectedRow([...jobs, ci(fourth, 'dddddd1', '4776')], row);
    expect(joined?.selected).toBe(fourth);
  });

  it('follows the most remaining members when the whole row changes status together', () => {
    const row = jobRowOf(merged(), third)!;
    const done = { status: 'succeeded', liveness: 'finished' } as const;
    const jobs = [ci(older, '857dc0c', '4776', done), ci(newer, '8c88cd7', '4776', done), ci(third, 'a1b2c3d', '4790')];
    const followed = followSelectedRow(jobs, row);
    expect(followed?.selected).toBe(newer);
    expect(followed?.row.members).toEqual([newer, older]);
  });

  it('selects nothing once no member is listed, and a single Job follows itself', () => {
    const row = jobRowOf(merged(), third)!;
    expect(followSelectedRow([], row)).toBeUndefined();
    const single = jobRowOf([ci(older, '857dc0c', undefined)], older)!;
    expect(followSelectedRow([ci(older, '857dc0c', undefined)], single)?.selected).toBe(older);
  });
});
