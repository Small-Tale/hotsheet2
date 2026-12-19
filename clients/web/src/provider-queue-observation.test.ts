import { describe, expect, it, vi } from 'vitest';

import { ApiHttpError, type ChangeEvent, type ProviderQueueObservation } from './api';
import type { ChangeEventKind } from './change-stream-protocol';
import { createProviderQueueObservation } from './provider-queue-observation';
import { defined } from './test-defined';

const source = { projectId: 'checkout', connectionId: 'github', apiPath: '/project-api', locator: 'synthetic/issues' };
const snapshot = { items: [], truncated: false, watch_ready: true };
const event = (cursor: number, store = source.connectionId, kind: ChangeEventKind = 'changed'): ChangeEvent => ({
  cursor,
  store,
  kind,
  id: '7',
  slug: 'GH-7',
});

describe('HS2-53Q87P linked provider queue observation', () => {
  it('coalesces exact-source events, recovers the cursor and leaves idle reads quiet', async () => {
    const read = vi.fn().mockResolvedValue(snapshot);
    const publish = vi.fn();
    const observation = createProviderQueueObservation({ read, publish });
    observation.events('checkout', [event(1)]);
    observation.resync('checkout');
    expect(read).not.toHaveBeenCalled();
    observation.select(source);
    await vi.waitFor(() => {
      expect(publish).toHaveBeenLastCalledWith({ kind: 'ready', snapshot, stale: false });
    });
    observation.events('other-checkout', [event(1)]);
    observation.events('checkout', [event(2, 'other-provider'), event(3, 'github', 'site_handoff_push')]);
    expect(read).toHaveBeenCalledTimes(1);
    observation.events('checkout', [event(4), event(5, 'github', 'deleted')]);
    observation.events('checkout', [event(4), event(5, 'github', 'deleted')]);
    await vi.waitFor(() => {
      expect(publish).toHaveBeenCalledTimes(3);
    });
    expect(read).toHaveBeenCalledTimes(2);
    observation.disconnected('checkout');
    expect(publish).toHaveBeenLastCalledWith({ kind: 'ready', snapshot, stale: true });
    observation.resync('checkout');
    await vi.waitFor(() => {
      expect(publish).toHaveBeenCalledTimes(5);
    });
    observation.events('checkout', [event(1)]);
    await vi.waitFor(() => {
      expect(publish).toHaveBeenCalledTimes(6);
    });
    expect(read).toHaveBeenCalledTimes(4);
    expect(publish).toHaveBeenLastCalledWith({ kind: 'ready', snapshot, stale: false });
  });

  it('discards late results after a same-id source rebind or navigation', async () => {
    let resolveFirst: ((value: ProviderQueueObservation) => void) | undefined;
    const first = new Promise<ProviderQueueObservation>((resolve) => {
      resolveFirst = resolve;
    });
    const read = vi
      .fn()
      .mockReturnValueOnce(first)
      .mockRejectedValueOnce(new ApiHttpError('fixture disabled', 409, 'provider_queue_disabled'));
    const publish = vi.fn();
    const observation = createProviderQueueObservation({ read, publish });
    observation.select(source);
    observation.select({ ...source, locator: 'synthetic/relinked' });
    expect(defined(read.mock.calls[0])[1].aborted).toBe(true);
    resolveFirst?.(snapshot);
    await vi.waitFor(() => {
      expect(publish).toHaveBeenLastCalledWith({ kind: 'disabled' });
    });
    expect(publish.mock.calls.some(([state]) => state.kind === 'ready')).toBe(false);
    observation.select();
    observation.resync('checkout');
    expect(read).toHaveBeenCalledTimes(2);
    expect(publish).toHaveBeenLastCalledWith({ kind: 'idle' });
  });
});
