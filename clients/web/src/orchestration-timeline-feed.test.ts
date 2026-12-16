import { describe, expect, it, vi } from 'vitest';

import type { OrchestrationTimeline } from './orchestration-timeline';
import { type OrchestrationTimelineChannel, startOrchestrationTimelineFeed } from './orchestration-timeline-feed';
import type { RealtimeSubscriber } from './realtime-channel';
import { ORCHESTRATION_TIMELINE_TOPIC } from './realtime-protocol';
import { demoTimeline } from './ux-demo/orchestration-fixtures';

const versioned = (version: string): OrchestrationTimeline => ({ ...demoTimeline('running'), version });

/** A channel whose advertised topics and latest values the test drives. */
function fakeChannel() {
  const subscribers = new Map<string, RealtimeSubscriber>();
  const listeners = new Set<() => void>();
  let available: boolean | undefined;
  const channel: OrchestrationTimelineChannel = {
    subscribe: (topic, subscriber) => {
      subscribers.set(topic, subscriber);
      return () => subscribers.delete(topic);
    },
    topicAvailable: () => available,
    onAvailableTopics: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
  return {
    channel,
    advertise(next: boolean) {
      available = next;
      for (const listener of [...listeners]) listener();
    },
    latest(data: unknown) {
      subscribers
        .get(ORCHESTRATION_TIMELINE_TOPIC)
        ?.onLatest?.({ topic: ORCHESTRATION_TIMELINE_TOPIC, version: 1, data });
    },
    following: () => subscribers.has(ORCHESTRATION_TIMELINE_TOPIC),
    watching: () => listeners.size,
  };
}

/** A client whose reads are answered in order; an exhausted queue holds the read open. */
function queuedClient(answers: Array<OrchestrationTimeline | Error>) {
  const asked: Array<string | undefined> = [];
  const client = {
    orchestrationTimeline: vi.fn((_checkout: string, after?: string) => {
      asked.push(after);
      const next = answers.shift();
      if (!next) return new Promise<OrchestrationTimeline>(() => undefined);
      return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
    }),
  };
  return { client, asked };
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

describe('the orchestration timeline feed (HS2-MA5VQA)', () => {
  it('follows the advertised channel topic after one opening read, reporting each version once', async () => {
    const fake = fakeChannel();
    const { client, asked } = queuedClient([versioned('v1')]);
    const seen: string[] = [];
    const stop = startOrchestrationTimelineFeed({
      client,
      checkout: 'launch-0123456789ab',
      channel: fake.channel,
      onTimeline: (timeline) => seen.push(timeline.version),
      onError: vi.fn(),
    });
    await settle();
    expect(seen).toEqual(['v1']);
    fake.advertise(true);
    fake.latest({ state: 'ready', timeline: versioned('v1') });
    fake.latest({ state: 'ready', timeline: versioned('v2') });
    fake.latest({ state: 'ready', timeline: versioned('v2') });
    await settle();
    expect(seen).toEqual(['v1', 'v2']);
    // Only the opening read went over HTTP: no long poll while the channel delivers.
    expect(asked).toEqual([undefined]);
    stop();
    expect(fake.following()).toBe(false);
    expect(fake.watching()).toBe(0);
    fake.latest({ state: 'ready', timeline: versioned('v3') });
    expect(seen).toEqual(['v1', 'v2']);
  });

  it('uses the long poll, starting from the opening read, when the host does not offer the topic', async () => {
    const fake = fakeChannel();
    const { client, asked } = queuedClient([versioned('v1'), versioned('v2')]);
    const seen: string[] = [];
    const stop = startOrchestrationTimelineFeed({
      client,
      checkout: 'launch-0123456789ab',
      channel: fake.channel,
      onTimeline: (timeline) => seen.push(timeline.version),
      onError: vi.fn(),
      delay: () => Promise.resolve(),
    });
    fake.advertise(false);
    await settle();
    await settle();
    expect(seen).toEqual(['v1', 'v2']);
    // The opening read is the long poll's first read; the next ones pass the version.
    expect(asked).toEqual([undefined, 'v1', 'v2']);
    // A latest value from a channel that does not advertise the topic is ignored.
    fake.latest({ state: 'ready', timeline: versioned('forged') });
    expect(seen).toEqual(['v1', 'v2']);
    stop();
  });

  it('falls back to the long poll while the host cannot read the timeline, and returns to the channel', async () => {
    const fake = fakeChannel();
    const refused = Object.assign(new Error('plan unreadable'), { code: 'plan_unreadable' });
    const { client, asked } = queuedClient([versioned('v1'), refused]);
    const seen: string[] = [];
    const errors: unknown[] = [];
    const stop = startOrchestrationTimelineFeed({
      client,
      checkout: 'launch-0123456789ab',
      channel: fake.channel,
      onTimeline: (timeline) => seen.push(timeline.version),
      onError: (error) => errors.push(error),
      delay: () => new Promise<void>(() => undefined),
    });
    fake.advertise(true);
    await settle();
    fake.latest({ state: 'unavailable' });
    await settle();
    // The HTTP read reports why, with its code.
    expect(errors).toEqual([refused]);
    expect(asked).toEqual([undefined, 'v1']);
    fake.latest({ state: 'ready', timeline: versioned('v2') });
    expect(seen).toEqual(['v1', 'v2']);
    // A malformed snapshot is an error, and the long poll takes over again.
    fake.latest({ state: 'ready', timeline: { version: 7 } });
    expect(errors).toHaveLength(2);
    stop();
  });

  it('reads only over HTTP without a channel, and stopping aborts the open read', async () => {
    const { client } = queuedClient([]);
    const onTimeline = vi.fn();
    const stop = startOrchestrationTimelineFeed({
      client,
      checkout: 'launch-0123456789ab',
      onTimeline,
      onError: vi.fn(),
    });
    expect(client.orchestrationTimeline).toHaveBeenCalledTimes(1);
    const signal = client.orchestrationTimeline.mock.calls[0] as unknown[];
    stop();
    expect((signal[2] as AbortSignal).aborted).toBe(true);
    expect(onTimeline).not.toHaveBeenCalled();
  });
});
