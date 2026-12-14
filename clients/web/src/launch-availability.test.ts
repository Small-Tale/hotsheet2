import { describe, expect, it } from 'vitest';

import type { ChangeEvent } from './api';
import type { LaunchAvailability } from './continue-offer';
import { createLaunchAvailability } from './launch-availability';

const NOW = 1_800_000_000_000;
const event = (kind: string) => ({ kind, id: 'codex' }) as ChangeEvent;
const limited = (until: number): LaunchAvailability => ({
  providers: [
    { tool: 'codex', state: 'limited', until_ms: until },
    { tool: 'claude', state: 'available' },
  ],
});
const recovered: LaunchAvailability = {
  providers: [
    { tool: 'codex', state: 'available' },
    { tool: 'claude', state: 'available' },
  ],
};

function harness(answers: LaunchAvailability[], afterAnswers = () => Promise.resolve(recovered)) {
  let time = NOW;
  const reads: string[] = [];
  const timers: { run: () => void; ms: number }[] = [];
  const cleared: unknown[] = [];
  const resource = createLaunchAvailability(
    (projectId) => {
      reads.push(projectId);
      const answer = answers.shift();
      return answer ? Promise.resolve(answer) : afterAnswers();
    },
    {
      now: () => time,
      setTimer: (run, ms) => {
        const timer = { run, ms };
        timers.push(timer);
        return timer;
      },
      clearTimer: (handle) => {
        cleared.push(handle);
      },
    },
  );
  return {
    resource,
    reads,
    timers,
    cleared,
    advance: (ms: number) => {
      time += ms;
    },
  };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

describe('launch availability readings (HS2-NAR3Y0)', () => {
  it('reads a project once when it is first retained, and forgets it when released', async () => {
    const { resource, reads } = harness([limited(NOW + 60_000)]);
    resource.retain(['p1']);
    resource.retain(['p1']);
    await settle();
    expect(reads).toEqual(['p1']);
    expect(resource.reading('p1')).toEqual(limited(NOW + 60_000));
    resource.retain([]);
    expect(resource.reading('p1')).toBeUndefined();
    // Retained again: read again (empty, then refill).
    resource.retain(['p1']);
    await settle();
    expect(reads).toEqual(['p1', 'p1']);
    expect(resource.reading('p1')).toEqual(recovered);
  });

  it('rereads only on a tool_capacity event or a resync of a retained project', async () => {
    const { resource, reads } = harness([limited(NOW + 60_000), recovered]);
    expect(resource.applyEvents('p1', [event('tool_capacity')])).toBeUndefined();
    expect(resource.resync('p1')).toBeUndefined();
    resource.retain(['p1']);
    await settle();
    expect(resource.applyEvents('p1', [event('provider_usage')])).toBeUndefined();
    await resource.applyEvents('p1', [event('tool_capacity')]);
    expect(resource.reading('p1')).toEqual(recovered);
    await resource.resync('p1');
    expect(reads).toEqual(['p1', 'p1', 'p1']);
  });

  it('coalesces a request during a read into one more read', async () => {
    const { resource, reads } = harness([limited(NOW + 60_000), recovered]);
    resource.retain(['p1']);
    void resource.applyEvents('p1', [event('tool_capacity')]);
    void resource.applyEvents('p1', [event('tool_capacity')]);
    await settle();
    await settle();
    expect(reads).toEqual(['p1', 'p1']);
    expect(resource.reading('p1')).toEqual(recovered);
  });

  it('advances its clock with one local timer at the earliest reset, never a network read', async () => {
    const { resource, reads, timers, advance } = harness([limited(NOW + 60_000)]);
    const before = resource.clock.peek();
    resource.retain(['p1']);
    await settle();
    expect(timers.map((timer) => timer.ms)).toEqual([60_000]);
    advance(60_000);
    timers[0]?.run();
    expect(resource.clock.peek()).toBe(before + 60_000);
    // The reset passed: no further timer, and no extra read.
    expect(timers).toHaveLength(1);
    expect(reads).toEqual(['p1']);
  });

  it('clears its timer on dispose and ignores reads that settle afterwards', async () => {
    let markRefreshStarted = () => {};
    let deliverRefresh!: (value: LaunchAvailability) => void;
    const refreshStarted = new Promise<void>((done) => {
      markRefreshStarted = done;
    });
    const heldReply = new Promise<LaunchAvailability>((done) => {
      deliverRefresh = done;
    });
    const initial = limited(NOW + 60_000);
    const { resource, reads, timers, cleared } = harness([initial], () => {
      markRefreshStarted();
      return heldReply;
    });
    resource.retain(['p1']);
    const refresh = resource.resync('p1');
    expect(refresh).toBeDefined();
    await refreshStarted;
    expect(resource.reading('p1')).toEqual(initial);
    expect(timers.map((timer) => timer.ms)).toEqual([60_000]);
    resource.dispose();
    deliverRefresh(limited(NOW + 120_000));
    await refresh;
    expect(resource.reading('p1')).toBeUndefined();
    expect(cleared).toEqual([timers[0]]);
    expect(timers).toHaveLength(1);
    expect(reads).toEqual(['p1', 'p1']);
  });

  it('keeps the last reading when a read fails', async () => {
    let fail = false;
    const resource = createLaunchAvailability(
      () => (fail ? Promise.reject(new Error('offline')) : Promise.resolve(recovered)),
      { setTimer: () => undefined, clearTimer: () => undefined },
    );
    resource.retain(['p1']);
    await settle();
    fail = true;
    await resource.resync('p1');
    expect(resource.reading('p1')).toEqual(recovered);
  });
});
