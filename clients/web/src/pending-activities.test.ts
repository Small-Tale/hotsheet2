import { describe, expect, it } from 'vitest';

import {
  createActivityRouter,
  PENDING_ACTIVITY_LIMIT,
  PENDING_ACTIVITY_TTL_MS,
  PendingActivities,
} from './pending-activities';

describe('PendingActivities (HS2-SX3DDS)', () => {
  it('retries held items oldest first and keeps the declined ones', () => {
    const pending = new PendingActivities<string>();
    pending.hold('p', 'a', 0);
    pending.hold('p', 'b', 1);
    pending.hold('q', 'other', 1);
    const offered: string[] = [];
    pending.retry('p', 2, (item) => {
      offered.push(item);
      return item === 'a';
    });
    expect(offered).toEqual(['a', 'b']);
    expect(pending.size('p')).toBe(1);
    pending.retry('p', 3, () => true);
    expect(pending.size('p')).toBe(0);
    expect(pending.size('q')).toBe(1);
  });

  it('drops expired items and caps each project', () => {
    const pending = new PendingActivities<number>();
    pending.hold('p', 1, 0);
    const offered: number[] = [];
    pending.retry('p', PENDING_ACTIVITY_TTL_MS, (item) => offered.push(item) > 0);
    expect(offered).toEqual([]);
    expect(pending.size('p')).toBe(0);
    for (let item = 0; item < PENDING_ACTIVITY_LIMIT + 5; item += 1) pending.hold('p', item, 10);
    expect(pending.size('p')).toBe(PENDING_ACTIVITY_LIMIT);
    pending.retry('p', 11, (item) => offered.push(item) > 0);
    expect(offered[0]).toBe(5);
  });

  it('refills a project after its items were all delivered', () => {
    const pending = new PendingActivities<string>();
    pending.hold('p', 'a', 0);
    pending.retry('p', 1, () => true);
    expect(pending.size('p')).toBe(0);
    pending.hold('p', 'b', 2);
    expect(pending.size('p')).toBe(1);
  });

  /** A conversation list whose connections become known only when they are read. */
  function harness() {
    let now = 0;
    const known = new Set<string>(),
      delivered: string[] = [];
    const router = createActivityRouter<{ id: string; session: string }>(
      (projectId, activity) => {
        if (!known.has(`${projectId}:${activity.session}`)) return false;
        delivered.push(activity.id);
        return true;
      },
      () => now,
    );
    return {
      router,
      delivered,
      read: (projectId: string, session: string) => {
        known.add(`${projectId}:${session}`);
        router.connectionsRead(projectId);
      },
      advance: (ms: number) => (now += ms),
    };
  }

  it('routes an activity whether it arrives before or after its connection read', () => {
    // Connection read first: the activity routes at once.
    const first = harness();
    first.read('p', 's1');
    first.router.deliver('p', { id: 'a1', session: 's1' });
    expect(first.delivered).toEqual(['a1']);
    expect(first.router.held('p')).toBe(0);
    // Activity first, on another channel: it waits, then routes when the read names its session.
    const second = harness();
    second.router.deliver('p', { id: 'a1', session: 's1' });
    expect(second.delivered).toEqual([]);
    expect(second.router.held('p')).toBe(1);
    second.read('p', 'other');
    expect(second.router.held('p')).toBe(1);
    second.read('p', 's1');
    expect(second.delivered).toEqual(['a1']);
    expect(second.router.held('p')).toBe(0);
  });

  it('lets a held activity expire, and keeps projects apart', () => {
    const { router, delivered, read, advance } = harness();
    router.deliver('p', { id: 'old', session: 's' });
    router.deliver('q', { id: 'q1', session: 's' });
    advance(PENDING_ACTIVITY_TTL_MS);
    router.deliver('p', { id: 'new', session: 's' });
    read('p', 's');
    expect(delivered).toEqual(['new']);
    expect(router.held('q')).toBe(1);
  });
});
