import { describe, expect, it } from 'vitest';

import type { CommandDefinition, JobsPage, JobView } from './api';
import { commandJobFeedback, commandJobFor, commandJobKey } from './project-command-jobs';
import { demoJob } from './ux-demo/jobs-fixtures';

const command: CommandDefinition = {
  id: 'check',
  title: 'Run checks',
  kind: 'program',
  job_key: `project-command:${'a'.repeat(64)}`,
};
const owned = (overrides: Partial<JobView> = {}) =>
  demoJob({ kind: { family: 'owned', name: 'project-command' }, job_key: command.job_key!, ...overrides });
const page = (jobs: JobView[]): JobsPage => ({
  checkout_id: 'demo-checkout',
  cursor: 1,
  epoch: 'one',
  jobs,
  unreadable: [],
});

describe('HS2-YT619Z command Job projection', () => {
  it('uses the server key only for program definitions, including the default kind', () => {
    expect(commandJobKey(command)).toBe(command.job_key);
    expect(commandJobKey({ ...command, kind: undefined })).toBe(command.job_key);
    expect(commandJobKey({ ...command, job_key: undefined })).toBeUndefined();
    expect(commandJobKey({ ...command, kind: 'shell' })).toBeUndefined();
    expect(commandJobKey({ ...command, kind: 'ai' })).toBeUndefined();
    expect(commandJobFor(command, undefined)).toBeUndefined();
    expect(commandJobFor(command, page([]))).toBeUndefined();
  });

  it('ignores another checkout, kind and command key; prefers the newest active Job over a later finished one', () => {
    const running = owned({ id: 'active', created_ms: 20 });
    const queued = owned({ id: 'queued', status: 'queued', liveness: 'idle', created_ms: 21 });
    const finished = owned({ id: 'finished', status: 'succeeded', liveness: 'finished', created_ms: 22 });
    const unrelated = [
      owned({ checkout_id: 'other-checkout', created_ms: 100 }),
      owned({ kind: { family: 'reported', name: 'project-command' }, created_ms: 101 }),
      owned({ kind: { family: 'owned', name: 'another-command' }, created_ms: 102 }),
      owned({ job_key: `project-command:${'b'.repeat(64)}`, created_ms: 103 }),
    ];
    expect(commandJobFor(command, page([finished, ...unrelated, running, queued]))).toBe(queued);
    expect(commandJobFor(command, page([finished, ...unrelated, running]))).toBe(running);
    expect(commandJobFor(command, page([finished, ...unrelated]))).toBe(finished);
    expect(commandJobFor(command, page(unrelated))).toBeUndefined();
    expect(commandJobFor({ ...command, job_key: undefined }, page([running]))).toBeUndefined();
    expect(commandJobFor(command, page([owned({ id: 'aa', created_ms: 20 }), running]))).toBe(running);
  });

  it('reports the actual terminal result, queued, cancelling and stalled states without inventing an outcome', () => {
    expect(commandJobFeedback(undefined, 0)).toEqual({ running: false });
    expect(commandJobFeedback(owned({ status: 'queued', liveness: 'idle' }), 0)).toEqual({
      running: true,
      runningLabel: 'Queued',
      lastRun: 'queued',
    });
    expect(commandJobFeedback(owned({ cancel_requested_ms: 25 }), 0)).toMatchObject({
      running: true,
      runningLabel: 'Cancelling',
    });
    expect(commandJobFeedback(owned({ liveness: 'stalled' }), 0)).toMatchObject({
      running: true,
      runningLabel: 'Stalled',
    });
    expect(
      commandJobFeedback(owned({ status: 'failed', liveness: 'finished', outcome: { refs: { exit_code: '7' } } }), 0),
    ).toMatchObject({
      running: false,
      lastRun: 'failed (exit 7)',
    });
    expect(
      commandJobFeedback(owned({ status: 'cancelled', liveness: 'finished', outcome: { refs: {} } }), 0),
    ).toMatchObject({
      running: false,
      lastRun: 'cancelled',
    });
  });
});
