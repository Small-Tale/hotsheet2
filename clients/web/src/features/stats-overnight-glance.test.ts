import { signal } from 'kerfjs';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { LiveHistoryList } from '../api';
import type { ProjectTabBarMode } from '../components/project-tab-bar';
import type { StatsDashboardState } from '../components/stats-dashboard';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import { featureSettings, resetFeatureSettings } from '../feature-areas';
import type { Project } from '../interactions/types';
import { createLiveStateStore } from '../live-state';
import { defined } from '../test-defined';
import { GLANCE_FIXTURE_NOW as NOW, glanceScenario } from '../ux-demo/live-state-fixtures';
import { createStatsGlanceController } from './stats-glance';

const HOUR = 3_600_000;
const project = (id: string, name: string) => ({ id, name, apiPath: '/api' }) as unknown as Project;

function setup(options: { mode?: ProjectTabBarMode; standbyAt?: number; fail?: boolean } = {}) {
  let now = NOW;
  const liveStates = createLiveStateStore();
  for (const state of glanceScenario()) liveStates.apply(state);
  const store = defined([...liveStates.states.peek().values()][0]);
  const reads: number[] = [];
  const list = (since: number): LiveHistoryList => ({
    since_ms: since,
    until_ms: now,
    stores: [
      {
        store: store.store,
        name: store.name,
        checkouts: store.checkouts,
        segments: [{ state: 'active', start_ms: since, end_ms: now }],
        completions: [{ slug: 'HS2-1', at_ms: now - HOUR }],
      },
      // A store the scope does not include never shows.
      { store: 'closed', name: 'Closed', checkouts: ['nowhere'], segments: [], completions: [] },
    ],
  });
  const liveHistory = vi.fn((since: number) => {
    reads.push(since);
    return options.fail ? Promise.reject(new Error('offline')) : Promise.resolve(list(since));
  });
  const shellMode = signal<ProjectTabBarMode>(options.mode ?? 'project');
  const controller = createStatsGlanceController({
    projects: signal<Project[]>(store.checkouts.map((id) => project(id, store.name))),
    shellMode,
    statsProjectId: signal<string | undefined>(undefined),
    liveStates,
    analyticsByProject: signal<Record<string, StatsDashboardState>>({}),
    terminalGroups: signal<TerminalDashboardGroup[]>([]),
    liveHistory,
    standbyEnteredAtMs: () => options.standbyAt,
    now: () => now,
    setInterval: () => 1,
    clearInterval: () => undefined,
  });
  return {
    controller,
    shellMode,
    liveHistory,
    reads,
    store,
    liveStates,
    advance(ms: number) {
      now += ms;
    },
  };
}

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

afterEach(() => {
  resetFeatureSettings();
});

describe('HS2-9AN4DN stats overnight timeline', () => {
  it('reads the history once when Stats opens, never while hidden or on a timer', async () => {
    const test = setup();
    await flush();
    expect(test.liveHistory).not.toHaveBeenCalled();
    test.shellMode.value = 'stats';
    await flush();
    expect(test.reads).toEqual([NOW - 12 * HOUR]);
    test.advance(HOUR);
    await flush();
    expect(test.liveHistory).toHaveBeenCalledTimes(1);
    const card = test.controller.overnight()!;
    expect(card).toMatchObject({ window: '12h', standbyAvailable: false, status: 'ready' });
    expect(card.lanes.map((lane) => lane.store)).toEqual([defined(test.store).store]);
    // The pushed state extends the read segments to now, and the tick is placed in the window.
    expect(card.lanes[0]?.segments.at(-1)!.end_ms).toBe(NOW + HOUR);
    expect(card.lanes[0]?.ticks).toHaveLength(1);
  });

  it('defaults to since standby once it was entered, and a window change reads again', async () => {
    const test = setup({ mode: 'stats', standbyAt: NOW - 5 * HOUR });
    await flush();
    expect(test.reads).toEqual([NOW - 5 * HOUR]);
    expect(test.controller.overnight()).toMatchObject({ window: 'standby', standbyAvailable: true });
    test.controller.setOvernightWindow('24h');
    await flush();
    expect(test.reads).toEqual([NOW - 5 * HOUR, NOW - 24 * HOUR]);
    expect(test.controller.overnight()!.fromMs).toBe(NOW - 24 * HOUR);
    // Choosing the same window again reads nothing.
    test.controller.setOvernightWindow('24h');
    await flush();
    expect(test.reads).toHaveLength(2);
    // A resync re-reads once.
    await test.controller.refreshOvernight();
    expect(test.reads).toHaveLength(3);
  });

  it('HS2-951155 offers since standby only while the Standby feature is on', async () => {
    const standby = (on: boolean) => {
      featureSettings.value = { defaults: {}, configured: { standby: on }, effective: { standby: on } };
    };
    standby(false);
    const test = setup({ mode: 'stats', standbyAt: NOW - 5 * HOUR });
    await flush();
    // Off: the earlier standby is ignored, the card defaults to 12 hours and offers no Since Standby.
    expect(test.reads).toEqual([NOW - 12 * HOUR]);
    expect(test.controller.overnight()).toMatchObject({ window: '12h', standbyAvailable: false });
    standby(true);
    expect(test.controller.overnight()).toMatchObject({ window: 'standby', standbyAvailable: true });
    expect(test.controller.overnight()!.fromMs).toBe(NOW - 5 * HOUR);
    test.controller.setOvernightWindow('standby');
    await flush();
    expect(test.reads.at(-1)).toBe(NOW - 5 * HOUR);
    // Off again: even an explicit standby choice falls back, and on restores it.
    standby(false);
    expect(test.controller.overnight()).toMatchObject({ window: '12h', standbyAvailable: false });
    expect(test.controller.overnight()!.fromMs).toBe(NOW - 12 * HOUR);
    standby(true);
    expect(test.controller.overnight()).toMatchObject({ window: 'standby', standbyAvailable: true });
  });

  it('keeps the read failure visible', async () => {
    const test = setup({ mode: 'stats', fail: true });
    await flush();
    expect(test.controller.overnight()).toMatchObject({ status: 'error', message: 'offline', lanes: [] });
  });

  it.each(['empty reply', 'failure'] as const)('keeps the newer 24h history after an older %s', async (outcome) => {
    const test = setup();
    const empty = { since_ms: NOW - 12 * HOUR, until_ms: NOW, stores: [] };
    let acceptOlder!: (list: LiveHistoryList) => void;
    let rejectOlder!: (reason: Error) => void;
    const older = new Promise<LiveHistoryList>((resolve, reject) => {
      acceptOlder = resolve;
      rejectOlder = reject;
    });
    const admitted = new Promise<void>((resolve) => {
      test.liveHistory.mockImplementationOnce(() => {
        resolve();
        return older;
      });
    });
    try {
      test.shellMode.value = 'stats';
      await admitted;
      expect(test.controller.overnight()?.status).toBe('loading');
      test.controller.setOvernightWindow('24h');
      expect(test.liveHistory.mock.calls).toEqual([[NOW - 12 * HOUR], [NOW - 24 * HOUR]]);
      await defined(test.liveHistory.mock.results[1]).value;
      const current = test.controller.overnight();
      expect(current).toMatchObject({
        window: '24h',
        fromMs: NOW - 24 * HOUR,
        status: 'ready',
        lanes: [{ store: defined(test.store).store, ticks: [{ slug: 'HS2-1' }] }],
      });

      if (outcome === 'empty reply') acceptOlder(empty);
      else rejectOlder(new Error('superseded read failed'));
      await older.catch(() => undefined);
      expect(test.controller.overnight()).toEqual(current);
    } finally {
      acceptOlder(empty);
      test.controller.dispose();
    }
  });

  it('is absent without a history transport', () => {
    const controller = createStatsGlanceController({
      projects: signal<Project[]>([]),
      shellMode: signal<ProjectTabBarMode>('project'),
      statsProjectId: signal<string | undefined>(undefined),
      liveStates: createLiveStateStore(),
      analyticsByProject: signal<Record<string, StatsDashboardState>>({}),
      terminalGroups: signal<TerminalDashboardGroup[]>([]),
      setInterval: () => 1,
      clearInterval: () => undefined,
    });
    expect(controller.overnight()).toBeUndefined();
  });
});
