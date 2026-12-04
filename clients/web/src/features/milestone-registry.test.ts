import { effect } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import type { MilestoneListing } from '../api';
import { assessCompatibility } from '../compatibility';
import type { Project } from '../interactions/types';
import { createMilestoneRegistry } from './milestone-registry';

const project = (id: string): Project => ({
  id,
  apiPath: '',
  root: '',
  name: id,
  stores: [],
  compatibility: assessCompatibility(undefined),
});

function response() {
  let complete!: (result: MilestoneListing) => void;
  const promise = new Promise<MilestoneListing>((resolve) => {
    complete = resolve;
  });
  return { complete, promise };
}

const listing = (timeZone: string): MilestoneListing => ({ registry: true, milestones: [], time_zone: timeZone });

describe('milestone registry (HS2-NSVKGE)', () => {
  it('coalesces overlapping changes and does not expose a stale reply', async () => {
    const first = response(),
      next = response();
    const checkoutMilestones = vi.fn().mockReturnValueOnce(first.promise).mockReturnValueOnce(next.promise);
    const registry = createMilestoneRegistry(() => ({ checkoutMilestones }));
    const current = project('a'),
      flight = registry.refresh(current);
    await vi.waitFor(() => {
      expect(checkoutMilestones).toHaveBeenCalledOnce();
    });
    expect(registry.refresh(current)).toBe(flight);
    expect(registry.refresh(current)).toBe(flight);
    first.complete(listing('UTC'));
    await vi.waitFor(() => {
      expect(checkoutMilestones).toHaveBeenCalledTimes(2);
    });
    expect(registry.listing(current.id)).toBeUndefined();
    next.complete(listing('Europe/Berlin'));
    await flight;
    expect(registry.listing(current.id)).toEqual(listing('Europe/Berlin'));
  });

  it('preserves the last listing on a failed refresh, scoped by checkout', async () => {
    const checkoutMilestones = vi
      .fn()
      .mockResolvedValueOnce(listing('UTC'))
      .mockRejectedValueOnce(new Error('unavailable'))
      .mockResolvedValueOnce(listing('Asia/Tokyo'));
    const registry = createMilestoneRegistry(() => ({ checkoutMilestones }));
    const a = project('a'),
      b = project('b');
    await registry.refresh(a);
    await registry.refresh(a);
    await registry.refresh(b);
    expect(registry.error(a.id)).toBe('unavailable');
    expect(registry.error(b.id)).toBeUndefined();
    expect(registry.listing(a.id)).toEqual(listing('UTC'));
    expect(registry.listing(b.id)).toEqual(listing('Asia/Tokyo'));
  });

  it('HS2-N21NBG keeps the stored state for an unchanged answer or failure and replaces it after a change', async () => {
    const checkoutMilestones = vi
      .fn()
      .mockResolvedValueOnce(listing('UTC'))
      .mockResolvedValueOnce(listing('UTC'))
      .mockRejectedValueOnce(new Error('unavailable'))
      .mockRejectedValueOnce(new Error('unavailable'))
      .mockResolvedValueOnce(listing('UTC'))
      .mockResolvedValueOnce(listing('Asia/Tokyo'));
    const registry = createMilestoneRegistry(() => ({ checkoutMilestones }));
    const current = project('a');
    let reads = 0;
    const dispose = effect(() => {
      registry.listing(current.id);
      reads += 1;
    });
    await registry.refresh(current);
    expect(reads).toBe(2);
    await registry.refresh(current);
    // The same answer leaves the stored state in place, so nothing reading it re-renders.
    expect(reads).toBe(2);
    await registry.refresh(current);
    expect(registry.error(current.id)).toBe('unavailable');
    expect(reads).toBe(3);
    await registry.refresh(current);
    // A repeated failure keeps the stored state too.
    expect(reads).toBe(3);
    expect(registry.error(current.id)).toBe('unavailable');
    // An equal listing after an error still clears the error.
    await registry.refresh(current);
    expect(registry.error(current.id)).toBeUndefined();
    expect(registry.listing(current.id)).toEqual(listing('UTC'));
    await registry.refresh(current);
    expect(registry.listing(current.id)).toEqual(listing('Asia/Tokyo'));
    dispose();
  });
});
