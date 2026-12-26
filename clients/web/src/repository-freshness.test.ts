import { describe, expect, it } from 'vitest';

import type { RemoteFreshness } from './api';
import { checkTime, remoteFreshnessCopy } from './repository-freshness';

const now = new Date(2026, 11, 26, 15, 30);
const at = (hours: number, minutes: number, day = 26) => new Date(2026, 11, day, hours, minutes).getTime();
const freshness = (overrides: Partial<RemoteFreshness>): RemoteFreshness => ({
  state: 'current',
  reason: null,
  remote: 'origin',
  remote_ref: 'refs/heads/main',
  remote_tip: 'a'.repeat(40),
  tracking_tip: 'a'.repeat(40),
  checked_at_ms: at(14, 5),
  last_success_ms: at(14, 5),
  error: null,
  ...overrides,
});

describe('remote freshness copy (HS2-QFCZFM)', () => {
  it('shows today as a time and earlier days with their date, never a ticking relative age', () => {
    expect(checkTime(at(14, 5), now)).toBe(
      new Date(at(14, 5)).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' }),
    );
    const yesterday = checkTime(at(9, 0, 25), now);
    expect(yesterday).toBe(
      new Date(at(9, 0, 25)).toLocaleString(undefined, {
        month: 'short',
        day: 'numeric',
        hour: 'numeric',
        minute: '2-digit',
      }),
    );
    expect(yesterday).not.toBe(checkTime(at(9, 0), now));
  });

  it('names every state without calling a changed tip "behind"', () => {
    const time = checkTime(at(14, 5), now);
    expect(remoteFreshnessCopy(freshness({}), now)).toEqual({
      summary: 'Matches last fetch',
      detail: `Checked ${time}`,
    });
    const changed = remoteFreshnessCopy(freshness({ state: 'changed', remote_tip: 'b'.repeat(40) }), now);
    expect(changed).toEqual({ summary: 'Changed since last fetch', detail: `Checked ${time}` });
    expect(JSON.stringify(changed)).not.toMatch(/behind/i);
    expect(remoteFreshnessCopy(freshness({ state: 'unchecked', checked_at_ms: null }), now)).toEqual({
      summary: 'Not checked yet',
      detail: '',
    });
    expect(remoteFreshnessCopy(null)).toEqual({ summary: 'Not checked', detail: '' });
    expect(remoteFreshnessCopy(undefined)).toEqual({ summary: 'Not checked', detail: '' });
  });

  it('keeps the last success time and the reason when a check fails', () => {
    const failed = remoteFreshnessCopy(
      freshness({ state: 'unknown', checked_at_ms: at(15, 0), error: 'fatal: could not read from remote' }),
      now,
    );
    expect(failed.summary).toBe('Unknown');
    expect(failed.detail).toBe(
      `Check failed, last reached ${checkTime(at(14, 5), now)}: fatal: could not read from remote`,
    );
    expect(remoteFreshnessCopy(freshness({ state: 'unknown', last_success_ms: null, error: null }), now).detail).toBe(
      'Check failed, never reached',
    );
  });

  it('explains each unavailable reason', () => {
    const reasons = {
      detached: 'No branch to compare',
      no_upstream: 'No upstream branch',
      local_upstream: 'Upstream is a local branch',
      remote_branch_missing: 'Remote branch not found',
    } as const;
    for (const [reason, summary] of Object.entries(reasons))
      expect(
        remoteFreshnessCopy(
          freshness({ state: 'unavailable', reason: reason as RemoteFreshness['reason'], checked_at_ms: null }),
          now,
        ),
      ).toEqual({ summary, detail: '' });
    expect(remoteFreshnessCopy(freshness({ state: 'unavailable', reason: 'remote_branch_missing' }), now).detail).toBe(
      `Checked ${checkTime(at(14, 5), now)}`,
    );
  });
});
