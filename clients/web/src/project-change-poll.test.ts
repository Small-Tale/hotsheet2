import { describe, expect, it, vi } from 'vitest';

import type { PollResponse } from './api';
import type { ChangeEventKind } from './change-stream-protocol';
import {
  containsAutomationChange,
  containsGroupRegistrySyncChange,
  containsMilestoneRegistrySyncChange,
  containsMilestoneRiskChange,
  containsMilestonesChange,
  containsRepositoryChange,
  containsRepositorySizeChange,
  containsTicketChange,
  containsTicketStoreSyncChange,
  createProjectChangeWake,
  startProjectChangeStream,
} from './project-change-poll';
import { PROJECT_SESSION_LOST_MESSAGE } from './project-session-recovery';
import { remoteProjectId } from './remote-projects/identity';
import { defined } from './test-defined';

const response = (cursor: number, kind?: ChangeEventKind, overflow = false): PollResponse => ({
  cursor,
  events: kind ? [{ store: 'local', kind, id: '01', slug: 'HS2-ONE' }] : [],
  overflow,
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

class FakeSocket extends EventTarget {
  readyState = 0;
  open() {
    this.readyState = 1;
    this.dispatchEvent(new Event('open'));
  }
  message(value: unknown) {
    const event = new Event('message') as MessageEvent;
    Object.defineProperty(event, 'data', { value: typeof value === 'string' ? value : JSON.stringify(value) });
    this.dispatchEvent(event);
  }
  close() {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.dispatchEvent(new Event('close'));
  }
  fail() {
    this.dispatchEvent(new Event('error'));
  }
}

describe('project change long polling', () => {
  it('classifies ticket invalidations without treating activity as ticket presence', () => {
    expect(containsTicketChange(response(1, 'changed'))).toBe(true);
    expect(containsTicketChange(response(1, 'claimed'))).toBe(true);
    expect(containsTicketChange(response(1, 'activity'))).toBe(false);
    // HS2-T0ENZG: a provider process claim changes its row's claim fields.
    expect(containsTicketChange(response(1, 'process_claim_changed'))).toBe(true);
    expect(containsTicketChange(response(1, undefined, true))).toBe(true);
  });

  it('scopes repository invalidations to their checkout without treating them as ticket changes', () => {
    const changed = response(2, 'repository_changed');
    defined(changed.events[0]).id = 'checkout-one';
    expect(containsRepositoryChange(changed, 'checkout-one')).toBe(true);
    expect(containsRepositoryChange(changed, 'checkout-two')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
  });

  it('scopes repository size-limit crossings to their checkout (HS2-KKFEY5)', () => {
    const crossed = response(3, 'repository_size');
    defined(crossed.events[0]).id = 'checkout-one';
    expect(containsRepositorySizeChange(crossed, 'checkout-one')).toBe(true);
    expect(containsRepositorySizeChange(crossed, 'checkout-two')).toBe(false);
    expect(containsRepositoryChange(crossed, 'checkout-one')).toBe(false);
    expect(containsTicketChange(crossed)).toBe(false);
  });

  it('scopes ticket-store sync state changes to their checkout (HS2-ADHFKZ)', () => {
    const changed = response(4, 'ticket_store_sync');
    defined(changed.events[0]).id = 'checkout-one';
    expect(containsTicketStoreSyncChange(changed, 'checkout-one')).toBe(true);
    expect(containsTicketStoreSyncChange(changed, 'checkout-two')).toBe(false);
    expect(containsRepositorySizeChange(changed, 'checkout-one')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
  });

  it('scopes group registry publication changes to their checkout (HS2-1CWD0H)', () => {
    const changed = response(5, 'group_registry_sync');
    defined(changed.events[0]).id = 'checkout-one';
    expect(containsGroupRegistrySyncChange(changed, 'checkout-one')).toBe(true);
    expect(containsGroupRegistrySyncChange(changed, 'checkout-two')).toBe(false);
    expect(containsTicketStoreSyncChange(changed, 'checkout-one')).toBe(false);
    expect(containsGroupRegistrySyncChange(response(6, 'ticket_store_sync'), '01')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
  });

  it('scopes milestone publication changes without invalidating ticket or group reads (HS2-BXKWB4)', () => {
    const changed = response(6, 'milestone_registry_sync');
    defined(changed.events[0]).id = 'checkout-one';
    expect(containsMilestoneRegistrySyncChange(changed, 'checkout-one')).toBe(true);
    expect(containsMilestoneRegistrySyncChange(changed, 'checkout-two')).toBe(false);
    const remote = (checkoutId: string) => remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', checkoutId);
    expect(containsMilestoneRegistrySyncChange(changed, remote('checkout-one'))).toBe(true);
    expect(containsMilestoneRegistrySyncChange(changed, remote('checkout-two'))).toBe(false);
    expect(containsGroupRegistrySyncChange(changed, 'checkout-one')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
    expect(containsMilestoneRegistrySyncChange(response(7, 'milestones_changed'), '01')).toBe(false);
  });

  it('rereads groups when the registry entries change, scoped to their checkout (HS2-70JS8B)', () => {
    const renamed = response(7, 'group_registry_changed');
    defined(renamed.events[0]).id = 'checkout-one';
    expect(containsGroupRegistrySyncChange(renamed, 'checkout-one')).toBe(true);
    expect(containsGroupRegistrySyncChange(renamed, 'checkout-two')).toBe(false);
    expect(containsTicketChange(renamed)).toBe(false);
  });

  it('scopes milestone and time-zone invalidations to local and remote checkouts (HS2-S39PG2)', () => {
    const changed = response(8, 'milestones_changed');
    defined(changed.events[0]).id = 'checkout-one';
    const remote = (checkoutId: string) => remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', checkoutId);
    expect(containsMilestonesChange(changed, 'checkout-one')).toBe(true);
    expect(containsMilestonesChange(changed, remote('checkout-one'))).toBe(true);
    expect(containsMilestonesChange(changed, remote('checkout-two'))).toBe(false);
    expect(containsMilestonesChange(changed, 'checkout-two')).toBe(false);
    expect(containsMilestonesChange(response(9, 'updated'), '01')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
  });

  it('scopes automation setting changes to local and remote checkouts (HS2-PV2F9H)', () => {
    const changed = response(8, 'automation_changed');
    defined(changed.events[0]).id = 'checkout-one';
    const remote = (checkoutId: string) => remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', checkoutId);
    expect(containsAutomationChange(changed, 'checkout-one')).toBe(true);
    expect(containsAutomationChange(changed, remote('checkout-one'))).toBe(true);
    expect(containsAutomationChange(changed, remote('checkout-two'))).toBe(false);
    expect(containsAutomationChange(changed, 'checkout-two')).toBe(false);
    expect(containsAutomationChange(response(9, 'milestones_changed'), 'checkout-one')).toBe(false);
    expect(containsMilestonesChange(changed, 'checkout-one')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
  });

  it('scopes a milestone gate wake without triggering settings or ticket refresh (HS2-FVRRQ4)', () => {
    const changed = response(9, 'milestone_risk_changed');
    defined(changed.events[0]).id = 'checkout-one';
    const remote = (checkoutId: string) => remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', checkoutId);
    expect(containsMilestoneRiskChange(changed, 'checkout-one')).toBe(true);
    expect(containsMilestoneRiskChange(changed, remote('checkout-one'))).toBe(true);
    expect(containsMilestoneRiskChange(changed, 'checkout-two')).toBe(false);
    expect(containsMilestoneRiskChange(changed, remote('checkout-two'))).toBe(false);
    expect(containsMilestonesChange(changed, 'checkout-one')).toBe(false);
    expect(containsTicketChange(changed)).toBe(false);
  });

  it('handshakes, coalesces batches, ignores unrelated events, and refreshes overflow', async () => {
    const pending = deferred<PollResponse>();
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(4))
      .mockResolvedValueOnce(response(6, 'changed'))
      .mockResolvedValueOnce(response(7, 'activity'))
      .mockResolvedValueOnce(response(520, undefined, true))
      .mockReturnValueOnce(pending.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const stop = startProjectChangeStream({ client: { pollEvents }, refresh });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(5);
    });
    expect(pollEvents.mock.calls.map((call) => call[0])).toEqual([undefined, 4, 6, 7, 520]);
    expect(refresh).toHaveBeenCalledTimes(2);
    stop();
    pending.resolve(response(520));
  });

  it('reconciles after failure, backs off, and performs a fresh handshake', async () => {
    const pending = deferred<PollResponse>();
    const pollEvents = vi
      .fn()
      .mockRejectedValueOnce(new Error('server restarted'))
      .mockResolvedValueOnce(response(2))
      .mockResolvedValueOnce(response(3, 'updated'))
      .mockReturnValueOnce(pending.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const wait = vi.fn().mockResolvedValue(undefined);
    const onError = vi.fn();
    const stop = startProjectChangeStream({ client: { pollEvents }, refresh, wait, onError });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(4);
    });
    expect(pollEvents.mock.calls.map((call) => call[0])).toEqual([undefined, undefined, 2, 3]);
    expect(refresh).toHaveBeenCalledTimes(2);
    expect(wait).toHaveBeenCalledWith(500, expect.any(AbortSignal));
    expect(onError).toHaveBeenCalledTimes(1);
    stop();
    pending.resolve(response(3));
  });

  it.each([
    [3, true],
    [8, true],
    [12, true],
    [3, false],
  ])('HS2-BMBWF9 reconciles a replaced ring at cursor %i with epochs %s', async (cursor, hasEpoch) => {
    const pending = deferred<PollResponse>();
    const before = { ...response(8), ...(hasEpoch ? { epoch: 'before-restart' } : {}) };
    const after = { ...response(cursor), ...(hasEpoch ? { epoch: 'after-restart' } : {}) };
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(before)
      .mockResolvedValueOnce(after)
      .mockResolvedValueOnce(after)
      .mockReturnValueOnce(pending.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const onResync = vi.fn();
    const stop = startProjectChangeStream({ client: { pollEvents }, refresh, onResync, shouldRefresh: () => false });
    try {
      await vi.waitFor(() => {
        expect(pollEvents).toHaveBeenCalledTimes(4);
      });
      expect(pollEvents.mock.calls.map((call) => call[0])).toEqual([undefined, 8, cursor, cursor]);
      expect(onResync.mock.calls).toEqual([
        ['initial', 8],
        ['overflow', cursor],
      ]);
      expect(refresh).toHaveBeenCalledTimes(1);
    } finally {
      stop();
      pending.resolve(after);
    }
  });

  it('does not refresh from a response that arrives after stop', async () => {
    const pending = deferred<PollResponse>();
    const refresh = vi.fn().mockResolvedValue(undefined);
    const stop = startProjectChangeStream({ client: { pollEvents: vi.fn(() => pending.promise) }, refresh });
    stop();
    pending.resolve(response(1, 'changed'));
    await Promise.resolve();
    await Promise.resolve();
    expect(refresh).not.toHaveBeenCalled();
  });

  it('delivers non-ticket events without forcing a project refresh', async () => {
    const pending = deferred<PollResponse>();
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(2))
      .mockResolvedValueOnce(response(3, 'permission_asked'))
      .mockReturnValueOnce(pending.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const onEvents = vi.fn().mockResolvedValue(undefined);
    const stop = startProjectChangeStream({ client: { pollEvents }, refresh, onEvents });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(3);
    });
    expect(onEvents).toHaveBeenCalledWith(response(3, 'permission_asked'));
    expect(refresh).not.toHaveBeenCalled();
    stop();
    pending.resolve(response(3));
  });

  it('holds an authoritative refresh behind an in-flight local projection', async () => {
    const pendingPoll = deferred<PollResponse>();
    const projection = deferred<undefined>();
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(8))
      .mockResolvedValueOnce(response(9, 'created'))
      .mockReturnValueOnce(pendingPoll.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const beforeRefresh = vi.fn(() => projection.promise);
    const stop = startProjectChangeStream({ client: { pollEvents }, refresh, beforeRefresh });
    await vi.waitFor(() => {
      expect(beforeRefresh).toHaveBeenCalledTimes(1);
    });
    expect(refresh).not.toHaveBeenCalled();
    projection.resolve(undefined);
    await vi.waitFor(() => {
      expect(refresh).toHaveBeenCalledTimes(1);
    });
    expect(pollEvents).toHaveBeenCalledTimes(3);
    stop();
    pendingPoll.resolve(response(9));
  });

  it('rechecks an invalidation after the local mutation barrier settles', async () => {
    const pendingPoll = deferred<PollResponse>();
    const projection = deferred<undefined>();
    let locallyAcknowledged = false;
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(8))
      .mockResolvedValueOnce(response(9, 'updated'))
      .mockReturnValueOnce(pendingPoll.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const stop = startProjectChangeStream({
      client: { pollEvents },
      refresh,
      beforeRefresh: () => projection.promise,
      shouldRefresh: () => !locallyAcknowledged,
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    locallyAcknowledged = true;
    projection.resolve(undefined);
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(3);
    });
    expect(refresh).not.toHaveBeenCalled();
    stop();
    pendingPoll.resolve(response(9));
  });

  it('does not reconcile repeatedly while a polling outage continues', async () => {
    const pending = deferred<PollResponse>();
    const pollEvents = vi
      .fn()
      .mockRejectedValueOnce(new Error('unsupported by running server'))
      .mockRejectedValueOnce(new Error('still unsupported'))
      .mockReturnValueOnce(pending.promise);
    const refresh = vi.fn().mockResolvedValue(undefined);
    const wait = vi.fn().mockResolvedValue(undefined);
    const stop = startProjectChangeStream({ client: { pollEvents }, refresh, wait });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(3);
    });
    expect(refresh).not.toHaveBeenCalled();
    expect(wait.mock.calls.map((call) => call[0])).toEqual([500, 1_000]);
    stop();
    pending.resolve(response(0));
  });
});

describe('project change WebSocket stream', () => {
  it('backs off repeated overflows until a caught-up socket stays healthy (HS2-NY3V9A)', async () => {
    const sockets: FakeSocket[] = [],
      onEvents = vi.fn().mockResolvedValue(undefined),
      onError = vi.fn(),
      refresh = vi.fn().mockResolvedValue(undefined),
      wait = vi.fn().mockResolvedValue(undefined),
      wake = createProjectChangeWake();
    let cursor = 10,
      clock = 0;
    const pollEvents = vi.fn(() => Promise.resolve(response(cursor)));
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh,
      onEvents,
      onError,
      wait,
      wake,
      now: () => clock,
      retryMs: 500,
      maxRetryMs: 2_000,
      webSocketStableMs: 10_000,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });

    try {
      const lifetimes = [100, 100, 100, 100, 10_000, 100, 100];
      for (const [index, lifetime] of lifetimes.entries()) {
        await vi.waitFor(() => {
          expect(pollEvents).toHaveBeenCalledTimes((index + 1) * 2);
        });
        const socket = defined(sockets[index]);
        // A short-lived socket can deliver a valid event before it falls behind again.
        cursor += 1;
        socket.message({ ...response(cursor, 'activity').events[0], cursor });
        await vi.waitFor(() => {
          expect(onEvents).toHaveBeenCalledTimes(index + 1);
        });
        const interrupt = index === lifetimes.length - 2;
        if (interrupt)
          wait.mockImplementationOnce(
            (_milliseconds: number, signal: AbortSignal) =>
              new Promise<void>((resolve) => {
                signal.addEventListener(
                  'abort',
                  () => {
                    resolve();
                  },
                  { once: true },
                );
              }),
          );
        clock += lifetime;
        cursor += 1;
        socket.message('overflow');
        expect(socket.readyState).toBe(3);
        if (interrupt) {
          await vi.waitFor(() => {
            expect(wait).toHaveBeenCalledTimes(index + 1);
          });
          expect(refresh).toHaveBeenCalledTimes(index);
          wake.wake();
        }
      }
      await vi.waitFor(() => {
        expect(refresh).toHaveBeenCalledTimes(lifetimes.length);
      });
      expect(wait.mock.calls.map(([milliseconds]) => milliseconds)).toEqual([
        500, 1_000, 2_000, 2_000, 500, 1_000, 500,
      ]);
      expect(onError).not.toHaveBeenCalled();
    } finally {
      stop();
    }
  });

  it.each([false, true])(
    'rebuilds at a fresh cursor after a socket overflows during catch-up (HS2-8H4ZTX, HS2-BMBWF9), restart: %s',
    async (restarted) => {
      const epoch = restarted ? 'replacement-ring' : 'original-ring';
      const initial = { ...response(4), epoch: 'original-ring' };
      const fresh = { ...response(20), epoch };
      const catchup = deferred<PollResponse>(),
        pollEvents = vi
          .fn()
          .mockResolvedValueOnce(initial)
          .mockReturnValueOnce(catchup.promise)
          .mockRejectedValueOnce(new Error('fresh cursor unavailable'))
          .mockResolvedValueOnce(fresh)
          .mockResolvedValueOnce(fresh);
      const refresh = vi.fn().mockResolvedValue(undefined),
        onEvents = vi.fn().mockResolvedValue(undefined),
        onResync = vi.fn().mockResolvedValue(undefined),
        onError = vi.fn(),
        wait = vi.fn().mockResolvedValue(undefined),
        sockets: FakeSocket[] = [];
      const stop = startProjectChangeStream({
        client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
        refresh,
        onEvents,
        onResync,
        onError,
        shouldRefresh: () => false,
        wait,
        openWebSocket: () => {
          const socket = new FakeSocket();
          sockets.push(socket);
          queueMicrotask(() => {
            socket.open();
          });
          return socket as unknown as WebSocket;
        },
      });
      try {
        await vi.waitFor(() => {
          expect(pollEvents).toHaveBeenCalledTimes(2);
        });
        defined(sockets[0]).message({ cursor: 5, store: 'local', kind: 'updated', id: '01', slug: 'HS2-ONE' });
        defined(sockets[0]).message('overflow');
        defined(sockets[0]).close();
        catchup.resolve({ ...response(5, 'updated'), epoch });

        await vi.waitFor(() => {
          expect(pollEvents).toHaveBeenCalledTimes(5);
        });
        expect(pollEvents.mock.calls.map(([since]) => since)).toEqual([undefined, 4, undefined, undefined, 20]);
        expect(onResync.mock.calls).toEqual([
          ['initial', 4],
          ['overflow', 20],
        ]);
        expect(refresh).toHaveBeenCalledTimes(1);
        expect(onEvents).not.toHaveBeenCalled();
        expect(onError).toHaveBeenCalledTimes(1);
        expect(onError).toHaveBeenCalledWith(new Error('fresh cursor unavailable'));
        expect(wait.mock.calls.map(([milliseconds]) => milliseconds)).toEqual([500, 500]);
        expect(sockets).toHaveLength(2);

        const updated = { cursor: 21, store: 'local', kind: 'updated', id: '02', slug: 'HS2-TWO' };
        defined(sockets[1]).message(updated);
        await vi.waitFor(() => {
          expect(onEvents).toHaveBeenCalledExactlyOnceWith({ cursor: 21, events: [updated], overflow: false, epoch });
        });
      } finally {
        stop();
        catchup.resolve(initial);
      }
    },
  );

  it.each([false, true])('HS2-BMBWF9 continues in the new ring when replacement during open is %s', async (onOpen) => {
    const before = { ...response(8), epoch: 'before-restart' };
    const after = { ...response(3), epoch: 'after-restart' };
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(before)
      .mockResolvedValueOnce(onOpen ? after : before)
      .mockResolvedValueOnce(after)
      .mockResolvedValueOnce(after);
    const refresh = vi.fn().mockResolvedValue(undefined),
      onEvents = vi.fn().mockResolvedValue(undefined),
      onResync = vi.fn(),
      onError = vi.fn(),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh,
      onEvents,
      onResync,
      onError,
      shouldRefresh: () => false,
      wait: () => Promise.resolve(),
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        return socket as unknown as WebSocket;
      },
    });
    const change = { cursor: 4, store: 'local', kind: 'activity', id: 'synthetic', slug: 'HS2-FRESH' };
    try {
      await vi.waitFor(() => {
        expect(sockets).toHaveLength(1);
      });
      defined(sockets[0]).open();
      if (onOpen) defined(sockets[0]).message({ ...change, slug: 'HS2-OLD' });
      else {
        await vi.waitFor(() => {
          expect(pollEvents).toHaveBeenCalledTimes(2);
        });
        defined(sockets[0]).close();
      }
      await vi.waitFor(() => {
        expect(sockets).toHaveLength(2);
      });
      expect(sockets[0]?.readyState).toBe(3);
      defined(sockets[1]).open();
      await vi.waitFor(() => {
        expect(pollEvents).toHaveBeenCalledTimes(4);
      });
      defined(sockets[1]).message(change);
      await vi.waitFor(() => {
        expect(onEvents).toHaveBeenCalledTimes(1);
      });

      expect(pollEvents.mock.calls.map((call) => call[0])).toEqual([undefined, 8, onOpen ? 3 : 8, 3]);
      expect(onResync.mock.calls).toEqual([
        ['initial', 8],
        ['overflow', 3],
      ]);
      expect(refresh).toHaveBeenCalledTimes(1);
      expect(onEvents).toHaveBeenCalledWith({ cursor: 4, epoch: after.epoch, events: [change], overflow: false });
      expect(onError).toHaveBeenCalledTimes(onOpen ? 0 : 1);
    } finally {
      stop();
    }
  });

  it('uses one handshake and one subscribe-race replay while an idle socket stays open', async () => {
    const pollEvents = vi.fn().mockResolvedValueOnce(response(4)).mockResolvedValueOnce(response(4));
    const refresh = vi.fn().mockResolvedValue(undefined),
      onEvents = vi.fn().mockResolvedValue(undefined),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh,
      onEvents,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    defined(sockets[0]).message({ cursor: 5, store: 'local', kind: 'updated', id: '01', slug: 'HS2-ONE' });
    await vi.waitFor(() => {
      expect(refresh).toHaveBeenCalledTimes(1);
    });
    expect(onEvents).toHaveBeenCalledWith({
      cursor: 5,
      events: [{ cursor: 5, store: 'local', kind: 'updated', id: '01', slug: 'HS2-ONE' }],
      overflow: false,
    });
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(pollEvents).toHaveBeenCalledTimes(2);
    stop();
  });

  it('replays the disconnect gap before reconnecting without duplicating queued socket events', async () => {
    const replay = {
      cursor: 6,
      events: [
        { cursor: 5, store: 'local', kind: 'updated', id: '01', slug: 'HS2-ONE' },
        { cursor: 6, store: 'local', kind: 'activity', id: '02', slug: 'HS2-TWO' },
      ],
      overflow: false,
    };
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(4))
      .mockResolvedValueOnce(response(4))
      .mockResolvedValueOnce(replay)
      // The rest of the fallback window is long-polled (HS2-BX4MCH) before the upgrade retry.
      .mockResolvedValueOnce(response(6))
      .mockResolvedValueOnce(response(6));
    const refresh = vi.fn().mockResolvedValue(undefined),
      onEvents = vi.fn().mockResolvedValue(undefined),
      wait = vi.fn().mockResolvedValue(undefined),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh,
      onEvents,
      wait,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    defined(sockets[0]).close();
    await vi.waitFor(() => {
      expect(sockets).toHaveLength(2);
    });
    expect(onEvents).toHaveBeenCalledWith(replay);
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(wait).toHaveBeenCalledWith(expect.any(Number), expect.any(AbortSignal));
    expect(defined(wait.mock.calls[0])[0]).toBeGreaterThan(0);
    expect(defined(wait.mock.calls[0])[0]).toBeLessThanOrEqual(500);
    defined(sockets[1]).message({ cursor: 6, store: 'local', kind: 'activity', id: '02', slug: 'HS2-TWO' });
    await Promise.resolve();
    expect(onEvents).toHaveBeenCalledTimes(1);
    stop();
  });

  it('starts a fresh handshake when a closed socket catch-up reports session loss (HS2-KENQ4F)', async () => {
    const catchup = deferred<undefined>();
    const lost = new Error(PROJECT_SESSION_LOST_MESSAGE);
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(4))
      .mockImplementationOnce(() => catchup.promise.then(() => Promise.reject(lost)))
      .mockResolvedValue(response(4));
    const refresh = vi.fn().mockResolvedValue(undefined),
      onError = vi.fn(),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh,
      onError,
      wait: vi.fn().mockResolvedValue(undefined),
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });
    try {
      await vi.waitFor(() => {
        expect(pollEvents).toHaveBeenCalledTimes(2);
      });
      defined(sockets[0]).close();
      catchup.resolve(undefined);
      await vi.waitFor(() => {
        expect(sockets).toHaveLength(2);
      });
      expect(pollEvents.mock.calls.slice(0, 3).map(([cursor]) => cursor)).toEqual([undefined, 4, undefined]);
      expect(onError).toHaveBeenCalledExactlyOnceWith(lost);
      expect(refresh).toHaveBeenCalledTimes(1);
    } finally {
      catchup.resolve(undefined);
      stop();
    }
  });

  it('falls back and backs off when an older socket sends a non-replayable event', async () => {
    const waiting = deferred<undefined>(),
      pollEvents = vi
        .fn()
        .mockResolvedValueOnce(response(9))
        .mockResolvedValueOnce(response(9))
        .mockResolvedValueOnce(response(9));
    const refresh = vi.fn().mockResolvedValue(undefined),
      onError = vi.fn(),
      wait = vi.fn<(milliseconds: number, signal: AbortSignal) => Promise<undefined>>(() => waiting.promise),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh,
      onError,
      wait,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    defined(sockets[0]).message({ store: 'local', kind: 'updated', id: '01', slug: 'HS2-ONE' });
    await vi.waitFor(() => {
      expect(wait).toHaveBeenCalledWith(expect.any(Number), expect.any(AbortSignal));
    });
    expect(defined(wait.mock.calls[0])[0]).toBeGreaterThan(0);
    expect(defined(wait.mock.calls[0])[0]).toBeLessThanOrEqual(500);
    expect(onError.mock.calls.some(([reason]) => String(reason).includes('not replayable'))).toBe(true);
    expect(refresh).not.toHaveBeenCalled();
    stop();
    waiting.resolve(undefined);
  });

  it('keeps replay long-polls short after a healthy quiet socket drops, but backs off a flapping one (HS2-CNWHW3)', async () => {
    // Replay poll timeouts across five reconnects of a project that never receives an event.
    const replayTimeouts = async (stable: boolean) => {
      const timeouts: number[] = [],
        done = deferred<undefined>();
      let clock = 0,
        stop = () => {};
      const pollEvents = vi.fn((since?: number, _signal?: AbortSignal, timeoutMs?: number) => {
        // The handshake has no cursor and the post-open catch-up waits 0 ms; the rest are replays.
        if (since !== undefined && timeoutMs !== 0) timeouts.push(timeoutMs ?? -1);
        if (timeouts.length === 5) {
          stop();
          done.resolve(undefined);
        }
        return Promise.resolve(response(3));
      });
      stop = startProjectChangeStream({
        client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
        refresh: vi.fn().mockResolvedValue(undefined),
        wait: vi.fn().mockResolvedValue(undefined),
        now: () => clock,
        retryMs: 500,
        maxRetryMs: 30_000,
        openWebSocket: () => {
          const socket = new FakeSocket();
          queueMicrotask(() => {
            socket.open();
            // Let the catch-up poll finish, then the server drops the socket.
            setTimeout(() => {
              clock += stable ? 60_000 : 100;
              socket.close();
            }, 0);
          });
          return socket as unknown as WebSocket;
        },
      });
      await done.promise;
      return timeouts;
    };
    // A socket that served for a minute each time: every replay is a short 500 ms poll, so a
    // server restart cannot leave every open project holding a 30 s request.
    expect(await replayTimeouts(true)).toEqual([500, 500, 500, 500, 500]);
    // One that drops within 100 ms keeps the exponential backoff (no tight reconnect loop).
    expect(await replayTimeouts(false)).toEqual([500, 1_000, 2_000, 4_000, 8_000]);
  });

  it('caps repeated upgrade retry delays while long-poll remains available', async () => {
    const delays: number[] = [],
      done = deferred<undefined>(),
      pollEvents = vi.fn().mockResolvedValue(response(0));
    let stop = () => {};
    const wait = vi.fn(async (milliseconds: number) => {
      delays.push(milliseconds);
      if (delays.length === 4) {
        stop();
        done.resolve(undefined);
      }
    });
    stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh: vi.fn().mockResolvedValue(undefined),
      wait,
      retryMs: 500,
      maxRetryMs: 2_000,
      openWebSocket: () => {
        const socket = new FakeSocket();
        queueMicrotask(() => {
          socket.fail();
        });
        return socket as unknown as WebSocket;
      },
    });
    await done.promise;
    expect(delays).toHaveLength(4);
    expect(delays[0]).toBeLessThanOrEqual(500);
    expect(delays[1]).toBeLessThanOrEqual(1_000);
    expect(delays[2]).toBeLessThanOrEqual(2_000);
    expect(delays[3]).toBeLessThanOrEqual(2_000);
    expect(Math.max(...delays)).toBeLessThanOrEqual(2_000);
  });

  // HS2-BX4MCH: without a WebSocket, an event that arrives after an early-returning replay
  // page used to wait out the rest of the retry window (up to `maxRetryMs`) undelivered.
  const event = (cursor: number, kind: ChangeEventKind) => ({
    cursor,
    store: 'local',
    kind,
    id: '01',
    slug: 'HS2-ONE',
  });
  const failingSocket = (sockets: FakeSocket[]) => () => {
    const socket = new FakeSocket();
    sockets.push(socket);
    queueMicrotask(() => {
      socket.fail();
    });
    return socket as unknown as WebSocket;
  };

  it('keeps long-polling through the retry window after a fallback page delivers events', async () => {
    const halted = { cursor: 5, events: [event(5, 'terminal_halted')], overflow: false },
      cleared = { cursor: 6, events: [event(6, 'terminal_halted')], overflow: false },
      waiting = deferred<undefined>(),
      pollEvents = vi
        .fn()
        .mockResolvedValueOnce(response(4))
        .mockResolvedValueOnce(halted)
        .mockResolvedValueOnce(cleared)
        .mockResolvedValueOnce(response(6));
    const onEvents = vi.fn().mockResolvedValue(undefined),
      wait = vi.fn(() => waiting.promise),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh: vi.fn().mockResolvedValue(undefined),
      onEvents,
      wait,
      retryMs: 5_000,
      openWebSocket: failingSocket(sockets),
      // A fixed clock: the first fallback poll's timeout is the remaining window, which a wall-clock
      // millisecond under load made 4999 (HS2-WXJWYP).
      now: () => 2_000_000,
    });
    await vi.waitFor(() => {
      expect(wait).toHaveBeenCalledTimes(1);
    });
    // Both event pages were delivered by consecutive long polls, before any sleep.
    expect(onEvents.mock.calls.map(([page]) => page as PollResponse)).toEqual([halted, cleared]);
    expect(pollEvents).toHaveBeenCalledTimes(4);
    const timeouts = pollEvents.mock.calls.slice(1).map((call) => call[2] as number);
    expect(pollEvents.mock.calls.slice(1).map((call) => call[0] as number)).toEqual([4, 5, 6]);
    expect(timeouts[0]).toBe(5_000);
    for (const [index, timeout] of timeouts.entries()) {
      expect(timeout).toBeGreaterThan(0);
      if (index > 0) expect(timeout).toBeLessThanOrEqual(defined(timeouts[index - 1]));
    }
    // Only the empty page ends the window early, and it still sleeps out the remainder.
    expect((wait.mock.calls[0] as unknown[])[0]).toBeGreaterThan(0);
    expect(sockets).toHaveLength(1);
    stop();
    waiting.resolve(undefined);
  });

  it('ends the fallback window on time even while every page carries events', async () => {
    let now = 1_000_000;
    const clock = vi.spyOn(Date, 'now').mockImplementation(() => now),
      sockets: FakeSocket[] = [],
      timeouts: number[] = [];
    let cursor = 0,
      stop = () => {};
    const pollEvents = vi.fn((since: number | undefined, _signal?: AbortSignal, timeoutMs?: number) => {
      if (since === undefined) return Promise.resolve(response(0));
      timeouts.push(timeoutMs ?? -1);
      now += 300;
      cursor += 1;
      if (sockets.length === 2) stop();
      return Promise.resolve({ cursor, events: [event(cursor, 'activity')], overflow: false });
    });
    const wait = vi.fn().mockResolvedValue(undefined);
    try {
      stop = startProjectChangeStream({
        client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
        refresh: vi.fn().mockResolvedValue(undefined),
        wait,
        retryMs: 500,
        openWebSocket: failingSocket(sockets),
      });
      await vi.waitFor(() => {
        expect(sockets).toHaveLength(2);
      });
      // A 500 ms window holds two 300 ms polls, then retries the upgrade with no extra sleep.
      expect(timeouts.slice(0, 2)).toEqual([500, 200]);
      expect(wait).not.toHaveBeenCalled();
    } finally {
      stop();
      clock.mockRestore();
    }
  });
});

describe('project change resync (HS2-NKCXW4)', () => {
  it('resyncs on the first handshake, after an outage, and on overflow — never per failure', async () => {
    const pending = deferred<PollResponse>();
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(1))
      .mockResolvedValueOnce(response(2, 'permission_asked'))
      .mockRejectedValueOnce(Object.assign(new Error('401'), { status: 401 }))
      .mockRejectedValueOnce(Object.assign(new Error('401'), { status: 401 }))
      .mockResolvedValueOnce(response(5))
      .mockResolvedValueOnce(response(9, undefined, true))
      .mockReturnValueOnce(pending.promise);
    const onResync = vi.fn().mockResolvedValue(undefined),
      onEvents = vi.fn().mockResolvedValue(undefined),
      wait = vi.fn().mockResolvedValue(undefined);
    const stop = startProjectChangeStream({
      client: { pollEvents },
      refresh: vi.fn().mockResolvedValue(undefined),
      onEvents,
      onResync,
      wait,
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(7);
    });
    expect(onResync.mock.calls.map((call) => call[0])).toEqual(['initial', 'reconnect', 'overflow']);
    // An ordinary replayed event is delivered, not turned into a resync.
    expect(onEvents).toHaveBeenCalledWith(response(2, 'permission_asked'));
    // Consecutive auth failures back off instead of looping.
    expect(wait.mock.calls.map((call) => call[0])).toEqual([500, 1_000]);
    stop();
    pending.resolve(response(9));
  });

  it('keeps streaming when a resync handler fails, and stops resyncing after stop', async () => {
    const pending = deferred<PollResponse>();
    const pollEvents = vi.fn().mockResolvedValueOnce(response(1)).mockReturnValueOnce(pending.promise);
    const onError = vi.fn(),
      onResync = vi.fn().mockRejectedValue(new Error('permissions offline'));
    const stop = startProjectChangeStream({
      client: { pollEvents },
      refresh: vi.fn().mockResolvedValue(undefined),
      onResync,
      onError,
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    expect(onError).toHaveBeenCalledWith(new Error('permissions offline'));
    stop();
    pending.resolve(response(2, undefined, true));
    await new Promise((resolve) => setTimeout(resolve, 5));
    expect(onResync).toHaveBeenCalledTimes(1);
  });

  it('resyncs a WebSocket stream on its handshake and on a fresh handshake after a lost replay', async () => {
    const pollEvents = vi
      .fn()
      .mockResolvedValueOnce(response(4))
      .mockResolvedValueOnce(response(4))
      .mockRejectedValueOnce(new Error('server restarting'))
      .mockResolvedValueOnce(response(1))
      .mockResolvedValue(response(1));
    const onResync = vi.fn().mockResolvedValue(undefined),
      wait = vi.fn().mockResolvedValue(undefined),
      sockets: FakeSocket[] = [];
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh: vi.fn().mockResolvedValue(undefined),
      onResync,
      wait,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    expect(onResync.mock.calls.map((call) => call[0])).toEqual(['initial']);
    // An idle open socket does not resync or poll again.
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(pollEvents).toHaveBeenCalledTimes(2);
    defined(sockets[0]).close();
    await vi.waitFor(() => {
      expect(onResync.mock.calls.map((call) => call[0])).toEqual(['initial', 'reconnect']);
    });
    stop();
  });
});

describe('waking a backed-off change stream (HS2-ZTAJ1R)', () => {
  /** A wait that only ends when its signal aborts or the test releases it, recording each delay. */
  function heldWaits() {
    const delays: number[] = [],
      releases: Array<() => void> = [];
    const wait = (milliseconds: number, signal: AbortSignal) =>
      new Promise<void>((resolve) => {
        delays.push(milliseconds);
        if (signal.aborted) {
          resolve();
          return;
        }
        signal.addEventListener('abort', () => {
          resolve();
        });
        releases.push(resolve);
      });
    return { delays, releases, wait };
  }

  it('retries a polling outage at once and restarts its backoff, then backs off again', async () => {
    const wake = createProjectChangeWake(),
      { delays, releases, wait } = heldWaits(),
      pollEvents = vi.fn().mockRejectedValue(new Error('remote down')),
      onError = vi.fn();
    const stop = startProjectChangeStream({
      client: { pollEvents },
      refresh: vi.fn().mockResolvedValue(undefined),
      wait,
      wake,
      onError,
    });
    await vi.waitFor(() => {
      expect(delays).toEqual([500]);
    });
    releases.shift()!();
    await vi.waitFor(() => {
      expect(delays).toEqual([500, 1_000]);
    });
    releases.shift()!();
    await vi.waitFor(() => {
      expect(delays).toEqual([500, 1_000, 2_000]);
    });
    expect(pollEvents).toHaveBeenCalledTimes(3);
    // A tab click: the 2 s sleep ends now, one attempt runs, and the next sleep starts over.
    wake.wake();
    await vi.waitFor(() => {
      expect(delays).toEqual([500, 1_000, 2_000, 500]);
    });
    expect(pollEvents).toHaveBeenCalledTimes(4);
    // Repeated wakes each make exactly one attempt.
    wake.wake();
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(5);
    });
    stop();
    wake.wake();
    await Promise.resolve();
    expect(pollEvents).toHaveBeenCalledTimes(5);
  });

  it('ends a WebSocket replay window on a wake without dropping the cursor', async () => {
    const wake = createProjectChangeWake(),
      sockets: FakeSocket[] = [],
      onError = vi.fn(),
      since: Array<number | undefined> = [];
    const pollEvents = vi.fn((cursor: number | undefined, signal?: AbortSignal, timeoutMs?: number) => {
      since.push(cursor);
      // The handshake and the subscribe-race catch-up answer at once; a replay long-poll holds.
      if (cursor === undefined || timeoutMs === 0) return Promise.resolve(response(7));
      return new Promise<PollResponse>((_resolve, reject) => {
        signal?.addEventListener('abort', () => {
          reject(new DOMException('aborted', 'AbortError'));
        });
      });
    });
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh: vi.fn().mockResolvedValue(undefined),
      wake,
      onError,
      retryMs: 500,
      maxRetryMs: 30_000,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.fail();
        });
        return socket as unknown as WebSocket;
      },
    });
    await vi.waitFor(() => {
      expect(since).toEqual([undefined, 7]);
    });
    expect(sockets).toHaveLength(1);
    const errorsBefore = onError.mock.calls.length;
    wake.wake();
    // The held replay ends without an outage: no fresh handshake, and the socket is retried now.
    await vi.waitFor(() => {
      expect(sockets).toHaveLength(2);
    });
    expect(since.filter((cursor) => cursor === undefined)).toHaveLength(1);
    expect(onError.mock.calls.slice(errorsBefore).some(([reason]) => reason instanceof DOMException)).toBe(false);
    stop();
  });

  it('does nothing for a live socket: no extra request or socket', async () => {
    const wake = createProjectChangeWake(),
      sockets: FakeSocket[] = [];
    const pollEvents = vi.fn().mockResolvedValue(response(3));
    const stop = startProjectChangeStream({
      client: { pollEvents, changeWebSocketUrl: () => 'ws://localhost/project/ws/sync' },
      refresh: vi.fn().mockResolvedValue(undefined),
      wake,
      openWebSocket: () => {
        const socket = new FakeSocket();
        sockets.push(socket);
        queueMicrotask(() => {
          socket.open();
        });
        return socket as unknown as WebSocket;
      },
    });
    await vi.waitFor(() => {
      expect(pollEvents).toHaveBeenCalledTimes(2);
    });
    wake.wake();
    wake.wake();
    // Let any wake-driven attempt start: two macrotask turns, no fixed delay.
    for (let turn = 0; turn < 2; turn++) await new Promise((resolve) => setTimeout(resolve, 0));
    expect(pollEvents).toHaveBeenCalledTimes(2);
    expect(sockets).toHaveLength(1);
    stop();
  });
});
