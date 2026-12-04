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
});
