import { describe, expect, it } from 'vitest';

import type { JobView } from './api';
import {
  CI_RUN_IDENTITY_KEYS,
  estimatedJobFraction,
  JOB_ESTIMATE_CAP,
  jobDetailFields,
  jobPresentation,
  jobStartAge,
  jobStepProgress,
  jobStepRows,
  jobUrl,
} from './job-presentation';
import { parseJobFeed, parseJobsPage, parseJobView } from './server-response-parsers';
import { defined } from './test-defined';
import { demoJob } from './ux-demo/jobs-fixtures';

describe('HS2-WXRQCX Job start age', () => {
  const start = 1_800_000_000_000;
  const job = demoJob({
    started_ms: start,
    created_ms: start - 86_400_000,
    status: 'failed',
    liveness: 'finished',
  });

  it.each([
    [-1, 'Now'],
    [59_999, 'Now'],
    [60_000, '1m ago'],
    [3_599_999, '59m ago'],
    [3_600_000, '1h ago'],
    [86_400_000, '1d ago'],
  ])('formats elapsed time %i from the recorded start of a finished Job', (elapsed, label) => {
    expect(jobStartAge({ ...job, updated_ms: start + elapsed }, start + elapsed)).toBe(label);
  });

  it.each([null, undefined, Number.NaN])('omits the age when the start is %s', (started_ms) => {
    expect(jobStartAge({ ...job, started_ms }, start + 60_000)).toBeUndefined();
  });
});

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
    const step = defined(defined(job.steps[0]).children[0]);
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
    const root = defined(demoJob().steps[0]);
    expect(jobStepProgress(root)).toEqual({ fraction: 0.4, indeterminate: false });
    const measured = defined(root.children[0]);
    expect(jobStepProgress({ ...measured, status: 'failed' }).fraction).toBe(0.4);
    expect(jobStepProgress({ ...measured, status: 'skipped' }).fraction).toBe(1);
    expect(
      jobStepProgress({ ...root, children: [measured, { ...measured, id: 'unknown', done: null, total: null }] }),
    ).toEqual({ fraction: 0.2, indeterminate: true });
  });
  describe('HS2-GS868H estimated progress from the ETA', () => {
    // Started at 0 s, ETA at 100 s: at 40 s the estimate is 40%, with 1 minute shown remaining.
    const start = 1_800_000_000_000;
    const waiting = demoJob({
      status: 'waiting',
      started_ms: start,
      progress: { fraction: 0, indeterminate: true },
      eta: { finish_at_ms: start + 100_000, source: 'producer' },
    });
    it('replaces a held 0% with a marked estimate that agrees with the time remaining', () => {
      expect(estimatedJobFraction(waiting, start + 40_000)).toBeCloseTo(0.4);
      expect(jobPresentation(waiting, start + 40_000)).toMatchObject({
        value: 0.4,
        percent: '~40%',
        percentLabel: 'estimated 40%',
        estimated: true,
        eta: '~1m',
      });
      // The same for a Job with no progress at all, and for a running Job.
      expect(jobPresentation({ ...waiting, progress: null }, start + 40_000).percent).toBe('~40%');
      expect(jobPresentation({ ...waiting, status: 'running' }, start + 40_000).percent).toBe('~40%');
    });
    it('falls back to the creation time when the Job has no start time', () => {
      const created = { ...waiting, started_ms: null, created_ms: start + 20_000 };
      expect(estimatedJobFraction(created, start + 60_000)).toBeCloseTo(0.5);
    });
    it('keeps measured progress once it is ahead, so the value never moves backwards', () => {
      const measured = { ...waiting, progress: { fraction: 0.7, indeterminate: false } };
      expect(jobPresentation(measured, start + 40_000)).toMatchObject({
        value: 0.7,
        percent: '70%',
        percentLabel: '70%',
        estimated: false,
      });
      const rising = [10_000, 40_000, 60_000, 90_000].map((elapsed, index) => {
        const fraction = [0.05, 0.2, 0.7, 0.75][index];
        return jobPresentation(
          { ...waiting, progress: { fraction: defined(fraction), indeterminate: false } },
          start + elapsed,
        ).value!;
      });
      expect(rising).toEqual([...rising].sort((a, b) => a - b));
      // An indeterminate lower bound below the estimate gives way to the estimate.
      expect(
        jobPresentation({ ...waiting, progress: { fraction: 0.1, indeterminate: true } }, start + 40_000).percent,
      ).toBe('~40%');
    });
    it('caps the estimate below 100% after the ETA passes', () => {
      expect(jobPresentation(waiting, start + 500_000)).toMatchObject({ percent: '~95%', eta: 'ETA now' });
      expect(estimatedJobFraction(waiting, start + 500_000)).toBe(JOB_ESTIMATE_CAP);
    });
    it.each([
      ['queued', { status: 'queued' }],
      ['stalled', { liveness: 'stalled' }],
      ['idle', { liveness: 'idle' }],
      ['finished', { status: 'succeeded', liveness: 'finished' }],
      ['without an ETA', { eta: null }],
      ['with an ETA before its start', { eta: { finish_at_ms: start, source: 'history' } }],
    ] as const)('never estimates a %s Job', (_label, override) => {
      const job = { ...waiting, ...override } as JobView;
      expect(estimatedJobFraction(job, start + 40_000)).toBeUndefined();
      expect(jobPresentation(job, start + 40_000).estimated).toBe(false);
    });
    it('gives no estimate before the start time on the render clock', () => {
      expect(estimatedJobFraction(waiting, start)).toBeUndefined();
      expect(estimatedJobFraction(waiting, 0)).toBeUndefined();
    });
  });
  describe('HS2-1ZVWK0 Job detail fields', () => {
    const ciLatest = {
      current_step: 'coverage (Rust, gated)',
      run_attempt: '1',
      run_head_sha: 'f6c37db429e594b44292f8ba392515412d550bf0',
      run_id: '47766293766',
      run_started_ms: '1800000000000',
      run_status: 'in_progress',
    };
    it('leaves a CI watch run identity out of the details', () => {
      const watch = demoJob({ kind: { family: 'watch', name: 'github-actions' }, latest: ciLatest });
      expect(jobDetailFields(watch)).toEqual([]);
      expect([...CI_RUN_IDENTITY_KEYS].sort()).toEqual(Object.keys(ciLatest).sort());
      expect(jobDetailFields({ ...watch, latest: { ...ciLatest, watch: 'retrying' } })).toEqual([
        { key: 'watch', label: 'Watch', value: 'retrying' },
      ]);
    });
    it('HS2-SG75V9 shows a recorded outage as one provider line with its start and reason, never the HS2-405WN6 poll count', () => {
      const clock = (ms: number) => `at ${ms}`;
      const watch = demoJob({ kind: { family: 'watch', name: 'github-actions' }, latest: ciLatest });
      const outage = (reason?: string) => ({
        ...watch,
        latest: {
          ...ciLatest,
          watch: 'retrying',
          unreachable_since: '1800000000000',
          unreachable_polls: '12',
          ...(reason === undefined ? {} : { unreachable_reason: reason }),
        },
      });
      for (const [code, text] of [
        ['offline', 'offline'],
        ['credentials', 'credentials refused'],
        ['rate_limited', 'rate limited'],
        ['server', 'server error'],
        ['future_reason', 'future reason'],
      ] as const)
        expect(jobDetailFields(outage(code), clock)).toEqual([
          { key: 'watch', label: 'Provider', value: `unreachable since at 1800000000000 (${text})` },
        ]);
      expect(jobDetailFields(outage(), clock)).toEqual([
        { key: 'watch', label: 'Provider', value: 'unreachable since at 1800000000000' },
      ]);
      // A record from before HS2-SG75V9, or an unreadable start, keeps the bare retry state.
      expect(jobDetailFields({ ...watch, latest: { watch: 'retrying', unreachable_since: 'soon' } }, clock)).toEqual([
        { key: 'watch', label: 'Watch', value: 'retrying' },
        { key: 'unreachable_since', label: 'Unreachable since', value: 'soon' },
      ]);
      // Recovery clears every key, so nothing is left to show.
      expect(jobDetailFields(watch, clock)).toEqual([]);
      // The default clock names the date, because an outage can outlast a day.
      expect(jobDetailFields(outage('offline'))[0]?.value).toContain(
        new Date(1_800_000_000_000).toLocaleString(undefined, { month: 'short', day: 'numeric' }),
      );
    });
    it('keeps other producer values under humanized labels, never raw snake_case keys', () => {
      const runner = demoJob({
        kind: { family: 'owned', name: 'vitest' },
        latest: { passed: '12', failed: '0', last_test_file: 'synthetic.test.ts', 'retry-count': '2' },
      });
      expect(jobDetailFields(runner).map(({ label, value }) => `${label}: ${value}`)).toEqual([
        'Passed: 12',
        'Failed: 0',
        'Last test file: synthetic.test.ts',
        'Retry count: 2',
      ]);
      // A reported Job's own run_id is its producer's value, not a CI watch's identity.
      expect(jobDetailFields(demoJob({ latest: { run_id: '7' } }))).toEqual([
        { key: 'run_id', label: 'Run id', value: '7' },
      ]);
    });
  });
  it('opens only declared http(s) targets and preserves step hierarchy', () => {
    expect(jobUrl(demoJob())).toBe('https://example.com/synthetic-run');
    for (const url of ['javascript:alert(1)', 'file:///tmp/example', 'invalid'])
      expect(jobUrl(demoJob({ url }))).toBeUndefined();
    expect(jobUrl(demoJob({ capabilities: { cancel: false, retry: false, open_url: false } }))).toBeUndefined();
    expect(jobStepRows(demoJob().steps).map((item) => item.label)).toEqual(['Checks', 'Checks / Unit tests']);
  });
});

it('HS2-Z6R8JT renders an unmatched GitHub watch without a stale history estimate', () => {
  const waiting = demoJob({
    kind: { family: 'watch', name: 'github-actions' },
    status: 'waiting',
    latest: {},
    progress: undefined,
    eta: { finish_at_ms: 1_800_000_120_000, source: 'history' },
  });
  expect(jobPresentation(waiting, 1_800_003_600_000)).toMatchObject({
    status: 'Awaiting CI',
    value: undefined,
    percent: undefined,
    eta: undefined,
  });
});

it('HS2-Z6R8JT estimates the covering run from its start after a long watch wait', () => {
  const runStart = 1_800_003_600_000;
  const job = demoJob({
    kind: { family: 'watch', name: 'github-actions' },
    latest: { run_id: '9', run_started_ms: String(runStart) },
    progress: undefined,
    eta: { finish_at_ms: runStart + 120_000, source: 'producer' },
  });
  expect(jobPresentation(job, runStart + 30_000).percent).toBe('~25%');
  expect(jobPresentation({ ...job, latest: { run_id: '9' } }, runStart + 30_000).percent).toBeUndefined();
});
