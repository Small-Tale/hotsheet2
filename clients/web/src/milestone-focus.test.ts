import { describe, expect, it } from 'vitest';

import {
  compareFocusMilestones,
  effectiveMilestoneFocus,
  type FocusMilestone,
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
  it('keeps a closed pinned milestone in Archive and hides it in Queue and Backlog', () => {
    expect(pinnedFocusMilestones(registry, allPins, 'archive').map(({ id }) => id)).toContain('m-shipped');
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

  it('has no focus outside Queue, Backlog, and Archive', () => {
    for (const view of ['trash', 'errors', 'custom:mine', 'all-tickets'] as const) {
      expect(isMilestoneFocusView(view)).toBe(false);
      expect(pinnedFocusMilestones(registry, allPins, view)).toEqual([]);
    }
    for (const view of ['all', 'backlog', 'archive'] as const) expect(isMilestoneFocusView(view)).toBe(true);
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
    expect(lanes[0].milestoneId).toBe('m-later');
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

describe('Columns View focus strip and Pinned union', () => {
  const queuePins = pinnedFocusMilestones(registry, ['m-next', 'm-later', 'm-shipped'], 'all');

  it('offers All, Pinned, then each eligible pin in order, and nothing without pins', () => {
    expect(milestoneFocusChoices(queuePins).map(({ value, label }) => [value, label])).toEqual([
      ['all', 'All'],
      ['pinned', 'Pinned'],
      ['milestone:m-later', '1.2'],
      ['milestone:m-next', '1.1'],
    ]);
    expect(milestoneFocusChoices([])).toEqual([]);
  });

  it('treats Pinned as the union of the milestones shown in the strip', () => {
    const match = (milestoneId: string | undefined, focus: MilestoneFocus) =>
      matchesMilestoneFocus(milestoneId ? { milestone: milestoneId } : {}, focus, queuePins);
    expect(match('m-next', 'pinned')).toBe(true);
    expect(match('m-later', 'pinned')).toBe(true);
    // A closed pin is not shown in the Queue strip, so its tickets are outside Pinned there.
    expect(match('m-shipped', 'pinned')).toBe(false);
    expect(match('m-docs', 'pinned')).toBe(false);
    expect(match(undefined, 'pinned')).toBe(false);
  });

  it('shows one milestone, or every ticket under All', () => {
    expect(matchesMilestoneFocus({ milestone: 'm-next' }, 'milestone:m-next', queuePins)).toBe(true);
    expect(matchesMilestoneFocus({ milestone: 'm-later' }, 'milestone:m-next', queuePins)).toBe(false);
    expect(matchesMilestoneFocus({}, 'milestone:m-next', queuePins)).toBe(false);
    expect(matchesMilestoneFocus({}, 'all', queuePins)).toBe(true);
    expect(matchesMilestoneFocus({ milestone: 'm-docs' }, 'all', queuePins)).toBe(true);
  });

  it('falls back to All when the remembered focus is no longer eligible', () => {
    expect(effectiveMilestoneFocus(undefined, queuePins)).toBe('all');
    expect(effectiveMilestoneFocus('pinned', queuePins)).toBe('pinned');
    expect(effectiveMilestoneFocus('milestone:m-next', queuePins)).toBe('milestone:m-next');
    expect(effectiveMilestoneFocus('milestone:m-docs', queuePins)).toBe('all');
    expect(effectiveMilestoneFocus('milestone:m-shipped', queuePins)).toBe('all');
    expect(effectiveMilestoneFocus('pinned', [])).toBe('all');
    expect(effectiveMilestoneFocus('milestone:m-next', [])).toBe('all');
    // Pinning the milestone again restores the remembered choice.
    expect(
      effectiveMilestoneFocus('milestone:m-docs', pinnedFocusMilestones(registry, ['m-next', 'm-docs'], 'all')),
    ).toBe('milestone:m-docs');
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

  it('round-trips each project focus and stores nothing for All', () => {
    const storage = memoryStorage();
    let remembered = withMilestoneFocus({}, 'p1', 'pinned');
    remembered = withMilestoneFocus(remembered, 'p2', 'milestone:m-next');
    saveMilestoneFocus(storage, remembered);
    expect(loadMilestoneFocus(storage)).toEqual({ p1: 'pinned', p2: 'milestone:m-next' });
    remembered = withMilestoneFocus(remembered, 'p1', 'all');
    saveMilestoneFocus(storage, remembered);
    expect(loadMilestoneFocus(storage)).toEqual({ p2: 'milestone:m-next' });
  });

  it('ignores missing, malformed, and foreign stored values', () => {
    expect(loadMilestoneFocus(memoryStorage())).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('not json'))).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('[1]'))).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('null'))).toEqual({});
    expect(loadMilestoneFocus(memoryStorage('{"p1":"pinned","p2":"bogus","p3":"all"}'))).toEqual({ p1: 'pinned' });
  });

  it('keeps the live focus when storage refuses the write', () => {
    expect(() => {
      saveMilestoneFocus(
        {
          setItem: () => {
            throw new Error('QuotaExceededError');
          },
        },
        { p1: 'pinned' },
      );
    }).not.toThrow();
  });
});
