import { describe, expect, it, vi } from 'vitest';

import {
  type OrchestrationRunEventsChannel,
  parsePushedRunEvent,
  startOrchestrationRunEventsFeed,
} from './orchestration-run-events-feed';
import type { RealtimeSubscriber } from './realtime-channel';
import { ORCHESTRATION_RUN_EVENTS_TOPIC } from './realtime-protocol';

const RUN = '01ARZ3NDEKTSV4RRFFQ69G5FR1';
const OTHER = '01ARZ3NDEKTSV4RRFFQ69G5FR2';

/** A channel whose advertised topics, events, heads and resets the test drives. */
function fakeChannel() {
  const subscribers = new Map<string, RealtimeSubscriber>();
  const listeners = new Set<() => void>();
  let available: boolean | undefined;
  let seq = 0;
  const channel: OrchestrationRunEventsChannel = {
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
  const subscriber = () => subscribers.get(ORCHESTRATION_RUN_EVENTS_TOPIC);
  return {
    channel,
    advertise(next: boolean) {
      available = next;
      for (const listener of [...listeners]) listener();
    },
    event(after: number, cursor: number, run: string) {
      subscriber()?.onEvent?.({
        seq: ++seq,
        topic: ORCHESTRATION_RUN_EVENTS_TOPIC,
        data: { after, cursor, event: { seq: cursor, run_id: run, kind: 'lease' } },
      });
    },
    malformed(data: unknown) {
      subscriber()?.onEvent?.({ seq: ++seq, topic: ORCHESTRATION_RUN_EVENTS_TOPIC, data });
    },
    head(data: unknown) {
      subscriber()?.onLatest?.({ topic: ORCHESTRATION_RUN_EVENTS_TOPIC, version: ++seq, data });
    },
    reset() {
      subscriber()?.onReset?.();
    },
    following: () => subscribers.has(ORCHESTRATION_RUN_EVENTS_TOPIC),
    watching: () => listeners.size,
  };
}

type Page = Record<string, unknown>;
const page = (cursor: number, entries = 0, more = false): Page => ({
  entries: Array.from({ length: entries }, (_, index) => ({ seq: cursor - entries + index + 1, run_id: RUN })),
  cursor,
  gap: false,
  more,
});

/** A client whose long-poll and catch-up reads are answered in order; an exhausted queue holds the read open. */
function queuedClient(after: Array<Page | Error>, since: Array<Page | Error> = []) {
  const asked: Array<string | undefined> = [];
  const caught: number[] = [];
  const answer = (queue: Array<Page | Error>) => {
    const next = queue.shift();
    if (!next) return new Promise<Page>(() => undefined);
    return next instanceof Error ? Promise.reject(next) : Promise.resolve(next);
  };
  const client = {
    orchestrationRunEventsAfter: vi.fn((_checkout: string, _run: string, cursor: string | undefined) => {
      asked.push(cursor);
      return answer(after);
    }),
    orchestrationRunEventsSince: vi.fn((_checkout: string, _run: string, cursor: number) => {
      caught.push(cursor);
      return answer(since);
    }),
  };
  return { client, asked, caught };
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const noDelay = () => Promise.resolve();

function start(client: ReturnType<typeof queuedClient>['client'], channel?: OrchestrationRunEventsChannel) {
  const onEvents = vi.fn();
  const stop = startOrchestrationRunEventsFeed({
    client,
    checkout: 'launch-0123456789ab',
    run: RUN,
    ...(channel ? { channel } : {}),
    onEvents,
    delay: noDelay,
  });
  return { onEvents, stop };
}

describe('pushed run events (HS2-MV2YGD)', () => {
  it('reads the cursors and the run or plan step an event concerns', () => {
    expect(parsePushedRunEvent({ after: 1, cursor: 2, event: { run_id: RUN, step_id: 'step-1' } })).toEqual({
      after: 1,
      cursor: 2,
      subjects: [RUN, 'step-1'],
    });
    expect(parsePushedRunEvent({ after: 2, cursor: 2, event: {} })).toBeUndefined();
    expect(parsePushedRunEvent({ after: -1, cursor: 2, event: {} })).toBeUndefined();
    expect(parsePushedRunEvent({ after: 1, cursor: 2 })).toBeUndefined();
    expect(parsePushedRunEvent('x')).toBeUndefined();
  });
});

describe('the orchestration run events feed (HS2-MV2YGD)', () => {
  it('follows the channel after one opening read, reporting each event of its run once and in order', async () => {
    const fake = fakeChannel();
    const { client, asked, caught } = queuedClient([page(4, 1)]);
    const { onEvents, stop } = start(client, fake.channel);
    await settle();
    // The opening read is the cursor the details were read at: nothing new yet.
    expect(onEvents).not.toHaveBeenCalled();
    fake.advertise(true);
    fake.head({ state: 'ready', cursor: 4 });
    fake.event(4, 5, RUN);
    fake.event(5, 6, OTHER);
    fake.event(6, 7, RUN);
    // A repeat after a reconnect is dropped.
    fake.event(6, 7, RUN);
    fake.head({ state: 'ready', cursor: 7 });
    await settle();
    expect(onEvents).toHaveBeenCalledTimes(2);
    // Only the opening read went over HTTP: no long poll, and no catch-up for a head it already knows.
    expect(asked).toEqual([undefined]);
    expect(caught).toEqual([]);
    stop();
    expect(fake.following()).toBe(false);
    expect(fake.watching()).toBe(0);
    fake.event(7, 8, RUN);
    expect(onEvents).toHaveBeenCalledTimes(2);
  });

  it('catches up from the route when the head or an event skips past what it knows, and after a reset', async () => {
    const fake = fakeChannel();
    const { client, asked, caught } = queuedClient(
      [page(4)],
      [page(6, 1), page(6), page(9, 2), page(12, 1, true), page(13, 1)],
    );
    const { onEvents } = start(client, fake.channel);
    await settle();
    fake.advertise(true);
    // An entry recorded between the details read and the subscription shows in the head.
    fake.head({ state: 'ready', cursor: 6 });
    await settle();
    expect(caught).toEqual([4]);
    expect(onEvents).toHaveBeenCalledTimes(1);
    // A reset re-reads from the known cursor; an empty answer reports nothing.
    fake.reset();
    await settle();
    expect(caught).toEqual([4, 6]);
    expect(onEvents).toHaveBeenCalledTimes(1);
    // An event past a gap reads the gap; then pages are followed until none remain.
    fake.event(8, 9, OTHER);
    await settle();
    expect(caught).toEqual([4, 6, 6]);
    expect(onEvents).toHaveBeenCalledTimes(2);
    fake.head({ state: 'ready', cursor: 13 });
    await settle();
    expect(caught).toEqual([4, 6, 6, 9, 12]);
    expect(onEvents).toHaveBeenCalledTimes(3);
    // The next contiguous event is live again.
    fake.event(13, 14, RUN);
    expect(onEvents).toHaveBeenCalledTimes(4);
    expect(asked).toEqual([undefined]);
  });

  it('waits for the opening read before acting on a signal that arrived first', async () => {
    const fake = fakeChannel();
    let open: (value: Page) => void = () => undefined;
    const client = {
      orchestrationRunEventsAfter: vi.fn(() => new Promise<Page>((resolve) => (open = resolve))),
      orchestrationRunEventsSince: vi.fn(() => Promise.resolve(page(6, 1))),
    };
    const onEvents = vi.fn();
    startOrchestrationRunEventsFeed({ client, checkout: 'c', run: RUN, channel: fake.channel, onEvents });
    fake.advertise(true);
    fake.event(4, 5, RUN);
    fake.head({ state: 'ready', cursor: 6 });
    expect(client.orchestrationRunEventsSince).not.toHaveBeenCalled();
    open(page(4));
    await settle();
    expect(client.orchestrationRunEventsSince).toHaveBeenCalledTimes(1);
    expect(client.orchestrationRunEventsSince).toHaveBeenCalledWith('c', RUN, 4, expect.any(AbortSignal));
    expect(onEvents).toHaveBeenCalledTimes(1);
  });

  it('keeps the long poll on a host without the topic, and when the host cannot read the journal', async () => {
    const fake = fakeChannel();
    const { client, asked } = queuedClient([page(4), page(4), page(5, 1)]);
    const { onEvents, stop } = start(client, fake.channel);
    await settle();
    fake.advertise(false);
    // The poll continues from the opening read's cursor; a new cursor is a new event.
    await vi.waitFor(() => {
      expect(asked).toEqual([undefined, '4', '4', '5']);
    });
    expect(onEvents).toHaveBeenCalledTimes(1);
    stop();

    const second = fakeChannel();
    const unavailable = queuedClient([page(2), page(3, 1)]);
    const feed = start(unavailable.client, second.channel);
    await settle();
    second.advertise(true);
    second.head({ state: 'unavailable' });
    await vi.waitFor(() => {
      expect(unavailable.asked).toEqual([undefined, '2', '3']);
    });
    expect(feed.onEvents).toHaveBeenCalledTimes(1);
    // A later ready head switches back to the channel and stops the poll.
    second.head({ state: 'ready', cursor: 3 });
    second.event(3, 4, RUN);
    expect(feed.onEvents).toHaveBeenCalledTimes(2);
    expect(unavailable.client.orchestrationRunEventsSince).not.toHaveBeenCalled();
    feed.stop();
  });

  it('falls back to the long poll when a catch-up read fails, and ignores a malformed event by catching up', async () => {
    const fake = fakeChannel();
    const { client, asked, caught } = queuedClient([page(4), page(4)], [new Error('offline'), page(5, 1)]);
    const { onEvents } = start(client, fake.channel);
    await settle();
    fake.advertise(true);
    fake.head({ state: 'ready', cursor: 5 });
    await settle();
    expect(caught).toEqual([4]);
    await vi.waitFor(() => {
      expect(asked).toEqual([undefined, '4', '4']);
    });
    fake.head({ state: 'ready', cursor: 5 });
    await settle();
    fake.malformed({ after: 'x' });
    await settle();
    expect(caught).toEqual([4, 4, 5]);
    expect(onEvents).toHaveBeenCalledTimes(1);
  });

  it('holds only the cursor long poll without a channel, its first answer being the details’ cursor', async () => {
    const { client, asked } = queuedClient([page(4), page(5, 1)]);
    const { onEvents, stop } = start(client);
    await vi.waitFor(() => {
      expect(asked).toEqual([undefined, '4', '5']);
    });
    expect(onEvents).toHaveBeenCalledTimes(1);
    stop();
  });
});
