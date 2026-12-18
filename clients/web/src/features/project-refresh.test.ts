import { signal } from 'kerfjs';
import { beforeEach, describe, expect, it, vi } from 'vitest';

import {
  type CheckoutTicketCounts,
  type CheckoutTicketQuery,
  type CorruptTicket,
  type FullTicket,
  type TicketRow,
} from '../api';
import type { BoardColumnPage } from '../board-pagination';
import { checkoutTicketCountsFixture } from '../checkout-ticket-counts-fixture';
import { createFocusLossAutosave } from '../debounced-autosave';
import type { InlineSearchToken } from '../inline-search';
import type { Project } from '../interactions/types';
import type { ProjectTicketSources } from '../new-ticket-source';
import { PendingCreatedTickets } from '../pending-created-tickets';
import type { ProjectTicketRefresh } from '../project-ticket-refresh';
import { createRefreshBarrier } from '../refresh-barrier';
import { replaceTicketSearch } from '../ticket-search-model';
import type { TicketView } from '../ticket-views';
import {
  type CachedProjectProjection,
  createProjectRefresh,
  refreshPrunesSelectedTicket,
  sameTicketQuery,
} from './project-refresh';
import { createWorkspaceSearchController, type SidebarSearchCounts } from './workspace-search';

const { load, readDetail } = vi.hoisted(() => ({
  load: vi.fn<() => Promise<ProjectTicketRefresh>>(),
  readDetail: vi.fn<(checkout: string, id: string) => Promise<{ store: string; ticket: FullTicket }>>(),
}));
vi.mock('../api', async (original) => {
  const actual = await original<typeof import('../api')>();
  return {
    ...actual,
    Api: class extends actual.Api {
      override checkoutTicket = async (checkout: string, id: string) => {
        const result = await readDetail(checkout, id);
        return { ...result, ticket: { ...result.ticket, store: result.store } };
      };
    },
  };
});
vi.mock('../project-ticket-refresh', async (original) => ({
  ...(await original<typeof import('../project-ticket-refresh')>()),
  loadProjectTicketRefresh: load,
}));

const row = (slug: string): TicketRow => ({
  connection_id: 'git',
  native_id: slug,
  qualified_id: `git:${slug}`,
  id: slug,
  slug,
  title: slug,
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
});
const counts = checkoutTicketCountsFixture({ total: 2, queued: 2, open: 2, started: 2 });

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

function owner(search?: () => ReturnType<typeof createWorkspaceSearchController>) {
  let current = { id: 'p1', apiPath: '/api/p1' } as Project;
  const project = () => current;
  const barrier = createRefreshBarrier();
  let anchor: string | undefined = 'git:GONE';
  const bindings = {
    loading: signal(false),
    error: signal(''),
    refreshError: signal(''),
    selectedView: signal<TicketView>('all'),
    tickets: signal<TicketRow[]>([]),
    ticketRowsByProject: signal<Record<string, TicketRow[]>>({}),
    ticketNextCursor: signal<string | undefined>(undefined),
    ticketPageQuery: signal<CheckoutTicketQuery>({ collection: 'queue' }),
    ticketCountsByProject: signal<Record<string, CheckoutTicketCounts>>({}),
    partialSourcesByProject: signal<Record<string, boolean>>({}),
    boardColumnPages: signal<Record<string, BoardColumnPage>>({}),
    defaultProviders: signal<Record<string, ProjectTicketSources | undefined>>({
      p1: { sources: [{ provider: 'git', capabilities: { native_store: true } }] } as unknown as ProjectTicketSources,
    }),
    selectedTicketKeys: signal<string[]>(['git:A', 'git:GONE']),
    selectedTicket: signal<FullTicket | null>(null),
    corruptTickets: signal<CorruptTicket[]>([]),
    selectedCorruptKey: signal<string | undefined>(undefined),
    repository: signal(null),
    repositoryError: signal(''),
    commandDefinitions: signal([]),
    commandRuns: signal([]),
    projectProjectionById: signal<Record<string, CachedProjectProjection>>({}),
  };
  const reconcile = vi.fn();
  const flushEdits = vi.fn<() => Promise<boolean> | undefined>(() => undefined);
  const refresh = createProjectRefresh({
    ...bindings,
    localTicketMutationBarrier: barrier,
    pendingCreatedTickets: new PendingCreatedTickets(),
    ticketSelectionAnchor: {
      get: () => anchor,
      set: (value) => {
        anchor = value;
      },
    },
    project,
    sortedTicketQuery: (query) => ({ ...query, sort: 'updated', direction: 'descending' }),
    boardRefreshSpec: () => undefined,
    boardPagesWithVisibleLimit: (pages) => pages,
    workspaceSearchActive: () => search?.().workspaceSearchActive() ?? false,
    refreshTicketSearch: async () => search?.().refreshTicketSearch(),
    markProjectWarm: vi.fn(),
    recordAuthoritativeTicketTrend: vi.fn(),
    scheduleClaimLeaseExpiry: vi.fn(),
    reconcileRefreshedSelected: reconcile,
    flushSelectedTicketEdits: () => flushEdits(),
  });
  return {
    refresh,
    bindings,
    barrier,
    reconcile,
    flushEdits,
    project,
    anchor: () => anchor,
    switchProject: () => {
      current = { id: 'p2', apiPath: '/api/p2' } as Project;
      bindings.error.value = '';
      bindings.refreshError.value = '';
    },
  };
}

beforeEach(() => {
  load.mockReset();
  readDetail.mockReset();
});

describe('selected project refresh owner (HS2-BSSWGV)', () => {
  it.each(['after startup settles', 'while startup waits', 'before changing projects'] as const)(
    'HS2-0QEXGN restores the base view when search clears %s',
    async (timing) => {
      vi.useFakeTimers();
      vi.stubGlobal('window', { setTimeout, clearTimeout });
      try {
        const matching = {
            ...row('MATCH'),
            title: 'Synthetic sheet',
          },
          decoy = row('DECOY'),
          baseRows = [matching, decoy],
          base = { tickets: baseRows, nextCursor: 'base-cursor' },
          initialListReturned = deferred<undefined>(),
          repository = deferred<Response>(),
          lateSearch = deferred<Response>();
        let sentLateSearch = false;
        load.mockResolvedValue(base).mockImplementationOnce(async () => {
          initialListReturned.resolve(undefined);
          return base;
        });
        vi.stubGlobal(
          'fetch',
          vi.fn<typeof fetch>(async (input) => {
            const url = new URL(
              typeof input === 'string' ? input : input instanceof URL ? input.href : input.url,
              'http://local',
            );
            if (url.pathname.endsWith('/repository/status')) return repository.promise;
            if (url.searchParams.get('expr')?.includes('late')) {
              sentLateSearch = true;
              return lateSearch.promise;
            }
            return Response.json({
              items: [matching],
              counts,
              expression_applied: true,
              next_cursor: url.searchParams.has('cursor') ? null : 'search-cursor',
            });
          }),
        );
        const { refresh, bindings, project, switchProject } = owner(
          (): ReturnType<typeof createWorkspaceSearchController> => search,
        );
        const search = createWorkspaceSearchController({
          searchQuery: signal(''),
          searchTokens: signal<InlineSearchToken[]>([]),
          searchHelpOpen: signal(false),
          searchMatchKeys: signal<Set<string> | undefined>(undefined),
          sidebarSearchCounts: signal<SidebarSearchCounts | undefined>(undefined),
          selectedView: bindings.selectedView,
          searchAllTickets: signal(false),
          error: bindings.error,
          ticketPageQuery: bindings.ticketPageQuery,
          ticketNextCursor: bindings.ticketNextCursor,
          tickets: bindings.tickets,
          ticketRowsByProject: bindings.ticketRowsByProject,
          project,
          customViewFor: () => undefined,
          customViewsFor: () => [],
          activeWorkspaceSort: () => ({ sort: 'updated', sortDirection: 'descending' }),
          ticketSearchKey: (ticket) => ticket.qualified_id,
          mergeTicketLinkRows: (_existing, incoming) => [...incoming],
          refreshProject: refresh.refreshProject,
          resetBoardColumnPages: vi.fn(),
          resetProgressiveTicketRendering: vi.fn(),
          scheduleProjectSessionPersistence: vi.fn(),
        });

        const opening = refresh.refreshProject({ refreshRepository: true });
        await initialListReturned.promise;
        expect(bindings.tickets.value).toEqual([]);
        replaceTicketSearch(search.workspaceSearchModel, 'type:bug AND sheet');
        await vi.advanceTimersByTimeAsync(200);
        expect(bindings.tickets.value).toEqual([matching]);

        const finishRepository = () => {
          repository.resolve(
            Response.json({ ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0 }),
          );
        };
        if (timing !== 'while startup waits') {
          finishRepository();
          await opening;
          expect(bindings.tickets.value).toEqual([matching]);
        } else expect(bindings.loading.value).toBe(true);
        expect(bindings.ticketNextCursor.value).toBe('search-cursor');

        replaceTicketSearch(search.workspaceSearchModel, 'late OR sheet');
        await vi.advanceTimersByTimeAsync(200);
        expect(sentLateSearch).toBe(true);

        const previousBase = deferred<ProjectTicketRefresh>();
        if (timing === 'before changing projects') load.mockImplementationOnce(() => previousBase.promise);
        search.workspaceSearchModel.clear();
        await vi.advanceTimersByTimeAsync(200);
        expect(search.workspaceSearchActive()).toBe(false);
        expect(load).toHaveBeenCalledTimes(2);

        if (timing === 'before changing projects') {
          switchProject();
          const nextRows = [row('NEXT-PROJECT')];
          load.mockResolvedValueOnce({ tickets: nextRows, nextCursor: 'next-project-cursor' });
          await refresh.refreshProject();
          previousBase.resolve(base);
          lateSearch.resolve(Response.json({ items: [row('LATE')], counts, expression_applied: true }));
          await vi.advanceTimersByTimeAsync(0);
          expect(bindings.tickets.value).toEqual(nextRows);
          expect(bindings.ticketNextCursor.value).toBe('next-project-cursor');
        } else {
          expect(bindings.loading.value).toBe(false);
          if (timing === 'while startup waits') finishRepository();
          await opening;
          lateSearch.resolve(Response.json({ items: [row('LATE')], counts, expression_applied: true }));
          await vi.advanceTimersByTimeAsync(0);
          expect(bindings.tickets.value).toEqual(baseRows);
          expect(bindings.ticketNextCursor.value).toBe('base-cursor');
        }
      } finally {
        vi.useRealTimers();
        vi.unstubAllGlobals();
      }
    },
  );

  it('HS2-J118P3 reconciles against the current same-ticket state instead of a captured previous object', async () => {
    const { refresh, bindings, reconcile } = owner();
    const previous = row('A') as FullTicket;
    bindings.selectedTicketKeys.value = ['git:A'];
    bindings.selectedTicket.value = previous;
    load.mockResolvedValue({ tickets: [row('A')] });
    let release!: (result: { store: string; ticket: FullTicket }) => void;
    const detail = readDetail.mockImplementation(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    const pending = refresh.refreshProject();
    await vi.waitFor(() => {
      expect(detail).toHaveBeenCalled();
    });
    const shown = { ...previous, title: 'current shown state' },
      refreshed = { ...previous, title: 'refreshed' };
    bindings.selectedTicket.value = shown;
    release({ store: 'git', ticket: refreshed });
    await pending;
    expect(reconcile).toHaveBeenCalledExactlyOnceWith(shown, expect.objectContaining(refreshed));
  });
  it('HS2-J118P3 keeps newer Worker detail when an older ordinary read finishes, and clears loading', async () => {
    const { refresh, bindings, reconcile } = owner();
    const previous = { ...row('A'), title: 'before' } as FullTicket;
    const newer = { ...previous, title: 'newer Worker detail', concurrency_token: 'worker-new' };
    bindings.selectedTicketKeys.value = ['git:A'];
    bindings.selectedTicket.value = previous;
    load.mockResolvedValue({ tickets: [row('A')], ticketCounts: counts });
    let release!: (result: { store: string; ticket: FullTicket }) => void;
    const detail = readDetail.mockImplementation(
      () =>
        new Promise((resolve) => {
          release = resolve;
        }),
    );
    const pending = refresh.refreshProject();
    await vi.waitFor(() => {
      expect(detail).toHaveBeenCalledWith('p1', 'git:A');
    });
    refresh.invalidateSelectedDetail();
    bindings.selectedTicket.value = newer;
    release({ store: 'git', ticket: { ...previous, title: 'older ordinary response' } });
    await pending;
    expect(reconcile).not.toHaveBeenCalled();
    expect(bindings.selectedTicket.value).toBe(newer);
    expect(bindings.loading.value).toBe(false);
    expect(bindings.tickets.value).toEqual([row('A')]);
    detail.mockResolvedValue({ store: 'git', ticket: newer });
    await refresh.refreshProject();
    expect(reconcile).toHaveBeenCalledWith(newer, expect.objectContaining(newer));
  });

  it('HS2-J118P3 rejects ordinary detail after a duplicate-slug selection or project change', async () => {
    for (const changeProject of [false, true]) {
      const { refresh, bindings, reconcile, switchProject } = owner();
      const previous = row('A') as FullTicket;
      bindings.selectedTicketKeys.value = ['git:A'];
      bindings.selectedTicket.value = previous;
      load.mockResolvedValue({ tickets: [row('A')] });
      let release!: (result: { store: string; ticket: FullTicket }) => void;
      const detail = readDetail.mockImplementation(
        () =>
          new Promise((resolve) => {
            release = resolve;
          }),
      );
      const pending = refresh.refreshProject();
      await vi.waitFor(() => {
        expect(detail).toHaveBeenCalled();
      });
      const next = { ...previous, qualified_id: 'another:A' };
      bindings.selectedTicket.value = next;
      if (changeProject) switchProject();
      release({ store: 'git', ticket: previous });
      await pending;
      expect(reconcile).not.toHaveBeenCalled();
      expect(bindings.selectedTicket.value).toBe(next);
      detail.mockReset();
    }
  });
  it('HS2-0SB96H keeps an open Workers ticket the list does not draw, and prunes by key', async () => {
    const { refresh, bindings } = owner();
    // The open ticket is another source's ticket the list keeps by its id, not by its key.
    const workers = { ...row('A'), qualified_id: 'other:A' } as FullTicket;
    bindings.selectedTicketKeys.value = ['other:A'];
    bindings.selectedTicket.value = workers;
    readDetail.mockResolvedValue({ store: 'other', ticket: workers });
    load.mockResolvedValue({ tickets: [row('A')], ticketCounts: counts });
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual(['other:A']);
    // Without an open ticket, a key the rows do not carry leaves even when a row shares its slug.
    bindings.selectedTicket.value = null;
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual([]);
  });
  it('applies the authoritative rows, counts, and projection and prunes a vanished selection', async () => {
    const { refresh, bindings, anchor } = owner();
    load.mockResolvedValue({ tickets: [row('A'), row('B')], ticketCounts: counts, nextCursor: 'c2' });
    await refresh.refreshProject();
    expect(bindings.tickets.value.map((item) => item.slug)).toEqual(['A', 'B']);
    expect(bindings.ticketRowsByProject.value.p1).toHaveLength(2);
    expect(bindings.ticketCountsByProject.value.p1).toBe(counts);
    expect(bindings.ticketNextCursor.value).toBe('c2');
    expect(bindings.selectedTicketKeys.value).toEqual(['git:A']);
    expect(anchor()).toBeUndefined();
    expect(bindings.projectProjectionById.value.p1).toMatchObject({ corruptTickets: [], repository: null });
    expect(bindings.loading.value).toBe(false);
  });

  it('pairs the continuation cursor with the sorted query it was issued for (HS2-9ZZ8QQ)', async () => {
    const { refresh, bindings } = owner();
    load.mockResolvedValue({ tickets: [row('A')], ticketCounts: counts, nextCursor: 'c-sorted' });
    await refresh.refreshProject();
    const requested = load.mock.calls[0] as unknown as [unknown, string, CheckoutTicketQuery];
    expect(requested[2]).toMatchObject({ sort: 'updated', direction: 'descending' });
    expect(bindings.ticketNextCursor.value).toBe('c-sorted');
    expect(bindings.ticketPageQuery.value).toEqual(requested[2]);
    // A later sort change refreshes again: cursor and query move together.
    load.mockResolvedValue({ tickets: [row('B')], ticketCounts: counts, nextCursor: 'c-next' });
    await refresh.refreshProject();
    expect(bindings.ticketPageQuery.value).toEqual((load.mock.calls[1] as unknown as unknown[])[2]);
    expect(bindings.ticketNextCursor.value).toBe('c-next');
  });

  it('drops a refresh invalidated by a local write that began while it waited', async () => {
    const { refresh, bindings, barrier } = owner();
    load.mockResolvedValue({ tickets: [row('STALE')], ticketCounts: counts });
    const release = barrier.begin(),
      pending = refresh.refreshProject();
    refresh.invalidate();
    release();
    await pending;
    expect(load).not.toHaveBeenCalled();
    expect(bindings.tickets.value).toEqual([]);
  });

  it('reports a failed refresh as the workspace error', async () => {
    const { refresh, bindings } = owner();
    load.mockRejectedValue(new Error('offline'));
    await refresh.refreshProject();
    expect(bindings.refreshError.value).toBe('offline');
    expect(bindings.error.value).toBe('');
    expect(bindings.loading.value).toBe(false);
  });

  it('HS2-4Q44N2 preserves mutation failures while repeated refreshes replace and clear only index errors', async () => {
    const { refresh, bindings } = owner();
    bindings.error.value = 'ticket changed since it was read';
    load.mockResolvedValueOnce({ tickets: [row('A')], ticketsError: 'index unavailable' });
    await refresh.refreshProject();
    expect(bindings.error.value).toBe('ticket changed since it was read');
    expect(bindings.refreshError.value).toBe('index unavailable');

    load.mockResolvedValueOnce({ tickets: [row('A')], corruptTicketsError: 'corrupt source unavailable' });
    await refresh.refreshProject();
    expect(bindings.error.value).toBe('ticket changed since it was read');
    expect(bindings.refreshError.value).toBe('corrupt source unavailable');

    load.mockResolvedValueOnce({ tickets: [row('A')] });
    await refresh.refreshProject();
    expect(bindings.error.value).toBe('ticket changed since it was read');
    expect(bindings.refreshError.value).toBe('');
  });

  it('HS2-4Q44N2 keeps equal-text mutation and refresh failures independent through dismissal and reset', async () => {
    const { refresh, bindings } = owner();
    bindings.error.value = 'same failure';
    load.mockResolvedValueOnce({ tickets: [row('A')], ticketsError: 'same failure' });
    await refresh.refreshProject();
    expect(bindings.error.value).toBe('same failure');
    expect(bindings.refreshError.value).toBe('same failure');

    // Dismissal and a further edit clear/change the mutation owner independently.
    bindings.error.value = '';
    bindings.refreshError.value = '';
    bindings.error.value = 'next edit failed';
    load.mockResolvedValueOnce({ tickets: [row('A')] });
    await refresh.refreshProject();
    expect(bindings.error.value).toBe('next edit failed');
    expect(bindings.refreshError.value).toBe('');
  });

  it('HS2-4Q44N2 ignores an old project refresh after activation resets both error owners', async () => {
    const { refresh, bindings, switchProject } = owner();
    let finish: ((value: ProjectTicketRefresh) => void) | undefined;
    load.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          finish = resolve;
        }),
    );
    bindings.error.value = 'old mutation';
    const pending = refresh.refreshProject();
    await vi.waitFor(() => {
      expect(finish).toBeDefined();
    });
    switchProject();
    finish?.({ tickets: [row('OLD')], ticketsError: 'old source' });
    await pending;
    expect(bindings.error.value).toBe('');
    expect(bindings.refreshError.value).toBe('');
  });
});

describe('a refresh that prunes the selected ticket with an open edit (HS2-QW3PGE)', () => {
  /** Mirrors updateSelectedTracked: the save resolves its ticket only when it runs. */
  function editedOwner() {
    const owned = owner();
    const { bindings } = owned;
    bindings.selectedTicketKeys.value = ['git:A'];
    bindings.selectedTicket.value = row('A') as FullTicket;
    bindings.tickets.value = [row('A'), row('B')];
    const writes: Array<{ slug: string; value: string; listed: boolean }> = [];
    let hold: Promise<void> | undefined;
    const autosave = createFocusLossAutosave(async (value: string) => {
      const target = bindings.selectedTicket.value;
      if (!target) return false;
      writes.push({ slug: target.slug, value, listed: bindings.tickets.value.some((item) => item.id === target.id) });
      await hold;
      return true;
    });
    owned.flushEdits.mockImplementation(() => (autosave.pending() ? autosave.flush() : undefined));
    return {
      ...owned,
      autosave,
      writes,
      holdSaves: (gate: Promise<void>) => {
        hold = gate;
      },
    };
  }
  function gate() {
    let open!: () => void;
    const promise = new Promise<void>((resolve) => {
      open = resolve;
    });
    return { promise, open };
  }

  it('saves the edit against its own ticket before deselecting, then a later blur writes nothing', async () => {
    const { refresh, bindings, autosave, writes, flushEdits } = editedOwner();
    autosave.schedule('typed text');
    load.mockResolvedValue({ tickets: [row('B')], ticketCounts: counts });
    await refresh.refreshProject();
    // The save ran while A was still selected and listed; the deferred refresh then pruned it.
    expect(writes).toEqual([{ slug: 'A', value: 'typed text', listed: true }]);
    await vi.waitFor(() => {
      expect(bindings.selectedTicket.value).toBeNull();
    });
    expect(bindings.tickets.value.map((item) => item.slug)).toEqual(['B']);
    expect(bindings.selectedTicketKeys.value).toEqual([]);
    expect(bindings.loading.value).toBe(false);
    expect(load).toHaveBeenCalledTimes(2);
    expect(flushEdits).toHaveBeenCalledTimes(2);
    // Focus leaves the (now closed) editor: nothing is left to save, so no duplicate write.
    await expect(autosave.flush()).resolves.toBe(true);
    expect(writes).toHaveLength(1);
  });

  it('prunes straight away when the selected ticket has no unsaved edit', async () => {
    const { refresh, bindings, flushEdits, writes } = editedOwner();
    load.mockResolvedValue({ tickets: [row('B')], ticketCounts: counts });
    await refresh.refreshProject();
    expect(flushEdits).toHaveBeenCalledOnce();
    expect(writes).toEqual([]);
    expect(bindings.selectedTicket.value).toBeNull();
    expect(load).toHaveBeenCalledOnce();
  });

  it('leaves an open edit alone while its ticket stays listed (no write while typing)', async () => {
    const { refresh, bindings, autosave, flushEdits, writes } = editedOwner();
    autosave.schedule('still typing');
    readDetail.mockResolvedValue({ store: 'git', ticket: row('A') as FullTicket });
    load.mockResolvedValue({ tickets: [row('A')], ticketCounts: counts });
    await refresh.refreshProject();
    expect(flushEdits).not.toHaveBeenCalled();
    expect(writes).toEqual([]);
    expect(autosave.pending()).toBe(true);
    expect(bindings.selectedTicket.value?.slug).toBe('A');
  });

  it('keeps the selection without a second write when the ticket comes back in the next refresh', async () => {
    const { refresh, bindings, autosave, flushEdits, writes } = editedOwner();
    autosave.schedule('typed text');
    readDetail.mockResolvedValue({ store: 'git', ticket: row('A') as FullTicket });
    load.mockResolvedValueOnce({ tickets: [row('B')], ticketCounts: counts });
    load.mockResolvedValue({ tickets: [row('A'), row('B')], ticketCounts: counts });
    await refresh.refreshProject();
    await vi.waitFor(() => {
      expect(load).toHaveBeenCalledTimes(2);
    });
    await vi.waitFor(() => {
      expect(readDetail).toHaveBeenCalled();
    });
    expect(bindings.selectedTicket.value?.slug).toBe('A');
    expect(bindings.selectedTicketKeys.value).toEqual(['git:A']);
    expect(writes).toEqual([{ slug: 'A', value: 'typed text', listed: true }]);
    expect(flushEdits).toHaveBeenCalledOnce();
    expect(autosave.pending()).toBe(false);
  });

  it('waits for a save already in flight, then saves the later edit to the same ticket before pruning', async () => {
    const { refresh, bindings, autosave, writes, holdSaves } = editedOwner();
    const first = gate();
    holdSaves(first.promise);
    autosave.schedule('first blur');
    const blur = autosave.flush();
    // The user refocuses and types again while the first save is still in flight.
    autosave.schedule('second edit');
    load.mockResolvedValue({ tickets: [row('B')], ticketCounts: counts });
    await refresh.refreshProject();
    // A repeated refresh during the same save neither prunes nor writes again.
    await refresh.refreshProject();
    expect(bindings.selectedTicket.value?.slug).toBe('A');
    expect(writes.map((write) => write.value)).toEqual(['first blur']);
    first.open();
    await blur;
    await vi.waitFor(() => {
      expect(bindings.selectedTicket.value).toBeNull();
    });
    expect(writes).toEqual([
      { slug: 'A', value: 'first blur', listed: true },
      { slug: 'A', value: 'second edit', listed: true },
    ]);
  });

  it('defers a prune caused by another worker changing the ticket (a live change event)', async () => {
    const { refresh, bindings, autosave, writes } = editedOwner();
    autosave.schedule('typed text');
    // The view is unchanged; the store now reports A completed, so the open view omits it.
    load.mockResolvedValue({ tickets: [row('B')], ticketCounts: counts });
    bindings.selectedView.value = 'all';
    await refresh.refreshProject({ showLoading: false, quiet: true });
    expect(writes).toEqual([{ slug: 'A', value: 'typed text', listed: true }]);
    await vi.waitFor(() => {
      expect(bindings.selectedTicket.value).toBeNull();
    });
  });

  it('clears a toggled-off range anchor when its row leaves', async () => {
    const { refresh, bindings, anchor } = owner();
    // GONE anchors a shift-click range but is no longer selected; selection length does not change.
    bindings.selectedTicketKeys.value = ['git:A'];
    load.mockResolvedValue({ tickets: [row('A'), row('B')], ticketCounts: counts });
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual(['git:A']);
    expect(anchor()).toBeUndefined();
  });

  it('HS2-YAME3D keeps a live anchor, then empties and refills without restoring the selection', async () => {
    const { refresh, bindings, anchor } = owner();
    // A leaves while the anchor's row stays: the anchor keeps ranging from GONE.
    load.mockResolvedValue({ tickets: [row('GONE'), row('B')], ticketCounts: counts });
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual(['git:GONE']);
    expect(anchor()).toBe('git:GONE');
    // A repeated refresh with the same rows changes nothing.
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual(['git:GONE']);
    expect(anchor()).toBe('git:GONE');
    // An empty refresh clears both, and a refill never brings them back.
    load.mockResolvedValue({ tickets: [], ticketCounts: counts });
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual([]);
    expect(anchor()).toBeUndefined();
    load.mockResolvedValue({ tickets: [row('A'), row('GONE')], ticketCounts: counts });
    await refresh.refreshProject();
    expect(bindings.selectedTicketKeys.value).toEqual([]);
    expect(anchor()).toBeUndefined();
  });

  it('decides a prune only for an authoritative, non-search page without the selected row', () => {
    const selected = { id: 'A' };
    expect(refreshPrunesSelectedTicket(selected, [{ id: 'B' }], false)).toBe(true);
    expect(refreshPrunesSelectedTicket(selected, [{ id: 'A' }], false)).toBe(false);
    expect(refreshPrunesSelectedTicket(selected, [{ id: 'B' }], true)).toBe(false);
    expect(refreshPrunesSelectedTicket(selected, undefined, false)).toBe(false);
    expect(refreshPrunesSelectedTicket(null, [{ id: 'B' }], false)).toBe(false);
    expect(refreshPrunesSelectedTicket(selected, [], false)).toBe(true);
  });
});

describe('sameTicketQuery (HS2-9DF0DA)', () => {
  it('matches queries that select the same rows in the same order', () => {
    expect(
      sameTicketQuery({ collection: 'archive', sort: 'updated' }, { sort: 'updated', collection: 'archive' }),
    ).toBe(true);
    expect(sameTicketQuery({ collection: 'archive' }, { collection: 'archive', tags: undefined })).toBe(true);
    expect(sameTicketQuery({ collection: 'archive' }, { collection: 'queue' })).toBe(false);
    expect(sameTicketQuery({ collection: 'archive', sort: 'updated' }, { collection: 'archive', sort: 'title' })).toBe(
      false,
    );
    expect(sameTicketQuery({ tags: 'a,b' }, { tags: 'b,a' })).toBe(false);
    expect(sameTicketQuery({}, {})).toBe(true);
  });
});
