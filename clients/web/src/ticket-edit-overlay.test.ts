import { describe, expect, it } from 'vitest';

import { TicketEditOverlay } from './ticket-edit-overlay';
import type { TicketPatch } from './ticket-operations';

type Copy = Record<string, unknown>;
const KEY = 'git-local:01';
const view = (confirmed: Copy | undefined, pending: readonly TicketPatch[]) =>
  pending.reduce<Copy>((copy, patch) => ({ ...copy, ...patch }), confirmed ?? {});

/** A two-edit sequence against a simulated server; the shown view must match it after every settle. */
type Outcome = 'saved' | 'rebased' | 'failed';
function run(first: Outcome, second: Outcome, a: TicketPatch, b: TicketPatch) {
  const overlay = new TicketEditOverlay<Copy>();
  let server: Copy = { priority: 'medium', status: 'not_started', category: 'bug' };
  const original = { ...server };
  const idA = overlay.begin(KEY, a, () => ({ ...server }));
  const idB = overlay.begin(KEY, b, () => {
    throw new Error('the second edit must not read the confirmed copy again');
  });
  // Both edits are on screen before either settles.
  expect(view(overlay.confirmed(KEY), overlay.pending(KEY))).toEqual({ ...original, ...a, ...b });
  const settle = (id: number, patch: TicketPatch, outcome: Outcome) => {
    if (outcome === 'failed') return overlay.reject(KEY, id);
    if (outcome === 'rebased') {
      // An unrelated write moved the token: the refetch becomes the confirmed copy, the edit retries.
      server = { ...server, details: `external-${String(id)}` };
      const rebased = overlay.rebase(KEY, () => ({ ...server }));
      expect(view(rebased.confirmed, rebased.pending)).toEqual(view(server, overlay.pending(KEY)));
    }
    server = { ...server, ...patch };
    return overlay.confirm(KEY, id, () => ({ ...server }));
  };
  const afterA = settle(idA, a, first);
  // The newer edit stays shown on whatever the server now holds.
  expect(view(afterA.confirmed, afterA.pending)).toEqual({ ...server, ...b });
  expect(afterA.failedMeanwhile).toBe(false);
  const afterB = settle(idB, b, second);
  // Every edit settled: what is shown is exactly what the server holds.
  expect(view(afterB.confirmed, afterB.pending)).toEqual(server);
  expect(afterB.pending).toEqual([]);
  expect(overlay.confirmed(KEY)).toBeUndefined();
  return { afterB, server, original };
}

describe('TicketEditOverlay (HS2-1YA4BP)', () => {
  const outcomes: Outcome[] = ['saved', 'rebased', 'failed'];
  for (const first of outcomes)
    for (const second of outcomes)
      for (const overlap of [false, true]) {
        const a: TicketPatch = { priority: 'high' },
          b: TicketPatch = overlap ? { priority: 'low' } : { status: 'started' };
        it(`first ${first}, second ${second}, ${overlap ? 'same field' : 'different fields'}`, () => {
          const { afterB, server, original } = run(first, second, a, b);
          // A failed first edit stays reported even when the second saves.
          expect(afterB.failedMeanwhile).toBe(first === 'failed');
          // A failed edit's value never reaches the server; a saved one does.
          if (second !== 'failed') expect(server.priority).toBe(b.priority ?? (first === 'failed' ? 'medium' : 'high'));
          if (first === 'failed' && second === 'failed') expect(server).toEqual(original);
        });
      }

  it('rolls back only the failed edit while a newer same-field edit stays shown', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium' }));
    overlay.begin(KEY, { priority: 'low' }, () => ({}));
    const settled = overlay.reject(KEY, a);
    expect(view(settled.confirmed, settled.pending)).toEqual({ priority: 'low' });
  });

  it('restores the confirmed copy, not an earlier unsaved value, when the newer edit fails', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium', status: 'not_started' }));
    const b = overlay.begin(KEY, { status: 'started' }, () => ({}));
    overlay.reject(KEY, a);
    const settled = overlay.reject(KEY, b);
    expect(view(settled.confirmed, settled.pending)).toEqual({ priority: 'medium', status: 'not_started' });
  });

  it('does not count a failure that settled before an edit started', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium' }));
    const b = overlay.begin(KEY, { status: 'started' }, () => ({}));
    overlay.reject(KEY, a);
    const c = overlay.begin(KEY, { category: 'feature' }, () => ({}));
    expect(overlay.confirm(KEY, b, (copy) => ({ ...copy, status: 'started' })).failedMeanwhile).toBe(true);
    expect(overlay.confirm(KEY, c, (copy) => ({ ...copy, category: 'feature' })).failedMeanwhile).toBe(false);
  });

  it('does not keep an error for a conflict shown in its own surface', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium' }));
    const b = overlay.begin(KEY, { status: 'started' }, () => ({}));
    const conflicted = overlay.reject(KEY, a, { reported: false });
    expect(view(conflicted.confirmed, conflicted.pending)).toEqual({ priority: 'medium', status: 'started' });
    expect(overlay.confirm(KEY, b, (copy) => ({ ...copy, status: 'started' })).failedMeanwhile).toBe(false);
  });

  it('reports the confirmed copy a confirmed edit replaced (HS2-SSGSR9)', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium' }));
    const b = overlay.begin(KEY, { priority: 'low' }, () => ({}));
    expect(overlay.reject(KEY, a).replaced).toBeUndefined();
    const saved = overlay.confirm(KEY, b, () => ({ priority: 'low' }));
    // B replaced the confirmed 'medium', never A's unsaved 'high'.
    expect(saved.replaced).toEqual({ priority: 'medium' });
  });

  it('reads the confirmed copy again once every edit settled', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium' }));
    overlay.confirm(KEY, a, () => ({ priority: 'high' }));
    expect(overlay.confirmed(KEY)).toBeUndefined();
    overlay.begin(KEY, { priority: 'low' }, () => ({ priority: 'from-a-fresh-read' }));
    expect(overlay.confirmed(KEY)).toEqual({ priority: 'from-a-fresh-read' });
  });

  it('keeps tickets apart and ignores unknown edits', () => {
    const overlay = new TicketEditOverlay<Copy>();
    const a = overlay.begin(KEY, { priority: 'high' }, () => ({ priority: 'medium' }));
    overlay.begin('git-local:02', { status: 'started' }, () => ({ status: 'not_started' }));
    expect(overlay.reject('git-local:02', 999)).toEqual({
      confirmed: { status: 'not_started' },
      pending: [{ status: 'started' }],
      failedMeanwhile: false,
    });
    expect(overlay.reject('git-local:03', a)).toEqual({ confirmed: undefined, pending: [], failedMeanwhile: false });
    expect(overlay.pending(KEY)).toEqual([{ priority: 'high' }]);
    // A settled edit settled again changes nothing.
    overlay.confirm(KEY, a, () => ({ priority: 'high' }));
    expect(overlay.confirm(KEY, a, () => ({ priority: 'other' })).confirmed).toBeUndefined();
  });
});
