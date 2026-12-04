import { describe, expect, it } from 'vitest';

import { jobPresentation, jobStepProgress, jobStepRows, jobUrl } from './job-presentation';
import { parseJobFeed, parseJobsPage, parseJobView } from './server-response-parsers';
import { demoJob } from './ux-demo/jobs-fixtures';

describe('HS2-JR20NM Job boundary and presentation', () => {
  it('accepts server optional nulls and nested steps', () => {
    const job = demoJob({ ticket: null, eta: null, progress: null, cancel_failure: null });
    expect(parseJobView(job)).toEqual(job);
    expect(
      parseJobsPage({ checkout_id: job.checkout_id, cursor: 1, epoch: 'epoch', jobs: [job], unreadable: [] }).jobs,
    ).toEqual([job]);
    expect(parseJobFeed({ cursor: 0, entries: [], gap: null }).entries).toEqual([]);
  });
  it.each([
    { id: 'bad' },
    { status: 'unknown' },
    { liveness: 'unknown' },
    { version: 2 },
    { progress: { fraction: 2, indeterminate: false } },
    { revision: -1 },
  ])('rejects malformed Job fields %j', (override) => {
    expect(() => parseJobView({ ...demoJob(), ...override })).toThrow();
  });
  it('rejects duplicate, invalid and excessively deep steps', () => {
    const job = demoJob();
    const step = job.steps[0].children[0];
    expect(() => parseJobView({ ...job, steps: [step, step] })).toThrow();
    expect(() => parseJobView({ ...job, steps: [{ ...step, total: 0 }] })).toThrow();
    expect(() => parseJobView({ ...job, steps: [{ ...step, done: 11 }] })).toThrow();
    let tree = step;
    for (let i = 0; i < 9; i++) tree = { ...step, id: `level-${i}`, children: [tree] };
    expect(() => parseJobView({ ...job, steps: [tree] })).toThrow();
  });
  it('spins unknown progress only while the producer is live', () => {
    expect(jobPresentation(demoJob({ progress: null }), 0).value).toBeUndefined();
    for (const liveness of ['idle', 'stalled', 'finished'] as const)
      expect(jobPresentation(demoJob({ progress: null, liveness }), 0).value).toBe(0);
  });
  it('keeps server liveness across local ETA ticks and exposes cancellation', () => {
    const job = demoJob({ cancel_requested_ms: 123 });
    expect(jobPresentation(job, job.eta!.finish_at_ms + 60_000)).toMatchObject({
      status: 'Cancelling',
      eta: 'ETA now',
      finished: false,
    });
    expect(jobPresentation({ ...job, liveness: 'stalled' }, 0).status).toBe('Stalled');
    expect(jobPresentation({ ...job, status: 'failed', liveness: 'finished' }, 0)).toMatchObject({
      status: 'Failed',
      eta: undefined,
      tone: 'danger',
    });
  });
  it('rolls up measured child progress and keeps failed counts instead of filling them', () => {
    const root = demoJob().steps[0];
    expect(jobStepProgress(root)).toEqual({ fraction: 0.4, indeterminate: false });
    const measured = root.children[0];
    expect(jobStepProgress({ ...measured, status: 'failed' }).fraction).toBe(0.4);
    expect(jobStepProgress({ ...measured, status: 'skipped' }).fraction).toBe(1);
    expect(
      jobStepProgress({ ...root, children: [measured, { ...measured, id: 'unknown', done: null, total: null }] }),
    ).toEqual({ fraction: 0.2, indeterminate: true });
  });
  it('opens only declared http(s) targets and preserves step hierarchy', () => {
    expect(jobUrl(demoJob())).toBe('https://example.com/synthetic-run');
    for (const url of ['javascript:alert(1)', 'file:///tmp/example', 'invalid'])
      expect(jobUrl(demoJob({ url }))).toBeUndefined();
    expect(jobUrl(demoJob({ capabilities: { cancel: false, retry: false, open_url: false } }))).toBeUndefined();
    expect(jobStepRows(demoJob().steps).map((item) => item.label)).toEqual(['Checks', 'Checks / Unit tests']);
  });
});
