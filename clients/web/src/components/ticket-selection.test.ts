import { describe, expect, it } from 'vitest';

import {
  adjacentTicketSlug,
  collectionTicketSlugs,
  decodeHiddenTicketSlugs,
  type DrawnTicketEntry,
  encodeHiddenTicketSlugs,
  isPlainTicketReselection,
  pruneTicketSelection,
  selectAllTickets,
  updateGroupSelection,
  updateTicketSelection,
} from './ticket-selection';

describe('HS2-3SJ5G8 Select All includes tickets in collapsed groups', () => {
  it('collects drawn rows and collapsed members in drawn order, mixing collapsed and expanded groups', () => {
    const entries = [
      { slug: 'HS2-A' },
      { hiddenSlugs: ['HS2-B', 'HS2-C'] }, // collapsed group
      { slug: 'HS2-D' }, // expanded group's rows are ordinary drawn rows
      { slug: 'HS2-E' },
      { hiddenSlugs: ['HS2-F'] },
      { slug: 'HS2-G' },
    ];
    const all = collectionTicketSlugs(entries);
    expect(all).toEqual(['HS2-A', 'HS2-B', 'HS2-C', 'HS2-D', 'HS2-E', 'HS2-F', 'HS2-G']);
    const state = selectAllTickets(all, ['HS2-A', 'HS2-D', 'HS2-E', 'HS2-G']);
    expect([...state.selected]).toEqual(all);
    expect(state.anchor).toBe('HS2-A');
  });

  it('selects every member of an all-collapsed column and anchors on the first when nothing is drawn', () => {
    const all = collectionTicketSlugs([{ hiddenSlugs: ['HS2-B', 'HS2-C'] }, { hiddenSlugs: ['HS2-D'] }]);
    expect(all).toEqual(['HS2-B', 'HS2-C', 'HS2-D']);
    const state = selectAllTickets(all, []);
    expect([...state.selected]).toEqual(all);
    expect(state.anchor).toBe('HS2-B');
  });

  it('anchors on the first drawn row when a collapsed group comes first', () => {
    const all = collectionTicketSlugs([{ hiddenSlugs: ['HS2-B'] }, { slug: 'HS2-C' }]);
    expect(selectAllTickets(all, ['HS2-C']).anchor).toBe('HS2-C');
    // A reachable slug outside the selection is never the anchor.
    expect(selectAllTickets(all, ['HS2-X', 'HS2-C']).anchor).toBe('HS2-C');
  });

  it('selects nothing in an empty column, and an empty collapsed group adds nothing', () => {
    expect(collectionTicketSlugs([])).toEqual([]);
    expect(collectionTicketSlugs([{ hiddenSlugs: [] }])).toEqual([]);
    const state = selectAllTickets([], []);
    expect(state.selected.size).toBe(0);
    expect(state.anchor).toBeUndefined();
  });

  it('never selects a ticket twice', () => {
    expect(collectionTicketSlugs([{ slug: 'HS2-A' }, { hiddenSlugs: ['HS2-A', 'HS2-B', 'HS2-B'] }])).toEqual([
      'HS2-A',
      'HS2-B',
    ]);
  });

  it('deselects a hidden member with a toggle and reselects it, and a plain click replaces the whole selection', () => {
    const all = collectionTicketSlugs([{ slug: 'HS2-A' }, { hiddenSlugs: ['HS2-B', 'HS2-C'] }, { slug: 'HS2-D' }]);
    let state = selectAllTickets(all, ['HS2-A', 'HS2-D']);
    state = updateTicketSelection(all, state, 'HS2-B', { toggle: true });
    expect([...state.selected]).toEqual(['HS2-A', 'HS2-C', 'HS2-D']);
    state = updateTicketSelection(all, state, 'HS2-B', { toggle: true });
    expect(new Set(state.selected)).toEqual(new Set(all));
    // A plain click on a drawn row deselects everything else, hidden members included.
    state = updateTicketSelection(['HS2-A', 'HS2-D'], state, 'HS2-D');
    expect([...state.selected]).toEqual(['HS2-D']);
    // Select All again after deselecting takes every ticket once more.
    expect([...selectAllTickets(all, ['HS2-A', 'HS2-D']).selected]).toEqual(all);
  });

  it('round-trips hidden member slugs and treats a missing or malformed value as none', () => {
    const slugs = ['HS2-A', 'gh:owner/repo#12', 'with space'];
    expect(decodeHiddenTicketSlugs(encodeHiddenTicketSlugs(slugs))).toEqual(slugs);
    expect(decodeHiddenTicketSlugs(undefined)).toEqual([]);
    expect(decodeHiddenTicketSlugs('')).toEqual([]);
    expect(decodeHiddenTicketSlugs('not json')).toEqual([]);
    expect(decodeHiddenTicketSlugs('{"a":1}')).toEqual([]);
    expect(decodeHiddenTicketSlugs('["HS2-A", 3, "", null]')).toEqual(['HS2-A']);
  });
});

const slugs = ['HS2-A', 'HS2-B', 'HS2-C', 'HS2-D'];

describe('ticket selection', () => {
  it('replaces, toggles, and extends a contiguous range from a stable anchor', () => {
    let state = updateTicketSelection(slugs, { selected: new Set() }, 'HS2-B');
    expect([...state.selected]).toEqual(['HS2-B']);
    state = updateTicketSelection(slugs, state, 'HS2-D', { toggle: true });
    expect([...state.selected]).toEqual(['HS2-B', 'HS2-D']);
    state = updateTicketSelection(slugs, state, 'HS2-B', { range: true });
    expect([...state.selected]).toEqual(['HS2-B', 'HS2-C', 'HS2-D']);
    expect(state.anchor).toBe('HS2-D');
  });

  it('supports select all, bounded keyboard movement, and unknown rows safely', () => {
    expect([...selectAllTickets(slugs).selected]).toEqual(slugs);
    expect(adjacentTicketSlug(slugs, 'HS2-A', -1)).toBe('HS2-A');
    expect(adjacentTicketSlug(slugs, 'HS2-C', 1)).toBe('HS2-D');
    const state = { anchor: 'HS2-A', selected: new Set(['HS2-A']) };
    expect(updateTicketSelection(slugs, state, 'missing')).toBe(state);
  });

  it('falls back to one ticket when a range anchor is outside the active column', () => {
    const state = { anchor: 'HS2-A', selected: new Set(['HS2-A']) };
    expect([...updateTicketSelection(['HS2-C', 'HS2-D'], state, 'HS2-D', { range: true }).selected]).toEqual(['HS2-D']);
  });

  it('only treats a plain activation of the one loaded selection as a no-op', () => {
    expect(isPlainTicketReselection(['HS2-A'], 'HS2-A', 'HS2-A')).toBe(true);
    expect(isPlainTicketReselection(['HS2-A'], undefined, 'HS2-A')).toBe(false);
    expect(isPlainTicketReselection(['HS2-A', 'HS2-B'], 'HS2-A', 'HS2-A')).toBe(false);
    expect(isPlainTicketReselection(['HS2-A'], 'HS2-A', 'HS2-A', { toggle: true })).toBe(false);
    expect(isPlainTicketReselection(['HS2-A'], 'HS2-A', 'HS2-A', { range: true })).toBe(false);
  });
});

describe('HS2-3GHMPB selecting a group from its frame', () => {
  // Drawn order: a, then group g (b, c; c could be collapsed), then d, e.
  const order = ['a', 'b', 'c', 'd', 'e'];
  const members = ['b', 'c'];
  const state = (anchor: string | undefined, selected: string[]) => ({ anchor, selected: new Set(selected) });
  const selected = (next: { selected: ReadonlySet<string> }) => [...next.selected].sort();

  it('replaces the selection with exactly the members and anchors on the first', () => {
    const next = updateGroupSelection(order, state('e', ['a', 'e']), members);
    expect(selected(next)).toEqual(['b', 'c']);
    expect(next.anchor).toBe('b');
  });

  it('toggles: adds the rest, then removes all members, keeping other selections', () => {
    const added = updateGroupSelection(order, state('a', ['a', 'b']), members, { toggle: true });
    expect(selected(added)).toEqual(['a', 'b', 'c']);
    const removed = updateGroupSelection(order, added, members, { toggle: true });
    expect(selected(removed)).toEqual(['a']);
    // Empty, then refill.
    const refilled = updateGroupSelection(order, state(undefined, []), members, { toggle: true });
    expect(selected(refilled)).toEqual(['b', 'c']);
  });

  it('extends a range from the anchor through the members in either direction', () => {
    expect(selected(updateGroupSelection(order, state('a', ['a']), members, { range: true }))).toEqual(['a', 'b', 'c']);
    const before = updateGroupSelection(order, state('e', ['e']), members, { range: true });
    expect(selected(before)).toEqual(['b', 'c', 'd', 'e']);
    expect(before.anchor).toBe('e');
    // Range with toggle adds to what is selected.
    expect(
      selected(updateGroupSelection(order, state('e', ['a', 'e']), members, { range: true, toggle: true })),
    ).toEqual(['a', 'b', 'c', 'd', 'e']);
  });

  it('includes a collapsed group member the order lists, and one it does not draw', () => {
    const collapsedOrder = ['a', 'b', 'c', 'd'];
    expect(selected(updateGroupSelection(collapsedOrder, state('a', ['a']), ['b', 'c', 'x'], { range: true }))).toEqual(
      ['a', 'b', 'c', 'x'],
    );
  });

  it('falls back to a plain selection without a usable anchor, and ignores an empty group', () => {
    expect(selected(updateGroupSelection(order, state('gone', ['a']), members, { range: true }))).toEqual(['b', 'c']);
    const unchanged = state('a', ['a']);
    expect(updateGroupSelection(order, unchanged, [], { toggle: true })).toBe(unchanged);
  });
});

describe('HS2-XX6HHA a range across a collapsed group takes its hidden members', () => {
  // A collection drawn as rows and collapsed groups: the order a range runs over keeps each
  // collapsed group's members where the group sits (the column reads them from the DOM, the list
  // from its group-clustered tickets).
  const order = (entries: DrawnTicketEntry[]) => collectionTicketSlugs(entries);
  const range = (ordered: string[], anchor: string, slug: string) => [
    ...updateTicketSelection(ordered, { anchor, selected: new Set([anchor]) }, slug, { range: true }).selected,
  ];

  it('includes a collapsed group at the start, middle and end of the range', () => {
    const middle = order([{ slug: 'a' }, { hiddenSlugs: ['g1', 'g2'] }, { slug: 'b' }]);
    expect(range(middle, 'a', 'b')).toEqual(['a', 'g1', 'g2', 'b']);
    const start = order([{ hiddenSlugs: ['g1', 'g2'] }, { slug: 'a' }, { slug: 'b' }]);
    // From a visible row back to the first visible row before it takes nothing hidden past it.
    expect(range(start, 'b', 'a')).toEqual(['a', 'b']);
    expect(range(start, 'g1', 'b')).toEqual(['g1', 'g2', 'a', 'b']);
    const end = order([{ slug: 'a' }, { slug: 'b' }, { hiddenSlugs: ['g1', 'g2'] }]);
    expect(range(end, 'a', 'b')).toEqual(['a', 'b']);
    expect(range(end, 'b', 'g2')).toEqual(['b', 'g1', 'g2']);
  });

  it('keeps an anchor that a later collapse hid, ranging from where it sits', () => {
    const ordered = order([{ slug: 'a' }, { hiddenSlugs: ['g1', 'g2'] }, { slug: 'b' }, { slug: 'c' }]);
    expect(range(ordered, 'g2', 'c')).toEqual(['g2', 'b', 'c']);
    expect(range(ordered, 'g1', 'a')).toEqual(['a', 'g1']);
  });
});

describe('HS2-YAME3D selection anchor pruning across live refreshes and filter changes', () => {
  type State = { anchor?: string; selected: string[] };
  const live = (...slugs: string[]) => new Set(slugs);
  /** A Shift click on `slug` in `order`, from a pruned state, as the row handler runs it. */
  const shift = (order: string[], state: State, slug: string, toggle = false): State => {
    const next = updateTicketSelection(order, { anchor: state.anchor, selected: new Set(state.selected) }, slug, {
      range: true,
      toggle,
    });
    return { anchor: next.anchor, selected: [...next.selected] };
  };
  const click = (order: string[], state: State, slug: string, toggle = false): State => {
    const next = updateTicketSelection(order, { anchor: state.anchor, selected: new Set(state.selected) }, slug, {
      toggle,
    });
    return { anchor: next.anchor, selected: [...next.selected] };
  };

  it('prunes every combination of anchor and selected rows leaving', () => {
    const rows = live('a', 'b', 'c');
    // anchor live, selected live: unchanged.
    expect(pruneTicketSelection(rows, { anchor: 'a', selected: ['a', 'b'] })).toEqual({
      anchor: 'a',
      selected: ['a', 'b'],
    });
    // anchor live, some selected rows gone: they drop in order, the anchor stays.
    expect(pruneTicketSelection(rows, { anchor: 'b', selected: ['x', 'b', 'y', 'c'] })).toEqual({
      anchor: 'b',
      selected: ['b', 'c'],
    });
    // anchor live and toggled off, every selected row gone: the anchor still ranges.
    expect(pruneTicketSelection(rows, { anchor: 'c', selected: ['x'] })).toEqual({ anchor: 'c', selected: [] });
    // anchor gone while selected: both drop.
    expect(pruneTicketSelection(rows, { anchor: 'x', selected: ['x', 'a'] })).toEqual({
      anchor: undefined,
      selected: ['a'],
    });
    // anchor gone after it was toggled off: the selection is untouched but the anchor clears.
    expect(pruneTicketSelection(rows, { anchor: 'x', selected: ['a', 'b'] })).toEqual({
      anchor: undefined,
      selected: ['a', 'b'],
    });
    // no anchor, nothing selected, and an empty refresh: nothing to keep.
    expect(pruneTicketSelection(rows, { selected: [] })).toEqual({ anchor: undefined, selected: [] });
    expect(pruneTicketSelection(live(), { anchor: 'a', selected: ['a', 'b'] })).toEqual({
      anchor: undefined,
      selected: [],
    });
  });

  it('is idempotent across repeated refreshes with the same rows', () => {
    const rows = live('a', 'c');
    const once = pruneTicketSelection(rows, { anchor: 'b', selected: ['a', 'b', 'c'] });
    expect(pruneTicketSelection(rows, once)).toEqual(once);
    expect(pruneTicketSelection(rows, pruneTicketSelection(rows, once))).toEqual({
      anchor: undefined,
      selected: ['a', 'c'],
    });
  });

  it('a Shift click after the refresh removed the anchor is a plain selection that re-anchors', () => {
    let state: State = { anchor: 'b', selected: ['b', 'c', 'd'] };
    state = pruneTicketSelection(live('a', 'c', 'd', 'e'), state);
    expect(state).toEqual({ anchor: undefined, selected: ['c', 'd'] });
    state = shift(['a', 'c', 'd', 'e'], state, 'e');
    expect(state).toEqual({ anchor: 'e', selected: ['e'] });
    // The new anchor ranges normally on the next Shift click.
    expect(shift(['a', 'c', 'd', 'e'], state, 'c').selected).toEqual(['c', 'd', 'e']);
  });

  it('a Shift click after the refresh removed the selected rows still ranges from a live anchor', () => {
    let state: State = { anchor: 'b', selected: ['b', 'c'] };
    // b stays, c leaves; a new row arrives between them.
    state = pruneTicketSelection(live('a', 'b', 'n', 'd'), state);
    expect(state).toEqual({ anchor: 'b', selected: ['b'] });
    expect(shift(['a', 'b', 'n', 'd'], state, 'd').selected).toEqual(['b', 'n', 'd']);
    // A toggled-off anchor whose selected rows all left still ranges after the refresh.
    let toggled: State = click(['a', 'b', 'c'], { anchor: 'a', selected: ['a', 'c'] }, 'a', true);
    expect(toggled).toEqual({ anchor: 'a', selected: ['c'] });
    toggled = pruneTicketSelection(live('a', 'b'), toggled);
    expect(toggled).toEqual({ anchor: 'a', selected: [] });
    expect(shift(['a', 'b'], toggled, 'b').selected).toEqual(['a', 'b']);
  });

  it('ranges in the refreshed order when rows were reordered out of their earlier order', () => {
    let state: State = shift(['a', 'b', 'c', 'd'], { anchor: 'a', selected: ['a'] }, 'b');
    expect(state.selected).toEqual(['a', 'b']);
    // A sort change by another writer moves a to the end; nothing left, so nothing prunes.
    state = pruneTicketSelection(live('b', 'c', 'd', 'a'), state);
    expect(state).toEqual({ anchor: 'a', selected: ['a', 'b'] });
    expect(shift(['b', 'c', 'd', 'a'], state, 'c').selected).toEqual(['c', 'd', 'a']);
  });

  it('empties, then refills: the first Shift click after the refill selects one row', () => {
    let state: State = { anchor: 'a', selected: ['a', 'b'] };
    state = pruneTicketSelection(live(), state);
    expect(state).toEqual({ anchor: undefined, selected: [] });
    // The anchor never comes back with its row: a refill is a fresh collection.
    state = pruneTicketSelection(live('a', 'b', 'c'), state);
    expect(state).toEqual({ anchor: undefined, selected: [] });
    state = shift(['a', 'b', 'c'], state, 'c');
    expect(state).toEqual({ anchor: 'c', selected: ['c'] });
    expect(shift(['a', 'b', 'c'], state, 'a').selected).toEqual(['a', 'b', 'c']);
  });

  it('a filter that changes in the middle of a range selection ranges only over the filtered rows', () => {
    const all = ['a', 'b', 'c', 'd', 'e'];
    let state = shift(all, { anchor: 'b', selected: ['b'] }, 'c');
    expect(state.selected).toEqual(['b', 'c']);
    // The filter narrows to a, b, d: the search keeps the selection, the drawn order is narrower.
    const narrow = ['a', 'b', 'd'];
    state = shift(narrow, state, 'd');
    expect(state).toEqual({ anchor: 'b', selected: ['b', 'd'] });
    // Shift with the toggle modifier adds the range to an earlier selection instead of replacing it.
    state = shift(all, { anchor: 'b', selected: ['e'] }, 'd', true);
    expect(state.selected).toEqual(['e', 'b', 'c', 'd']);
    // A filter that hides the anchor: Shift falls back to a plain selection in the filtered rows.
    const hidden = shift(['a', 'd', 'e'], { anchor: 'b', selected: ['b', 'c'] }, 'e');
    expect(hidden).toEqual({ anchor: 'e', selected: ['e'] });
    // Clearing the filter again ranges from the new anchor across every row.
    expect(shift(all, hidden, 'c').selected).toEqual(['c', 'd', 'e']);
  });
});
