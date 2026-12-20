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
  createProjectChangeConsumer,
} from './project-change-poll';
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

describe('project change classification', () => {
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
});

// The channels feed this consumer (docs/40 §40.16); the legacy transport's own tests left with it (HS2-AD0BXV).
describe('project change consumer', () => {
  it('does nothing once its feed has stopped', async () => {
    const controller = new AbortController();
    const refresh = vi.fn().mockResolvedValue(undefined);
    const onEvents = vi.fn().mockResolvedValue(undefined);
    const sink = createProjectChangeConsumer({ refresh, onEvents }, controller.signal);
    controller.abort();
    await sink.deliver(response(1, 'changed'), true);
    expect(onEvents).not.toHaveBeenCalled();
    expect(refresh).not.toHaveBeenCalled();
  });

  it('delivers non-ticket events without forcing a project refresh', async () => {
    const refresh = vi.fn().mockResolvedValue(undefined);
    const onEvents = vi.fn().mockResolvedValue(undefined);
    const sink = createProjectChangeConsumer({ refresh, onEvents }, new AbortController().signal);
    await sink.deliver(response(2), false);
    expect(onEvents).not.toHaveBeenCalled();
    await sink.deliver(response(3, 'live_state'), false);
    expect(onEvents).toHaveBeenCalledWith(response(3, 'live_state'));
    expect(refresh).not.toHaveBeenCalled();
  });

  it('holds an authoritative refresh behind an in-flight local projection', async () => {
    const projection = deferred<undefined>();
    const refresh = vi.fn().mockResolvedValue(undefined);
    const beforeRefresh = vi.fn(() => projection.promise);
    const sink = createProjectChangeConsumer({ refresh, beforeRefresh }, new AbortController().signal);
    const delivered = sink.deliver(response(9, 'created'), false);
    await vi.waitFor(() => {
      expect(beforeRefresh).toHaveBeenCalledTimes(1);
    });
    expect(refresh).not.toHaveBeenCalled();
    projection.resolve(undefined);
    await delivered;
    expect(refresh).toHaveBeenCalledTimes(1);
  });

  it('rechecks an invalidation after the local mutation barrier settles', async () => {
    const projection = deferred<undefined>();
    let locallyAcknowledged = false;
    const refresh = vi.fn().mockResolvedValue(undefined);
    const sink = createProjectChangeConsumer(
      { refresh, beforeRefresh: () => projection.promise, shouldRefresh: () => !locallyAcknowledged },
      new AbortController().signal,
    );
    const delivered = sink.deliver(response(9, 'updated'), false);
    locallyAcknowledged = true;
    projection.resolve(undefined);
    await delivered;
    expect(refresh).not.toHaveBeenCalled();
  });

  it('resyncs an overflow before applying it, and a forced page refreshes without ticket events', async () => {
    const calls: string[] = [];
    const sink = createProjectChangeConsumer(
      {
        refresh: () => {
          calls.push('refresh');
          return Promise.resolve();
        },
        onResync: (reason, cursor) => {
          calls.push(`resync:${reason}:${cursor}`);
        },
        filterEvents: (page) => {
          if (page.overflow) throw new Error('an overflow page is never narrowed');
          return page;
        },
      },
      new AbortController().signal,
    );
    await sink.deliver(response(4, undefined, true), true);
    expect(calls).toEqual(['resync:overflow:4', 'refresh']);
    await sink.deliver(response(5), true);
    expect(calls).toEqual(['resync:overflow:4', 'refresh', 'refresh']);
  });

  it('reports a failed handler or refresh and keeps the next page flowing', async () => {
    const onError = vi.fn();
    const refresh = vi.fn().mockRejectedValueOnce(new Error('read failed')).mockResolvedValue(undefined);
    const onEvents = vi.fn().mockRejectedValueOnce(new Error('handler failed')).mockResolvedValue(undefined);
    const onResync = vi.fn(() => {
      throw new Error('resync failed');
    });
    const sink = createProjectChangeConsumer({ refresh, onEvents, onError, onResync }, new AbortController().signal);
    await sink.deliver(response(6, 'updated', true), false);
    await sink.deliver(response(7, 'updated'), false);
    expect(onError.mock.calls.map(([reason]) => (reason as Error).message)).toEqual([
      'resync failed',
      'handler failed',
      'read failed',
    ]);
    expect(refresh).toHaveBeenCalledTimes(2);
  });
});
