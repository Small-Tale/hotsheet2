import { describe, expect, it, vi } from 'vitest';

import { browserClampGuardHost, TicketScrollClampGuard, wireTicketScrollClampGuard } from './ticket-scroll-clamp';

describe('ticket scroll clamp wiring (HS2-0267SC)', () => {
  it('feeds owner scroll events and input to the guard, and stops on dispose', () => {
    const root = document.createElement('div'),
      list = document.createElement('section'),
      other = document.createElement('div');
    list.dataset.ticketScrollOwner = 'workspace';
    root.append(list, other);
    document.body.append(root);
    const guard = new TicketScrollClampGuard<HTMLElement>({ frame: () => undefined, watch: () => () => undefined }),
      scrolled = vi.spyOn(guard, 'scrolled'),
      input = vi.spyOn(guard, 'input'),
      dispose = wireTicketScrollClampGuard(root, guard);
    list.dispatchEvent(new Event('scroll'));
    other.dispatchEvent(new Event('scroll'));
    expect(scrolled.mock.calls).toEqual([[list]]);
    for (const type of ['wheel', 'touchstart', 'keydown', 'pointerdown'])
      other.dispatchEvent(new Event(type, { bubbles: true }));
    expect(input).toHaveBeenCalledTimes(4);
    dispose();
    list.dispatchEvent(new Event('scroll'));
    other.dispatchEvent(new Event('wheel', { bubbles: true }));
    expect([scrolled.mock.calls.length, input.mock.calls.length]).toEqual([1, 4]);
    root.remove();
  });

  it('observes clamped owners and their direct content, and schedules frames', () => {
    const observed: Element[] = [],
      disconnect = vi.fn(),
      frame = vi.fn();
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe(target: Element) {
          observed.push(target);
        }
        disconnect = disconnect;
      },
    );
    vi.stubGlobal('requestAnimationFrame', frame);
    try {
      const list = document.createElement('section'),
        rows = document.createElement('div');
      list.append(rows);
      const host = browserClampGuardHost(),
        stop = host.watch([list], () => undefined);
      expect(observed).toEqual([list, rows]);
      stop();
      expect(disconnect).toHaveBeenCalledTimes(1);
      const callback = () => undefined;
      host.frame(callback);
      expect(frame).toHaveBeenCalledWith(callback);
      vi.stubGlobal('ResizeObserver', undefined);
      expect(() => {
        host.watch([list], () => undefined)();
      }).not.toThrow();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
