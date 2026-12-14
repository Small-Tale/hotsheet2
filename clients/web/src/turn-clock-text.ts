/*
 * Running-turn time text without a whole-app render each second (HS2-AP0W1V). The HS2-XV1VCR turn
 * clock advances `clock`; text a component renders into a JSX hole binds to it as a Kerf value hole
 * (`live`), so each tick updates only those text nodes. A value a component accepts only as a plain
 * string (a Kerf UI `title` or `description`) is recorded with `fixed`; the tick re-renders the app
 * only when one of those, as the last render showed it, has changed.
 */

import { computed, type ReadonlySignal, signal } from 'kerfjs';

import { trackReactiveRead } from './track-reactive-read';

export interface TurnClockText {
  /** Start a render pass: forget the plain values the previous pass recorded. */
  beginRender(): void;
  /** A value hole that re-reads `read` at every clock tick and whenever a signal it reads changes. */
  live<T>(read: () => T): ReadonlySignal<T>;
  /** Read a plain value for this render, and remember it so a tick can tell when it went stale. */
  fixed<T>(read: () => T): T;
  /** Advance the clock. Returns whether a plain value from the last render changed, so the app must render. */
  advance(): boolean;
  /**
   * Whether a plain value from the last render changed, without advancing the clock (HS2-BWXC69):
   * a turn event that changed only bound text needs no app render.
   */
  stale(): boolean;
}

export function createTurnClockText(): TurnClockText {
  const clock = signal(0);
  let recorded: Array<() => boolean> = [];
  return {
    beginRender() {
      recorded = [];
    },
    live(read) {
      return computed(() => {
        trackReactiveRead(clock.value);
        return read();
      });
    },
    fixed(read) {
      const value = read();
      recorded.push(() => !Object.is(read(), value));
      return value;
    },
    advance() {
      clock.value += 1;
      return recorded.some((stale) => stale());
    },
    stale() {
      return recorded.some((stale) => stale());
    },
  };
}
