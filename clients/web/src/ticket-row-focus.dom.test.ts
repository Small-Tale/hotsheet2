import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  createTicketRowFocusContinuity,
  nextFollowedTicketRow,
  revealRowInScroller,
  ticketRowFocusTarget,
} from './ticket-row-focus';

/** A drawn ticket row, as TicketRow renders it, inside lane `lane`'s scroller. */
function drawRow(key: string, lane: string, options: { slugOnly?: boolean } = {}) {
  let scroller = document.querySelector<HTMLElement>(`[data-ticket-scroll-owner="column:${lane}"]`);
  if (!scroller) {
    scroller = document.createElement('div');
    scroller.dataset.ticketScrollOwner = `column:${lane}`;
    document.body.append(scroller);
  }
  const row = document.createElement('div');
  row.tabIndex = 0;
  row.dataset.action = 'select-ticket-row';
  row.dataset.ticketSlug = `slug-${key}`;
  if (!options.slugOnly) row.dataset.ticketKey = key;
  row.append(document.createElement('span'));
  scroller.append(row);
  return row;
}

/** What a keyed morph does to a row that changes lanes: remove the node, draw a new one. */
function moveRow(row: HTMLElement, key: string, lane: string) {
  row.remove();
  return drawRow(key, lane);
}

function dialog() {
  const element = document.createElement('dialog');
  const button = document.createElement('button');
  element.append(button);
  document.body.append(element);
  return { element, button };
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe('nextFollowedTicketRow (HS2-Z974RD)', () => {
  it('follows a row, keeps the follow through transient surfaces, and ends it anywhere else', () => {
    const row = drawRow('a', 'one'),
      other = drawRow('b', 'two'),
      surfaces = ['dialog', 'popover', 'menu'].map((kind) => {
        const element = document.createElement(kind === 'dialog' ? 'dialog' : 'div');
        if (kind === 'popover') element.setAttribute('popover', '');
        if (kind === 'menu') element.setAttribute('role', 'menu');
        const inner = document.createElement('button');
        element.append(inner);
        document.body.append(element);
        return inner;
      }),
      outside = document.createElement('button');
    document.body.append(outside);

    const followed = nextFollowedTicketRow(undefined, row.firstElementChild);
    expect(followed).toEqual({ key: 'a', row });
    for (const surface of surfaces) expect(nextFollowedTicketRow(followed, surface)).toBe(followed);
    expect(nextFollowedTicketRow(followed, null)).toBe(followed);
    expect(nextFollowedTicketRow(followed, window)).toBe(followed);
    expect(nextFollowedTicketRow(followed, other)).toEqual({ key: 'b', row: other });
    expect(nextFollowedTicketRow(followed, outside)).toBeUndefined();
    expect(nextFollowedTicketRow(undefined, surfaces[0])).toBeUndefined();
  });

  it('keys a row drawn without a selection key by its slug', () => {
    const row = drawRow('a', 'one', { slugOnly: true });
    expect(nextFollowedTicketRow(undefined, row)).toEqual({ key: 'slug-a', row });
  });
});

describe('ticketRowFocusTarget (HS2-Z974RD)', () => {
  it('returns the drawn row only when focus fell to the page and the followed node was replaced', () => {
    const old = drawRow('a', 'one'),
      followed = { key: 'a', row: old };
    expect(ticketRowFocusTarget(document, undefined)).toBeUndefined();
    // The followed node is still drawn: a render leaves it, a closing dialog returns focus to it.
    expect(ticketRowFocusTarget(document, followed)).toBeUndefined();
    expect(ticketRowFocusTarget(document, followed, true)).toBe(old);

    const moved = moveRow(old, 'a', 'two');
    expect(ticketRowFocusTarget(document, followed)).toBe(moved);
    // Focus somewhere other than the page is the person's choice.
    const outside = document.createElement('button');
    document.body.append(outside);
    outside.focus();
    expect(ticketRowFocusTarget(document, followed)).toBeUndefined();
    outside.blur();
    // A ticket that left the view (filtered out, deleted, in a collapsed group) has no row to focus.
    moved.remove();
    expect(ticketRowFocusTarget(document, followed)).toBeUndefined();
    expect(ticketRowFocusTarget(document, followed, true)).toBeUndefined();
  });

  it('treats focus that code displaced as fallen, except inside a transient surface', () => {
    const old = drawRow('a', 'one'),
      followed = { key: 'a', row: old },
      moved = moveRow(old, 'a', 'two'),
      control = document.createElement('button');
    document.body.append(control);
    control.focus();
    expect(ticketRowFocusTarget(document, followed, true)).toBeUndefined();
    expect(ticketRowFocusTarget(document, followed, true, true)).toBe(moved);
    const { button } = dialog();
    button.focus();
    expect(ticketRowFocusTarget(document, followed, true, true)).toBeUndefined();
  });
});

describe('createTicketRowFocusContinuity (HS2-Z974RD)', () => {
  function setup() {
    let settle: () => void = () => undefined;
    const settled = vi.fn(
        () =>
          new Promise<void>((resolve) => {
            settle = resolve;
          }),
      ),
      continuity = createTicketRowFocusContinuity(document, settled),
      dispose = continuity.wire(document.body);
    return {
      continuity,
      dispose,
      settled,
      settle: () => {
        settle();
      },
    };
  }

  it('moves focus to the row a render drew in another lane, again for repeated and reversed moves', () => {
    const { continuity, dispose } = setup();
    let row = drawRow('a', 'one');
    drawRow('b', 'one');
    row.focus();
    for (const lane of ['two', 'one', 'two']) {
      row = moveRow(row, 'a', lane);
      expect(document.activeElement).toBe(document.body);
      continuity.sync();
      expect(document.activeElement).toBe(row);
      expect(row.parentElement?.dataset.ticketScrollOwner).toBe(`column:${lane}`);
    }
    // A render that leaves the row in place changes nothing.
    continuity.sync();
    expect(document.activeElement).toBe(row);
    dispose();
  });

  it('leaves focus alone once the person moved on, by focus or by a press', () => {
    const { continuity, dispose } = setup();
    let row = drawRow('a', 'one');
    const outside = document.createElement('button');
    document.body.append(outside);

    row.focus();
    outside.focus();
    row = moveRow(row, 'a', 'two');
    continuity.sync();
    expect(document.activeElement).toBe(outside);

    row.focus();
    outside.blur();
    outside.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    moveRow(row, 'a', 'one');
    continuity.sync();
    expect(document.activeElement).toBe(document.body);
    dispose();
  });

  it('returns focus to the followed row when a dialog opened from it closes', () => {
    const { continuity, dispose } = setup();
    let row = drawRow('a', 'one');
    const { element, button } = dialog();
    row.focus();
    // The row menu and its dialog keep the follow; the row moves while the dialog is open.
    button.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    button.focus();
    row = moveRow(row, 'a', 'two');
    continuity.sync();
    expect(document.activeElement).toBe(button);
    // The browser returns focus to the dialog's removed opener, so it lands on the page.
    button.blur();
    element.dispatchEvent(new Event('close'));
    expect(document.activeElement).toBe(row);

    // A dialog that closes onto the row it stayed in place on returns focus there too.
    const second = dialog();
    second.button.focus();
    second.button.blur();
    second.element.dispatchEvent(new Event('close'));
    expect(document.activeElement).toBe(row);
    // Only dialogs: another element's close event is not a dialog returning focus.
    row.blur();
    const other = document.createElement('div');
    document.body.append(other);
    other.dispatchEvent(new Event('close'));
    expect(document.activeElement).toBe(document.body);
    dispose();
  });

  it('waits for ticket motion when the moved row cannot take focus yet', async () => {
    const { continuity, dispose, settled, settle } = setup();
    let row = drawRow('a', 'one');
    row.focus();
    row = moveRow(row, 'a', 'two');
    // A row hidden behind its moving copy refuses focus.
    const refuse = vi.spyOn(row, 'focus').mockImplementation(() => undefined);
    continuity.sync();
    expect(settled).toHaveBeenCalledOnce();
    expect(document.activeElement).toBe(document.body);
    refuse.mockRestore();
    settle();
    await flush();
    expect(document.activeElement).toBe(row);
    dispose();
  });

  it('drops a pending motion retry when the person moves on meanwhile', async () => {
    const { continuity, dispose, settle } = setup();
    let row = drawRow('a', 'one');
    const outside = document.createElement('button');
    document.body.append(outside);
    row.focus();
    row = moveRow(row, 'a', 'two');
    const refuse = vi.spyOn(row, 'focus').mockImplementation(() => undefined);
    continuity.sync();
    refuse.mockRestore();
    outside.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    settle();
    await flush();
    expect(document.activeElement).toBe(document.body);
    dispose();
  });

  // Linux WebKit CI: Kerf's reopened rail took focus while the undone row waited behind its motion.
  it('takes focus back from code that moved it while the row waited, again on a repeat', async () => {
    const { continuity, dispose, settle } = setup();
    let row = drawRow('a', 'one');
    const control = document.createElement('button');
    document.body.append(control);
    row.focus();
    for (const lane of ['two', 'one']) {
      row = moveRow(row, 'a', lane);
      const refuse = vi.spyOn(row, 'focus').mockImplementation(() => undefined);
      continuity.sync();
      refuse.mockRestore();
      control.focus();
      // Later renders while the row waits neither end the wait nor move focus.
      continuity.sync();
      expect(document.activeElement).toBe(control);
      settle();
      await flush();
      expect(document.activeElement).toBe(row);
    }
    dispose();
  });

  it('leaves focus where the person moved it by key while the row waited', async () => {
    const { continuity, dispose, settle } = setup();
    let row = drawRow('a', 'one');
    const control = document.createElement('button');
    document.body.append(control);
    row.focus();
    row = moveRow(row, 'a', 'two');
    const refuse = vi.spyOn(row, 'focus').mockImplementation(() => undefined);
    continuity.sync();
    refuse.mockRestore();
    // Tab: the key press comes first, then the focus it moves.
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true }));
    control.focus();
    settle();
    await flush();
    expect(document.activeElement).toBe(control);
    // The follow ended with that move, so a later render leaves focus there too.
    control.blur();
    moveRow(row, 'a', 'one');
    continuity.sync();
    expect(document.activeElement).toBe(document.body);
    dispose();
  });

  it('leaves focus in a transient surface that code opened while the row waited', async () => {
    const { continuity, dispose, settle } = setup();
    let row = drawRow('a', 'one');
    row.focus();
    row = moveRow(row, 'a', 'two');
    const refuse = vi.spyOn(row, 'focus').mockImplementation(() => undefined);
    continuity.sync();
    refuse.mockRestore();
    const { button } = dialog();
    button.focus();
    settle();
    await flush();
    expect(document.activeElement).toBe(button);
    dispose();
  });

  it('stops following once disposed', () => {
    const { continuity, dispose } = setup();
    let row = drawRow('a', 'one');
    row.focus();
    dispose();
    row = moveRow(row, 'a', 'two');
    continuity.sync();
    expect(document.activeElement).toBe(document.body);
    // A row focused after disposal is not followed either.
    row.focus();
    moveRow(row, 'a', 'one');
    continuity.sync();
    expect(document.activeElement).toBe(document.body);
  });
});

describe('revealRowInScroller (HS2-Z974RD)', () => {
  function geometry(row: HTMLElement, top: number, height = 40) {
    const scroller = row.parentElement!;
    vi.spyOn(scroller, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 100, 300, 200));
    vi.spyOn(row, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, top, 300, height));
    scroller.scrollTop = 500;
    return scroller;
  }

  it('scrolls only the lane, by the least distance, and not when the row is in view', () => {
    const row = drawRow('a', 'one');
    const inView = geometry(row, 150);
    revealRowInScroller(row);
    expect(inView.scrollTop).toBe(500);

    vi.restoreAllMocks();
    const above = geometry(row, 60);
    revealRowInScroller(row);
    expect(above.scrollTop).toBe(460);

    vi.restoreAllMocks();
    const below = geometry(row, 290);
    revealRowInScroller(row);
    expect(below.scrollTop).toBe(530);

    // A row taller than the lane aligns its top rather than its bottom.
    vi.restoreAllMocks();
    const tall = geometry(row, 320, 400);
    revealRowInScroller(row);
    expect(tall.scrollTop).toBe(720);
  });

  it('leaves a row outside any ticket scroller where it is', () => {
    const row = document.createElement('div');
    document.body.append(row);
    expect(() => {
      revealRowInScroller(row);
    }).not.toThrow();
  });

  it('reveals the row it moves focus to', () => {
    const continuity = createTicketRowFocusContinuity(document, () => Promise.resolve()),
      dispose = continuity.wire(document.body);
    let row = drawRow('a', 'one');
    row.focus();
    row = moveRow(row, 'a', 'two');
    const lane = geometry(row, 290);
    continuity.sync();
    expect(document.activeElement).toBe(row);
    expect(lane.scrollTop).toBe(530);
    dispose();
  });
});
