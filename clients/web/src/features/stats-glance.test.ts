import { signal } from 'kerfjs';
import { describe, expect, it, vi } from 'vitest';

import type { ProjectTabBarMode } from '../components/project-tab-bar';
import type { StatsDashboardState } from '../components/stats-dashboard';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import type { HostCpuFeedState } from '../host-cpu-feed';
import type { HostHealthChannel, HostHealthResourceState } from '../host-health-resource';
import type { Project } from '../interactions/types';
import { createLiveStateStore } from '../live-state';
import type { RealtimeSubscriber } from '../realtime-channel';
import { defined } from '../test-defined';
import { hostHealthFixture } from '../ux-demo/host-health-fixtures';
import { GLANCE_FIXTURE_NOW as NOW, glanceScenario } from '../ux-demo/live-state-fixtures';
import { createStatsGlanceController, STATS_GLANCE_TICK_MS, type StatsGlanceDependencies } from './stats-glance';

const project = (id: string, name: string) => ({ id, name, apiPath: '/api' }) as unknown as Project;

function setup(
  mode: ProjectTabBarMode = 'stats',
  host: Pick<StatsGlanceDependencies, 'hostHealthFeed' | 'hostLiveState' | 'pageVisible'> = {},
) {
  let now = NOW;
  const timers = new Map<number, () => void>();
  let nextTimer = 1;
  const setIntervalMock = vi.fn((callback: () => void) => {
    timers.set(nextTimer, callback);
    return nextTimer++;
  });
  const clearIntervalMock = vi.fn((id: number) => timers.delete(id));
  const liveStates = createLiveStateStore();
  const projects = signal<Project[]>([
    project('hotsheet2-a1b2', 'Hot Sheet 2'),
    project('website-c3d4', 'Small Tale Website'),
    project('review-e5f6', 'UX Review'),
  ]);
  const shellMode = signal<ProjectTabBarMode>(mode);
  const statsProjectId = signal<string | undefined>(undefined);
  const analyticsByProject = signal<Record<string, StatsDashboardState>>({});
  const terminalGroups = signal<TerminalDashboardGroup[]>([
    {
      projectId: 'website-c3d4',
      sessions: [{ id: 't-plain' }, { id: 't-halted', halt: { error_type: 'overloaded', message: 'x', at: '' } }],
    } as unknown as TerminalDashboardGroup,
  ]);
  const controller = createStatsGlanceController({
    projects,
    shellMode,
    statsProjectId,
    liveStates,
    analyticsByProject,
    terminalGroups,
    now: () => now,
    setInterval: setIntervalMock,
    clearInterval: clearIntervalMock,
    ...host,
  });
  return {
    controller,
    liveStates,
    projects,
    shellMode,
    statsProjectId,
    analyticsByProject,
    timers,
    setIntervalMock,
    clearIntervalMock,
    advance(ms: number) {
      now += ms;
      for (const callback of timers.values()) callback();
    },
  };
}

function hostChannel() {
  const subscribers = new Map<string, RealtimeSubscriber>();
  return {
    subscribers,
    get topics() {
      return [...subscribers.keys()];
    },
    subscribe: vi.fn((topic: string, subscriber: RealtimeSubscriber) => {
      subscribers.set(topic, subscriber);
      return () => {
        subscribers.delete(topic);
      };
    }),
  };
}

describe('HS2-ERTNJ7 stats glance controller', () => {
  it('runs its display clock only while Stats is shown and never as a request', () => {
    const test = setup('project');
    expect(test.setIntervalMock).not.toHaveBeenCalled();
    test.shellMode.value = 'stats';
    expect(test.setIntervalMock).toHaveBeenCalledWith(expect.any(Function), STATS_GLANCE_TICK_MS);
    test.shellMode.value = 'stats';
    expect(test.setIntervalMock).toHaveBeenCalledTimes(1);
    test.shellMode.value = 'terminals';
    expect(test.clearIntervalMock).toHaveBeenCalledTimes(1);
    expect(test.timers.size).toBe(0);
    test.shellMode.value = 'stats';
    expect(test.setIntervalMock).toHaveBeenCalledTimes(2);
    test.controller.dispose();
    expect(test.timers.size).toBe(0);
  });

  it('ages rows on the clock without a new snapshot', () => {
    const test = setup();
    for (const state of glanceScenario()) test.liveStates.apply(state);
    const before = test.controller.rightNow().rows.find((row) => row.name === 'Hot Sheet 2')!;
    test.advance(STATS_GLANCE_TICK_MS);
    const after = test.controller.rightNow().rows.find((row) => row.name === 'Hot Sheet 2')!;
    expect(after.progressAgeMs! - before.progressAgeMs!).toBe(STATS_GLANCE_TICK_MS);
    test.controller.dispose();
  });

  it('marks data as of the last applied snapshot', () => {
    const test = setup();
    expect(test.controller.rightNow().asOfMs).toBeUndefined();
    expect(test.controller.rightNow().stores).toBe(0);
    const first = defined(glanceScenario()[0]);
    test.liveStates.apply(first);
    expect(test.controller.rightNow().asOfMs).toBe(NOW);
    test.advance(5_000);
    test.liveStates.apply(first); // not newer: unchanged
    expect(test.controller.rightNow().asOfMs).toBe(NOW);
    test.liveStates.apply({ ...first, revision: 2 });
    expect(test.controller.rightNow().asOfMs).toBe(NOW + 5_000);
    test.controller.dispose();
  });

  it('scopes to the Stats project (HS2-PZPD83) and routes actions to open projects and terminals', () => {
    const test = setup();
    for (const state of glanceScenario()) test.liveStates.apply(state);
    const all = test.controller.rightNow();
    expect(all.scope).toEqual({ kind: 'all' });
    // All projects is the open tabs only: the Kerf store the server still hosts never shows (HS2-JGW031).
    expect(all.stores).toBe(3);
    expect(all.rows.find((row) => row.name === 'Kerf')).toBeUndefined();
    expect(all.rows.find((row) => row.state === 'may_be_stuck')?.action).toEqual({
      kind: 'open-terminal',
      terminalKey: 'website-c3d4:t-halted',
    });
    // Closing a tab drops its store from All projects, and reopening restores it.
    const open = test.projects.value;
    test.projects.value = open.filter((item) => item.id !== 'review-e5f6');
    expect(test.controller.rightNow().rows.map((row) => row.name)).not.toContain('UX Review');
    test.projects.value = open;
    expect(test.controller.rightNow().stores).toBe(3);
    test.statsProjectId.value = 'hotsheet2-a1b2';
    const scoped = test.controller.rightNow();
    expect(scoped.scope).toEqual({ kind: 'project', name: 'Hot Sheet 2' });
    expect(scoped.rows.map((row) => row.name)).toEqual(['Hot Sheet 2']);
    expect(scoped.tiles.needsYou).toBe(0);
    test.controller.dispose();
  });

  it('HS2-5K3XFW only changes health interest when visible Stats changes local host channel', () => {
    const first: HostHealthChannel = { ...hostChannel(), status: 'open', topicAvailable: () => true };
    const second: HostHealthChannel = { ...hostChannel(), status: 'open', topicAvailable: () => true };
    const selected = signal(first);
    const pageVisible = signal(true);
    const stops: Array<ReturnType<typeof vi.fn>> = [];
    const followLatest = vi.fn<(channel: HostHealthChannel) => () => void>(() => {
      const stop = vi.fn();
      stops.push(stop);
      return stop;
    });
    const test = setup('project', { pageVisible, hostHealthFeed: { channel: () => selected.value, followLatest } });
    expect(followLatest).not.toHaveBeenCalled();
    test.shellMode.value = 'stats';
    expect(followLatest).toHaveBeenLastCalledWith(first);
    selected.value = second;
    expect(stops[0]).toHaveBeenCalledOnce();
    expect(followLatest).toHaveBeenLastCalledWith(second);
    pageVisible.value = false;
    expect(stops[1]).toHaveBeenCalledOnce();
    selected.value = first;
    expect(followLatest).toHaveBeenCalledTimes(2);
    pageVisible.value = true;
    expect(followLatest).toHaveBeenLastCalledWith(first);
    test.controller.dispose();
    expect(stops[2]).toHaveBeenCalledOnce();
  });

  it('HS2-5K3XFW follows exact local live-state topics only while Stats is visible and in scope', () => {
    const firstChannel = hostChannel();
    const secondChannel = hostChannel();
    const pageVisible = signal(true);
    const selectChannel = vi.fn((path: string) => (path === '/second' ? secondChannel : firstChannel));
    const test = setup('project', { pageVisible, hostLiveState: selectChannel });
    const firstProject = defined(test.projects.value[0]),
      secondProject = defined(test.projects.value[1]);
    const remoteProject = { ...project('remote:paired:host-checkout', 'Synthetic remote'), apiPath: '/remote' };
    test.projects.value = [
      { ...firstProject, apiPath: '/first' },
      { ...secondProject, apiPath: '/second' },
      remoteProject,
    ];
    const states = glanceScenario().map((state, index) => ({
      ...state,
      store: String(index + 1).repeat(16),
    }));
    const first = defined(states[0]),
      second = defined(states[1]),
      shared = defined(states[2]),
      remote = defined(states[3]);
    const bothProjects = { ...shared, checkouts: [firstProject.id, secondProject.id] };
    for (const state of [
      { ...first, checkouts: [firstProject.id] },
      { ...second, checkouts: [secondProject.id] },
      bothProjects,
      { ...remote, checkouts: [remoteProject.id] },
    ])
      test.liveStates.apply(state);
    const topics = [first, second, shared].map(({ store }) => `live_state:${store}`);
    expect(selectChannel).not.toHaveBeenCalled();
    test.shellMode.value = 'stats';
    expect(firstChannel.topics).toEqual(topics);
    expect(firstChannel.subscribe).toHaveBeenCalledTimes(3);
    expect(secondChannel.topics).toEqual([]);

    const oldScope = firstChannel.subscribers.get(defined(topics[2]))!;
    test.statsProjectId.value = secondProject.id;
    expect(firstChannel.topics).toEqual([]);
    expect(secondChannel.topics).toEqual(topics.slice(1));
    const receive = (revision: number, subscriber = secondChannel.subscribers.get(defined(topics[2]))!) =>
      subscriber.onLatest?.({
        topic: defined(topics[2]),
        version: revision,
        data: { kind: 'live_state', store: shared.store, live: { ...bothProjects, revision } },
      });
    receive(3);
    receive(2);
    receive(4, oldScope);
    expect(test.liveStates.states.value.get(shared.store)?.revision).toBe(3);
    expect(secondChannel.subscribe).toHaveBeenCalledTimes(2);

    pageVisible.value = false;
    expect(secondChannel.topics).toEqual([]);
    test.liveStates.apply({ ...second, revision: 5, checkouts: [secondProject.id] });
    expect(test.controller.rightNow().rows.map((row) => row.name)).toContain(second.name);
    pageVisible.value = true;
    expect(secondChannel.topics).toEqual(topics.slice(1));
    test.statsProjectId.value = remoteProject.id;
    expect(secondChannel.topics).toEqual([]);
    expect(selectChannel).not.toHaveBeenCalledWith('/remote');
    test.statsProjectId.value = undefined;
    expect(firstChannel.topics).toContain(topics[0]);
    test.shellMode.value = 'terminals';
    expect(firstChannel.topics).toEqual([]);
    test.shellMode.value = 'stats';
    test.controller.dispose();
    expect(firstChannel.topics).toEqual([]);
  });

  it('passes the pushed server-host snapshot to the This Mac cards (HS2-NS0AYR)', () => {
    const test = setup();
    expect(test.controller.thisMac()).toBeUndefined();
    test.controller.dispose();
    const state = signal<HostHealthResourceState>({ loading: true });
    const withHost = createStatsGlanceController({
      projects: signal<Project[]>([]),
      shellMode: signal<ProjectTabBarMode>('project'),
      statsProjectId: signal<string | undefined>(undefined),
      liveStates: createLiveStateStore(),
      analyticsByProject: signal<Record<string, StatsDashboardState>>({}),
      terminalGroups: signal<TerminalDashboardGroup[]>([]),
      hostHealth: { state },
    });
    expect(withHost.thisMac()).toEqual({ state: { loading: true } });
    state.value = { loading: false, snapshot: hostHealthFixture('crossed') };
    expect(withHost.thisMac()?.state.snapshot?.host.name).toBe('studio');
    withHost.dispose();
  });

  it('counts completions once per shared store, only after no scoped analytics report is loading', () => {
    const test = setup();
    const report = (stores: string[]) => ({
      status: 'ready' as const,
      report: {
        stores: stores.map((store_id) => ({
          store_id,
          ticket_flow: { throughput_by_day: { '2026-11-06': 3 } },
          usage: {},
        })),
        unavailable_sources: [],
      } as never,
    });
    test.analyticsByProject.value = { 'hotsheet2-a1b2': report(['s1']), 'website-c3d4': report(['s1', 's2']) };
    expect(test.controller.rightNow().completed).toBeUndefined();
    test.analyticsByProject.value = { ...test.analyticsByProject.value, 'review-e5f6': { status: 'loading' } };
    expect(test.controller.rightNow().completed).toBeUndefined();
    test.analyticsByProject.value = {
      ...test.analyticsByProject.value,
      'review-e5f6': { status: 'error', message: 'Unavailable' },
    };
    expect(test.controller.rightNow().completed).toEqual({ count: 6, sinceMs: Date.parse('2026-11-06T00:00:00Z') });
    test.statsProjectId.value = 'hotsheet2-a1b2';
    expect(test.controller.rightNow().completed?.count).toBe(3);
    test.controller.dispose();
  });

  it('HS2-CPFBWP HS2-A6AYZ7 runs only the visible Stats host feed and replaces it when the API path changes', () => {
    const shellMode = signal<ProjectTabBarMode>('project');
    const pageVisible = signal(true);
    const apiPath = signal('/first');
    const makeFeed = () => {
      let running = false;
      return {
        state: signal<HostCpuFeedState>({}),
        start: vi.fn(() => {
          running = true;
        }),
        stop: vi.fn(() => {
          running = false;
        }),
        running: () => running,
      };
    };
    const first = makeFeed(),
      second = makeFeed();
    const createFeed = vi.fn((path: string) => (path === '/first' ? first : second));
    const hostHealth = {
      state: signal<HostHealthResourceState>({ snapshot: hostHealthFixture('normal'), loading: false }),
    };
    const controller = createStatsGlanceController({
      projects: signal<Project[]>([]),
      shellMode,
      statsProjectId: signal<string | undefined>(undefined),
      liveStates: createLiveStateStore(),
      analyticsByProject: signal<Record<string, StatsDashboardState>>({}),
      terminalGroups: signal<TerminalDashboardGroup[]>([]),
      hostHealth,
      hostCpu: { apiPath: () => apiPath.value, createFeed },
      pageVisible,
      setInterval: () => 1,
      clearInterval: () => undefined,
    });
    expect(createFeed).not.toHaveBeenCalled();
    shellMode.value = 'stats';
    expect(first.running()).toBe(true);
    pageVisible.value = false;
    expect(first.running()).toBe(false);
    pageVisible.value = true;
    expect(first.running()).toBe(true);
    // The live frame reaches the cards only while the feed runs.
    const frame = {
      seq: 2,
      status: 'live' as const,
      sampled_at: null,
      busy_percent: 9,
      core_percent: [9],
      interval_ms: 2000,
    };
    first.state.value = { frame };
    expect(controller.thisMac()?.liveCpu).toEqual(frame);
    apiPath.value = '/second';
    expect(first.running()).toBe(false);
    expect(second.running()).toBe(true);
    expect(controller.thisMac()?.liveCpu).toBeUndefined();
    const current = { ...frame, seq: 1, busy_percent: 23 };
    second.state.value = { frame: current };
    expect(controller.thisMac()?.liveCpu).toEqual(current);
    shellMode.value = 'project';
    expect(second.running()).toBe(false);
    expect(controller.thisMac()?.liveCpu).toBeUndefined();
    shellMode.value = 'stats';
    expect(controller.thisMac()?.liveCpu).toEqual(current);
    expect(createFeed.mock.calls).toEqual([['/first'], ['/second']]);
    controller.dispose();
    expect(second.running()).toBe(false);
  });
});

describe('HS2-0TRWE1 Stats host section for a remote project tab', () => {
  const remoteId = 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:api-c3d4';

  function remoteSetup(withRemote = true, scope: string | undefined = 'launch-a1b2') {
    const shellMode = signal<ProjectTabBarMode>('stats');
    const pageVisible = signal(true);
    const statsProjectId = signal<string | undefined>(scope);
    const projects = signal<Project[]>([
      { id: 'launch-a1b2', name: 'Launch', apiPath: '/local' } as unknown as Project,
      { id: remoteId, name: 'Build Host · API', apiPath: '/remote', remoteHost: 'Build Host' } as unknown as Project,
    ]);
    const local = signal<HostHealthResourceState>({ snapshot: hostHealthFixture('normal'), loading: false });
    const readings = signal<Record<string, HostHealthResourceState>>({});
    const localChannel: HostHealthChannel = { ...hostChannel(), status: 'open', topicAvailable: () => true };
    const localStops: Array<ReturnType<typeof vi.fn>> = [];
    const followLatest = vi.fn<(channel: HostHealthChannel) => () => void>(() => {
      const stop = vi.fn();
      localStops.push(stop);
      return stop;
    });
    const remoteStops: Array<ReturnType<typeof vi.fn>> = [];
    const follow = vi.fn<(projectId: string, apiPath: string) => () => void>(() => {
      const stop = vi.fn();
      remoteStops.push(stop);
      return stop;
    });
    const feeds = new Map<string, { running: () => boolean; state: ReturnType<typeof signal<HostCpuFeedState>> }>();
    const createFeed = vi.fn((path: string) => {
      let running = false;
      const feed = {
        state: signal<HostCpuFeedState>({}),
        start: () => {
          running = true;
        },
        stop: () => {
          running = false;
        },
        running: () => running,
      };
      feeds.set(path, feed);
      return feed;
    });
    const controller = createStatsGlanceController({
      projects,
      shellMode,
      statsProjectId,
      liveStates: createLiveStateStore(),
      analyticsByProject: signal<Record<string, StatsDashboardState>>({}),
      terminalGroups: signal<TerminalDashboardGroup[]>([]),
      hostHealth: { state: local },
      hostHealthFeed: { channel: () => localChannel, followLatest },
      ...(withRemote ? { remoteHostHealth: { reading: (id: string) => readings.value[id], follow } } : {}),
      hostCpu: { apiPath: () => '/local', createFeed },
      pageVisible,
      setInterval: () => 1,
      clearInterval: () => undefined,
    });
    return {
      controller,
      shellMode,
      pageVisible,
      statsProjectId,
      local,
      readings,
      followLatest,
      localStops,
      follow,
      remoteStops,
      createFeed,
      feeds,
    };
  }

  it("switches local → remote → local, showing the remote's own state and never local numbers", () => {
    const t = remoteSetup();
    expect(t.controller.thisMac()).toEqual({ state: t.local.value });
    expect(t.followLatest).toHaveBeenCalledOnce();
    expect(t.follow).not.toHaveBeenCalled();

    t.statsProjectId.value = remoteId;
    // Not reported yet: loading for Build Host, never this machine's snapshot.
    expect(t.controller.thisMac()).toEqual({
      state: { loading: true },
      context: 'Paired Remote',
      machineName: 'Build Host',
      diskChoices: 'elsewhere',
    });
    expect(t.localStops[0]).toHaveBeenCalledOnce();
    expect(t.follow).toHaveBeenLastCalledWith(remoteId, '/remote');

    t.readings.value = { [remoteId]: { loading: false, error: 'The remote did not answer.' } };
    expect(t.controller.thisMac()?.state).toEqual({ loading: false, error: 'The remote did not answer.' });
    const remoteSnapshot = {
      ...hostHealthFixture('crossed'),
      host: { ...hostHealthFixture('crossed').host, name: 'build' },
    };
    t.readings.value = { [remoteId]: { loading: false, snapshot: remoteSnapshot } };
    expect(t.controller.thisMac()?.state.snapshot?.host.name).toBe('build');

    t.statsProjectId.value = 'launch-a1b2';
    expect(t.remoteStops[0]).toHaveBeenCalledOnce();
    expect(t.followLatest).toHaveBeenCalledTimes(2);
    expect(t.controller.thisMac()).toEqual({ state: t.local.value });
    // All projects keeps this machine's follow on the same channel and adds the remote server's (HS2-2396Q3).
    t.statsProjectId.value = undefined;
    expect(t.followLatest).toHaveBeenCalledTimes(2);
    expect(t.follow).toHaveBeenCalledTimes(2);
    t.controller.dispose();
    expect(t.localStops[1]).toHaveBeenCalledOnce();
    expect(t.remoteStops[1]).toHaveBeenCalledOnce();
  });

  it("follows the remote only while Stats shows on a visible page, and reads its live CPU through the tab's path", () => {
    const t = remoteSetup();
    t.statsProjectId.value = remoteId;
    expect(t.createFeed.mock.calls).toEqual([['/local'], ['/remote']]);
    expect(t.feeds.get('/local')?.running()).toBe(false);
    expect(t.feeds.get('/remote')?.running()).toBe(true);
    const frame = {
      seq: 1,
      status: 'live' as const,
      sampled_at: null,
      busy_percent: 41,
      core_percent: [41],
      interval_ms: 2000,
    };
    t.feeds.get('/remote')!.state.value = { frame };
    expect(t.controller.thisMac()?.liveCpu).toEqual(frame);

    t.pageVisible.value = false;
    expect(t.remoteStops[0]).toHaveBeenCalledOnce();
    expect(t.feeds.get('/remote')?.running()).toBe(false);
    expect(t.controller.thisMac()?.liveCpu).toBeUndefined();
    t.pageVisible.value = true;
    expect(t.follow).toHaveBeenCalledTimes(2);
    t.shellMode.value = 'project';
    expect(t.remoteStops[1]).toHaveBeenCalledOnce();
    t.shellMode.value = 'stats';
    expect(t.follow).toHaveBeenCalledTimes(3);
    // Closing the remote tab while scoped to it falls back to this machine.
    t.statsProjectId.value = 'closed-e5f6';
    expect(t.remoteStops[2]).toHaveBeenCalledOnce();
    expect(t.controller.thisMac()).toEqual({ state: t.local.value });
    t.controller.dispose();
  });

  it('shows no host section rather than local numbers when no remote reading exists', () => {
    const t = remoteSetup(false);
    t.statsProjectId.value = remoteId;
    expect(t.controller.thisMac()).toBeUndefined();
    expect(t.localStops[0]).toHaveBeenCalledOnce();
    t.controller.dispose();
  });
});

describe('HS2-2396Q3 Stats host sections for all projects', () => {
  const build = 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:api-c3d4',
    build2 = 'remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:web-e5f6',
    lab = 'remote:01ARZ3NDEKTSV4RRFFQ69G5FB0:ops-a1a1';

  function allSetup() {
    const shellMode = signal<ProjectTabBarMode>('stats');
    const projects = signal<Project[]>([
      { id: 'launch-a1b2', name: 'Launch', apiPath: '/local' } as unknown as Project,
      { id: build, name: 'Build Host · API', apiPath: '/build', remoteHost: 'Build Host' } as unknown as Project,
      { id: build2, name: 'Build Host · Web', apiPath: '/build2', remoteHost: 'Build Host' } as unknown as Project,
    ]);
    const local = signal<HostHealthResourceState>({ snapshot: hostHealthFixture('normal'), loading: false });
    const readings = signal<Record<string, HostHealthResourceState>>({});
    const localChannel: HostHealthChannel = { ...hostChannel(), status: 'open', topicAvailable: () => true };
    const followLatest = vi.fn(() => vi.fn());
    const stops = new Map<string, ReturnType<typeof vi.fn>>();
    const follow = vi.fn((projectId: string) => {
      const stop = vi.fn();
      stops.set(projectId, stop);
      return stop;
    });
    const feed = {
      state: signal<HostCpuFeedState>({
        frame: { seq: 1, status: 'live', sampled_at: null, busy_percent: 7, core_percent: [7], interval_ms: 2000 },
      }),
      start: vi.fn(),
      stop: vi.fn(),
      running: () => true,
    };
    const createFeed = vi.fn(() => feed);
    const controller = createStatsGlanceController({
      projects,
      shellMode,
      statsProjectId: signal<string | undefined>(undefined),
      liveStates: createLiveStateStore(),
      analyticsByProject: signal<Record<string, StatsDashboardState>>({}),
      terminalGroups: signal<TerminalDashboardGroup[]>([]),
      hostHealth: { state: local },
      hostHealthFeed: { channel: () => localChannel, followLatest },
      remoteHostHealth: { reading: (id: string) => readings.value[id], follow },
      hostCpu: { apiPath: () => '/local', createFeed },
      setInterval: () => 1,
      clearInterval: () => undefined,
    });
    return { controller, shellMode, projects, readings, follow, followLatest, stops, createFeed };
  }
  const heads = (hosts: ReturnType<ReturnType<typeof allSetup>['controller']['hosts']>) =>
    hosts.map((host) => host.machineName ?? host.state.snapshot?.host.name);

  it("shows this server, then one section per remote server, each its own state, and only this server's live CPU", () => {
    const t = allSetup();
    // Two tabs on Build Host are one section read through the first tab; not reported yet, it loads.
    expect(heads(t.controller.hosts())).toEqual(['studio', 'Build Host']);
    expect(t.controller.hosts()[1]).toEqual({
      state: { loading: true },
      context: 'Paired Remote',
      machineName: 'Build Host',
      diskChoices: 'elsewhere',
    });
    expect(t.controller.hosts()[0]?.liveCpu?.busy_percent).toBe(7);
    expect(t.createFeed.mock.calls).toEqual([['/local']]);
    expect(t.followLatest).toHaveBeenCalledOnce();
    expect(t.follow.mock.calls).toEqual([[build, '/build']]);
    // Unreachable keeps its section and says so; a later snapshot refills it.
    t.readings.value = { [build]: { loading: false, error: 'The remote did not answer.' } };
    expect(t.controller.hosts()[1]?.state.error).toBe('The remote did not answer.');
    t.readings.value = { [build]: { loading: false, snapshot: hostHealthFixture('crossed') } };
    expect(t.controller.hosts()[1]?.state.snapshot?.level).toBe(hostHealthFixture('crossed').level);
    expect(t.controller.hosts()[1]?.liveCpu).toBeUndefined();
    t.controller.dispose();
  });

  it('adds a section when a server gains its first tab and removes it when its last tab closes', () => {
    const t = allSetup();
    const [launch, first, second] = t.projects.value;
    t.projects.value = [
      ...t.projects.value,
      { id: lab, name: 'Analysis Lab · Ops', apiPath: '/lab', remoteHost: 'Analysis Lab' } as unknown as Project,
    ];
    expect(heads(t.controller.hosts())).toEqual(['studio', 'Analysis Lab', 'Build Host']);
    expect(t.follow).toHaveBeenLastCalledWith(lab, '/lab');
    // Closing Build Host's first tab moves its section to the remaining tab.
    t.projects.value = t.projects.value.filter((item) => item !== first);
    expect(t.stops.get(build)).toHaveBeenCalledOnce();
    expect(t.follow).toHaveBeenLastCalledWith(build2, '/build2');
    expect(heads(t.controller.hosts())).toEqual(['studio', 'Analysis Lab', 'Build Host']);
    // Its last tab closing removes the section.
    t.projects.value = t.projects.value.filter((item) => item !== second);
    expect(t.stops.get(build2)).toHaveBeenCalledOnce();
    expect(heads(t.controller.hosts())).toEqual(['studio', 'Analysis Lab']);
    t.projects.value = [defined(launch)];
    expect(heads(t.controller.hosts())).toEqual(['studio']);
    expect(t.stops.get(lab)).toHaveBeenCalledOnce();
    // Hiding Stats releases every follow; showing it again follows only what is open.
    t.shellMode.value = 'project';
    t.shellMode.value = 'stats';
    expect(t.follow).toHaveBeenCalledTimes(3);
    expect(t.followLatest).toHaveBeenCalledTimes(2);
    t.controller.dispose();
  });
});
