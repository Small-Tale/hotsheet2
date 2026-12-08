import { describe, expect, it } from 'vitest';

import { followConversationEnd, pinConversationsAfterSend, syncConversationScroll } from './conversation-scroll';

interface FakeTranscript {
  scrollTop: number;
  clientHeight: number;
  scrollHeight: number;
  clientWidth: number;
  parentElement: { getBoundingClientRect: () => { top: number } };
  getBoundingClientRect: () => { top: number };
  addEventListener: (type: string, listener: () => void) => void;
  scroll: (top: number) => void;
  resize: (height: number) => void;
  move: (top: number) => void;
  /** Moves the whole conversation on screen, as a window resize recentering the dialog does. */
  shift: (by: number) => void;
}

function transcript(clientHeight: number, scrollHeight: number): FakeTranscript {
  const listeners: Array<() => void> = [];
  let viewportTop = 0,
    parentTop = 0;
  const fake: FakeTranscript = {
    scrollTop: 0,
    clientHeight,
    scrollHeight,
    clientWidth: 600,
    parentElement: { getBoundingClientRect: () => ({ top: parentTop }) },
    getBoundingClientRect: () => ({ top: parentTop + viewportTop }),
    addEventListener: (type, listener) => {
      if (type === 'scroll') listeners.push(listener);
    },
    // Mirrors the browser: user scrolling and height clamping both dispatch `scroll`.
    scroll: (top) => {
      fake.scrollTop = Math.max(0, Math.min(top, fake.scrollHeight - fake.clientHeight));
      for (const listener of listeners) listener();
    },
    resize: (height) => {
      fake.scrollHeight = height;
      const clamped = Math.max(0, Math.min(fake.scrollTop, height - fake.clientHeight));
      if (clamped !== fake.scrollTop) fake.scroll(clamped);
    },
    move: (top) => {
      viewportTop = top;
    },
    shift: (by) => {
      parentTop += by;
    },
  };
  return fake;
}

function rootOf(...transcripts: FakeTranscript[]) {
  return { querySelectorAll: () => transcripts } as unknown as ParentNode;
}

describe('conversation scroll', () => {
  it('pins the first render and follows growth while the reader stays at the latest edge', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_000);
    view.resize(1_200);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_200);
  });

  it('does not pull a scrolled-back reader away from older messages unless opening is forced', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.scroll(100);
    view.resize(1_200);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(100);
    syncConversationScroll(root, true);
    expect(view.scrollTop).toBe(1_200);
    view.resize(1_400);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_400);
  });

  it('keeps a scrolled-back reader in place across repeated selection rerenders', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.scroll(150);
    for (let pass = 0; pass < 3; pass++) {
      view.resize(pass % 2 ? 1_000 : 1_040);
      syncConversationScroll(root);
      expect(view.scrollTop).toBe(150);
    }
  });

  it('keeps the same message at the same screen position as selection chrome appears and clears', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.scroll(150);
    view.move(67);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(217);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(217);
    view.move(0);
    view.scroll(192); // Browser anchoring changed scrollTop before the render hook ran.
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(150);
    view.scroll(200);
    view.move(67);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(267);
  });

  it('still follows the latest edge when chrome changes while pinned', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.move(67);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_000);
    view.scroll(150);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(150);
  });

  it('pins again once the reader returns to the latest edge', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.scroll(200);
    view.scroll(690);
    view.resize(1_300);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_300);
  });

  it('stays pinned when transient content shrinks and the browser clamps the scroll', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.resize(1_200);
    syncConversationScroll(root);
    view.resize(1_050);
    expect(view.scrollTop).toBe(750);
    view.resize(1_400);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_400);
  });

  it('tracks each mounted transcript independently', () => {
    const dialog = transcript(300, 1_000),
      drawer = transcript(200, 800),
      root = rootOf(dialog, drawer);
    syncConversationScroll(root);
    expect([dialog.scrollTop, drawer.scrollTop]).toEqual([1_000, 800]);
    dialog.scroll(50);
    drawer.resize(900);
    syncConversationScroll(root);
    expect([dialog.scrollTop, drawer.scrollTop]).toEqual([50, 900]);
  });

  it('never moves or pins a scrolled-back reader when the composer clearance changes (HS2-4J9QFX)', () => {
    const view = transcript(300, 650),
      root = rootOf(view);
    syncConversationScroll(root);
    view.scroll(150);
    // Selecting re-renders: the clearance drops (the end shortens) and the selection bar appears.
    view.resize(540);
    view.move(67);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(217);
    // The browser reports the sync's own scroll, now within the latest-edge slop of the short end.
    view.scroll(217);
    // The wiring restores the clearance and keeps only following transcripts at the end.
    view.resize(650);
    followConversationEnd(root);
    expect(view.scrollTop).toBe(217);
    view.resize(700);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(217);
  });

  it('returns a scrolled-back reader to the position a dropped clearance clamped (HS2-FAP9B8)', () => {
    const view = transcript(555, 857),
      root = rootOf(view);
    // Like the browser, a script write clamps to the scroll range; its event arrives later.
    let top = 0;
    Object.defineProperty(view, 'scrollTop', {
      get: () => top,
      set: (value: number) => {
        top = Math.max(0, Math.min(value, view.scrollHeight - view.clientHeight));
      },
    });
    syncConversationScroll(root);
    view.scroll(160);
    // Selecting re-renders: the clearance drops by 110 px and the 67 px selection row appears, so the
    // compensated position (227) is past the shorter end and clamps to 192.
    view.resize(747);
    view.move(67);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(192);
    view.scroll(192);
    // The restored clearance makes room, and the reader returns to the compensated position.
    view.resize(857);
    followConversationEnd(root);
    expect(view.scrollTop).toBe(227);
    view.scroll(227);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(227);
    // A later re-render drops the clearance again. Layout clamps at once, but the browser reports
    // that scroll only at its next frame, after the render's sync, which keeps the same goal.
    view.scrollHeight = 747;
    top = 192;
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(192);
    view.scroll(192);
    syncConversationScroll(root);
    view.resize(857);
    followConversationEnd(root);
    expect(view.scrollTop).toBe(227);
    // The reader's own scroll replaces the goal: a clearance change no longer moves them.
    view.scroll(100);
    view.resize(900);
    followConversationEnd(root);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(100);
  });

  it('keeps a following transcript at the end the clearance moves, and skips an unsynced one (HS2-4J9QFX)', () => {
    const view = transcript(300, 1_000),
      unsynced = transcript(300, 1_000);
    syncConversationScroll(rootOf(view));
    // A re-render drops the clearance and the sync pins the shorter end; the restore lengthens it.
    view.resize(890);
    syncConversationScroll(rootOf(view));
    expect(view.scrollTop).toBe(890);
    view.resize(1_000);
    followConversationEnd(rootOf(view, unsynced));
    expect(view.scrollTop).toBe(1_000);
    expect(unsynced.scrollTop).toBe(0);
    // The reader still scrolls back and returns to the end as before.
    view.scroll(100);
    followConversationEnd(rootOf(view));
    expect(view.scrollTop).toBe(100);
    view.scroll(700);
    view.resize(1_100);
    followConversationEnd(rootOf(view));
    expect(view.scrollTop).toBe(1_100);
  });

  it('adopts a reader scroll whose event has not arrived when a render syncs (HS2-TG2ZV3)', () => {
    const view = transcript(525, 1_219),
      root = rootOf(view);
    syncConversationScroll(root);
    // The reader scrolls back; a slow host renders (opening the message menu) before the frame
    // that would dispatch the scroll event.
    view.scrollTop = 298;
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(298);
    // The late event and further renders, including growth, keep the reader in place.
    view.scroll(298);
    view.resize(1_400);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(298);
    // A pending scroll further down while unpinned is the reader's position too.
    view.scrollTop = 400;
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(400);
  });

  it('never compensates a recentred conversation or a reflow as selection chrome (HS2-TG2ZV3)', () => {
    const view = transcript(525, 1_219),
      root = rootOf(view);
    syncConversationScroll(root);
    view.scroll(298);
    syncConversationScroll(root);
    // A phone-width resize moves the dialog up 452px and narrows the messages before any render;
    // the reader then scrolls a message into view, and that event is held for the reflow.
    view.shift(-452);
    view.clientWidth = 360;
    view.scroll(345);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(345);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(345);
    // Selection chrome after the resize is still compensated.
    view.move(40);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(385);
  });

  it('keeps following the end through a reflow while pinned (HS2-TG2ZV3)', () => {
    const view = transcript(300, 1_000),
      root = rootOf(view);
    syncConversationScroll(root);
    view.clientWidth = 360;
    view.resize(1_500);
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(1_500);
  });

  it('keeps a following transcript at its end when a late reflow leaves a stale shorter position (HS2-3KQVNM)', () => {
    // The traced WebKit sequence: a 390 to 1280px resize pinned the end, then the drawer's late
    // layout narrowed the scroller to 656px and WebKit, without scroll anchoring, reported an older
    // position well short of the new end.
    const view = transcript(262, 711),
      root = rootOf(view);
    view.clientWidth = 1_280;
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(711);
    view.clientWidth = 656;
    view.scrollHeight = 669;
    view.scrollTop = 339;
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(669);
    // The re-render's restored composer clearance lengthens the end; the transcript still follows it.
    view.scrollHeight = 779;
    followConversationEnd(root);
    expect(view.scrollTop).toBe(779);
    // Scrolling back afterwards still unpins, and a later reflow keeps that reader where it is.
    view.scroll(100);
    view.clientWidth = 400;
    view.scrollHeight = 900;
    syncConversationScroll(root);
    expect(view.scrollTop).toBe(100);
    followConversationEnd(root);
    expect(view.scrollTop).toBe(100);
  });

  describe('the deferred pin after a send (HS2-M3QF19)', () => {
    /** Holds frame callbacks, as a slow host or a held requestAnimationFrame does. */
    function heldFrames() {
      const pending: Array<() => void> = [];
      return {
        frame: (callback: () => void) => pending.push(callback),
        release: () => {
          for (const callback of pending.splice(0)) callback();
        },
        get count() {
          return pending.length;
        },
      };
    }

    it('yields to a reader who scrolls back before the frame, whether or not the event has arrived', () => {
      for (const dispatched of [true, false]) {
        const view = transcript(525, 1_219),
          root = rootOf(view),
          frames = heldFrames();
        syncConversationScroll(root);
        expect(view.scrollTop).toBe(1_219);
        pinConversationsAfterSend(root, frames.frame);
        // The reader scrolls back up before the pin frame runs.
        if (dispatched) view.scroll(298);
        else view.scrollTop = 298;
        frames.release();
        expect(view.scrollTop, `dispatched=${String(dispatched)}`).toBe(298);
        // Later growth and renders keep the reader in place.
        view.resize(1_400);
        syncConversationScroll(root);
        expect(view.scrollTop).toBe(298);
      }
    });

    it('follows the new turn to the end when the reader does not scroll', () => {
      const view = transcript(525, 1_219),
        root = rootOf(view),
        frames = heldFrames();
      syncConversationScroll(root);
      pinConversationsAfterSend(root, frames.frame);
      view.resize(1_500);
      expect(frames.count).toBe(1);
      frames.release();
      expect(view.scrollTop).toBe(1_500);
    });

    it('brings a scrolled-back sender to the end, then yields to a scroll back after the send', () => {
      const view = transcript(525, 1_219),
        root = rootOf(view),
        frames = heldFrames();
      syncConversationScroll(root);
      view.scroll(298);
      syncConversationScroll(root);
      expect(view.scrollTop).toBe(298);
      // Sending from a scrolled-back position follows the new turn, at the next render or frame.
      pinConversationsAfterSend(root, frames.frame);
      view.resize(1_400);
      syncConversationScroll(root);
      expect(view.scrollTop).toBe(1_400);
      frames.release();
      expect(view.scrollTop).toBe(1_400);
      // A second send whose frame is held: the reader scrolls back again and the frame leaves them.
      pinConversationsAfterSend(root, frames.frame);
      view.scrollTop = 600;
      frames.release();
      expect(view.scrollTop).toBe(600);
    });

    it('pins a transcript the send mounts, which has no reader position yet', () => {
      const existing = transcript(525, 1_219),
        mounted = transcript(400, 900),
        mountedList: FakeTranscript[] = [existing],
        root = { querySelectorAll: () => mountedList } as unknown as ParentNode,
        frames = heldFrames();
      syncConversationScroll(root);
      pinConversationsAfterSend(root, frames.frame);
      existing.scroll(298);
      mountedList.push(mounted);
      frames.release();
      expect(mounted.scrollTop).toBe(900);
      expect(existing.scrollTop).toBe(298);
    });
  });

  it('is a no-op when no conversation is mounted', () => {
    expect(() => {
      pinConversationsAfterSend(rootOf(), (callback) => {
        callback();
      });
    }).not.toThrow();
    expect(() => {
      syncConversationScroll(rootOf());
    }).not.toThrow();
  });
});
