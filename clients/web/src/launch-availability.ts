import { signal } from 'kerfjs';

import type { ChangeEvent } from './api';
import { type LaunchAvailability, nextResetMs, TOOL_CAPACITY_EVENT } from './continue-offer';

/** Reads one project's saved provider order with each provider's capacity reading. */
export type LaunchAvailabilityReader = (projectId: string) => Promise<LaunchAvailability>;

export interface LaunchAvailabilityOptions {
  now?: () => number;
  /** A one-shot local timer; injected by tests. */
  setTimer?: (run: () => void, ms: number) => unknown;
  clearTimer?: (handle: unknown) => void;
}

/**
 * HS2-NAR3Y0: the launch availability of the projects that show a blocked chat or a limit halt.
 * A project is read once when it starts needing it (`retain`), then only on a `tool_capacity`
 * change event or a stream resync, so nothing polls the network. A Limited reading ends at its
 * reset without an event, so one local timer for the earliest reset advances `clock`, and the
 * offer hides then. Reads of one project never overlap: a request during a read reruns once it
 * settles, and the newest answer wins.
 */
export function createLaunchAvailability(read: LaunchAvailabilityReader, options: LaunchAvailabilityOptions = {}) {
  const now = options.now ?? Date.now;
  const setTimer = options.setTimer ?? ((run: () => void, ms: number) => setTimeout(run, ms));
  const clearTimer =
    options.clearTimer ??
    ((handle: unknown) => {
      clearTimeout(handle as ReturnType<typeof setTimeout>);
    });
  const readings = signal<Readonly<Record<string, LaunchAvailability>>>({});
  /** The render time of the offer: advanced when a known reset passes. */
  const clock = signal(now());
  const inFlight = new Map<string, Promise<void>>();
  const again = new Set<string>();
  const known = new Set<string>();
  let timer: unknown;
  let generation = 0;

  function schedule() {
    if (timer !== undefined) clearTimer(timer);
    timer = undefined;
    const at = now();
    let earliest: number | undefined;
    for (const reading of Object.values(readings.peek())) {
      const reset = nextResetMs(reading, at);
      if (reset !== undefined) earliest = earliest === undefined ? reset : Math.min(earliest, reset);
    }
    if (earliest === undefined) return;
    timer = setTimer(
      () => {
        timer = undefined;
        clock.value = now();
        schedule();
      },
      Math.max(0, earliest - at),
    );
  }

  function refresh(projectId: string): Promise<void> {
    const pending = inFlight.get(projectId);
    if (pending) {
      again.add(projectId);
      return pending;
    }
    const epoch = generation;
    const operation = (async () => {
      do {
        again.delete(projectId);
        try {
          const reading = await read(projectId);
          if (epoch !== generation || !known.has(projectId)) return;
          readings.value = { ...readings.peek(), [projectId]: reading };
          clock.value = now();
          schedule();
        } catch {
          // A failed read keeps the last reading; the next change event or resync reads again.
        }
      } while (again.has(projectId) && epoch === generation && known.has(projectId));
    })().finally(() => {
      inFlight.delete(projectId);
    });
    inFlight.set(projectId, operation);
    return operation;
  }

  function forget(projectId: string) {
    known.delete(projectId);
    again.delete(projectId);
    if (!(projectId in readings.peek())) return;
    readings.value = Object.fromEntries(Object.entries(readings.peek()).filter(([id]) => id !== projectId));
    schedule();
  }

  return {
    readings,
    clock,
    /** The project's reading, if it has been read. */
    reading(projectId: string): LaunchAvailability | undefined {
      return readings.value[projectId];
    },
    /** Read exactly the projects that need an offer: each new one once, and forget the rest. */
    retain(projectIds: readonly string[]) {
      const wanted = new Set(projectIds);
      for (const id of Array.from(known)) if (!wanted.has(id)) forget(id);
      for (const id of wanted)
        if (!known.has(id)) {
          known.add(id);
          void refresh(id);
        }
    },
    /** Reread a retained project when its stream carries a `tool_capacity` event. */
    applyEvents(projectId: string, events: readonly ChangeEvent[]): Promise<void> | undefined {
      if (!known.has(projectId) || !events.some((event) => event.kind === TOOL_CAPACITY_EVENT)) return;
      return refresh(projectId);
    },
    /** Reread a retained project after a stream outage or overflow may have dropped events. */
    resync(projectId: string): Promise<void> | undefined {
      return known.has(projectId) ? refresh(projectId) : undefined;
    },
    dispose() {
      generation++;
      known.clear();
      again.clear();
      if (timer !== undefined) clearTimer(timer);
      timer = undefined;
      readings.value = {};
    },
  };
}
export type LaunchAvailabilityResource = ReturnType<typeof createLaunchAvailability>;
