/** Browser history entries for the phone navigation stack (HS2-AZTESX decision 4).
 *
 * Every pushed phone view adds one same-URL history entry whose state records its depth, so the
 * browser's Back, Android's Back, and the iOS edge swipe pop the stack like Kerf's Back control does.
 * The stack stays app-owned: this controller only keeps the session history in step with its depth.
 *
 * - The app pushes or closes views and calls {@link PhoneNavigationHistory.sync} with the new depth;
 *   deeper adds entries, shallower traverses back over the controller's own entries.
 * - A `popstate` that lands on a shallower entry asks the app to close views down to that depth; one
 *   that lands deeper than the stack (Forward into a closed view) traverses back again.
 * - Kerf's Back calls {@link PhoneNavigationHistory.back}, which goes back one entry when the top view
 *   owns one, so the history and the stack never drift apart.
 * - A reload or deep link starts at whatever depth the current entry records and settles on the
 *   restored stack's depth through the same sync. */

/** The key this controller writes into `history.state`; the app keeps no other history state. */
export const PHONE_NAVIGATION_STATE_KEY = 'hotsheetPhoneNavigation';

/** The `History` members the controller uses, so tests can drive a fake session history. */
export interface PhoneHistoryHost {
  readonly state: unknown;
  pushState(data: unknown, unused: string): void;
  go(delta: number): void;
}

export interface PhoneNavigationHistoryOptions {
  history: PhoneHistoryHost;
  /** The current phone stack depth (pushed views above the root). */
  depth: () => number;
  /** Close views until `depth` remain, as Kerf's Back would one at a time. */
  popTo: (depth: number) => void;
}

export interface PhoneNavigationHistory {
  /** Reconcile the session history with the stack's new depth. */
  sync(depth: number): void;
  /** Kerf's Back: go back one entry, or close the top view directly when it owns none. */
  back(): void;
  /** Handle the window's `popstate` with the entry's state. */
  popState(state: unknown): void;
  /** The depth the current history entry records. */
  historyDepth(): number;
}

/** The phone stack depth an entry's state records; 0 for entries the controller did not write. */
export function phoneNavigationStateDepth(state: unknown): number {
  if (!state || typeof state !== 'object') return 0;
  const value = (state as Record<string, unknown>)[PHONE_NAVIGATION_STATE_KEY];
  return typeof value === 'number' && Number.isInteger(value) && value > 0 ? value : 0;
}

/** The history state for a phone view at `depth`. */
export function phoneNavigationState(depth: number): Record<string, number> {
  return { [PHONE_NAVIGATION_STATE_KEY]: depth };
}

export function createPhoneNavigationHistory({
  history,
  depth,
  popTo,
}: PhoneNavigationHistoryOptions): PhoneNavigationHistory {
  let current = phoneNavigationStateDepth(history.state),
    /** The depth an in-flight traversal the controller started will land on. */
    pending: number | undefined,
    /** A depth reported while that traversal was in flight, applied once it lands. */
    queued: number | undefined,
    /** Whether the in-flight traversal is a Back that closes the view it leaves (HS2-T2FJBX). */
    closeOnLand = false;
  function traverseTo(target: number) {
    if (target === current) return;
    pending = target;
    closeOnLand = false;
    const delta = target - current;
    current = target;
    history.go(delta);
  }
  function sync(next: number) {
    if (pending !== undefined) {
      queued = next;
      return;
    }
    if (next > current) {
      for (let level = current + 1; level <= next; level += 1) history.pushState(phoneNavigationState(level), '');
      current = next;
    } else if (next < current) traverseTo(next);
  }
  function popState(state: unknown) {
    const level = phoneNavigationStateDepth(state);
    if (pending !== undefined) {
      const expected = pending,
        close = closeOnLand;
      pending = undefined;
      closeOnLand = false;
      if (level === expected) {
        const next = queued;
        queued = undefined;
        if (close && depth() > level) popTo(level);
        else if (next !== undefined) sync(next);
        return;
      }
      queued = undefined;
    }
    current = level;
    const stack = depth();
    if (stack > level) popTo(level);
    // Forward into a view that was closed: the stack has nothing there, so go back to its top.
    else if (stack < level) traverseTo(stack);
  }
  function back() {
    const stack = depth();
    if (stack === 0) return;
    // The traversal is tracked like any other, so a depth change reported before it lands (a
    // layout flip that empties the stack) is applied from the landed entry; going back from the
    // depth before it would overshoot past the app's first entry (HS2-T2FJBX).
    if (pending === undefined && current === stack) {
      traverseTo(stack - 1);
      closeOnLand = true;
    } else popTo(Math.min(stack, pending ?? stack) - 1);
  }
  return { sync, back, popState, historyDepth: () => current };
}
