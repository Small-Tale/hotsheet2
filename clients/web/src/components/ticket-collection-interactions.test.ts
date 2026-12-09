import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import {
  type TicketCollectionBindings,
  type TicketCollectionMenu,
  wireTicketCollection,
} from './ticket-collection-interactions';

interface Registration {
  root: unknown;
  event: string;
  selector: string;
  handle: (event: Event, target: Element) => unknown;
}
const registrations = vi.hoisted(() => [] as Registration[]);
vi.mock('kerfjs', async (original) => ({
  ...(await original<typeof import('kerfjs')>()),
  delegate: (root: unknown, event: string, selector: string, handle: Registration['handle']) => {
    registrations.push({ root, event, selector, handle });
    return () => undefined;
  },
}));
const rowSelector = '[data-action="select-ticket-row"]';
function handler(event: string, selector: string) {
  const found = registrations.find((item) => item.event === event && item.selector === selector);
  expect(found, `${event} ${selector}`).toBeDefined();
  return found!.handle;
}
const rows = new Map<string, HTMLElement>();
function row(slug: string) {
  const element = {
    dataset: { ticketSlug: slug },
    closest: () => null,
    focus: () => focused.push(slug),
  } as unknown as HTMLElement;
  rows.set(slug, element);
  return element;
}
/** A row drawn with a selection key (HS2-0SB96H): two sources' rows can share `slug`. */
function keyedRow(key: string, slug: string) {
  const element = {
    dataset: { ticketKey: key, ticketSlug: slug },
    closest: () => null,
    focus: () => focused.push(key),
  } as unknown as HTMLElement;
  rows.set(key, element);
  return element;
}
/** Listeners the wiring adds on the root itself (the keyboard menu's `keyup` release, HS2-QF2D1F). */
const rootListeners = new Map<string, () => void>();
const root = {
  addEventListener: (type: string, listener: () => void) => rootListeners.set(type, listener),
  removeEventListener: (type: string) => rootListeners.delete(type),
  querySelector: (selector: string) => {
    const key = /data-ticket-key="([^"]+)"/.exec(selector)?.[1];
    if (key) return rows.get(key) ?? null;
    const slug = /data-ticket-slug="([^"]+)"/.exec(selector)?.[1];
    return slug ? (rows.get(slug) ?? null) : null;
  },
} as unknown as HTMLElement;
/** A plain event record; `insideControl` makes its target sit inside a nested control. */
const event = (type: string, init: Record<string, unknown> = {}, insideControl = false) =>
  ({
    type,
    target: { closest: () => (insideControl ? {} : null) },
    shiftKey: false,
    metaKey: false,
    ctrlKey: false,
    preventDefault: vi.fn(),
    stopPropagation: vi.fn(),
    stopImmediatePropagation: vi.fn(),
    ...init,
  }) as unknown as Event;
const focused: string[] = [];

function bindings(selected: string[] = []) {
  let menu: TicketCollectionMenu | undefined;
  const value = {
    selectedKeys: () => selected,
    selectionOrder: () => ['A', 'B', 'C'],
    select: vi.fn(),
    isSelectAll: (keyboard: KeyboardEvent) => keyboard.metaKey && keyboard.key === 'a',
    selectAll: vi.fn(),
    selectColumn: vi.fn(),
    openReader: vi.fn(),
    contextMenu: () => menu,
    setContextMenu: vi.fn((next: TicketCollectionMenu | undefined) => {
      menu = next;
    }),
    onContextField: vi.fn(),
    onContextAction: vi.fn(),
  } satisfies TicketCollectionBindings;
  return value;
}

beforeEach(() => {
  registrations.length = 0;
  rows.clear();
  rootListeners.clear();
  focused.length = 0;
  vi.stubGlobal('window', { innerWidth: 1440, innerHeight: 900 });
  vi.stubGlobal('CSS', { escape: (value: string) => value });
});
afterEach(() => vi.unstubAllGlobals());

describe('wireTicketCollection (HS2-RWY78R)', () => {
  it('selects with click modifiers but ignores the row Up Next star', () => {
    const state = bindings();
    wireTicketCollection(root, state);
    const click = handler('click', rowSelector);
    click(event('click', { shiftKey: true }), row('B'));
    expect(state.select).toHaveBeenCalledWith(
      'B',
      { range: true, toggle: false },
      ['A', 'B', 'C'],
      rows.get('B'),
      expect.anything(),
    );
    click(event('click', {}, true), row('C'));
    expect(state.select).toHaveBeenCalledOnce();
  });

  it('ranges over the collapsed-inclusive order but steps arrows over visible rows (HS2-XX6HHA)', () => {
    // B and C are drawn; a collapsed group's hidden G1 and G2 sit between them.
    const state = { ...bindings(), selectionOrder: () => ['B', 'C'], rangeOrder: () => ['B', 'G1', 'G2', 'C'] };
    wireTicketCollection(root, state);
    const keydown = handler('keydown', rowSelector),
      click = handler('click', rowSelector);
    row('C');
    keydown(event('keydown', { key: 'ArrowDown', shiftKey: true }), row('B'));
    // The arrow lands on the next drawn row, never a hidden member.
    expect(focused).toEqual(['C']);
    expect(state.select).toHaveBeenLastCalledWith(
      'C',
      { range: true },
      ['B', 'G1', 'G2', 'C'],
      rows.get('C'),
      expect.anything(),
    );
    keydown(event('keydown', { key: 'ArrowUp' }), rows.get('C')!);
    expect(state.select).toHaveBeenLastCalledWith('B', { range: false }, ['B', 'C'], rows.get('B'), expect.anything());
    click(event('click', { shiftKey: true }), rows.get('C')!);
    expect(state.select.mock.lastCall?.[2]).toEqual(['B', 'G1', 'G2', 'C']);
    click(event('click', { metaKey: true }), rows.get('C')!);
    expect(state.select.mock.lastCall?.[2]).toEqual(['B', 'C']);
  });

  it('walks arrows to the adjacent row, select-all, and Enter toggle', () => {
    const state = bindings();
    wireTicketCollection(root, state);
    const keydown = handler('keydown', rowSelector);
    row('A');
    row('C');
    keydown(event('keydown', { key: 'ArrowDown', shiftKey: true }), row('B'));
    expect(focused).toEqual(['C']);
    expect(state.select).toHaveBeenLastCalledWith(
      'C',
      { range: true },
      ['A', 'B', 'C'],
      rows.get('C'),
      expect.anything(),
    );
    keydown(event('keydown', { key: 'ArrowUp' }), rows.get('A')!);
    // The top row clamps to itself.
    expect(state.select).toHaveBeenLastCalledWith(
      'A',
      { range: false },
      ['A', 'B', 'C'],
      rows.get('A'),
      expect.anything(),
    );
    keydown(event('keydown', { key: 'a', metaKey: true }), rows.get('A')!);
    expect(state.selectAll).toHaveBeenCalledOnce();
    keydown(event('keydown', { key: 'Enter', metaKey: true }), rows.get('A')!);
    expect(state.select).toHaveBeenLastCalledWith(
      'A',
      { range: false, toggle: true },
      ['A', 'B', 'C'],
      rows.get('A'),
      expect.anything(),
    );
  });

  it('opens a context menu, selecting an unselected row first, then routes field and action choices', () => {
    const state = bindings(['A', 'B']);
    wireTicketCollection(root, state);
    const contextmenu = handler('contextmenu', rowSelector);
    contextmenu(event('contextmenu', { clientX: 10, clientY: 20 }), row('A'));
    expect(state.select).not.toHaveBeenCalled();
    expect(state.contextMenu()).toMatchObject({ ticketKey: 'A' });
    const field = { dataset: { contextField: 'priority', contextValue: 'high' } } as unknown as Element;
    handler('click', '[data-context-field]')(event('click'), field);
    expect(state.onContextField).toHaveBeenCalledWith('priority', 'high', ['A', 'B']);
    expect(state.contextMenu()).toBeUndefined();
    // A stale action after the menu closed does nothing.
    const action = { dataset: { contextAction: 'Archive ticket' } } as unknown as Element;
    handler('click', '[data-context-action]')(event('click'), action);
    expect(state.onContextAction).not.toHaveBeenCalled();
    contextmenu(event('contextmenu', { clientX: 10, clientY: 20 }), row('C'));
    expect(state.select).toHaveBeenCalledWith('C', {}, ['A', 'B', 'C'], rows.get('C'), expect.anything());
    handler('click', '[data-context-action]')(event('click'), action);
    expect(state.onContextAction).toHaveBeenCalledWith('Archive ticket', ['A', 'B'], 'C');
    contextmenu(event('contextmenu', { clientX: 10, clientY: 20 }), row('A'));
    handler('click', '[data-context-action]')(event('click'), {
      dataset: { contextAction: 'Copy ticket IDs' },
    } as unknown as Element);
    expect(state.onContextAction).toHaveBeenCalledWith('Copy ticket IDs', ['A', 'B'], 'A');
  });

  it('opens a focused row’s menu from Shift+F10 or the context-menu key, anchored to the row (HS2-QF2D1F)', () => {
    const state = bindings(['B']);
    const dispose = wireTicketCollection(root, state);
    const keydown = handler('keydown', rowSelector),
      contextmenu = handler('contextmenu', rowSelector),
      box = { left: 40, top: 100, right: 400, bottom: 132, width: 360, height: 32 },
      anchored = (slug: string) => Object.assign(row(slug), { getBoundingClientRect: () => box });
    // An unselected row is selected first, as a secondary click does; the menu anchors to the row.
    const keyPrevented = vi.fn(),
      first = event('keydown', { key: 'F10', shiftKey: true, preventDefault: keyPrevented }),
      a = anchored('A');
    keydown(first, a);
    expect(keyPrevented).toHaveBeenCalled();
    expect(state.select).toHaveBeenCalledWith('A', {}, ['A', 'B', 'C'], a, first);
    expect(state.setContextMenu).toHaveBeenCalledOnce();
    expect(state.contextMenu()).toEqual({
      x: 40,
      y: 132,
      trigger: { element: a, placement: 'bottom-start' },
      ticketKey: 'A',
    });
    // Chromium's own contextmenu for the same key only suppresses the browser menu: no second open.
    const echoPrevented = vi.fn();
    contextmenu(event('contextmenu', { clientX: 60, clientY: 116, preventDefault: echoPrevented }), a);
    expect(echoPrevented).toHaveBeenCalled();
    expect(state.setContextMenu).toHaveBeenCalledOnce();
    // WebKit sends none: the key coming back up re-arms pointer menus, so the next right-click opens.
    keydown(event('keydown', { key: 'ContextMenu' }), anchored('B'));
    expect(state.select).toHaveBeenCalledOnce();
    expect(state.contextMenu()).toMatchObject({ ticketKey: 'B', trigger: { placement: 'bottom-start' } });
    rootListeners.get('keyup')!();
    contextmenu(event('contextmenu', { clientX: 10, clientY: 20 }), row('C'));
    expect(state.setContextMenu).toHaveBeenCalledTimes(3);
    expect(state.contextMenu()).toEqual({ x: 10, y: 20, ticketKey: 'C' });
    // F10 alone, or Shift with another key, is not the menu key.
    keydown(event('keydown', { key: 'F10' }), anchored('A'));
    keydown(event('keydown', { key: 'a', shiftKey: true }), anchored('A'));
    expect(state.setContextMenu).toHaveBeenCalledTimes(3);
    dispose();
    expect(rootListeners.has('keyup')).toBe(false);
  });

  it('keeps the keyboard menu off rows in a worker view and milestone inspector cards (HS2-QF2D1F)', () => {
    const state = bindings();
    wireTicketCollection(root, state);
    const keydown = handler('keydown', rowSelector);
    for (const marker of ['[data-worker-view]', '[data-milestone-signals="true"]']) {
      const card = {
        dataset: { ticketSlug: 'A' },
        closest: (selector: string) => (selector === marker ? { dataset: { milestoneSignals: 'true' } } : null),
      } as unknown as HTMLElement;
      const prevented = vi.fn();
      keydown(event('keydown', { key: 'F10', shiftKey: true, preventDefault: prevented }), card);
      expect(prevented).not.toHaveBeenCalled();
    }
    expect(state.select).not.toHaveBeenCalled();
    expect(state.setContextMenu).not.toHaveBeenCalled();
  });

  it('selects a whole column and opens the reader on double-click outside controls', () => {
    const state = bindings();
    wireTicketCollection(root, state);
    const drawn = (slug: string) => Object.assign(row(slug), { matches: () => true }),
      // HS2-3SJ5G8: a collapsed group between the rows contributes its hidden members in place.
      collapsed = {
        matches: () => false,
        getAttribute: (name: string) => (name === 'data-ticket-group-hidden-keys' ? '["H1","H2"]' : null),
      },
      column = {
        dataset: { columnId: 'done' },
        querySelectorAll: () => [drawn('A'), collapsed, drawn('B')],
      };
    handler('click', '[data-action="select-ticket-column"]')(event('click'), {
      closest: () => column,
    } as unknown as Element);
    expect(state.selectColumn).toHaveBeenCalledWith(['A', 'H1', 'H2', 'B'], ['A', 'B']);
    const dblclick = handler('dblclick', rowSelector);
    dblclick(event('dblclick'), row('B'));
    expect(state.openReader).toHaveBeenCalledWith('B', ['A', 'B', 'C'], rows.get('B'));
    dblclick(event('dblclick', {}, true), row('C'));
    expect(state.openReader).toHaveBeenCalledOnce();
  });

  it('routes an Add to Group choice to the menu’s targets and closes the menu (HS2-TX17CM)', () => {
    const state = { ...bindings(['A', 'B']), onContextGroup: vi.fn() };
    wireTicketCollection(root, state);
    const choose = handler('click', '[data-context-group]'),
      choice = (contextGroup?: string) => ({ dataset: { contextGroup } }) as unknown as Element;
    // No open menu: nothing happens.
    choose(event('click'), choice('Board'));
    expect(state.onContextGroup).not.toHaveBeenCalled();
    handler('contextmenu', rowSelector)(event('contextmenu', { clientX: 10, clientY: 20 }), row('A'));
    choose(event('click'), choice('Board'));
    expect(state.onContextGroup).toHaveBeenCalledWith('Board', ['A', 'B']);
    expect(state.contextMenu()).toBeUndefined();
    // New Group… reports the empty choice.
    handler('contextmenu', rowSelector)(event('contextmenu', { clientX: 10, clientY: 20 }), row('A'));
    choose(event('click'), choice(''));
    expect(state.onContextGroup).toHaveBeenLastCalledWith('', ['A', 'B']);
  });

  it('leaves milestone inspector cards to the inspector: no select, reader, menu or keys (HS2-TB9YAR)', () => {
    const state = bindings();
    wireTicketCollection(root, state);
    const signals = { dataset: { milestoneSignals: 'true' } };
    const card = {
      dataset: { ticketSlug: 'B' },
      closest: (selector: string) => (selector === '[data-milestone-signals="true"]' ? signals : null),
      focus: vi.fn(),
    } as unknown as HTMLElement;
    handler('click', rowSelector)(event('click'), card);
    handler('dblclick', rowSelector)(event('dblclick'), card);
    handler('contextmenu', rowSelector)(event('contextmenu', { clientX: 4, clientY: 4 }), card);
    const preventDefault = vi.fn(),
      keydown = event('keydown', { key: 'ArrowDown', preventDefault });
    handler('keydown', rowSelector)(keydown, card);
    expect(state.select).not.toHaveBeenCalled();
    expect(state.openReader).not.toHaveBeenCalled();
    expect(state.setContextMenu).not.toHaveBeenCalled();
    expect(preventDefault).not.toHaveBeenCalled();
    // The same card in a workspace list still selects.
    handler('click', rowSelector)(event('click'), row('B'));
    expect(state.select).toHaveBeenCalledOnce();
  });

  it('acts on a single-ticket menu’s own ticket, never the workspace selection (HS2-9WXBGF)', () => {
    const state = { ...bindings(['A', 'B']), onContextGroup: vi.fn() };
    wireTicketCollection(root, state);
    // The milestone inspector opened this menu for C, with A and B selected in the list.
    state.setContextMenu({ x: 10, y: 20, ticketKey: 'C', qualifiedId: 'git:c' });
    handler('click', '[data-context-field]')(event('click'), {
      dataset: { contextField: 'priority', contextValue: 'high' },
    } as unknown as Element);
    expect(state.onContextField).toHaveBeenCalledWith('priority', 'high', ['C']);
    state.setContextMenu({ x: 10, y: 20, ticketKey: 'C', qualifiedId: 'git:c' });
    handler('click', '[data-context-action]')(event('click'), {
      dataset: { contextAction: 'Archive ticket' },
    } as unknown as Element);
    expect(state.onContextAction).toHaveBeenCalledWith('Archive ticket', ['C'], 'C');
    // A list row's menu still targets the selection.
    handler('contextmenu', rowSelector)(event('contextmenu', { clientX: 10, clientY: 20 }), row('A'));
    handler('click', '[data-context-action]')(event('click'), {
      dataset: { contextAction: 'Archive ticket' },
    } as unknown as Element);
    expect(state.onContextAction).toHaveBeenLastCalledWith('Archive ticket', ['A', 'B'], 'A');
  });
});

describe('wireTicketCollection keys (HS2-0SB96H)', () => {
  it('selects, walks, and targets two sources that share a slug by their keys', () => {
    const state = { ...bindings(['github:A']), selectionOrder: () => ['git:A', 'github:A'] };
    wireTicketCollection(root, state);
    const git = keyedRow('git:A', 'HS2-SAME'),
      github = keyedRow('github:A', 'HS2-SAME');
    handler('click', rowSelector)(event('click', { metaKey: true }), github);
    expect(state.select).toHaveBeenLastCalledWith(
      'github:A',
      { range: false, toggle: true },
      ['git:A', 'github:A'],
      github,
      expect.anything(),
    );
    // Arrow Up from the GitHub row lands on the git row, found by its key rather than the shared slug.
    handler('keydown', rowSelector)(event('keydown', { key: 'ArrowUp' }), github);
    expect(focused).toEqual(['git:A']);
    expect(state.select).toHaveBeenLastCalledWith(
      'git:A',
      { range: false },
      ['git:A', 'github:A'],
      git,
      expect.anything(),
    );
    // A menu on the selected GitHub row targets only its key, never the git sibling.
    handler('contextmenu', rowSelector)(event('contextmenu', { clientX: 4, clientY: 4 }), github);
    expect(state.contextMenu()).toMatchObject({ ticketKey: 'github:A' });
    handler('click', '[data-context-action]')(event('click'), {
      dataset: { contextAction: 'Archive ticket' },
    } as unknown as Element);
    expect(state.onContextAction).toHaveBeenLastCalledWith('Archive ticket', ['github:A'], 'github:A');
  });
});
