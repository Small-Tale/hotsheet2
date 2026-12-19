import { afterEach, describe, expect, it, vi } from 'vitest';

import { defined } from './test-defined';
import {
  createTicketRowFocusContinuity,
  nextFollowedTicketRow,
  OWN_MOVE_WINDOW_MS,
  pagedLaneOf,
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
    expect(nextFollowedTicketRow(undefined, defined(surfaces[0]))).toBeUndefined();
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

describe('paged lane follow (HS2-ZRP82Y)', () => {
  /** A row drawn inside lane `lane` of a board laid out as `layout`, as TicketBoard renders it. */
  function drawBoardRow(key: string, lane: string, layout: 'paged' | 'grid' = 'paged') {
    let board = document.querySelector<HTMLElement>(`[data-layout="${layout}"]`);
    if (!board) {
      board = document.createElement('div');
      board.dataset.layout = layout;
      document.body.append(board);
    }
    let column = board.querySelector<HTMLElement>(`[data-column-id="${lane}"]`);
    if (!column) {
      column = document.createElement('div');
      column.dataset.columnId = lane;
      const scroller = document.createElement('div');
      scroller.dataset.ticketScrollOwner = `column:${lane}`;
      column.append(scroller);
      board.append(column);
    }
    const row = document.createElement('div');
    row.tabIndex = 0;
    row.dataset.action = 'select-ticket-row';
    row.dataset.ticketKey = key;
    row.dataset.ticketSlug = `slug-${key}`;
    column.firstElementChild!.append(row);
    return row;
  }

  function moveBoardRow(row: HTMLElement, key: string, lane: string, layout: 'paged' | 'grid' = 'paged') {
    row.remove();
    return drawBoardRow(key, lane, layout);
  }

  function setup() {
    let clock = 1_000;
    const turned: string[] = [],
      continuity = createTicketRowFocusContinuity(
        document,
        () => Promise.resolve(),
        (column) => turned.push(column),
        () => clock,
      ),
      dispose = continuity.wire(document.body);
    return {
      continuity,
      dispose,
      turned,
      advance: (ms: number) => {
        clock += ms;
      },
    };
  }

  it('reports the paged lane only inside a paged board', () => {
    expect(pagedLaneOf(drawBoardRow('a', 'milestone:one'))).toBe('milestone:one');
    expect(pagedLaneOf(drawBoardRow('b', 'milestone:one', 'grid'))).toBeUndefined();
    expect(pagedLaneOf(drawRow('c', 'loose'))).toBeUndefined();
  });

  it('turns to the new lane after the person moved the row from a dialog, and again after a later move', () => {
    const { continuity, dispose, turned } = setup();
    let row = drawBoardRow('a', 'milestone:one');
    drawBoardRow('b', 'milestone:one');
    row.focus();
    for (const lane of ['milestone:two', 'milestone:one', 'milestone:two']) {
      const { element } = dialog();
      element.dispatchEvent(new Event('close'));
      row = moveBoardRow(row, 'a', lane);
      continuity.sync();
      expect(document.activeElement).toBe(row);
      expect(turned.at(-1)).toBe(lane);
      element.remove();
    }
    expect(turned).toHaveLength(3);
    dispose();
  });

  it('turns after a key press or a press outside the row, such as a menu item', () => {
    const { continuity, dispose, turned } = setup();
    let row = drawBoardRow('a', 'milestone:one');
    row.focus();
    row.dispatchEvent(new KeyboardEvent('keydown', { key: 'z', metaKey: true, bubbles: true }));
    row = moveBoardRow(row, 'a', 'milestone:two');
    continuity.sync();
    expect(turned).toEqual(['milestone:two']);
    const menu = document.createElement('div');
    menu.setAttribute('role', 'menu');
    const item = document.createElement('button');
    menu.append(item);
    document.body.append(menu);
    item.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    row = moveBoardRow(row, 'a', 'milestone:one');
    continuity.sync();
    expect(document.activeElement).toBe(row);
    expect(turned).toEqual(['milestone:two', 'milestone:one']);
    dispose();
  });

  it('keeps the page for a move made elsewhere, after the window, inside the same lane, or off a paged board', () => {
    const { continuity, dispose, turned, advance } = setup();
    let row = drawBoardRow('a', 'milestone:one');
    // Choosing the row by pointer starts the follow; that press moves nothing.
    row.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    row.focus();
    row = moveBoardRow(row, 'a', 'milestone:two');
    continuity.sync();
    expect(document.activeElement).toBe(row);
    // An own press long before the move no longer counts.
    row.dispatchEvent(new KeyboardEvent('keydown', { key: 'x', bubbles: true }));
    advance(OWN_MOVE_WINDOW_MS + 1);
    row = moveBoardRow(row, 'a', 'milestone:one');
    continuity.sync();
    // A redraw in the same lane is not a lane move.
    row.dispatchEvent(new KeyboardEvent('keydown', { key: 'x', bubbles: true }));
    row = moveBoardRow(row, 'a', 'milestone:one');
    continuity.sync();
    expect(document.activeElement).toBe(row);
    expect(turned).toEqual([]);
    dispose();
    document.body.replaceChildren();
    const grid = setup();
    let gridRow = drawBoardRow('g', 'milestone:one', 'grid');
    gridRow.focus();
    gridRow.dispatchEvent(new KeyboardEvent('keydown', { key: 'x', bubbles: true }));
    gridRow = moveBoardRow(gridRow, 'g', 'milestone:two', 'grid');
    grid.continuity.sync();
    expect(document.activeElement).toBe(gridRow);
    expect(grid.turned).toEqual([]);
    grid.dispose();
  });

  it('forgets an earlier press once another row is chosen', () => {
    const { continuity, dispose, turned } = setup();
    const first = drawBoardRow('a', 'milestone:one');
    let second = drawBoardRow('b', 'milestone:one');
    first.focus();
    first.dispatchEvent(new KeyboardEvent('keydown', { key: 'x', bubbles: true }));
    second.dispatchEvent(new PointerEvent('pointerdown', { bubbles: true }));
    second.focus();
    second = moveBoardRow(second, 'b', 'milestone:two');
    continuity.sync();
    expect(document.activeElement).toBe(second);
    expect(turned).toEqual([]);
    dispose();
  });
});
