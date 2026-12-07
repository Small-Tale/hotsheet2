import { describe, expect, it } from 'vitest';

import type { JobView } from './api';
import { groupJobsByRun, jobGroupTitle } from './job-groups';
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
    expect(groups[0].lead.id).toBe(newer);
    expect(groups[0].members.map((job) => job.id)).toEqual([newer, older]);
    expect(jobGroupTitle(groups[0])).toBe('CI on main for 8c88cd7 +1');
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
