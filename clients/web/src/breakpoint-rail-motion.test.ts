import { describe, expect, it } from 'vitest';

import { createBreakpointRailMotion } from './breakpoint-rail-motion';

function frames() {
  let queue: Array<() => void> = [];
  return {
    request: (callback: () => void) => {
      queue.push(callback);
    },
    /** Run one animation frame: only the callbacks queued before it started. */
    tick() {
      const due = queue;
      queue = [];
      for (const callback of due) callback();
    },
    get pending() {
      return queue.length;
    },
  };
}

describe('breakpoint rail motion (HS2-WKFVZ7, HS2-HA9RRG)', () => {
  it('slides by default and stays instant from begin until two frames after settle', () => {
    const frame = frames();
    const rails = createBreakpointRailMotion(frame.request);
    expect(rails.motion.value).toBe('slide');
    rails.begin();
    expect(rails.motion.value).toBe('none');
    // The crossing's restore frame has not run yet: nothing schedules the return.
    frame.tick();
    expect(rails.motion.value).toBe('none');
    rails.settle();
    frame.tick();
    expect(rails.motion.value).toBe('none');
    frame.tick();
    expect(rails.motion.value).toBe('slide');
    expect(frame.pending).toBe(0);
  });

  it('keeps motion off when another crossing begins before the previous one settles', () => {
    const frame = frames();
    const rails = createBreakpointRailMotion(frame.request);
    rails.begin();
    rails.settle();
    frame.tick();
    // Narrow again before the wide crossing's second frame.
    rails.begin();
    frame.tick();
    expect(rails.motion.value).toBe('none');
    rails.settle();
    frame.tick();
    frame.tick();
    expect(rails.motion.value).toBe('slide');
  });

  it('settles once per crossing when settle repeats, and an empty-then-refill cycle starts clean', () => {
    const frame = frames();
    const rails = createBreakpointRailMotion(frame.request);
    rails.begin();
    rails.settle();
    rails.settle();
    frame.tick();
    frame.tick();
    expect(rails.motion.value).toBe('slide');
    rails.begin();
    expect(rails.motion.value).toBe('none');
    rails.settle();
    frame.tick();
    frame.tick();
    expect(rails.motion.value).toBe('slide');
  });

  it('settle without a crossing leaves the slide in place', () => {
    const frame = frames();
    const rails = createBreakpointRailMotion(frame.request);
    rails.settle();
    frame.tick();
    frame.tick();
    expect(rails.motion.value).toBe('slide');
  });
});
