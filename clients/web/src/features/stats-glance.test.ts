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
    const [first] = glanceScenario();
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
    const [firstProject, secondProject] = test.projects.value;
    const remoteProject = { ...project('remote:paired:host-checkout', 'Synthetic remote'), apiPath: '/remote' };
    test.projects.value = [
      { ...firstProject, apiPath: '/first' },
      { ...secondProject, apiPath: '/second' },
      remoteProject,
    ];
    const [first, second, shared, remote] = glanceScenario().map((state, index) => ({
      ...state,
      store: String(index + 1).repeat(16),
    }));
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

    const oldScope = firstChannel.subscribers.get(topics[2])!;
    test.statsProjectId.value = secondProject.id;
    expect(firstChannel.topics).toEqual([]);
    expect(secondChannel.topics).toEqual(topics.slice(1));
    const receive = (revision: number, subscriber = secondChannel.subscribers.get(topics[2])!) =>
      subscriber.onLatest?.({
        topic: topics[2],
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
