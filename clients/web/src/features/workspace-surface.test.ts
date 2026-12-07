import { signal } from 'kerfjs';
import { describe, expect, it } from 'vitest';

import type { CheckoutTicketCounts, TicketRow } from '../api';
import type { WorkspaceViewMode } from '../components/workspace-header';
import { type FocusMilestone, type MilestoneFocus, pinnedFocusMilestones } from '../milestone-focus';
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
}

function surface({ mode, view, rows, pins = [], focus, nextCursor, counts }: Options) {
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
    milestoneFocus: (scope: TicketScope) => ({ pinned: pinnedFocusMilestones(registry, pins, scope), focus }),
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

describe('pinned milestone lanes in List View (HS2-HC6CVE)', () => {
  it('stays a plain list without an eligible pin', () => {
    const rows = [ticket('not_started', 'm-next'), ticket('started')];
    expect(surface({ mode: 'list', view: 'all', rows }).kind).toBe('list');
    // A closed pin is not eligible in Queue.
    expect(surface({ mode: 'list', view: 'all', rows, pins: ['m-shipped'] }).kind).toBe('list');
  });

  it('lays Queue out as pinned lanes, latest due first, then Other Milestones', () => {
    const later = ticket('started', 'm-later'),
      next = ticket('not_started', 'm-next'),
      docs = ticket('completed', 'm-docs'),
      none = ticket('started'),
      closed = ticket('not_started', 'm-shipped');
    const props = surface({
      mode: 'list',
      view: 'all',
      rows: [next, docs, later, none, closed],
      pins: ['m-next', 'm-later', 'm-shipped'],
    });
    expect(props.kind === 'board' && props.board.label).toBe('Pinned milestone lanes');
    expect(lanesOf(props)).toEqual([
      expect.objectContaining({ id: 'milestone:m-later', title: '1.2', slugs: [later.slug], total: 1 }),
      expect.objectContaining({ id: 'milestone:m-next', title: '1.1', slugs: [next.slug], total: 1 }),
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
    expect(lanesOf(surface({ mode: 'list', view: 'archive', rows: [archived], pins: ['m-shipped'] }))).toEqual([
      expect.objectContaining({ id: 'milestone:m-shipped', slugs: [archived.slug] }),
      expect.objectContaining({ id: 'milestone-other', slugs: [] }),
    ]);
    expect(surface({ mode: 'list', view: 'backlog', rows: [parked], pins: ['m-shipped'] }).kind).toBe('list');
    expect(lanesOf(surface({ mode: 'list', view: 'backlog', rows: [parked], pins: ['m-shipped', 'm-docs'] }))).toEqual([
      expect.objectContaining({ id: 'milestone:m-docs', slugs: [] }),
      expect.objectContaining({ id: 'milestone-other', slugs: [parked.slug] }),
    ]);
  });

  it('continues the list cursor in the lane of the last loaded ticket and marks counts partial', () => {
    const first = ticket('not_started', 'm-docs'),
      last = ticket('started', 'm-next');
    const lanes = lanesOf(
      surface({ mode: 'list', view: 'all', rows: [first, last], pins: ['m-next', 'm-docs'], nextCursor: 'c2' }),
    );
    expect(lanes.map(({ id, continuation, partial }) => [id, continuation, partial])).toEqual([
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

describe('Queue Columns View focus strip (HS2-HC6CVE)', () => {
  const later = ticket('started', 'm-later'),
    next = ticket('not_started', 'm-next'),
    docs = ticket('completed', 'm-docs'),
    none = ticket('started');
  const rows = [later, next, docs, none];
  const board = (focus?: MilestoneFocus, pins = ['m-next', 'm-later']) => {
    const props = surface({ mode: 'board', view: 'all', rows, pins, focus });
    if (props.kind !== 'board') throw new Error('expected a board');
    return props.board;
  };
  const statusSlugs = (focus?: MilestoneFocus) =>
    Object.fromEntries(board(focus).columns.map((column) => [column.id, column.tickets.map(({ slug }) => slug)]));

  it('offers All, Pinned, and each pinned milestone, defaulting to All', () => {
    expect(board().focus).toEqual({
      projectId: 'p1',
      value: 'all',
      choices: [
        expect.objectContaining({ value: 'all', label: 'All' }),
        expect.objectContaining({ value: 'pinned', label: 'Pinned' }),
        { value: 'milestone:m-later', label: '1.2' },
        { value: 'milestone:m-next', label: '1.1' },
      ],
    });
    expect(statusSlugs()).toEqual({
      'not-started': [next.slug],
      started: [later.slug, none.slug],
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

  it('falls back to All when the remembered milestone is no longer pinned', () => {
    expect(board('milestone:m-docs').focus?.value).toBe('all');
    expect(statusSlugs('milestone:m-docs').started).toEqual([later.slug, none.slug]);
  });

  it('shows no strip without an eligible pin, or outside Queue', () => {
    expect(board(undefined, []).focus).toBeUndefined();
    expect(board('pinned', ['m-shipped']).focus).toBeUndefined();
    expect(statusSlugs('pinned').started).toEqual([later.slug]);
    const archive = surface({ mode: 'board', view: 'archive', rows: [ticket('archive', 'm-next')], pins: ['m-next'] });
    expect(archive.kind === 'board' && archive.board.focus).toBeUndefined();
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
