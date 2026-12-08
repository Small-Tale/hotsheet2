import { describe, expect, it, vi } from 'vitest';

import { CLAMP_RECOVERY_FRAMES, type ClampGuardHost, TicketScrollClampGuard } from './ticket-scroll-clamp';
import { TicketScrollMemory } from './ticket-scroll-state';

/** A scroll owner whose browser clamps its offset to the range, as layout does. */
function owner(key = 'workspace', top = 0, height = 1022) {
  const box = {
    dataset: { ticketScrollOwner: key },
    isConnected: true,
    clientHeight: 719,
    clientWidth: 390,
    scrollWidth: 390,
    scrollLeft: 0,
    scrollTop: top,
    scrollHeight: height,
    scrolls: 0,
    scrollTo(left: number, nextTop: number) {
      box.scrolls++;
      box.scrollLeft = left;
      box.scrollTop = nextTop;
    },
    /** Layout with a new content height, clamping the offset like the browser. */
    layout(nextHeight: number) {
      box.scrollHeight = nextHeight;
      box.scrollTop = Math.min(box.scrollTop, Math.max(0, nextHeight - box.clientHeight));
    },
  };
  return box;
}
type Owner = ReturnType<typeof owner>;

function harness() {
  const frames: (() => void)[] = [],
    watched: Owner[][] = [];
  let resize: (() => void) | undefined;
  const host: ClampGuardHost<Owner> = {
    frame: (callback) => frames.push(callback),
    watch: (owners, changed) => {
      watched.push([...owners]);
      resize = changed;
      return () => {
        resize = undefined;
      };
    },
  };
  const guard = new TicketScrollClampGuard(host);
  return {
    guard,
    watched,
    /** Run the frame callbacks requested so far. */
    frame: () => {
      for (const callback of frames.splice(0)) callback();
    },
    resize: () => resize?.(),
    watching: () => resize !== undefined,
    pendingFrames: () => frames.length,
  };
}

describe('ticket scroll clamp guard (HS2-0267SC)', () => {
  it('puts back an offset a one-frame shrink clamped, as soon as the range regrows', () => {
    const list = owner('workspace', 0),
      { guard, frame, resize, watching } = harness();
    list.scrollTop = 303;
    guard.scrolled(list);
    // A render drops 60 px of clearance; the menu's focus lays out and the browser clamps.
    list.layout(962);
    expect(list.scrollTop).toBe(243);
    guard.scrolled(list);
    expect(guard.recovering()).toBe(true);
    expect(watching()).toBe(true);
    // Still short: nothing to put back yet.
    resize();
    expect(list.scrollTop).toBe(243);
    // The clearance returns on the next frame; the resize restores the offset before paint.
    list.layout(1022);
    resize();
    expect(list.scrollTop).toBe(303);
    expect(guard.recovering()).toBe(false);
    expect(watching()).toBe(false);
    // The restore's own scroll event is not a new clamp, and later frames change nothing.
    guard.scrolled(list);
    frame();
    expect(list.scrollTop).toBe(303);
    expect(list.scrolls).toBe(1);
  });

  it('recovers on a frame when no resize is delivered, within the frame window only', () => {
    const list = owner('workspace', 303),
      { guard, frame, pendingFrames } = harness();
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    frame();
    expect(list.scrollTop).toBe(243);
    list.layout(1022);
    frame();
    expect(list.scrollTop).toBe(303);
    expect(pendingFrames()).toBe(0);

    // A shrink that stays, such as a collapsed group, keeps its clamp once the window ends.
    list.layout(800);
    guard.scrolled(list);
    for (let index = 0; index < CLAMP_RECOVERY_FRAMES; index++) frame();
    expect(guard.recovering()).toBe(false);
    expect(pendingFrames()).toBe(0);
    list.layout(1022);
    frame();
    expect(list.scrollTop).toBe(81);
  });

  it('never undoes the person: input or another move ends the recovery', () => {
    const list = owner('workspace', 303),
      { guard, resize } = harness();
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    guard.input();
    expect(guard.recovering()).toBe(false);
    list.layout(1022);
    resize();
    expect(list.scrollTop).toBe(243);

    // A scroll to another offset while clamped is authoritative.
    list.scrollTop = 303;
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    list.scrollTop = 100;
    guard.scrolled(list);
    expect(guard.recovering()).toBe(false);
    list.layout(1022);
    resize();
    expect(list.scrollTop).toBe(100);

    // A move that the recovery finds (no event yet) also wins.
    list.scrollTop = 303;
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    list.scrollTop = 50;
    list.layout(1022);
    resize();
    expect(list.scrollTop).toBe(50);
    expect(guard.recovering()).toBe(false);
    // Repeated events at a clamped offset keep a single recovery.
    list.scrollTop = 303;
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    guard.scrolled(list);
    list.layout(1022);
    resize();
    expect(list.scrollTop).toBe(303);
  });

  it('treats a scroll to the end and the first event of an owner as the person, not a clamp', () => {
    const list = owner('workspace', 0),
      { guard } = harness();
    guard.scrolled(list);
    list.scrollTop = 303;
    guard.scrolled(list);
    list.scrollTop = 1022 - 719;
    guard.scrolled(list);
    expect(guard.recovering()).toBe(false);
    const fresh = owner('column:started', 0, 600);
    fresh.layout(500);
    guard.scrolled(fresh);
    expect(guard.recovering()).toBe(false);
  });

  it('forgets every offset on a scope change and trusts an applied restore', () => {
    const list = owner('workspace', 303),
      { guard, resize } = harness();
    guard.scrolled(list);
    guard.forget();
    list.layout(500);
    guard.scrolled(list);
    expect(guard.recovering()).toBe(false);

    list.layout(1022);
    list.scrollTop = 303;
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    expect(guard.recovering()).toBe(true);
    // Scroll memory restored this owner itself; the guard follows that placement.
    guard.applied(list, { top: 200, left: 0 });
    expect(guard.recovering()).toBe(false);
    list.scrollTop = 200;
    list.layout(1022);
    resize();
    expect(list.scrollTop).toBe(200);
    // A disconnected owner is dropped, not scrolled.
    list.scrollTop = 303;
    guard.scrolled(list);
    list.layout(962);
    guard.scrolled(list);
    list.isConnected = false;
    list.layout(1022);
    resize();
    expect([list.scrollTop, guard.recovering()]).toEqual([243, false]);
  });

  it('recovers each owner independently and clamps only the axis that shrank', () => {
    const first = owner('column:a', 300),
      second = owner('column:b', 100),
      { guard, watched, resize } = harness();
    Object.assign(second, { scrollWidth: 900, scrollLeft: 400 });
    guard.scrolled(first);
    guard.scrolled(second);
    first.layout(1000);
    guard.scrolled(first);
    // The second owner loses horizontal room only.
    second.scrollWidth = 600;
    second.scrollLeft = 210;
    guard.scrolled(second);
    expect(watched.at(-1)).toEqual([first, second]);
    first.layout(1200);
    resize();
    expect([first.scrollTop, second.scrollLeft]).toEqual([300, 210]);
    second.scrollWidth = 900;
    resize();
    expect([second.scrollLeft, second.scrollTop]).toEqual([400, 100]);
    expect(guard.recovering()).toBe(false);
  });

  it('learns scroll-memory restores and resets on scope changes', () => {
    const list = owner('workspace', 0),
      root = { querySelectorAll: () => [list] } as unknown as ParentNode,
      guard = new TicketScrollClampGuard<HTMLElement>({ frame: () => undefined, watch: () => () => undefined }),
      applied = vi.spyOn(guard, 'applied'),
      forget = vi.spyOn(guard, 'forget'),
      memory = new TicketScrollMemory(guard),
      scope = { project: 'p', mode: 'project:list', view: 'all' };
    memory.afterRender(memory.beforeRender(scope, root), root, true);
    expect(forget).toHaveBeenCalledTimes(1);
    expect(applied).toHaveBeenCalledWith(list, { top: 0, left: 0 });
    memory.afterRender(memory.beforeRender(scope, root), root, true);
    expect(forget).toHaveBeenCalledTimes(1);
    memory.beforeRender({ ...scope, mode: 'project:board' }, root);
    expect(forget).toHaveBeenCalledTimes(2);
  });
});
