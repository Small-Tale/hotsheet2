import { signal } from 'kerfjs';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { CheckoutTicketCounts, LiveStoreState } from '../api';
import {
  aggregateTerminalProjectSummaries,
  GRID_SIDEBAR_PAGE_STORAGE_KEY,
} from '../components/terminal-operations-sidebar';
import type { Project } from '../interactions/types';
import { createLiveStateStore } from '../live-state';
import { allProjectLiveStates, createRemoteLiveStates } from '../remote-live-states';
import { remoteProjectId } from '../remote-projects/identity';
import { createTerminalOperationsSurface } from './terminal-operations-surface';

const MINUTE = 60_000;
const NOW = 1_800_000_000_000; // a whole minute

/** A snapshot in the server's exact shape (HS2-JTTQMY); synthetic names only. */
function store(id: string, checkouts: string[], overrides: Partial<LiveStoreState> = {}): LiveStoreState {
  return {
    store: id,
    root: `/work/${id}.hs2`,
    name: id,
    checkouts,
    epoch_ms: 1,
    revision: 1,
    state: 'active',
    activity: {
      word: 'active',
      active_since_ms: NOW - 10 * MINUTE,
      stopped_at_ms: null,
      last_progress_ms: NOW - 2 * MINUTE,
      idle_deadline_ms: null,
      stalled: [],
      halted: [],
      causes: [],
    },
    claims: [],
    workers: { live: 1, expected: 1 },
    waiting: { count: 0, tickets: [] },
    rates: {
      tokens: { window_minutes: 1, minutes: [{ start_ms: NOW, tokens: 600 }], peak_per_minute: 1000 },
      tickets_updated: { window_minutes: 60, at_ms: [NOW - MINUTE], peak_per_hour: 10 },
    },
    ...overrides,
  };
}

function memoryStorage(initial: Record<string, string> = {}) {
  const values = new Map(Object.entries(initial));
  return {
    values,
    getItem: (key: string) => values.get(key) ?? null,
    setItem: (key: string, value: string) => void values.set(key, value),
  };
}

function surfaceWith(options: Partial<Parameters<typeof createTerminalOperationsSurface>[0]> = {}) {
  return createTerminalOperationsSurface({
    partialSourcesByProject: signal({}),
    projects: signal([{ id: 'p1', name: 'One' } as Project, { id: 'p2', name: 'Two' } as Project]),
    projectTicketCounts: () => ({ completed_today: 0, started: 0 }) as CheckoutTicketCounts,
    selectedProjectId: signal('p1'),
    ticketRowsByProject: signal({}),
    tickets: signal([]),
    ...options,
  });
}

describe('grid sidebar live numbers and page (HS2-EZSQDF)', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('projects each project its linked stores and counts a shared store once in All projects', () => {
    const liveStates = createLiveStateStore();
    liveStates.apply(store('s1', ['p1', 'p2']));
    liveStates.apply(store('s2', ['p2'], { state: 'may_be_stuck' }));
    const surface = surfaceWith({ liveStates });
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.projects.map((item) => [item.id, item.live?.state, item.live?.tokensPerMinute])).toEqual([
      ['p1', 'active', 600],
      ['p2', 'may_be_stuck', 1200],
    ]);
    expect(props.allLive).toMatchObject({ state: 'may_be_stuck', tokensPerMinute: 1200, workersLive: 2 });
    surface.dispose();
  });

  it('gives each project its sorted live store keys for the All projects completion count (HS2-AZX4H6)', () => {
    const liveStates = createLiveStateStore();
    liveStates.apply(store('s2', ['p1', 'p2']));
    liveStates.apply(store('s1', ['p1', 'p2']));
    const surface = surfaceWith({
      liveStates,
      projectTicketCounts: () => ({ completed_today: 3, started: 2 }) as CheckoutTicketCounts,
    });
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.projects.map((item) => item.storeKeys)).toEqual([
      ['s1', 's2'],
      ['s1', 's2'],
    ]);
    expect(aggregateTerminalProjectSummaries(props.projects)).toMatchObject({ completedToday: 3, inProgress: 2 });
    surface.dispose();
  });

  it('counts shared instances once and scopes legacy URL ids by host (HS2-23AEMM, HS2-0YFJ1C)', () => {
    const local = createLiveStateStore();
    const peers = createRemoteLiveStates();
    const binding = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
    const clone = remoteProjectId(binding, 'p2');
    const legacy = remoteProjectId(binding, 'p4');
    local.apply(store('local-store', ['p1'], { instance_id: 'I1', workers: { live: 2, expected: 3 } }));
    peers.storeFor(clone).apply(store('peer-store', ['p2'], { instance_id: 'I1', workers: { live: 2, expected: 3 } }));
    // Each legacy store only has a server-local URL id. These two equal ids are independent stores.
    local.apply(store('legacy', ['p3'], { workers: { live: 1, expected: 2 } }));
    peers.storeFor(legacy).apply(store('legacy', ['p4'], { workers: { live: 3, expected: 4 } }));
    const projects = signal([
      { id: 'p1', name: 'Local clone' } as Project,
      { id: clone, name: 'Host · Clone' } as Project,
      { id: 'p3', name: 'Local legacy' } as Project,
      { id: legacy, name: 'Host · Legacy' } as Project,
    ]);
    const surface = surfaceWith({
      liveStates: allProjectLiveStates(local, peers, () => 'Host'),
      projects,
      projectTicketCounts: () => ({ completed_today: 4, started: 1 }) as CheckoutTicketCounts,
    });
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.projects.map((item) => item.storeKeys)).toEqual([
      ['instance:I1'],
      ['instance:I1'],
      ['legacy'],
      [`remote:${binding}:legacy`],
    ]);
    expect(props.projects.map((item) => [item.live?.workersLive, item.live?.workersExpected])).toEqual([
      [2, 3],
      [2, 3],
      [1, 2],
      [3, 4],
    ]);
    expect(aggregateTerminalProjectSummaries(props.projects)).toMatchObject({ completedToday: 12, inProgress: 3 });
    expect(props.allLive).toMatchObject({ workersLive: 6, workersExpected: 9 });
    surface.dispose();
  });

  it('passes each project its reported source shares for All projects (HS2-AP1ZCS)', () => {
    const shares = {
      p1: [{ source: 'instance:S1', started: 1, completed_today: 2, completion_trend: [2] }],
      p2: [
        { source: 'instance:S1', started: 1, completed_today: 2, completion_trend: [2] },
        { source: 'instance:S2', started: 0, completed_today: 1, completion_trend: [1] },
      ],
    } as Record<string, CheckoutTicketCounts['sources']>;
    const surface = surfaceWith({
      projects: signal([{ id: 'p1', name: 'One' } as Project, { id: 'p2', name: 'Two' } as Project]),
      projectTicketCounts: (id: string) =>
        ({ completed_today: 9, started: 9, sources: shares[id] }) as CheckoutTicketCounts,
    });
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.projects.map((item) => item.sources?.map((share) => share.source))).toEqual([
      ['instance:S1'],
      ['instance:S1', 'instance:S2'],
    ]);
    expect(aggregateTerminalProjectSummaries(props.projects)).toMatchObject({ completedToday: 3, inProgress: 1 });
    surface.dispose();
  });

  it('counts All projects workers only for loaded projects with a tab (HS2-0ZVS5W)', () => {
    const liveStates = createLiveStateStore();
    liveStates.apply(store('s1', ['p1'], { workers: { live: 2, expected: 3 } }));
    liveStates.apply(store('s2', ['p2'], { workers: { live: 1, expected: 4 } }));
    // A registered project without an open tab still has a hosted store with workers.
    liveStates.apply(store('closed', ['p3'], { workers: { live: 5, expected: 9 } }));
    const projects = signal([{ id: 'p1', name: 'One' } as Project, { id: 'p2', name: 'Two' } as Project]);
    const surface = surfaceWith({ liveStates, projects });
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.allLive).toMatchObject({ workersLive: 3, workersExpected: 7 });
    // Closing a tab drops its store from the count; opening one adds it.
    projects.value = [{ id: 'p1', name: 'One' } as Project];
    expect(surface.terminalOperationsSurfaceProps().projects.map((item) => item.id)).toEqual(['p1']);
    projects.value = [{ id: 'p1', name: 'One' } as Project, { id: 'p3', name: 'Three' } as Project];
    expect(surface.terminalOperationsSurfaceProps().allLive).toMatchObject({ workersLive: 7, workersExpected: 12 });
    surface.dispose();
  });

  it('leaves live numbers out before any store reports, and arms no clock', () => {
    const liveStates = createLiveStateStore();
    const surface = surfaceWith({ liveStates });
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.projects.every((item) => item.live === undefined)).toBe(true);
    expect(props.allLive).toBeUndefined();
    expect(vi.getTimerCount()).toBe(0);
  });

  it('decays rates on a local minute clock that re-renders without a request', () => {
    const fetchSpy = vi.spyOn(globalThis, 'fetch');
    const liveStates = createLiveStateStore();
    liveStates.apply(store('s1', ['p1']));
    const surface = surfaceWith({ liveStates });
    expect(surface.terminalOperationsSurfaceProps().projects[0]?.live?.tokensPerMinute).toBe(600);
    expect(vi.getTimerCount()).toBe(1);
    // One render arms one timer; renders in between do not stack timers.
    surface.terminalOperationsSurfaceProps();
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(MINUTE);
    expect(surface.terminalOperationsSurfaceProps().projects[0]?.live?.tokensPerMinute).toBe(0);
    expect(fetchSpy).not.toHaveBeenCalled();
    surface.dispose();
    expect(vi.getTimerCount()).toBe(0);
    // The clock stops when the last store is gone.
    const again = surfaceWith({ liveStates });
    again.terminalOperationsSurfaceProps();
    liveStates.reset();
    vi.advanceTimersByTime(MINUTE);
    expect(vi.getTimerCount()).toBe(0);
    fetchSpy.mockRestore();
  });

  it('keeps the display clock while a peer tab is open and stops after it closes (HS2-0YFJ1C)', () => {
    const local = createLiveStateStore();
    const peers = createRemoteLiveStates();
    const projectId = remoteProjectId('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'peer');
    const projects = signal([{ id: projectId, name: 'Host · Peer' } as Project]);
    peers.storeFor(projectId).apply(store('remote', ['peer']));
    const surface = surfaceWith({ liveStates: allProjectLiveStates(local, peers, () => 'Host'), projects });
    expect(surface.terminalOperationsSurfaceProps().allLive?.tokensPerMinute).toBe(600);
    expect(vi.getTimerCount()).toBe(1);
    vi.advanceTimersByTime(MINUTE);
    expect(vi.getTimerCount()).toBe(1);
    expect(surface.terminalOperationsSurfaceProps().allLive?.tokensPerMinute).toBe(0);
    projects.value = [];
    vi.advanceTimersByTime(MINUTE);
    expect(vi.getTimerCount()).toBe(0);
    expect(surface.terminalOperationsSurfaceProps().allLive).toBeUndefined();
    surface.dispose();
  });

  it('feeds the Gauges page host readout the All projects live summary (HS2-Y3E10H)', () => {
    const liveStates = createLiveStateStore();
    // s1 is linked by both projects and counts once; the unopened project's store is left out.
    liveStates.apply(store('s1', ['p1', 'p2']));
    liveStates.apply(store('s2', ['p2']));
    liveStates.apply(store('closed', ['p3']));
    const host = {
      hostName: 'Synthetic host',
      hasReport: true,
      cpu: { status: 'unavailable' },
      memory: { status: 'unavailable' },
      cpuTrend: [],
    } as const;
    const hostGauges = vi.fn(() => host);
    const surface = surfaceWith({ liveStates, hostGauges });
    // Other pages read the host, whose report offers Host Stats (HS2-0WVTWP), but not the summary.
    expect(surface.terminalOperationsSurfaceProps()).not.toHaveProperty('hostSummary');
    expect(hostGauges).toHaveBeenCalled();
    surface.selectGridSidebarPage('gauges');
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.host).toBe(host);
    expect(props.hostSummary).toMatchObject({ tokensPerMinute: 1200, workersLive: 2 });
    expect(props.hostSummary?.tokenSeries).toEqual({ bucketMs: 60_000, buckets: [{ startMs: NOW, tokens: 1200 }] });
    // Without host readings there is no readout, so no summary either.
    const hostless = surfaceWith({ liveStates, hostGauges: () => undefined });
    hostless.selectGridSidebarPage('gauges');
    expect(hostless.terminalOperationsSurfaceProps()).not.toHaveProperty('hostSummary');
    surface.dispose();
    hostless.dispose();
  });

  it('feeds the Host Stats page the selected host, its callouts, remote flag, and allowances (HS2-0WVTWP)', () => {
    const liveStates = createLiveStateStore();
    liveStates.apply(store('s1', ['p1', 'p2']));
    const host = {
      hostName: 'Synthetic host',
      hasReport: true,
      cpu: { status: 'unavailable' },
      memory: { status: 'unavailable' },
      cpuTrend: [],
    } as const;
    const callouts = [{ signal: 'disk', level: 'warning', text: 'Disk 5 GB free' }] as const;
    const hostCallouts = vi.fn(() => callouts);
    const providerAllowances = vi.fn(() => ({ error: 'Allowances unavailable' }));
    const storage = memoryStorage({ [GRID_SIDEBAR_PAGE_STORAGE_KEY]: 'host-stats' });
    const surface = surfaceWith({ liveStates, hostGauges: () => host, hostCallouts, providerAllowances, storage });
    // The persisted Host Stats page restores, with every Host Stats prop.
    const props = surface.terminalOperationsSurfaceProps();
    expect(props.page).toBe('host-stats');
    expect(props.host).toBe(host);
    expect(props.hostSummary).toMatchObject({ workersLive: 1 });
    expect(props.hostCallouts).toBe(callouts);
    expect(props.hostIsRemote).toBe(false);
    expect(props.allowances).toEqual({ error: 'Allowances unavailable' });
    expect(hostCallouts).toHaveBeenCalledWith(expect.objectContaining({ id: 'p1' }));
    // Other pages keep the host (it decides whether the page is offered) but skip the page's extras.
    surface.selectGridSidebarPage('completion');
    const completion = surface.terminalOperationsSurfaceProps();
    expect(completion.host).toBe(host);
    for (const key of ['hostSummary', 'hostCallouts', 'hostIsRemote', 'allowances'])
      expect(completion).not.toHaveProperty(key);
    // A remote project's host reads as remote.
    const remote = surfaceWith({
      projects: signal([{ id: 'remote:demo', name: 'Remote' } as Project]),
      selectedProjectId: signal('remote:demo'),
      hostGauges: () => host,
      storage: memoryStorage({ [GRID_SIDEBAR_PAGE_STORAGE_KEY]: 'host-stats' }),
    });
    expect(remote.terminalOperationsSurfaceProps()).toMatchObject({ hostIsRemote: true, hostCallouts: [] });
    // Without host readings there is nothing to show, and the stored choice survives for when a report arrives.
    const hostless = surfaceWith({
      hostGauges: () => undefined,
      storage: memoryStorage({ [GRID_SIDEBAR_PAGE_STORAGE_KEY]: 'host-stats' }),
    });
    expect(hostless.terminalOperationsSurfaceProps()).toMatchObject({ page: 'host-stats' });
    expect(hostless.terminalOperationsSurfaceProps()).not.toHaveProperty('host');
    expect(hostless.terminalOperationsSurfaceProps()).not.toHaveProperty('hostCallouts');
    surface.dispose();
    remote.dispose();
    hostless.dispose();
  });

  it('starts on Completion, restores and persists the viewer page, and ignores unknown values', () => {
    expect(surfaceWith().terminalOperationsSurfaceProps().page).toBe('completion');
    const storage = memoryStorage({ [GRID_SIDEBAR_PAGE_STORAGE_KEY]: 'triage' });
    const surface = surfaceWith({ storage });
    expect(surface.terminalOperationsSurfaceProps().page).toBe('triage');
    surface.selectGridSidebarPage('gauges');
    expect(surface.terminalOperationsSurfaceProps().page).toBe('gauges');
    expect(storage.values.get(GRID_SIDEBAR_PAGE_STORAGE_KEY)).toBe('gauges');
    surface.selectGridSidebarPage('bogus');
    expect(surface.gridSidebarPage.value).toBe('completion');
    expect(
      surfaceWith({ storage: memoryStorage({ [GRID_SIDEBAR_PAGE_STORAGE_KEY]: 'x' }) }).gridSidebarPage.value,
    ).toBe('completion');
  });

  it('keeps working when storage throws', () => {
    const storage = {
      getItem: () => {
        throw new Error('blocked');
      },
      setItem: () => {
        throw new Error('blocked');
      },
    };
    const surface = surfaceWith({ storage });
    expect(surface.gridSidebarPage.value).toBe('completion');
    surface.selectGridSidebarPage('triage');
    expect(surface.gridSidebarPage.value).toBe('triage');
  });
});

describe('grid sidebar Minimized Projects group (HS2-RNW1YT)', () => {
  it('passes minimized tabs through, starts collapsed, and toggles on every page', () => {
    const minimizedProjectIds = signal<string[]>([]);
    const surface = surfaceWith({ minimizedProjectIds });
    expect(surface.terminalOperationsSurfaceProps()).not.toHaveProperty('minimizedProjectIds');
    minimizedProjectIds.value = ['p2'];
    expect(surface.terminalOperationsSurfaceProps()).toMatchObject({
      minimizedProjectIds: ['p2'],
      minimizedExpanded: false,
    });
    // Every open project, minimized ones included, still feeds All projects.
    expect(surface.terminalOperationsSurfaceProps().projects.map((item) => item.id)).toEqual(['p1', 'p2']);
    surface.toggleMinimizedProjects();
    expect(surface.terminalOperationsSurfaceProps().minimizedExpanded).toBe(true);
    surface.selectGridSidebarPage('triage');
    expect(surface.terminalOperationsSurfaceProps().minimizedExpanded).toBe(true);
    surface.toggleMinimizedProjects();
    expect(surface.terminalOperationsSurfaceProps().minimizedExpanded).toBe(false);
    // Restoring the last minimized project removes the group; minimizing again starts it as left.
    minimizedProjectIds.value = [];
    expect(surface.terminalOperationsSurfaceProps()).not.toHaveProperty('minimizedExpanded');
    minimizedProjectIds.value = ['p1'];
    expect(surface.terminalOperationsSurfaceProps().minimizedProjectIds).toEqual(['p1']);
    surface.dispose();
  });
});
