import { describe, expect, it, vi } from 'vitest';

import { followTargetLines, type TargetLinesChannel } from './orchestration-target-lines-feed';
import type { OrchestrationTargetLines } from './orchestration-timeline';
import { findTimelineItem } from './orchestration-timeline-board';
import type { RealtimeSubscriber } from './realtime-channel';
import { ORCHESTRATION_TARGET_LINES_TOPIC } from './realtime-protocol';
import { defined } from './test-defined';
import { demoTimeline } from './ux-demo/orchestration-fixtures';

const item = findTimelineItem(demoTimeline('running'), 'step-6')!.item;
const lines = (version: string, state = item.state): OrchestrationTargetLines => ({
  version,
  orchestrated: true,
  lines: [{ owner_checkout_id: 'launch', owner_label: 'Launch', proposed: false, item: { ...item, state } }],
});
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A scripted server: each read waits until the test answers it. */
function server() {
  const reads: Array<{
    after: string | undefined;
    signal: AbortSignal;
    settled: boolean;
    resolve: (value: OrchestrationTargetLines) => void;
    reject: (reason: Error) => void;
  }> = [];
  const read = (after: string | undefined, signal: AbortSignal) =>
    new Promise<OrchestrationTargetLines>((resolve, reject) => {
      const entry = {
        after,
        signal,
        settled: false,
        resolve: (value: OrchestrationTargetLines) => {
          entry.settled = true;
          resolve(value);
        },
        reject: (reason: Error) => {
          entry.settled = true;
          reject(reason);
        },
      };
      reads.push(entry);
    });
  return { reads, read, open: () => reads.filter((entry) => !entry.signal.aborted && !entry.settled) };
}

/** A tickets channel double: the test decides what the handshake advertises and what arrives. */
function channel(topic = ORCHESTRATION_TARGET_LINES_TOPIC) {
  let offered: boolean | undefined;
  let subscriber: RealtimeSubscriber | undefined;
  let observe: (() => void) | undefined;
  const unsubscribe = vi.fn();
  const fake: TargetLinesChannel = {
    topicAvailable: (asked) => (asked === topic ? offered : undefined),
    onAvailableTopics(listener) {
      observe = listener;
      return () => {
        observe = undefined;
      };
    },
    subscribe(asked, follower) {
      expect(asked).toBe(topic);
      subscriber = follower;
      return unsubscribe;
    },
  };
  let version = 0;
  return {
    fake,
    unsubscribe,
    watching: () => observe !== undefined,
    offer(value: boolean | undefined) {
      offered = value;
      observe?.();
    },
    latest(data: unknown) {
      version += 1;
      subscriber?.onLatest?.({ topic, version, data });
    },
  };
}

describe('following one server’s target lines (HS2-PYP3P1)', () => {
  it('follows the advertised topic with no long poll and reports each version once', async () => {
    const { reads, read } = server();
    const host = channel();
    const seen: string[] = [];
    const stop = followTargetLines({
      read,
      channel: host.fake,
      topic: ORCHESTRATION_TARGET_LINES_TOPIC,
      initialVersion: 'v1',
      onValue: (value) => seen.push(value.version),
    });
    // Before the handshake nothing is read: the opening read already answered.
    expect(reads).toEqual([]);
    host.offer(true);
    // The first push repeats the opening version; it is not reported again.
    host.latest({ state: 'ready', lines: lines('v1') });
    host.latest({ state: 'ready', lines: lines('v2', 'running') });
    host.latest({ state: 'ready', lines: lines('v2', 'running') });
    host.latest({ state: 'ready', lines: { ...lines('v3'), lines: [] } });
    host.latest({ state: 'ready', lines: lines('v4') });
    await settle();
    expect(seen).toEqual(['v2', 'v3', 'v4']);
    expect(reads).toEqual([]);
    stop();
    expect(host.unsubscribe).toHaveBeenCalledTimes(1);
    expect(host.watching()).toBe(false);
    host.latest({ state: 'ready', lines: lines('v5') });
    expect(seen).toEqual(['v2', 'v3', 'v4']);
  });

  it('long polls from the known version when the host does not advertise the topic', async () => {
    const { reads, read, open } = server();
    const host = channel();
    const seen: string[] = [];
    const stop = followTargetLines({
      read,
      channel: host.fake,
      topic: ORCHESTRATION_TARGET_LINES_TOPIC,
      initialVersion: 'v1',
      onValue: (value) => seen.push(value.version),
    });
    host.offer(false);
    expect(reads.map((entry) => entry.after)).toEqual(['v1']);
    // A value for a topic the host never offered is ignored.
    host.latest({ state: 'ready', lines: lines('v9') });
    defined(reads[0]).resolve(lines('v2'));
    await settle();
    expect(seen).toEqual(['v2']);
    expect(reads.map((entry) => entry.after)).toEqual(['v1', 'v2']);
    stop();
    expect(open()).toEqual([]);
  });

  it('moves from the long poll to the channel and back, keeping its version both ways', async () => {
    const { reads, read, open } = server();
    const host = channel();
    const seen: string[] = [];
    const stop = followTargetLines({
      read,
      channel: host.fake,
      topic: ORCHESTRATION_TARGET_LINES_TOPIC,
      initialVersion: 'v1',
      onValue: (value) => seen.push(value.version),
    });
    // A polled reconnect cannot reach the channel first: the long poll runs.
    host.offer(false);
    defined(reads[0]).resolve(lines('v2'));
    await settle();
    // The host now advertises the topic; the poll keeps running until the channel delivers.
    host.offer(true);
    expect(open().map((entry) => entry.after)).toEqual(['v2']);
    host.latest({ state: 'ready', lines: lines('v2') });
    expect(open()).toEqual([]);
    host.latest({ state: 'ready', lines: lines('v3') });
    // The host cannot read the lines: the HTTP read takes over from the last version and says why.
    host.latest({ state: 'unavailable' });
    expect(open().map((entry) => entry.after)).toEqual(['v3']);
    // A malformed push also falls back; the poll already running is kept.
    host.latest({ state: 'ready', lines: { version: 'bad' } });
    expect(open()).toHaveLength(1);
    defined(open()[0]).resolve(lines('v4'));
    await settle();
    host.latest({ state: 'ready', lines: lines('v4') });
    expect(open()).toEqual([]);
    expect(seen).toEqual(['v2', 'v3', 'v4']);
    stop();
  });

  it('long polls with no channel, keeping the last lines through a failure', async () => {
    const { reads, read, open } = server();
    const seen: string[] = [];
    const delays: number[] = [];
    const stop = followTargetLines({
      read,
      initialVersion: 'v1',
      onValue: (value) => seen.push(value.version),
      delay: (ms) => {
        delays.push(ms);
        return Promise.resolve();
      },
    });
    defined(reads[0]).reject(new Error('offline'));
    await settle();
    await settle();
    // After a failure the read starts again without a cursor, after the bounded backoff.
    expect(delays).toEqual([1_000]);
    expect(reads.map((entry) => entry.after)).toEqual(['v1', undefined]);
    // The same version again is not reported; the next change is.
    defined(reads[1]).resolve(lines('v1'));
    await settle();
    expect(seen).toEqual([]);
    defined(reads[2]).resolve(lines('v2'));
    await settle();
    expect(seen).toEqual(['v2']);
    stop();
    expect(open()).toEqual([]);
  });
});
