import { describe, expect, it } from 'vitest';

import { createPendingTicketReader, type PendingTicketReader } from './ticket-reader-pending';

function harness() {
  const published: (PendingTicketReader | undefined)[] = [];
  let next = 0;
  const timers = new Map<number, () => void>();
  const controller = createPendingTicketReader({
    publish: (pending) => published.push(pending),
    schedule: (callback) => {
      timers.set(++next, callback);
      return next;
    },
    unschedule: (handle) => timers.delete(handle as number),
  });
  const elapse = () => {
    const due = [...timers.values()];
    timers.clear();
    for (const callback of due) callback();
  };
  return { controller, published, timers, elapse };
}

describe('pending ticket reader (HS2-5P2WK0)', () => {
  it('shows a load still pending after the delay, then removes it when the reader opens', () => {
    const { controller, published, elapse } = harness();
    const token = controller.begin('HS2-ONE', 'Hot Sheet');
    expect(published).toEqual([]);
    elapse();
    expect(published).toEqual([{ token, slug: 'HS2-ONE', projectName: 'Hot Sheet' }]);
    expect(controller.isCurrent(token)).toBe(true);
    controller.finish(token);
    expect(published.at(-1)).toBeUndefined();
    expect(published).toHaveLength(2);
  });

  it('never shows a load that finishes within the delay', () => {
    const { controller, published, timers, elapse } = harness();
    const token = controller.begin('HS2-FAST');
    controller.finish(token);
    expect(timers.size).toBe(0);
    elapse();
    expect(published).toEqual([]);
    expect(controller.isCurrent(token)).toBe(true);
  });

  it('drops a cancelled open so its late result is not current, shown or not', () => {
    const { controller, published, elapse } = harness();
    const hidden = controller.begin('HS2-HIDDEN');
    controller.cancel();
    expect(controller.isCurrent(hidden)).toBe(false);
    expect(published).toEqual([]);
    const shown = controller.begin('HS2-SHOWN');
    elapse();
    controller.cancel();
    expect(controller.isCurrent(shown)).toBe(false);
    expect(published).toEqual([{ token: shown, slug: 'HS2-SHOWN' }, undefined]);
    controller.finish(shown);
    expect(published).toHaveLength(2);
  });

  it('lets a newer open replace an older one, whose finish then changes nothing', () => {
    const { controller, published, elapse } = harness();
    const first = controller.begin('HS2-FIRST');
    elapse();
    const second = controller.begin('HS2-SECOND');
    expect(published).toEqual([{ token: first, slug: 'HS2-FIRST' }, undefined]);
    controller.finish(first);
    expect(controller.isCurrent(first)).toBe(false);
    elapse();
    expect(published.at(-1)).toEqual({ token: second, slug: 'HS2-SECOND' });
    controller.finish(second);
    expect(published.at(-1)).toBeUndefined();
    // Empty, then refilled: a later open starts over.
    const third = controller.begin('HS2-THIRD');
    elapse();
    expect(published.at(-1)).toEqual({ token: third, slug: 'HS2-THIRD' });
  });
});
