import { signal } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import { createChannelHostCpuFeed, HOST_CPU_TOPIC, type HostChannel } from './host-channel-feed';
import type { HostCpuFeed, HostCpuFeedState, HostCpuFrame } from './host-cpu-feed';
import type { RealtimeStatus, RealtimeSubscriber } from './realtime-channel';

const frame = (seq: number, busy = 10): HostCpuFrame => ({
  seq,
  status: 'live',
  sampled_at: '2026-12-09T00:00:00Z',
  busy_percent: busy,
  core_percent: [busy],
  interval_ms: 2000,
});

function fakeChannel(initial: RealtimeStatus = 'idle') {
  const subscribers = new Map<string, Set<RealtimeSubscriber>>(),
    listeners = new Set<(status: RealtimeStatus) => void>();
  const channel = {
    status: initial,
    subscribe: vi.fn((topic: string, subscriber: RealtimeSubscriber) => {
      const set = subscribers.get(topic) ?? new Set();
      subscribers.set(topic, set.add(subscriber));
      return () => {
        set.delete(subscriber);
      };
    }),
    onStatus: (listener: (status: RealtimeStatus) => void) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  } satisfies HostChannel;
  return {
    channel,
    followers: (topic = HOST_CPU_TOPIC) => subscribers.get(topic)?.size ?? 0,
    latest(data: unknown, version = 1) {
      for (const subscriber of subscribers.get(HOST_CPU_TOPIC) ?? [])
        subscriber.onLatest?.({ topic: HOST_CPU_TOPIC, version, data });
    },
    setStatus(status: RealtimeStatus) {
      channel.status = status;
      for (const listener of [...listeners]) listener(status);
    },
  };
}

function fakePollFeed() {
  const state = signal<HostCpuFeedState>({});
  let running = false;
  const feed: HostCpuFeed = {
    state,
    start: vi.fn(() => {
      running = true;
    }),
    stop: vi.fn(() => {
      running = false;
    }),
    running: () => running,
  };
  return feed;
}

describe('createChannelHostCpuFeed (HS2-5K3XFW)', () => {
  it('follows host_cpu only while started and keeps the last frame across stop and start', () => {
    const host = fakeChannel(),
      fallback = vi.fn(fakePollFeed),
      feed = createChannelHostCpuFeed(() => host.channel, fallback);
    expect(host.followers()).toBe(0);
    feed.start();
    feed.start();
    expect(host.followers()).toBe(1);
    expect(feed.running()).toBe(true);
    host.latest(frame(1, 20));
    expect(feed.state.value.frame?.busy_percent).toBe(20);
    // A restarted server numbers frames from 1 again: the newest value still wins.
    host.latest(frame(7, 30), 2);
    host.latest(frame(1, 40), 3);
    expect(feed.state.value.frame?.busy_percent).toBe(40);
    feed.stop();
    expect(host.followers()).toBe(0);
    expect(feed.running()).toBe(false);
    expect(feed.state.value.frame?.busy_percent).toBe(40);
    feed.start();
    expect(host.followers()).toBe(1);
    expect(fallback).not.toHaveBeenCalled();
  });

  it('reports a malformed frame as an error and keeps the previous frame', () => {
    const host = fakeChannel(),
      feed = createChannelHostCpuFeed(() => host.channel, fakePollFeed);
    feed.start();
    host.latest(frame(1, 20));
    host.latest({ seq: 'two' });
    expect(feed.state.value.frame?.busy_percent).toBe(20);
    expect(feed.state.value.error).toBeTruthy();
    host.latest(frame(2, 25));
    expect(feed.state.value).toEqual({ frame: frame(2, 25) });
  });

  it('falls back to the long poll when the server speaks another protocol, before or after starting', () => {
    const later = fakeChannel(),
      poll = fakePollFeed(),
      feed = createChannelHostCpuFeed(
        () => later.channel,
        () => poll,
      );
    feed.start();
    later.setStatus('incompatible');
    expect(later.followers()).toBe(0);
    expect(poll.start).toHaveBeenCalledOnce();
    expect(feed.running()).toBe(true);
    poll.state.value = { frame: frame(3, 55) };
    expect(feed.state.value.frame?.busy_percent).toBe(55);
    feed.stop();
    expect(poll.stop).toHaveBeenCalledOnce();
    expect(feed.running()).toBe(false);
    // Polling's state no longer flows into the stopped feed.
    poll.state.value = { frame: frame(4, 66) };
    expect(feed.state.value.frame?.busy_percent).toBe(55);

    const already = fakeChannel('incompatible'),
      poll2 = fakePollFeed(),
      feed2 = createChannelHostCpuFeed(
        () => already.channel,
        () => poll2,
      );
    feed2.start();
    expect(already.channel.subscribe).not.toHaveBeenCalled();
    expect(poll2.start).toHaveBeenCalledOnce();
  });
});
