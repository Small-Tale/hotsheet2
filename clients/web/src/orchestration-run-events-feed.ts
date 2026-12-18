import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { ORCHESTRATION_RUN_EVENTS_TOPIC } from './realtime-protocol';
import { startVersionedLongPoll } from './versioned-long-poll';

/** The run-events reads the feed uses (`GET /checkouts/{owner}/orchestration/run-events`). */
export interface OrchestrationRunEventsClient {
  /** The cursor long poll: no wait without a cursor, otherwise until an event of the run or the deadline. */
  orchestrationRunEventsAfter: (
    checkout: string,
    run: string,
    after: string | undefined,
    signal?: AbortSignal,
  ) => Promise<Record<string, unknown>>;
  /** The run's events after a cursor, answered at once. */
  orchestrationRunEventsSince: (
    checkout: string,
    run: string,
    after: number,
    signal?: AbortSignal,
  ) => Promise<Record<string, unknown>>;
}

export type OrchestrationRunEventsChannel = Pick<RealtimeChannel, 'subscribe' | 'topicAvailable' | 'onAvailableTopics'>;

/** One pushed journal entry: the cursor before it, its own cursor, and the run or plan step it concerns. */
export interface PushedRunEvent {
  after: number;
  cursor: number;
  subjects: readonly string[];
}

const cursorNumber = (value: unknown): number | undefined =>
  typeof value === 'number' && Number.isSafeInteger(value) && value >= 0 ? value : undefined;

/** A pushed `orchestration_run_events` event (docs/40 §40.13), or undefined when malformed. */
export function parsePushedRunEvent(data: unknown): PushedRunEvent | undefined {
  if (!isRecord(data) || !isRecord(data.event)) return undefined;
  const after = cursorNumber(data.after),
    cursor = cursorNumber(data.cursor);
  if (after === undefined || cursor === undefined || cursor <= after) return undefined;
  const subjects = [data.event.run_id, data.event.step_id].filter(
    (subject): subject is string => typeof subject === 'string',
  );
  return { after, cursor, subjects };
}

/** Catch-up reads one signal may take before it stops; each read returns up to a full page. */
const MAX_CATCH_UP_PAGES = 10;

/**
 * One selected run's new events (HS2-9XJEZC), reported through `onEvents` so the card's details are read
 * again. A host that advertises the checkout-bound `orchestration_run_events` topic on its `tickets`
 * channel pushes each journal entry as an ordered must-deliver event (HS2-MV2YGD, docs/40 §40.13), and the
 * channel resends what a reconnect missed. The topic's latest value is the journal head: a head past what
 * this feed knows, an event that skips past it, or a channel reset reads the run's events again from the
 * HTTP route, once. An older host, a remote route, or a host that cannot read the journal keeps the cursor
 * long poll. Stopping aborts the open read and ends the subscription.
 */
export function startOrchestrationRunEventsFeed(options: {
  client: OrchestrationRunEventsClient;
  checkout: string;
  run: string;
  channel?: OrchestrationRunEventsChannel;
  onEvents: () => void;
  delay?: (ms: number, signal: AbortSignal) => Promise<void>;
}): () => void {
  const { channel, client, checkout, run } = options;
  const stopped = new AbortController();
  const alive = () => !stopped.signal.aborted;
  /** The journal cursor through which this run's events are reflected. */
  let known: number | undefined;
  /** A channel signal arrived before the opening read: catch up once it lands. */
  let pending = false;
  let pollStop: (() => void) | undefined;
  let catching = false,
    again = false;

  const advance = (cursor: unknown) => {
    const next = cursorNumber(cursor);
    if (next !== undefined && (known === undefined || next > known)) known = next;
  };
  const notify = () => {
    if (alive()) options.onEvents();
  };
  const stopPoll = () => {
    pollStop?.();
    pollStop = undefined;
  };
  // The first answer without a known cursor is the cursor the details were read at; later ones are new events.
  const poll = () => {
    if (pollStop || !alive()) return;
    let baseline = known === undefined;
    pollStop = startVersionedLongPoll({
      read: async (after, signal) => {
        const page = await client.orchestrationRunEventsAfter(checkout, run, after, signal);
        const cursor = cursorNumber(page.cursor);
        return { version: cursor === undefined ? (after ?? '0') : String(cursor), cursor };
      },
      onValue: ({ cursor }) => {
        advance(cursor);
        if (baseline) baseline = false;
        else notify();
      },
      onError: () => undefined,
      ...(options.delay ? { delay: options.delay } : {}),
      ...(known === undefined ? {} : { initialVersion: String(known) }),
    });
  };

  if (!channel) {
    poll();
    return () => {
      stopped.abort();
      stopPoll();
    };
  }

  /** Read the run's events after the known cursor, at once; report them once. A failed read keeps trying
   * through the long poll until the channel's next ready head. */
  const catchUp = async () => {
    if (!alive()) return;
    if (known === undefined) {
      pending = true;
      return;
    }
    if (catching) {
      again = true;
      return;
    }
    catching = true;
    try {
      let found = false;
      for (let page = 0; page < MAX_CATCH_UP_PAGES && alive(); page++) {
        const read = await client.orchestrationRunEventsSince(checkout, run, known, stopped.signal);
        if (!alive()) return;
        if ((Array.isArray(read.entries) && read.entries.length > 0) || read.gap === true) found = true;
        advance(read.cursor);
        if (read.more !== true) break;
      }
      if (found) notify();
    } catch {
      if (alive()) poll();
    } finally {
      catching = false;
      if (again && alive()) {
        again = false;
        void catchUp();
      }
    }
  };

  void client.orchestrationRunEventsAfter(checkout, run, undefined, stopped.signal).then(
    (page) => {
      if (!alive()) return;
      if (known === undefined) known = cursorNumber(page.cursor) ?? 0;
      if (pending) {
        pending = false;
        void catchUp();
      }
    },
    () => {
      // The details read reports the failure; the long poll keeps trying.
      if (alive()) poll();
    },
  );
  const supported = () => channel.topicAvailable(ORCHESTRATION_RUN_EVENTS_TOPIC) === true;
  const unwatch = channel.onAvailableTopics(() => {
    if (channel.topicAvailable(ORCHESTRATION_RUN_EVENTS_TOPIC) === false) poll();
  });
  const unfollow = channel.subscribe(ORCHESTRATION_RUN_EVENTS_TOPIC, {
    onEvent({ data }) {
      if (!alive() || !supported()) return;
      const event = parsePushedRunEvent(data);
      if (!event || known === undefined) {
        void catchUp();
        return;
      }
      if (event.cursor <= known) return;
      if (event.after > known) {
        void catchUp();
        return;
      }
      known = event.cursor;
      if (event.subjects.includes(run)) notify();
    },
    onLatest({ data }) {
      if (!alive() || !supported()) return;
      const head = isRecord(data) && data.state === 'ready' ? cursorNumber(data.cursor) : undefined;
      if (head === undefined) {
        // The host cannot read the journal; the HTTP route says why and keeps trying.
        poll();
        return;
      }
      stopPoll();
      if (known === undefined || head > known) void catchUp();
    },
    onReset() {
      if (alive()) void catchUp();
    },
  });
  if (channel.topicAvailable(ORCHESTRATION_RUN_EVENTS_TOPIC) === false) poll();
  return () => {
    stopped.abort();
    stopPoll();
    unwatch();
    unfollow();
  };
}
