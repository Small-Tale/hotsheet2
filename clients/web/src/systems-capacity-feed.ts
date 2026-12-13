import { signal } from 'kerfjs';

import type { SystemsMachineCapacity } from './api';
import { describeRequestFailure } from './bounded-backoff';
import { isRecord } from './json-value';
import type { RealtimeChannel } from './realtime-channel';
import { SYSTEMS_CAPACITY_TOPIC } from './realtime-protocol';
import { parseSystemsMachineCapacity } from './server-response-parsers';
import { startVersionedLongPoll } from './versioned-long-poll';

/** What the Systems screen last read from one machine's capacity stream. */
export interface SystemsCapacityState {
  capacity?: SystemsMachineCapacity;
  /** The last read failed; the last snapshot (if any) stays and may be out of date. */
  error?: string;
}

/** The read one stream makes: the hosted capacity snapshot through a project's path. */
export type SystemsCapacityRead = (
  projectId: string,
  after: string | undefined,
  signal: AbortSignal,
) => Promise<SystemsMachineCapacity>;

export type SystemsCapacityChannel = Pick<RealtimeChannel, 'subscribe' | 'topicAvailable' | 'onAvailableTopics'>;

/** One machine the Systems screen should be reading, through which open project. */
export interface SystemsCapacityTarget {
  machineId: string;
  projectId: string;
  channel?: SystemsCapacityChannel;
}

/** An older host sends no version; its answers never change one, so its stream backs off. */
const UNVERSIONED = 'unversioned';

/**
 * One owned capacity stream per visible machine. A project whose host explicitly supports
 * the checkout-bound topic receives latest values (HS2-5K3XFW). Tabless and older hosts use
 * the existing versioned long poll. A single opening read retains the sign-in recheck.
 */
export function createSystemsCapacityFeeds(
  read: SystemsCapacityRead,
  options: { delay?: (ms: number, signal: AbortSignal) => Promise<void>; now?: () => number } = {},
) {
  const states = signal<ReadonlyMap<string, SystemsCapacityState>>(new Map());
  const running = new Map<string, { target: SystemsCapacityTarget; stop: () => void }>();
  const lastOwners = new Map<string, SystemsCapacityTarget>();

  function update(machineId: string, change: (state: SystemsCapacityState) => SystemsCapacityState) {
    const next = new Map(states.peek());
    next.set(machineId, change(next.get(machineId) ?? {}));
    states.value = next;
  }

  function sameOwner(a: SystemsCapacityTarget | undefined, b: SystemsCapacityTarget): boolean {
    return a?.projectId === b.projectId && a.channel === b.channel;
  }

  function start(target: SystemsCapacityTarget) {
    const { machineId, projectId, channel } = target;
    if (!sameOwner(lastOwners.get(machineId), target)) forget(machineId);
    lastOwners.set(machineId, target);

    const opening = new AbortController();
    let firstRead: Promise<SystemsMachineCapacity> | undefined;
    let pollStop: (() => void) | undefined;
    let receivedTopic = false;
    const alive = () => !opening.signal.aborted;
    const publish = (capacity: SystemsMachineCapacity) => {
      if (!alive()) return;
      const previous = states.peek().get(machineId);
      if (previous?.capacity !== capacity || previous.error) update(machineId, () => ({ capacity }));
    };
    const stopPoll = () => {
      pollStop?.();
      pollStop = undefined;
    };
    const poll = () => {
      if (pollStop || !alive()) return;
      const priorVersion = receivedTopic ? states.peek().get(machineId)?.capacity?.version : undefined;
      pollStop = startVersionedLongPoll({
        read: async (after, abort) => {
          const existing = firstRead;
          firstRead = undefined;
          const capacity = await (existing ?? read(projectId, after === UNVERSIONED ? undefined : after, abort));
          return { capacity, version: capacity.version ?? UNVERSIONED };
        },
        onValue: ({ capacity }) => {
          publish(capacity);
        },
        onError: (reason) => {
          if (alive()) update(machineId, (state) => ({ ...state, error: describeRequestFailure(reason) }));
        },
        ...(options.delay ? { delay: options.delay } : {}),
        ...(options.now ? { now: options.now } : {}),
        ...(priorVersion === undefined ? {} : { initialVersion: priorVersion }),
      });
    };
    if (channel) {
      // If negotiation chooses HTTP, this is also the old stream's first read.
      firstRead = read(projectId, undefined, opening.signal);
      void firstRead.then(
        (capacity) => {
          if (!receivedTopic && !pollStop) publish(capacity);
        },
        (reason: unknown) => {
          if (alive() && !receivedTopic && !pollStop)
            update(machineId, (state) => ({ ...state, error: describeRequestFailure(reason) }));
        },
      );
    }

    const availability = () => {
      const supported = channel?.topicAvailable(SYSTEMS_CAPACITY_TOPIC);
      if (supported === true) stopPoll();
      else if (supported === false || !channel) poll();
    };
    const unwatch = channel?.onAvailableTopics(availability);
    const unfollow = channel?.subscribe(SYSTEMS_CAPACITY_TOPIC, {
      onLatest({ data }) {
        if (!alive() || !channel.topicAvailable(SYSTEMS_CAPACITY_TOPIC)) return;
        if (!isRecord(data) || data.state !== 'ready') {
          poll();
          return;
        }
        try {
          const capacity = parseSystemsMachineCapacity(data.capacity);
          receivedTopic = true;
          firstRead = undefined;
          stopPoll();
          publish(capacity);
        } catch {
          poll();
        }
      },
    });
    running.set(machineId, {
      target,
      stop() {
        opening.abort();
        stopPoll();
        unwatch?.();
        unfollow?.();
      },
    });
    availability();
  }

  /** Read exactly these machines: start the new ones, restart one whose project changed, stop the rest. */
  function sync(targets: readonly SystemsCapacityTarget[]) {
    const wanted = new Map(targets.map((target) => [target.machineId, target]));
    for (const [machineId, stream] of running) {
      const target = wanted.get(machineId);
      if (target && sameOwner(stream.target, target)) continue;
      stream.stop();
      running.delete(machineId);
    }
    for (const target of wanted.values()) if (!running.has(target.machineId)) start(target);
  }

  /** Stop every stream and abort its open read. */
  function stop() {
    sync([]);
  }

  /** Forget a machine's readings (it was unpaired or its last tab closed). */
  function forget(machineId: string) {
    lastOwners.delete(machineId);
    if (!states.peek().has(machineId)) return;
    const next = new Map(states.peek());
    next.delete(machineId);
    states.value = next;
  }

  return { states, sync, stop, forget, running: () => [...running.keys()] };
}

export type SystemsCapacityFeeds = ReturnType<typeof createSystemsCapacityFeeds>;
