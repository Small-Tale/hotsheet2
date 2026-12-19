import { describe, expect, it } from 'vitest';

import {
  compareFocusMilestones,
  DEFAULT_FOCUS_MILESTONE_COUNT,
  defaultFocusMilestones,
  effectiveMilestoneFocus,
  focusedMilestoneLanes,
  type FocusMilestone,
  focusMilestones,
  isMilestoneFocusView,
  loadMilestoneFocus,
  matchesMilestoneFocus,
  type MilestoneFocus,
  milestoneFocusChoices,
  milestoneLanes,
  OTHER_MILESTONES_LANE_ID,
  parseMilestoneFocus,
  pinnedFocusMilestones,
  saveMilestoneFocus,
  withMilestoneFocus,
} from './milestone-focus';

const milestone = (id: string, title: string, due_on?: string, state: FocusMilestone['state'] = 'open') => ({
  id,
  title,
  ...(due_on ? { due_on } : {}),
  state,
});

const stable = milestone('m-stable', '1.0 Stable', '2030-03-01');
const next = milestone('m-next', '1.1', '2030-06-01');
const later = milestone('m-later', '1.2', '2030-09-01');
const undatedB = milestone('m-docs', 'Docs refresh');
const undatedA = milestone('m-api', 'api cleanup');
const shipped = milestone('m-shipped', 'Public Beta 2', '2029-12-01', 'closed');
const registry = [stable, next, later, undatedB, undatedA, shipped];
const allPins = registry.map(({ id }) => id);

describe('pinned milestone order (HS2-HC6CVE)', () => {
  it('sorts latest due date first, undated last, then by title and id', () => {
    expect([undatedB, stable, undatedA, later, next].sort(compareFocusMilestones).map(({ title }) => title)).toEqual([
      '1.2',
      '1.1',
      '1.0 Stable',
      'api cleanup',
      'Docs refresh',
    ]);
    // Titles compare case-insensitively and numerically; ids break exact ties deterministically.
    const ten = milestone('b', 'Sprint 10'),
      nine = milestone('c', 'sprint 9'),
      twin = milestone('a', 'Sprint 10');
    expect([ten, nine, twin].sort(compareFocusMilestones).map(({ id }) => id)).toEqual(['c', 'a', 'b']);
    expect(compareFocusMilestones(ten, ten)).toBe(0);
  });

  it('ignores the shared Settings order and the order pins were made in', () => {
    const shuffled = [later, undatedA, stable, next];
    expect(
      pinnedFocusMilestones(shuffled, ['m-stable', 'm-api', 'm-later', 'm-next'], 'all').map(({ id }) => id),
    ).toEqual(['m-later', 'm-next', 'm-stable', 'm-api']);
  });
});

describe('closed-milestone eligibility per view', () => {
  it('keeps a closed pinned milestone in Archive, Trash and custom views and hides it in Queue and Backlog', () => {
    // HS2-FTX6RC (maintainer answer 2026-12-16): views that can hold finished tickets keep closed pins.
    for (const view of ['archive', 'trash', 'custom:mine'] as const)
      expect(pinnedFocusMilestones(registry, allPins, view).map(({ id }) => id)).toContain('m-shipped');
    expect(pinnedFocusMilestones(registry, allPins, 'all').map(({ id }) => id)).not.toContain('m-shipped');
    expect(pinnedFocusMilestones(registry, allPins, 'backlog').map(({ id }) => id)).not.toContain('m-shipped');
  });

  it('places the closed milestone by its due date among the Archive lanes', () => {
    expect(pinnedFocusMilestones(registry, allPins, 'archive').map(({ id }) => id)).toEqual([
      'm-later',
      'm-next',
      'm-stable',
      'm-shipped',
      'm-api',
      'm-docs',
    ]);
  });

  it('keeps conflicted and unknown milestones, which are not closed', () => {
    const conflicted = milestone('m-conflict', 'Conflict', '2030-01-01', 'conflicted');
    const unknown = milestone('m-unknown', 'Unknown', undefined, 'unknown');
    expect(pinnedFocusMilestones([conflicted, unknown], ['m-conflict', 'm-unknown'], 'all')).toHaveLength(2);
  });

  it('skips unpinned milestones and pins the registry no longer lists', () => {
    expect(pinnedFocusMilestones(registry, ['m-next', 'm-deleted'], 'all').map(({ id }) => id)).toEqual(['m-next']);
    expect(pinnedFocusMilestones(registry, [], 'all')).toEqual([]);
    expect(pinnedFocusMilestones([], allPins, 'all')).toEqual([]);
  });

  it('focuses every ticket view but not the parsing-errors list or the All Tickets search (HS2-FTX6RC)', () => {
    for (const view of ['errors', 'all-tickets'] as const) {
      expect(isMilestoneFocusView(view)).toBe(false);
      expect(pinnedFocusMilestones(registry, allPins, view)).toEqual([]);
    }
    for (const view of ['all', 'backlog', 'archive', 'trash', 'custom:mine'] as const)
      expect(isMilestoneFocusView(view)).toBe(true);
  });
});

describe('lane partitioning', () => {
  const ticket = (slug: string, milestoneId?: string) => ({ slug, ...(milestoneId ? { milestone: milestoneId } : {}) });
  const tickets = [
    ticket('A', 'm-next'),
    ticket('B'),
    ticket('C', 'm-later'),
    ticket('D', 'm-docs'),
    ticket('E', 'm-next'),
    ticket('F', 'm-shipped'),
  ];

  it('gives each pinned milestone a lane in order, then Other Milestones with unpinned and unassigned tickets', () => {
    const lanes = milestoneLanes(tickets, pinnedFocusMilestones(registry, ['m-next', 'm-later', 'm-shipped'], 'all'));
    expect(lanes.map(({ id, title }) => [id, title])).toEqual([
      ['milestone:m-later', '1.2'],
      ['milestone:m-next', '1.1'],
      [OTHER_MILESTONES_LANE_ID, 'Other Milestones'],
    ]);
    expect(lanes.map((lane) => lane.tickets.map(({ slug }) => slug))).toEqual([['C'], ['A', 'E'], ['B', 'D', 'F']]);
    expect(lanes.at(-1)?.milestoneId).toBeUndefined();
    expect(lanes[0]?.milestoneId).toBe('m-later');
  });

  it('gives a closed pinned milestone its own Archive lane', () => {
    const lanes = milestoneLanes(tickets, pinnedFocusMilestones(registry, ['m-shipped'], 'archive'));
    expect(lanes.map((lane) => [lane.id, lane.tickets.map(({ slug }) => slug)])).toEqual([
      ['milestone:m-shipped', ['F']],
      [OTHER_MILESTONES_LANE_ID, ['A', 'B', 'C', 'D', 'E']],
    ]);
  });

  it('keeps every lane, even empty ones, and places every ticket exactly once', () => {
    const lanes = milestoneLanes([ticket('B')], pinnedFocusMilestones(registry, ['m-next', 'm-stable'], 'backlog'));
    expect(lanes.map(({ tickets: members }) => members.length)).toEqual([0, 0, 1]);
    const all = milestoneLanes(tickets, pinnedFocusMilestones(registry, allPins, 'archive'));
    expect(all.flatMap((lane) => lane.tickets).sort((a, b) => a.slug.localeCompare(b.slug))).toEqual(tickets);
  });

  it('has no lanes without an eligible pin, so the view stays a list', () => {
    expect(milestoneLanes(tickets, [])).toEqual([]);
    expect(milestoneLanes(tickets, pinnedFocusMilestones(registry, ['m-shipped'], 'all'))).toEqual([]);
  });

  it('follows pin changes: pinning adds a lane and unpinning returns its tickets to Other Milestones', () => {
    const before = milestoneLanes(tickets, pinnedFocusMilestones(registry, ['m-next'], 'all'));
    const after = milestoneLanes(tickets, pinnedFocusMilestones(registry, ['m-next', 'm-docs'], 'all'));
    const reset = milestoneLanes(tickets, pinnedFocusMilestones(registry, ['m-docs'], 'all'));
    expect(before.map(({ id }) => id)).toEqual(['milestone:m-next', OTHER_MILESTONES_LANE_ID]);
    expect(after.map(({ id }) => id)).toEqual(['milestone:m-next', 'milestone:m-docs', OTHER_MILESTONES_LANE_ID]);
    expect(reset.at(-1)?.tickets.map(({ slug }) => slug)).toEqual(['A', 'B', 'C', 'E', 'F']);
  });
});

describe('default focus set (HS2-P7VXRC)', () => {
  const dated = (id: string, due: string, state: FocusMilestone['state'] = 'open') => milestone(id, id, due, state);
  const ids = (list: readonly FocusMilestone[]) => list.map(({ id }) => id);

  it('takes every open milestone when fewer than three are open', () => {
    expect(defaultFocusMilestones([])).toEqual([]);
    expect(ids(defaultFocusMilestones([dated('a', '2030-01-01')]))).toEqual(['a']);
    expect(ids(defaultFocusMilestones([dated('b', '2030-02-01'), dated('a', '2030-01-01')]))).toEqual(['a', 'b']);
  });

  it('takes the three open milestones due soonest', () => {
    const five = ['2030-05-01', '2030-01-01', '2030-04-01', '2030-02-01', '2030-03-01'].map((due, index) =>
      dated(`m${index}`, due),
    );
    expect(ids(defaultFocusMilestones(five))).toEqual(['m1', 'm3', 'm4']);
    expect(ids(defaultFocusMilestones(five.slice(0, 3)))).toEqual(['m1', 'm2', 'm0']);
    expect(DEFAULT_FOCUS_MILESTONE_COUNT).toBe(3);
  });

  it('never takes closed, conflicted, or unknown placeholder milestones', () => {
    const list = [
      dated('closed', '2029-01-01', 'closed'),
      dated('conflicted', '2029-02-01', 'conflicted'),
      milestone('unknown', 'unknown', undefined, 'unknown'),
      dated('open', '2031-01-01'),
    ];
    expect(ids(defaultFocusMilestones(list))).toEqual(['open']);
  });

  it('fills with dated milestones before any undated one', () => {
    const futureWork = milestone('future', 'Future Work'),
      threeDated = [dated('c', '2030-03-01'), dated('a', '2030-01-01'), dated('b', '2030-02-01')];
    expect(ids(defaultFocusMilestones([futureWork, ...threeDated, dated('d', '2030-04-01')]))).toEqual(['a', 'b', 'c']);
    // One dated milestone and three undated: the two alphabetically first undated ones fill the set.
    const undated = [milestone('u-z', 'zeta'), milestone('u-a', 'Alpha'), milestone('u-b', 'beta')];
    expect(ids(defaultFocusMilestones([...undated, dated('only', '2030-06-01')]))).toEqual(['only', 'u-a', 'u-b']);
  });

  it('breaks equal due dates and undated ties by name, case-insensitively', () => {
    const same = [milestone('x', 'beta', '2030-01-01'), milestone('y', 'Alpha', '2030-01-01')];
    expect(ids(defaultFocusMilestones([...same, dated('later', '2031-01-01'), dated('last', '2032-01-01')]))).toEqual([
      'y',
      'x',
      'later',
    ]);
    expect(ids(defaultFocusMilestones([milestone('q', 'b'), milestone('p', 'A'), milestone('r', 'c')]))).toEqual([
      'p',
      'q',
      'r',
    ]);
  });
});

describe('shown milestones: the default set plus pins (HS2-P7VXRC)', () => {
  const ids = (list: readonly FocusMilestone[]) => list.map(({ id }) => id);
  const soon = milestone('m-soon', '0.9', '2029-10-01');

  it('shows the default set with no pins, latest due date first, and nothing pinned', () => {
    const { shown, pinned } = focusMilestones([...registry, soon], [], 'all');
    expect(ids(shown)).toEqual(['m-next', 'm-stable', 'm-soon']);
    expect(pinned).toEqual([]);
  });

  it('adds pins outside the default set and keeps pins inside it once', () => {
    const { shown, pinned } = focusMilestones([...registry, soon], ['m-later', 'm-stable', 'm-docs'], 'all');
    expect(ids(shown)).toEqual(['m-later', 'm-next', 'm-stable', 'm-soon', 'm-docs']);
    expect(ids(pinned)).toEqual(['m-later', 'm-stable', 'm-docs']);
  });

  it('shows a closed pin in Archive only, and never a closed milestone by default', () => {
    expect(ids(focusMilestones(registry, ['m-shipped'], 'archive').shown)).toEqual([
      'm-later',
      'm-next',
      'm-stable',
      'm-shipped',
    ]);
    expect(ids(focusMilestones(registry, ['m-shipped'], 'all').shown)).not.toContain('m-shipped');
    expect(focusMilestones(registry, ['m-shipped'], 'backlog').pinned).toEqual([]);
  });

  it('shows undated milestones last in display order', () => {
    const { shown } = focusMilestones([undatedB, undatedA, stable], [], 'backlog');
    expect(ids(shown)).toEqual(['m-stable', 'm-api', 'm-docs']);
  });

  it('shows nothing in the parsing-errors list or the All Tickets search, or without milestones', () => {
    expect(focusMilestones(registry, allPins, 'errors')).toEqual({ shown: [], pinned: [] });
    expect(focusMilestones(registry, allPins, 'all-tickets')).toEqual({ shown: [], pinned: [] });
    expect(focusMilestones([], [], 'all')).toEqual({ shown: [], pinned: [] });
  });

  it('shows Trash and custom views the default set plus every pin, closed ones included (HS2-FTX6RC)', () => {
    for (const view of ['trash', 'custom:mine'] as const) {
      expect(focusMilestones(registry, ['m-shipped'], view)).toEqual(
        focusMilestones(registry, ['m-shipped'], 'archive'),
      );
      expect(ids(focusMilestones(registry, ['m-shipped'], view).pinned)).toEqual(['m-shipped']);
    }
  });
});

describe('Columns View focus strip and Pinned union', () => {
  const queue = focusMilestones(registry, ['m-next', 'm-later', 'm-shipped'], 'all'),
    unpinned = focusMilestones(registry, [], 'all');

  it('offers All, Pinned, then each shown milestone, and nothing when no milestone is shown', () => {
    expect(milestoneFocusChoices(queue).map(({ value, label }) => [value, label])).toEqual([
      ['all', 'All'],
      ['pinned', 'Pinned'],
      ['milestone:m-later', '1.2'],
      ['milestone:m-next', '1.1'],
      ['milestone:m-stable', '1.0 Stable'],
    ]);
    expect(milestoneFocusChoices({ shown: [], pinned: [] })).toEqual([]);
  });

  it('leaves Pinned out when nothing eligible is pinned', () => {
    expect(milestoneFocusChoices(unpinned).map(({ value }) => value)).toEqual([
      'all',
      'milestone:m-later',
      'milestone:m-next',
      'milestone:m-stable',
    ]);
    // A closed pin is not eligible in Queue, so it adds no Pinned choice there.
    expect(
      milestoneFocusChoices(focusMilestones(registry, ['m-shipped'], 'all')).map(({ value }) => value),
    ).not.toContain('pinned');
  });

  it('treats Pinned as the eligible pins only, not the default set', () => {
    const match = (milestoneId: string | undefined, focus: MilestoneFocus) =>
      matchesMilestoneFocus(milestoneId ? { milestone: milestoneId } : {}, focus, queue);
    expect(match('m-next', 'pinned')).toBe(true);
    expect(match('m-later', 'pinned')).toBe(true);
    // A default milestone is shown in the strip but is not pinned.
    expect(match('m-stable', 'pinned')).toBe(false);
    // A closed pin is not eligible in Queue, so its tickets are outside Pinned there.
    expect(match('m-shipped', 'pinned')).toBe(false);
    expect(match('m-docs', 'pinned')).toBe(false);
    expect(match(undefined, 'pinned')).toBe(false);
  });

  it('shows one milestone, or every ticket under All', () => {
    expect(matchesMilestoneFocus({ milestone: 'm-stable' }, 'milestone:m-stable', unpinned)).toBe(true);
    expect(matchesMilestoneFocus({ milestone: 'm-later' }, 'milestone:m-next', queue)).toBe(false);
    expect(matchesMilestoneFocus({}, 'milestone:m-next', queue)).toBe(false);
    expect(matchesMilestoneFocus({}, 'all', queue)).toBe(true);
    expect(matchesMilestoneFocus({ milestone: 'm-docs' }, 'all', queue)).toBe(true);
  });

  it('falls back to All when the remembered focus is no longer shown', () => {
    expect(effectiveMilestoneFocus(undefined, queue)).toBe('all');
    expect(effectiveMilestoneFocus('all', queue)).toBe('all');
    expect(effectiveMilestoneFocus('pinned', queue)).toBe('pinned');
    expect(effectiveMilestoneFocus('milestone:m-next', queue)).toBe('milestone:m-next');
    // A default milestone is a valid choice with no pins at all.
    expect(effectiveMilestoneFocus('milestone:m-stable', unpinned)).toBe('milestone:m-stable');
    expect(effectiveMilestoneFocus('milestone:m-docs', queue)).toBe('all');
    expect(effectiveMilestoneFocus('milestone:m-shipped', queue)).toBe('all');
    expect(effectiveMilestoneFocus('milestone:m-next', { shown: [], pinned: [] })).toBe('all');
    // Pinning the milestone again restores the remembered choice.
    expect(effectiveMilestoneFocus('milestone:m-docs', focusMilestones(registry, ['m-docs'], 'all'))).toBe(
      'milestone:m-docs',
    );
  });

  it('falls back from Pinned to All when the last pin goes, and returns when one is pinned again', () => {
    const remembered: MilestoneFocus = 'pinned';
    expect(effectiveMilestoneFocus(remembered, focusMilestones(registry, ['m-next'], 'all'))).toBe('pinned');
    expect(effectiveMilestoneFocus(remembered, unpinned)).toBe('all');
    expect(effectiveMilestoneFocus(remembered, focusMilestones(registry, ['m-shipped'], 'all'))).toBe('all');
    expect(effectiveMilestoneFocus(remembered, focusMilestones(registry, ['m-docs'], 'all'))).toBe('pinned');
  });

  it('parses only well-formed focus values', () => {
    expect(parseMilestoneFocus('all')).toBe('all');
    expect(parseMilestoneFocus('pinned')).toBe('pinned');
    expect(parseMilestoneFocus('milestone:m-next')).toBe('milestone:m-next');
    for (const value of ['milestone:', 'other', 7, null, undefined, {}])
      expect(parseMilestoneFocus(value)).toBeUndefined();
  });
});

describe('remembered focus', () => {
  const memoryStorage = (initial?: string) => {
    const items = new Map<string, string>(initial === undefined ? [] : [['hotsheet.milestone-focus', initial]]);
    return {
      items,
      getItem: (key: string) => items.get(key) ?? null,
      setItem: (key: string, value: string) => void items.set(key, value),
    };
  };

  it('round-trips each project and view focus and stores nothing for All (HS2-FTX6RC)', () => {
    const storage = memoryStorage();
    let remembered = withMilestoneFocus({}, 'p1', 'all', 'pinned');
    remembered = withMilestoneFocus(remembered, 'p1', 'backlog', 'milestone:m-next');
    remembered = withMilestoneFocus(remembered, 'p2', 'custom:mine', 'milestone:m-next');
    saveMilestoneFocus(storage, remembered);
    expect(loadMilestoneFocus(storage)).toEqual({
      p1: { all: 'pinned', backlog: 'milestone:m-next' },
      p2: { 'custom:mine': 'milestone:m-next' },
    });
    // Choosing in one view leaves the project's other views alone.
    remembered = withMilestoneFocus(remembered, 'p1', 'backlog', 'pinned');
    expect(remembered.p1).toEqual({ all: 'pinned', backlog: 'pinned' });
    remembered = withMilestoneFocus(remembered, 'p1', 'all', 'all');
    saveMilestoneFocus(storage, remembered);
    expect(loadMilestoneFocus(storage)).toEqual({
      p1: { backlog: 'pinned' },
      p2: { 'custom:mine': 'milestone:m-next' },
    });
    // A project whose last remembered view returns to All is dropped.
    remembered = withMilestoneFocus(remembered, 'p2', 'custom:mine', 'all');
    expect(remembered).toEqual({ p1: { backlog: 'pinned' } });
  });

  it('reads a project focus saved before HS2-FTX6RC as Queue focus', () => {
    // The old format kept one choice per project, made in Queue's Columns View.
    expect(loadMilestoneFocus(memoryStorage('{"p1":"pinned","p2":"milestone:m-next"}'))).toEqual({
      p1: { all: 'pinned' },
      p2: { all: 'milestone:m-next' },
    });
  });

  it('ignores missing, malformed, and foreign stored values', () => {
    expect(loadMilestoneFocus(memoryStorage())).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('not json'))).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('[1]'))).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('null'))).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('{"p1":"pinned","p2":"bogus","p3":"all"}'))).toEqual({
      p1: { all: 'pinned' },
    });
    expect(
      loadMilestoneFocus(
        memoryStorage('{"p1":{"trash":"pinned","errors":"pinned","all-tickets":"pinned","backlog":"bogus"},"p2":[1]}'),
      ),
    ).toEqual({ p1: { trash: 'pinned' } });
  });

  it('keeps the live focus when storage refuses the write', () => {
    expect(() => {
      saveMilestoneFocus(
        {
          setItem: () => {
            throw new Error('QuotaExceededError');
          },
        },
        { p1: { all: 'pinned' } },
      );
    }).not.toThrow();
  });
});

describe('List View lanes under a focus (HS2-FTX6RC)', () => {
  const lanes = [
    { id: 'milestone:m-later', milestoneId: 'm-later' },
    { id: 'milestone:m-next', milestoneId: 'm-next' },
    { id: 'milestone:m-stable', milestoneId: 'm-stable' },
    { id: OTHER_MILESTONES_LANE_ID },
  ];
  const pinned = [later, next];
  const laneIdsFor = (focus: MilestoneFocus) => focusedMilestoneLanes(lanes, focus, { pinned }).map(({ id }) => id);

  it('keeps every lane, Other Milestones included, under All', () => {
    expect(laneIdsFor('all')).toEqual(lanes.map(({ id }) => id));
  });

  it('keeps only the pinned milestones lanes under Pinned, without Other Milestones', () => {
    expect(laneIdsFor('pinned')).toEqual(['milestone:m-later', 'milestone:m-next']);
  });

  it('keeps only the chosen milestone lane', () => {
    expect(laneIdsFor('milestone:m-stable')).toEqual(['milestone:m-stable']);
    expect(laneIdsFor('milestone:m-missing')).toEqual([]);
  });

  it('returns a copy, so the caller can never change the lanes it passed', () => {
    const kept = focusedMilestoneLanes(lanes, 'all', { pinned });
    expect(kept).not.toBe(lanes);
    expect(kept).toEqual(lanes);
  });
});
