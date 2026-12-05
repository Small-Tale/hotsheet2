import { describe, expect, it } from 'vitest';

import {
  createPhoneNavigationHistory,
  type PhoneHistoryHost,
  phoneNavigationState,
  phoneNavigationStateDepth,
} from './phone-navigation-history';

/** A session history whose traversals land asynchronously, as a browser's do. */
function fakeHistory(initial: unknown = null) {
  const entries: unknown[] = [initial];
  let index = 0;
  const traversals: number[] = [];
  const host: PhoneHistoryHost = {
    get state() {
      return entries[index];
    },
    pushState(data) {
      entries.splice(index + 1);
      entries.push(data);
      index += 1;
    },
    go(delta) {
      traversals.push(delta);
    },
  };
  return {
    host,
    entries,
    index: () => index,
    /** Land the oldest queued traversal and return the state popstate reports. */
    land(): unknown {
      const delta = traversals.shift();
      if (delta === undefined) throw new Error('no traversal queued');
      index = Math.max(0, Math.min(entries.length - 1, index + delta));
      return entries[index];
    },
    /** The person presses the browser's Back. */
    userBack(): unknown {
      index = Math.max(0, index - 1);
      return entries[index];
    },
    userForward(): unknown {
      index = Math.min(entries.length - 1, index + 1);
      return entries[index];
    },
    traversals,
  };
}

function harness(initial?: unknown) {
  const session = fakeHistory(initial);
  let depth = 0;
  const pops: number[] = [];
  const controller = createPhoneNavigationHistory({
    history: session.host,
    depth: () => depth,
    popTo: (next) => {
      pops.push(next);
      depth = next;
      controller.sync(depth);
    },
  });
  return {
    session,
    controller,
    pops,
    setDepth: (next: number) => {
      depth = next;
      controller.sync(next);
    },
    depth: () => depth,
  };
}

describe('phone navigation history (HS2-AZTESX)', () => {
  it('reads only its own state key', () => {
    expect(phoneNavigationStateDepth(null)).toBe(0);
    expect(phoneNavigationStateDepth({ other: 3 })).toBe(0);
    expect(phoneNavigationStateDepth({ hotsheetPhoneNavigation: -1 })).toBe(0);
    expect(phoneNavigationStateDepth({ hotsheetPhoneNavigation: 1.5 })).toBe(0);
    expect(phoneNavigationStateDepth(phoneNavigationState(2))).toBe(2);
  });

  it('adds one entry per pushed view', () => {
    const { session, setDepth, controller } = harness();
    setDepth(1);
    setDepth(3);
    expect(session.entries).toEqual([null, phoneNavigationState(1), phoneNavigationState(2), phoneNavigationState(3)]);
    expect(controller.historyDepth()).toBe(3);
  });

  it('pops the stack when the browser goes back, one view per entry', () => {
    const { session, setDepth, controller, pops, depth } = harness();
    setDepth(2);
    controller.popState(session.userBack());
    expect(pops).toEqual([1]);
    expect(depth()).toBe(1);
    controller.popState(session.userBack());
    expect(pops).toEqual([1, 0]);
    expect(session.traversals).toEqual([]);
  });

  it("routes Kerf's Back through history so the entries stay in step", () => {
    const { session, setDepth, controller, pops } = harness();
    setDepth(2);
    controller.back();
    expect(session.traversals).toEqual([-1]);
    expect(pops).toEqual([]);
    controller.popState(session.land());
    expect(pops).toEqual([1]);
    expect(session.index()).toBe(1);
  });

  it('pushes a fresh entry after Back consumed one', () => {
    const { controller, pops, setDepth, session } = harness();
    setDepth(1);
    // A save that never confirmed left the view open after its entry was consumed.
    controller.popState(session.userBack());
    expect(pops).toEqual([0]);
    setDepth(1);
    expect(controller.historyDepth()).toBe(1);
    controller.back();
    expect(session.traversals).toEqual([-1]);
  });

  it('traverses back over its own entries when the app closes views itself', () => {
    const { session, setDepth, controller, pops } = harness();
    setDepth(3);
    setDepth(1);
    expect(session.traversals).toEqual([-2]);
    controller.popState(session.land());
    expect(pops).toEqual([]);
    expect(session.index()).toBe(1);
  });

  it('applies a push reported mid-traversal once the traversal lands (row tap resets the stack)', () => {
    const { session, setDepth, controller } = harness();
    setDepth(2);
    setDepth(0);
    setDepth(1);
    expect(session.traversals).toEqual([-2]);
    controller.popState(session.land());
    expect(session.index()).toBe(1);
    expect(session.entries.slice(0, 2)).toEqual([null, phoneNavigationState(1)]);
    expect(controller.historyDepth()).toBe(1);
  });

  it('goes back again when Forward lands on a view that was closed', () => {
    const { session, setDepth, controller, pops } = harness();
    setDepth(1);
    controller.popState(session.userBack());
    expect(pops).toEqual([0]);
    controller.popState(session.userForward());
    expect(session.traversals).toEqual([-1]);
    controller.popState(session.land());
    expect(controller.historyDepth()).toBe(0);
  });

  it('settles a reload that starts on a deep entry onto the restored stack', () => {
    const { session, setDepth, controller } = harness(phoneNavigationState(2));
    expect(controller.historyDepth()).toBe(2);
    setDepth(0);
    expect(session.traversals).toEqual([-2]);
    controller.popState(phoneNavigationState(0));
    expect(controller.historyDepth()).toBe(0);
  });

  it('lands Back from the landed entry when the stack empties mid-traversal (HS2-T2FJBX)', () => {
    const { session, setDepth, controller, pops } = harness();
    setDepth(2);
    controller.back();
    // The layout leaves the phone stack before Back's traversal lands.
    setDepth(0);
    expect(session.traversals).toEqual([-1]);
    controller.popState(session.land());
    expect(pops).toEqual([]);
    expect(session.traversals).toEqual([-1]);
    controller.popState(session.land());
    expect(session.index()).toBe(0);
    expect(controller.historyDepth()).toBe(0);
    expect(session.traversals).toEqual([]);
  });

  it('closes one view per Back even when the second press arrives before the first lands (HS2-T2FJBX)', () => {
    const { session, setDepth, controller, pops, depth } = harness();
    setDepth(3);
    controller.back();
    controller.back();
    expect(pops).toEqual([1]);
    expect(depth()).toBe(1);
    controller.popState(session.land());
    expect(depth()).toBe(1);
    expect(session.index()).toBe(2);
    controller.popState(session.land());
    expect(session.index()).toBe(1);
    expect(controller.historyDepth()).toBe(1);
    expect(session.traversals).toEqual([]);
  });

  it('never traverses past its own entries, whatever interleaves with Back (HS2-T2FJBX)', () => {
    for (const between of [[0], [1], [0, 1], [1, 0], [2, 0]]) {
      const { session, setDepth, controller } = harness();
      setDepth(2);
      controller.back();
      for (const next of between) setDepth(next);
      // The browser clamps nothing here: a net traversal below -2 would leave the app.
      let travelled = 0;
      for (let guard = 0; session.traversals.length > 0 && guard < 10; guard += 1) {
        travelled += session.traversals[0] ?? 0;
        controller.popState(session.land());
      }
      expect(travelled, `after ${between.join(',')}`).toBeGreaterThanOrEqual(-2);
      expect(2 + travelled, `after ${between.join(',')}`).toBe(controller.historyDepth());
    }
  });

  it('ignores Back at the root', () => {
    const { session, controller, pops } = harness();
    controller.back();
    expect(session.traversals).toEqual([]);
    expect(pops).toEqual([]);
  });
});
