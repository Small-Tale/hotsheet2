import { signal } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import type { CheckoutTicketCounts, TicketRow } from '../api';
import type { WorkspaceViewMode } from '../components/workspace-header';
import { type FocusMilestone, focusMilestones, type MilestoneFocus } from '../milestone-focus';
import type { TicketScope, TicketView } from '../ticket-views';
import { createWorkspaceSurface, type WorkspaceSurfaceDependencies } from './workspace-surface';

const registry: FocusMilestone[] = [
  { id: 'm-next', title: '1.1', due_on: '2030-06-01', state: 'open' },
  { id: 'm-later', title: '1.2', due_on: '2030-09-01', state: 'open' },
  { id: 'm-docs', title: 'Docs', state: 'open' },
  { id: 'm-shipped', title: 'Public Beta', due_on: '2029-12-01', state: 'closed' },
];

let serial = 0;
function ticket(status: string, milestone?: string): TicketRow {
  serial += 1;
  const slug = `HS2-T${serial}`;
  return {
    connection_id: 'local',
    native_id: slug,
    qualified_id: `local:${slug}`,
    id: slug,
    slug,
    title: `Ticket ${serial}`,
    status,
    up_next: false,
    feedback_needed: false,
    tags: [],
    blocked_by: [],
    claim_count: 0,
    ...(milestone ? { milestone } : {}),
  };
}

interface Options {
  mode: WorkspaceViewMode;
  view: TicketView;
  rows: TicketRow[];
  pins?: string[];
  focus?: MilestoneFocus;
  nextCursor?: string;
  counts?: CheckoutTicketCounts;
  milestones?: FocusMilestone[];
}

function surface({ mode, view, rows, pins = [], focus, nextCursor, counts, milestones = registry }: Options) {
  const project = { id: 'p1', name: 'Release planning', apiPath: '/api' };
  const dependencies = {
    boardColumnLoading: signal({}),
    boardColumnPages: signal({}),
    continueProgressiveTicketRendering: () => undefined,
    corruptRecovery: signal({}),
    corruptTickets: signal([]),
    error: signal(''),
    hideVerifiedColumn: () => false,
    loading: signal(false),
    partialSourcesByProject: signal({}),
    project: () => project,
    renderedTicketLimit: signal(500),
    row: (row: TicketRow) => ({ slug: row.slug, title: row.title }),
    ticketGroups: { collectionProps: () => ({ collapsedGroups: [], dropGroup: undefined }) },
    searchMatchKeys: signal(undefined),
    searchQuery: signal(''),
    searchTokens: signal([]),
    selectedProjectId: signal('p1'),
    selectedView: signal(view),
    ticketCollectionState: signal(undefined),
    ticketCountsByProject: signal(counts ? { p1: counts } : {}),
    ticketNextCursor: signal(nextCursor),
    ticketPageLoading: signal(false),
    tickets: signal(rows),
    ticketViewTitle: () => 'Queue',
    viewMode: signal(mode),
    viewportMobile: signal(false),
    visibleTickets: () => rows,
    workspaceSearchActive: () => false,
    searchScope: () => view,
    milestoneFocus: (scope: TicketScope) => ({ ...focusMilestones(milestones, pins, scope), focus }),
  } as unknown as WorkspaceSurfaceDependencies;
  return createWorkspaceSurface(dependencies).workspaceSurfaceProps();
}

const lanesOf = (props: ReturnType<typeof surface>) => {
  if (props.kind !== 'board') throw new Error(`expected a board, got ${props.kind}`);
  return props.board.columns.map((column) => ({
    id: column.id,
    title: column.title,
    slugs: column.tickets.map(({ slug }) => slug),
    total: column.totalCount,
    partial: column.countPartial,
    droppable: column.droppable,
    continuation: column.continuation !== undefined,
  }));
};

describe('milestone lanes in List View (HS2-HC6CVE, HS2-P7VXRC)', () => {
  const shipped = registry.filter(({ state }) => state === 'closed');

  it('stays a plain list when no milestone is shown', () => {
    const rows = [ticket('not_started', 'm-next'), ticket('started')];
    expect(surface({ mode: 'list', view: 'all', rows, milestones: [] }).kind).toBe('list');
    // A closed pin is not eligible in Queue, and a closed milestone is never in the default set.
    expect(surface({ mode: 'list', view: 'all', rows, pins: ['m-shipped'], milestones: shipped }).kind).toBe('list');
  });

  it('lays Queue out as the open milestones due soonest with no pins, then Other Milestones', () => {
    const next = ticket('not_started', 'm-next'),
      docs = ticket('completed', 'm-docs'),
      none = ticket('started');
    const props = surface({ mode: 'list', view: 'all', rows: [next, docs, none] });
    expect(props.kind === 'board' && props.board.label).toBe('Milestone lanes');
    expect(lanesOf(props).map(({ id, slugs }) => [id, slugs])).toEqual([
      ['milestone:m-later', []],
      ['milestone:m-next', [next.slug]],
      ['milestone:m-docs', [docs.slug]],
      ['milestone-other', [none.slug]],
    ]);
  });

  it('adds pinned lanes to the default set, latest due first, then Other Milestones', () => {
    const later = ticket('started', 'm-later'),
      next = ticket('not_started', 'm-next'),
      docs = ticket('completed', 'm-docs'),
      none = ticket('started'),
      closed = ticket('not_started', 'm-shipped'),
      soon = ticket('started', 'm-soon');
    const milestones: FocusMilestone[] = [
      ...registry,
      { id: 'm-soon', title: '1.0', due_on: '2030-01-01', state: 'open' },
    ];
    const props = surface({
      mode: 'list',
      view: 'all',
      rows: [next, docs, later, none, closed, soon],
      pins: ['m-later', 'm-shipped'],
      milestones,
    });
    expect(lanesOf(props)).toEqual([
      expect.objectContaining({ id: 'milestone:m-later', title: '1.2', slugs: [later.slug], total: 1 }),
      expect.objectContaining({ id: 'milestone:m-next', title: '1.1', slugs: [next.slug], total: 1 }),
      expect.objectContaining({ id: 'milestone:m-soon', title: '1.0', slugs: [soon.slug], total: 1 }),
      expect.objectContaining({
        id: 'milestone-other',
        title: 'Other Milestones',
        slugs: [docs.slug, none.slug, closed.slug],
        total: 3,
      }),
    ]);
    // Lanes are not statuses, so a ticket dropped on one keeps its status.
    expect(lanesOf(props).every((lane) => lane.droppable === false)).toBe(true);
  });

  it('shows a closed pinned milestone as an Archive lane, and in Backlog leaves it in Other Milestones', () => {
    const archived = ticket('archive', 'm-shipped'),
      parked = ticket('backlog', 'm-shipped');
    expect(
      lanesOf(surface({ mode: 'list', view: 'archive', rows: [archived], pins: ['m-shipped'] })).map(
        ({ id, slugs }) => [id, slugs],
      ),
    ).toEqual([
      ['milestone:m-later', []],
      ['milestone:m-next', []],
      ['milestone:m-shipped', [archived.slug]],
      ['milestone:m-docs', []],
      ['milestone-other', []],
    ]);
    expect(
      surface({ mode: 'list', view: 'backlog', rows: [parked], pins: ['m-shipped'], milestones: shipped }).kind,
    ).toBe('list');
    expect(lanesOf(surface({ mode: 'list', view: 'backlog', rows: [parked], pins: ['m-shipped'] })).at(-1)).toEqual(
      expect.objectContaining({ id: 'milestone-other', slugs: [parked.slug] }),
    );
  });

  it('continues the list cursor in the lane of the last loaded ticket and marks counts partial', () => {
    const first = ticket('not_started', 'm-docs'),
      last = ticket('started', 'm-next');
    const lanes = lanesOf(
      surface({ mode: 'list', view: 'all', rows: [first, last], pins: ['m-next', 'm-docs'], nextCursor: 'c2' }),
    );
    expect(lanes.map(({ id, continuation, partial }) => [id, continuation, partial])).toEqual([
      ['milestone:m-later', false, true],
      ['milestone:m-next', true, true],
      ['milestone:m-docs', false, true],
      ['milestone-other', false, true],
    ]);
  });

  it('leaves Columns View Backlog and Archive as their single collection column', () => {
    const rows = [ticket('backlog', 'm-next')];
    expect(lanesOf(surface({ mode: 'board', view: 'backlog', rows, pins: ['m-next'] })).map(({ id }) => id)).toEqual([
      'backlog',
    ]);
  });
});

describe('Queue Columns View focus strip (HS2-HC6CVE, HS2-P7VXRC)', () => {
  const later = ticket('started', 'm-later'),
    next = ticket('not_started', 'm-next'),
    docs = ticket('completed', 'm-docs'),
    none = ticket('started');
  const rows = [later, next, docs, none];
  const board = (focus?: MilestoneFocus, pins = ['m-next', 'm-later'], milestones = registry) => {
    const props = surface({ mode: 'board', view: 'all', rows, pins, focus, milestones });
    if (props.kind !== 'board') throw new Error('expected a board');
    return props.board;
  };
  const statusSlugs = (focus?: MilestoneFocus, pins?: string[]) =>
    Object.fromEntries(board(focus, pins).columns.map((column) => [column.id, column.tickets.map(({ slug }) => slug)]));

  it('offers All, Pinned, and each shown milestone, defaulting to All', () => {
    expect(board().focus).toEqual({
      projectId: 'p1',
      view: 'all',
      value: 'all',
      choices: [
        expect.objectContaining({ value: 'all', label: 'All' }),
        expect.objectContaining({ value: 'pinned', label: 'Pinned' }),
        { value: 'milestone:m-later', label: '1.2' },
        { value: 'milestone:m-next', label: '1.1' },
        { value: 'milestone:m-docs', label: 'Docs' },
      ],
    });
    expect(statusSlugs()).toEqual({
      'not-started': [next.slug],
      started: [later.slug, none.slug],
      completed: [docs.slug],
      verified: [],
    });
  });

  it('shows the strip without Pinned when nothing is pinned, and a default milestone can be chosen', () => {
    expect(board(undefined, []).focus?.choices.map(({ value }) => value)).toEqual([
      'all',
      'milestone:m-later',
      'milestone:m-next',
      'milestone:m-docs',
    ]);
    expect(statusSlugs('milestone:m-docs', [])).toEqual({
      'not-started': [],
      started: [],
      completed: [docs.slug],
      verified: [],
    });
  });

  it('narrows every status column to the Pinned union or one milestone', () => {
    expect(statusSlugs('pinned')).toEqual({
      'not-started': [next.slug],
      started: [later.slug],
      completed: [],
      verified: [],
    });
    expect(statusSlugs('milestone:m-later')).toEqual({
      'not-started': [],
      started: [later.slug],
      completed: [],
      verified: [],
    });
    expect(board('milestone:m-later').columns.find((column) => column.id === 'started')?.totalCount).toBe(1);
  });

  it('falls back to All when the remembered choice is no longer shown or nothing is pinned', () => {
    expect(board('milestone:m-shipped').focus?.value).toBe('all');
    expect(statusSlugs('milestone:m-shipped').started).toEqual([later.slug, none.slug]);
    // A remembered Pinned with no eligible pin shows every ticket.
    expect(board('pinned', ['m-shipped']).focus?.value).toBe('all');
    expect(statusSlugs('pinned', []).started).toEqual([later.slug, none.slug]);
    expect(statusSlugs('pinned').started).toEqual([later.slug]);
  });

  it('shows no strip with no milestone shown, and a strip in Archive, Trash and custom views (HS2-FTX6RC)', () => {
    expect(board(undefined, [], []).focus).toBeUndefined();
    expect(
      board(
        'pinned',
        ['m-shipped'],
        registry.filter(({ state }) => state === 'closed'),
      ).focus,
    ).toBeUndefined();
    // Each view's own status: Archive's archived tickets, Trash's deleted ones, and a custom view's open work.
    const statusFor = { archive: 'archive', trash: 'deleted', 'custom:mine': 'not_started' } as const;
    for (const view of ['archive', 'trash', 'custom:mine'] as const) {
      const shipped = ticket(statusFor[view], 'm-shipped'),
        next = ticket(statusFor[view], 'm-next');
      const props = surface({
        mode: 'board',
        view,
        rows: [shipped, next],
        pins: ['m-shipped'],
        focus: 'milestone:m-shipped',
      });
      if (props.kind !== 'board') throw new Error('expected a board');
      // These views keep a closed pin: its choice shows and narrows the columns to its tickets.
      expect(props.board.focus).toEqual(expect.objectContaining({ view, value: 'milestone:m-shipped' }));
      expect(props.board.focus?.choices.map(({ value }) => value)).toContain('milestone:m-shipped');
      expect(props.board.columns.flatMap((column) => column.tickets.map(({ slug }) => slug))).toEqual([shipped.slug]);
    }
  });

  it('counts a focused status at least its loaded matches while the server holds more', () => {
    const counts = { open: 300, started: 250, queued: 320, backlog: 0, archive: 0 } as CheckoutTicketCounts;
    const props = surface({ mode: 'board', view: 'all', rows, pins: ['m-next', 'm-later'], focus: 'pinned', counts });
    if (props.kind !== 'board') throw new Error('expected a board');
    const started = props.board.columns.find((column) => column.id === 'started');
    expect(started?.totalCount).toBe(1);
    expect(started?.countPartial).toBe(true);
    const unfocused = surface({ mode: 'board', view: 'all', rows, pins: ['m-next', 'm-later'], counts });
    if (unfocused.kind !== 'board') throw new Error('expected a board');
    expect(unfocused.board.columns.find((column) => column.id === 'started')?.totalCount).toBe(250);
  });
});

describe('List View lanes under the focus strip (HS2-FTX6RC)', () => {
  const later = ticket('not_started', 'm-later'),
    next = ticket('started', 'm-next'),
    docs = ticket('not_started', 'm-docs'),
    none = ticket('started');
  const rows = [later, next, docs, none];
  const list = (view: TicketView, focus?: MilestoneFocus) => {
    const props = surface({ mode: 'list', view, rows, pins: ['m-next'], focus });
    if (props.kind !== 'board') throw new Error('expected lanes');
    return props.board;
  };

  it('puts the strip above the lanes in every ticket view, with the view as its owner', () => {
    for (const view of ['all', 'backlog', 'archive', 'trash', 'custom:mine'] as const)
      expect(list(view).focus).toEqual(expect.objectContaining({ projectId: 'p1', view, value: 'all' }));
  });

  it('shows every lane under All, the pinned lanes under Pinned, and one lane for a milestone', () => {
    const ids = (focus?: MilestoneFocus) => list('backlog', focus).columns.map(({ id }) => id);
    expect(ids()).toEqual(['milestone:m-later', 'milestone:m-next', 'milestone:m-docs', 'milestone-other']);
    expect(ids('pinned')).toEqual(['milestone:m-next']);
    expect(ids('milestone:m-docs')).toEqual(['milestone:m-docs']);
    expect(list('backlog', 'milestone:m-docs').columns[0]?.tickets.map(({ slug }) => slug)).toEqual([docs.slug]);
    // A remembered choice no longer shown falls back to All.
    expect(list('backlog', 'milestone:m-gone').focus?.value).toBe('all');
    expect(ids('milestone:m-gone')).toHaveLength(4);
  });

  it('continues the list cursor in the last lane the focus keeps', () => {
    const props = surface({ mode: 'list', view: 'all', rows, pins: ['m-next'], focus: 'pinned', nextCursor: 'c2' });
    if (props.kind !== 'board') throw new Error('expected lanes');
    expect(props.board.columns.map(({ id, continuation }) => [id, continuation !== undefined])).toEqual([
      ['milestone:m-next', true],
    ]);
  });

  it('stays a plain list with no strip in the All Tickets search', () => {
    // The parsing-errors list never reaches the lanes: isMilestoneFocusView excludes it (milestone-focus.test.ts).
    expect(surface({ mode: 'list', view: 'all-tickets' as TicketView, rows, pins: ['m-next'] }).kind).not.toBe('board');
  });
});
