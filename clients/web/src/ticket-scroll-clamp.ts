/**
 * Undo a transient clamp of a ticket scroll owner (HS2-0267SC).
 *
 * A render can shrink a scroll owner's scroll range for a frame without anyone scrolling. Kerf's
 * morph, for example, drops the Workbench main region's runtime restore clearance until the next
 * animation frame (KF-DS79PK). Any layout in that window, such as an opening menu taking focus, makes
 * the browser clamp the owner's offset to the shorter range. The range comes back a frame later and
 * the offset does not, so the list moves under the person's pointer and under the menu they just
 * opened.
 *
 * The guard notices a scroll event that lands exactly at the new end of a range that has shrunk
 * below the previous offset. That is a clamp, because a person cannot scroll past the end. As soon
 * as the range regrows within a few frames, the guard puts the previous offset back. Any other move
 * of that owner, any wheel, touch, key or pointer input, a scope change, or an applied scroll-memory
 * restore ends the recovery. A range that stays short, such as after a collapsed group, keeps the
 * clamp.
 */
import type { TicketScrollPosition } from './ticket-scroll-state';

/** The scroll geometry the guard reads and writes; an `HTMLElement` satisfies it. */
export interface ClampScrollOwner {
  scrollTop: number;
  scrollLeft: number;
  readonly scrollHeight: number;
  readonly clientHeight: number;
  readonly scrollWidth: number;
  readonly clientWidth: number;
  readonly isConnected?: boolean;
  scrollTo(left: number, top: number): void;
}

/** Frame and resize delivery, injected so the logic runs without a browser. */
export interface ClampGuardHost<Owner extends ClampScrollOwner> {
  /** Run `callback` on the next animation frame. */
  frame(callback: () => void): void;
  /** Call `changed` whenever one of these owners or its content resizes; returns a disposer. */
  watch(owners: readonly Owner[], changed: () => void): () => void;
}

/** Animation frames a clamp may wait for its range to regrow before it counts as a real shrink. */
export const CLAMP_RECOVERY_FRAMES = 3;

/** Sub-pixel layout tolerance, in CSS pixels. */
const TOLERANCE = 1;

interface Clamp {
  /** The offset before the clamp, put back once the range allows it. */
  target: TicketScrollPosition;
  /** The clamped offset; a different live offset means something else moved the owner. */
  at: TicketScrollPosition;
  frames: number;
}

const positionOf = (owner: ClampScrollOwner): TicketScrollPosition => ({
  top: owner.scrollTop,
  left: owner.scrollLeft,
});

const rangeOf = (owner: ClampScrollOwner): TicketScrollPosition => ({
  top: Math.max(0, owner.scrollHeight - owner.clientHeight),
  left: Math.max(0, owner.scrollWidth - owner.clientWidth),
});

const near = (a: TicketScrollPosition, b: TicketScrollPosition) =>
  Math.abs(a.top - b.top) <= TOLERANCE && Math.abs(a.left - b.left) <= TOLERANCE;

/** Whether `live` is `previous` clamped to a range that shrank below it on one axis. */
const clampedAxis = (previous: number, live: number, range: number) =>
  previous > range + TOLERANCE && Math.abs(live - range) <= TOLERANCE;

export class TicketScrollClampGuard<Owner extends ClampScrollOwner = ClampScrollOwner> {
  private last = new WeakMap<Owner, TicketScrollPosition>();
  private readonly clamps = new Map<Owner, Clamp>();
  private frameRequested = false;
  private unwatch: (() => void) | undefined;

  constructor(private readonly host: ClampGuardHost<Owner>) {}

  /** A scroll event on `owner`: remember its offset, or recognize a clamp of the previous one. */
  scrolled(owner: Owner): void {
    const live = positionOf(owner),
      clamp = this.clamps.get(owner);
    if (clamp) {
      // A repeated event at the clamped offset changes nothing; any other offset is authoritative.
      if (near(live, clamp.at)) return;
      this.release(owner);
    }
    const previous = this.last.get(owner);
    this.last.set(owner, live);
    if (!previous || clamp) return;
    const range = rangeOf(owner),
      top = clampedAxis(previous.top, live.top, range.top),
      left = clampedAxis(previous.left, live.left, range.left);
    if (!top && !left) return;
    this.clamps.set(owner, {
      target: { top: top ? previous.top : live.top, left: left ? previous.left : live.left },
      at: live,
      frames: CLAMP_RECOVERY_FRAMES,
    });
    this.sync();
  }

  /** Put back every clamped offset whose range has regrown (a resize or a frame). */
  recover(): void {
    this.restoreRegrown();
    this.sync();
  }

  private restoreRegrown() {
    for (const [owner, clamp] of [...this.clamps]) {
      if (owner.isConnected === false) {
        this.release(owner);
        continue;
      }
      const live = positionOf(owner);
      if (!near(live, clamp.at)) {
        this.release(owner);
        this.last.set(owner, live);
        continue;
      }
      const range = rangeOf(owner);
      if (range.top + TOLERANCE < clamp.target.top || range.left + TOLERANCE < clamp.target.left) continue;
      const restored = {
        top: Math.min(clamp.target.top, range.top),
        left: Math.min(clamp.target.left, range.left),
      };
      this.release(owner);
      this.last.set(owner, restored);
      owner.scrollTo(restored.left, restored.top);
    }
  }

  /** Wheel, touch, key or pointer input: the person now owns every position. */
  input(): void {
    if (!this.clamps.size) return;
    this.clamps.clear();
    this.sync();
  }

  /** A scroll-memory restore placed `owner` at `position` on purpose. */
  applied(owner: Owner, position: TicketScrollPosition): void {
    this.release(owner);
    this.last.set(owner, { ...position });
    this.sync();
  }

  /** The project, mode or view changed, so no earlier offset belongs to what renders next. */
  forget(): void {
    this.last = new WeakMap();
    this.clamps.clear();
    this.sync();
  }

  /** Whether a clamp is waiting for its range to regrow. */
  recovering(): boolean {
    return this.clamps.size > 0;
  }

  private release(owner: Owner) {
    this.clamps.delete(owner);
  }

  private readonly tick = () => {
    this.frameRequested = false;
    this.restoreRegrown();
    for (const [owner, clamp] of [...this.clamps]) if (--clamp.frames <= 0) this.release(owner);
    this.sync();
  };

  /** Watch exactly the clamped owners, and count frames while any clamp waits. */
  private sync() {
    this.unwatch?.();
    this.unwatch = undefined;
    if (!this.clamps.size) return;
    this.unwatch = this.host.watch([...this.clamps.keys()], () => {
      this.recover();
    });
    if (!this.frameRequested) {
      this.frameRequested = true;
      this.host.frame(this.tick);
    }
  }
}

const SCROLL_OWNER = '[data-ticket-scroll-owner]';
const INPUT_EVENTS = ['wheel', 'touchstart', 'keydown', 'pointerdown'] as const;

/** Browser frame and resize delivery: a ResizeObserver on each clamped owner and its direct content. */
export function browserClampGuardHost(): ClampGuardHost<HTMLElement> {
  return {
    frame: (callback) => {
      requestAnimationFrame(callback);
    },
    watch: (owners, changed) => {
      if (typeof ResizeObserver === 'undefined') return () => undefined;
      const observer = new ResizeObserver(changed);
      for (const owner of owners) {
        observer.observe(owner);
        for (const child of owner.children) observer.observe(child);
      }
      return () => {
        observer.disconnect();
      };
    },
  };
}

/** Feed `root`'s ticket scroll owners' scroll events and the person's input to the guard. */
export function wireTicketScrollClampGuard(root: HTMLElement, guard: TicketScrollClampGuard<HTMLElement>): () => void {
  const scrolled = (event: Event) => {
    const owner = event.target;
    if (owner instanceof HTMLElement && owner.matches(SCROLL_OWNER)) guard.scrolled(owner);
  };
  const input = () => {
    guard.input();
  };
  // Scroll does not bubble; the capture phase sees every owner's scroll.
  root.addEventListener('scroll', scrolled, { capture: true, passive: true });
  for (const type of INPUT_EVENTS) root.addEventListener(type, input, { capture: true, passive: true });
  return () => {
    root.removeEventListener('scroll', scrolled, { capture: true });
    for (const type of INPUT_EVENTS) root.removeEventListener(type, input, { capture: true });
  };
}
