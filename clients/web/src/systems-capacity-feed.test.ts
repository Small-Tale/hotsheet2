import { describe, expect, it, vi } from 'vitest';

import type { OrchestrationCapacity } from './api';
import type { RealtimeSubscriber } from './realtime-channel';
import { SYSTEMS_CAPACITY_TOPIC } from './realtime-protocol';
import { createSystemsCapacityFeeds, type SystemsCapacityChannel } from './systems-capacity-feed';
import { defined } from './test-defined';
import { systemsDemoCapacity } from './ux-demo/systems-fixtures';

const snapshot = (version: string | undefined, free = 1000): OrchestrationCapacity => {
  const capacity = { ...systemsDemoCapacity('local'), memory: { free_mb: free, total_mb: 4000 } };
  if (version === undefined) delete capacity.version;
  else capacity.version = version;
  return capacity;
};

/** A scripted server: each read waits until the test answers it. */
function server() {
  const reads: {
    projectId: string;
    after: string | undefined;
    signal: AbortSignal;
    resolve: (value: OrchestrationCapacity) => void;
    reject: (reason: unknown) => void;
  }[] = [];
  const read = vi.fn(
    (projectId: string, after: string | undefined, signal: AbortSignal) =>
      new Promise<OrchestrationCapacity>((resolve, reject) => {
        reads.push({ projectId, after, signal, resolve, reject });
      }),
  );
  return { reads, read };
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

function source() {
  let offered: boolean | undefined;
  let subscription: RealtimeSubscriber | undefined;
  let observe: (() => void) | undefined;
  const stop = vi.fn();
  const channel: SystemsCapacityChannel = {
    topicAvailable: vi.fn(() => offered),
    onAvailableTopics(listener) {
      observe = listener;
      return () => {
        observe = undefined;
      };
    },
    subscribe(topic, follower) {
      expect(topic).toBe(SYSTEMS_CAPACITY_TOPIC);
      subscription = follower;
      return stop;
    },
  };
  return {
    channel,
    stop,
    supports(value: boolean) {
      offered = value;
      observe?.();
    },
    latest(data: unknown) {
      subscription?.onLatest?.({ data, topic: SYSTEMS_CAPACITY_TOPIC, version: 1 });
    },
  };
}

describe('HS2-DR0ZSQ Systems capacity streams', () => {
  it('uses advertised capacity after the one opening read and ignores a late response (HS2-5K3XFW)', async () => {
    const { reads, read } = server();
    const host = source();
    const feeds = createSystemsCapacityFeeds(read);
    feeds.sync([{ machineId: 'local', projectId: 'p1', channel: host.channel }]);
    expect(reads.map((item) => item.after)).toEqual([undefined]);
    host.latest({ state: 'ready', capacity: snapshot('before-negotiation') });
    expect(feeds.states.value.has('local')).toBe(false);
    host.supports(true);
    host.latest({ state: 'ready', capacity: snapshot('topic', 2500) });
    defined(reads[0]).resolve(snapshot('opening', 1200));
    await settle();
    expect(feeds.states.value.get('local')?.capacity?.version).toBe('topic');
    expect(reads).toHaveLength(1);
    feeds.stop();
    expect(host.stop).toHaveBeenCalledTimes(1);
    expect(reads[0]?.signal.aborted).toBe(true);
    host.latest({ state: 'ready', capacity: snapshot('after-hide') });
    expect(feeds.states.value.get('local')?.capacity?.version).toBe('topic');
  });

  it('reuses the opening read for an older host and recovers to the available topic (HS2-5K3XFW)', async () => {
    const { reads, read } = server();
    const host = source();
    const feeds = createSystemsCapacityFeeds(read);
    feeds.sync([{ machineId: 'local', projectId: 'p1', channel: host.channel }]);
    host.supports(false);
    expect(reads).toHaveLength(1);
    defined(reads[0]).resolve(snapshot('legacy'));
    await settle();
    expect(reads[1]?.after).toBe('legacy');
    host.supports(true);
    expect(reads[1]?.signal.aborted).toBe(true);
    host.latest({ state: 'ready', capacity: snapshot('topic') });
    defined(reads[1]).resolve(snapshot('late'));
    await settle();
    expect(feeds.states.value.get('local')?.capacity?.version).toBe('topic');

    host.latest({ state: 'unavailable' });
    expect(reads[2]?.after).toBe('topic');
    feeds.stop();
    expect(reads[2]?.signal.aborted).toBe(true);
  });

  it('discards inherited values across a same-ID host route replacement (HS2-5K3XFW)', async () => {
    const { reads, read } = server();
    const first = source(),
      replacement = source();
    const feeds = createSystemsCapacityFeeds(read);
    feeds.sync([{ machineId: 'remote', projectId: 'r1', channel: first.channel }]);
    first.supports(true);
    first.latest({ state: 'ready', capacity: snapshot('old') });
    feeds.sync([{ machineId: 'remote', projectId: 'r1', channel: replacement.channel }]);
    expect(first.stop).toHaveBeenCalledTimes(1);
    expect(reads[0]?.signal.aborted).toBe(true);
    expect(feeds.states.value.has('remote')).toBe(false);
    first.latest({ state: 'ready', capacity: snapshot('stale') });
    replacement.supports(true);
    replacement.latest({ state: 'ready', capacity: snapshot('new') });
    expect(feeds.states.value.get('remote')?.capacity?.version).toBe('new');
    expect(reads).toHaveLength(2);
    feeds.stop();
  });
  it('long-polls each machine with the version it last saw and reports each new snapshot once', async () => {
    const { reads, read } = server();
    let clock = 0;
    const delay = vi.fn(() => Promise.resolve());
    const feeds = createSystemsCapacityFeeds(read, { delay, now: () => clock });
    feeds.sync([{ machineId: 'local', projectId: 'p1' }]);
    await settle();
    expect(reads.map((item) => [item.projectId, item.after])).toEqual([['p1', undefined]]);
    defined(reads[0]).resolve(snapshot('v1'));
    await settle();
    expect(feeds.states.value.get('local')?.capacity?.version).toBe('v1');
    expect(reads[1]?.after).toBe('v1');
    // The server held the read past the floor and answered unchanged: no new report, no backoff.
    clock += 8000;
    const before = feeds.states.value;
    defined(reads[1]).resolve(snapshot('v1'));
    await settle();
    expect(feeds.states.value).toBe(before);
    expect(delay).not.toHaveBeenCalled();
    expect(reads[2]?.after).toBe('v1');
    defined(reads[2]).resolve(snapshot('v2', 500));
    await settle();
    expect(feeds.states.value.get('local')?.capacity?.memory.free_mb).toBe(500);
    feeds.stop();
    expect(reads[3]?.signal.aborted).toBe(true);
    expect(feeds.running()).toEqual([]);
  });

  it('keeps the last snapshot with the error on a failure, backs off, then recovers', async () => {
    const { reads, read } = server();
    const waits: number[] = [];
    const feeds = createSystemsCapacityFeeds(read, {
      delay: (ms) => {
        waits.push(ms);
        return Promise.resolve();
      },
      now: () => 0,
    });
    feeds.sync([{ machineId: 'local', projectId: 'p1' }]);
    await settle();
    defined(reads[0]).resolve(snapshot('v1'));
    await settle();
    defined(reads[1]).reject(new TypeError('Failed to fetch'));
    await settle();
    expect(feeds.states.value.get('local')).toEqual({
      capacity: snapshot('v1'),
      error: 'The Hot Sheet server could not be reached.',
    });
    expect(waits).toEqual([1000]);
    // After a failure the stream forgets its version and reads at once again.
    expect(reads[2]?.after).toBeUndefined();
    defined(reads[2]).resolve(snapshot('v1'));
    await settle();
    expect(feeds.states.value.get('local')).toEqual({ capacity: snapshot('v1') });
    feeds.stop();
  });

  it('starts new machines, restarts one whose project changed, and stops the rest', async () => {
    const { reads, read } = server();
    const feeds = createSystemsCapacityFeeds(read, { delay: () => Promise.resolve(), now: () => 0 });
    feeds.sync([
      { machineId: 'local', projectId: 'p1' },
      { machineId: 'remote:a', projectId: 'r1' },
    ]);
    await settle();
    expect(reads.map((item) => item.projectId)).toEqual(['p1', 'r1']);
    // Repeating the same set changes nothing.
    feeds.sync([
      { machineId: 'local', projectId: 'p1' },
      { machineId: 'remote:a', projectId: 'r1' },
    ]);
    await settle();
    expect(reads).toHaveLength(2);
    feeds.sync([{ machineId: 'remote:a', projectId: 'r2' }]);
    await settle();
    expect(reads[0]?.signal.aborted).toBe(true);
    expect(reads[1]?.signal.aborted).toBe(true);
    expect(reads[2]?.projectId).toBe('r2');
    expect(feeds.running()).toEqual(['remote:a']);
    // A late answer from the stopped stream is ignored.
    defined(reads[1]).resolve(snapshot('old'));
    await settle();
    expect(feeds.states.value.has('remote:a')).toBe(false);
    defined(reads[2]).resolve(snapshot('new'));
    await settle();
    expect(feeds.states.value.get('remote:a')?.capacity?.version).toBe('new');
    // Empty, then refilled: the machine reads again from the start, its last reading kept meanwhile.
    feeds.sync([]);
    expect(feeds.states.value.get('remote:a')?.capacity?.version).toBe('new');
    feeds.sync([{ machineId: 'remote:a', projectId: 'r2' }]);
    await settle();
    expect(reads.at(-1)?.after).toBeUndefined();
    feeds.forget('remote:a');
    feeds.forget('remote:a');
    expect(feeds.states.value.has('remote:a')).toBe(false);
    feeds.stop();
  });

  it('backs off on an older host that sends no version instead of reading in a tight loop', async () => {
    const { reads, read } = server();
    const waits: number[] = [];
    const feeds = createSystemsCapacityFeeds(read, {
      delay: (ms) => {
        waits.push(ms);
        return Promise.resolve();
      },
      now: () => 0,
    });
    feeds.sync([{ machineId: 'local', projectId: 'p1' }]);
    await settle();
    defined(reads[0]).resolve(snapshot(undefined));
    await settle();
    expect(feeds.states.value.get('local')?.capacity).toBeDefined();
    expect(reads[1]?.after).toBeUndefined();
    defined(reads[1]).resolve(snapshot(undefined));
    await settle();
    defined(reads[2]).resolve(snapshot(undefined));
    await settle();
    expect(waits).toEqual([1000, 2000]);
    feeds.stop();
  });
});
