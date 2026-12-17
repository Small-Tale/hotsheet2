import { describe, expect, it } from 'vitest';

import { parseWorkerBatches, workerBatchBanners } from './worker-batches';
import { parseWorkerView } from './worker-view-model';

const member = (native: string) => ({
  ticket: { connection_id: 'git-local', native_id: native },
  slug: `HS-${native}`,
});

const wire = {
  effective_strategy: 'serial',
  breaker_tripped: { at: 200, reason: '2 consecutive red batches' },
  active: [
    { id: 'b1', state: 'integrating', opened_at: 10, members: [member('1')] },
    {
      id: 'b2',
      state: 'red',
      opened_at: 50,
      members: [member('2'), member('3')],
      run: 'run-9',
      follow_ups: ['HS-8', 'HS-9'],
    },
  ],
};

const at = (seconds: number) => `t${seconds}`;

describe('worker batch state (HS2-S76HW1)', () => {
  it('parses the batch section and derives a breaker banner then each batch, oldest first', () => {
    const batches = parseWorkerBatches(wire);
    expect(batches?.breaker_tripped).toEqual({ at: 200, reason: '2 consecutive red batches' });
    expect(workerBatchBanners(batches, at)).toEqual([
      {
        key: 'breaker',
        tone: 'warning',
        title: 'Batch integration paused',
        detail:
          'Circuit breaker tripped t200: 2 consecutive red batches. Integrating one ticket at a time until main is green.',
      },
      { key: 'batch:b1', tone: 'info', title: 'Batch b1 · Integrating', detail: '1 ticket: HS-1' },
      {
        key: 'batch:b2',
        tone: 'danger',
        title: 'Batch b2 · Red',
        detail: '2 tickets: HS-2, HS-3 · CI run run-9 · Follow-ups: HS-8, HS-9',
      },
    ]);
  });

  it('maps every batch state to its label and tone', () => {
    const states = {
      integrating: ['Integrating', 'info'],
      aborted: ['Aborted', 'warning'],
      ci: ['Waiting for CI', 'info'],
      green: ['Green', 'success'],
      red: ['Red', 'danger'],
      promoted: ['Promoted', 'success'],
      restaged: ['Restaged', 'warning'],
    } as const;
    for (const [state, [label, tone]] of Object.entries(states)) {
      const [banner] = workerBatchBanners(
        parseWorkerBatches({
          effective_strategy: 'batch',
          active: [{ id: 'b', state, opened_at: 1, members: [member('1')], abort_reason: 'smoke failed' }],
        }),
        at,
      );
      expect(banner).toMatchObject({ title: `Batch b · ${label}`, tone, detail: '1 ticket: HS-1 · smoke failed' });
    }
  });

  it('shows nothing without a batch section and no breaker banner when it is not tripped', () => {
    expect(parseWorkerBatches(undefined)).toBeUndefined();
    expect(workerBatchBanners(undefined, at)).toEqual([]);
    const quiet = parseWorkerBatches({ effective_strategy: 'batch', active: [] });
    expect(quiet).toEqual({ effective_strategy: 'batch', breaker_tripped: null, active: [] });
    expect(workerBatchBanners(quiet, at)).toEqual([]);
  });

  it('drops malformed batch facts rather than guessing', () => {
    for (const bad of [
      null,
      [],
      { active: [] },
      { effective_strategy: 'batch' },
      { effective_strategy: 'batch', active: [{ id: 'b', state: 'unknown', opened_at: 1, members: [] }] },
      { effective_strategy: 'batch', active: [{ id: 'b', state: 'ci', opened_at: 1.5, members: [] }] },
      { effective_strategy: 'batch', active: [{ id: 'b', state: 'ci', opened_at: 1, members: [{ slug: 'HS-1' }] }] },
      { effective_strategy: 'batch', active: [{ id: 'b', state: 'ci', opened_at: 1, members: [], follow_ups: [3] }] },
      { effective_strategy: 'batch', active: [], breaker_tripped: { at: 1 } },
    ])
      expect(parseWorkerBatches(bad)).toBeUndefined();
  });

  it('reads the member leniently through parseWorkerView', () => {
    const base = {
      cursor: 'c',
      project_id: 'p',
      source_id: 'git-local',
      workers: [],
      uncovered_sources: [],
      connection_coverage: true,
    };
    expect(parseWorkerView({ ...base, batches: wire }).batches?.active).toHaveLength(2);
    expect(parseWorkerView(base)).not.toHaveProperty('batches');
    // A malformed member hides the banners but never makes the Workers view unavailable.
    expect(parseWorkerView({ ...base, batches: { active: 'x' } })).not.toHaveProperty('batches');
  });
});
