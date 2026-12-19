import { computed, effect, type Signal, signal } from 'kerfjs';

import type { LiveHistoryList, LiveStoreState } from '../api';
import type { ProjectTabBarMode } from '../components/project-tab-bar';
import type { StatsDashboardState } from '../components/stats-dashboard';
import type { StatsOvernightProps } from '../components/stats-overnight';
import type { StatsRightNowProps } from '../components/stats-right-now';
import type { StatsThisMacProps } from '../components/stats-this-mac';
import type { TerminalDashboardGroup } from '../components/terminal-dashboard';
import { featureOn } from '../feature-areas';
import type { HostCpuFeed } from '../host-cpu-feed';
import type { HostHealthChannel, HostHealthResourceState } from '../host-health-resource';
import type { Project } from '../interactions/types';
import { errorText, isRecord } from '../json-value';
import type { LiveStateStore } from '../live-state';
import { extendSegments, hourTicks, overnightFrom, type OvernightWindow, timelineLane } from '../overnight-timeline';
import type { RealtimeChannel } from '../realtime-channel';
import { isRemoteProjectId } from '../remote-projects/identity';
import { parseLiveStoreState } from '../server-response-parsers';
import { REMOTE_HOST_CONTEXT, statsHostKey, type StatsHostTarget, statsHostTargets } from '../stats-hosts';
import { completedSinceUtcMidnight, rightNowRows, rightNowTiles } from '../stats-right-now';

/** How often the Stats glance re-renders ages and decaying rates. A local display timer only. */
export const STATS_GLANCE_TICK_MS = 30_000;

// Keep the shared socket within the server's realtime Topics limit. Additional stores still have
// the existing change stream, so an unusually broad scope cannot disrupt other host subscribers.
const MAX_HOST_TOPICS = 256;
type StatsLiveStateChannel = Pick<RealtimeChannel, 'subscribe' | 'topics'>;

export interface StatsGlanceDependencies {
  projects: Signal<Project[]>;
  shellMode: Signal<ProjectTabBarMode>;
  statsProjectId: Signal<string | undefined>;
  liveStates: LiveStateStore;
  analyticsByProject: Signal<Record<string, StatsDashboardState>>;
  terminalGroups: Signal<TerminalDashboardGroup[]>;
  /** The server host's health for the This Mac cards (HS2-NS0AYR). */
  hostHealth?: { state: Signal<HostHealthResourceState> };
  hostHealthFeed?: { channel(): HostHealthChannel | undefined; followLatest(channel: HostHealthChannel): () => void };
  /**
   * A remote project tab's own server's health (HS2-0TRWE1): the tab's resource, fed by its change
   * stream (HS2-K4DY5G), and a follow of that server's `host_health_snapshot` topic through the tab's
   * bridge path while Stats shows it. `reading` is `undefined` before the tab's stream has opened.
   */
  remoteHostHealth?: {
    reading(projectId: string): HostHealthResourceState | undefined;
    follow(projectId: string, apiPath: string): () => void;
  };
  /** A live feed for the local host reached through the current project API path (HS2-A6AYZ7). */
  hostCpu?: { apiPath(): string; createFeed(apiPath: string): HostCpuFeed };
  /** The existing local project's host channel for visible Stats live-state snapshots (HS2-5K3XFW). */
  hostLiveState?: (apiPath: string) => StatsLiveStateChannel;
  /** Whether the document is visible; defaults to visible. */
  pageVisible?: Signal<boolean>;
  /** Why the last disk choice failed (HS2-NHK8V8). */
  hostDiskMessage?: Signal<string | undefined>;
  /**
   * Read the recorded live state history since a time (HS2-9AN4DN). It is read when Stats opens, when
   * its window changes, and on the Stats project's stream resync; pushed snapshots extend it between reads.
   */
  liveHistory?: (sinceMs: number) => Promise<LiveHistoryList>;
  /** When standby was last entered in this session, for the "Since standby" window. */
  standbyEnteredAtMs?: () => number | undefined;
  /** Injected for tests. */
  now?: () => number;
  setInterval?: (callback: () => void, ms: number) => number;
  clearInterval?: (id: number) => void;
}

/**
 * The Stats page's live glance surfaces (HS2-ERTNJ7, docs/34-glance-surfaces.md §34.8). It derives
 * the Right now props from the pushed live state and owns the display clock that ages them. The
 * clock runs only while Stats is shown and never issues a request. Visible local Stats adds
 * latest-value delivery to the shared live-state projection used by the change stream.
 */
export function createStatsGlanceController(dependencies: StatsGlanceDependencies) {
  const { projects, shellMode, statsProjectId, liveStates, analyticsByProject, terminalGroups } = dependencies;
  const now = dependencies.now ?? (() => Date.now());
  const startTimer = dependencies.setInterval ?? ((callback, ms) => window.setInterval(callback, ms));
  const stopTimer =
    dependencies.clearInterval ??
    ((id) => {
      window.clearInterval(id);
    });
  const clock = signal(now());
  /** When a pushed snapshot last changed what the client holds. */
  const appliedAt = signal<number | undefined>(undefined);
  let timer: number | undefined;
  /** The Overnight card's chosen window; unset means since standby when it was entered, else 12 hours. */
  const overnightChoice = signal<OvernightWindow | undefined>(undefined);
  const overnight = signal<{
    status: 'loading' | 'ready' | 'error';
    list?: LiveHistoryList;
    readAtMs?: number;
    message?: string;
  }>({ status: 'loading' });
  let overnightRead = 0;

  /** When standby was entered, while the Standby feature is on; off hides every since-standby path (HS2-951155). */
  function standbyEnteredAt(): number | undefined {
    return featureOn('standby') ? dependencies.standbyEnteredAtMs?.() : undefined;
  }

  function overnightWindow(): OvernightWindow {
    const chosen = overnightChoice.value;
    if (chosen === 'standby' && standbyEnteredAt() === undefined) return '12h';
    return chosen ?? (standbyEnteredAt() === undefined ? '12h' : 'standby');
  }

  /** Read the history once for the current window; an older read that lands late is dropped. */
  async function refreshOvernight(): Promise<void> {
    const read = dependencies.liveHistory;
    if (!read) return;
    const request = ++overnightRead,
      at = now(),
      from = overnightFrom(overnightWindow(), at, standbyEnteredAt());
    overnight.value = { ...overnight.peek(), status: overnight.peek().list ? 'ready' : 'loading' };
    try {
      const list = await read(from);
      if (request === overnightRead) overnight.value = { status: 'ready', list, readAtMs: at };
    } catch (reason) {
      if (request === overnightRead)
        overnight.value = {
          ...overnight.peek(),
          status: 'error',
          message: errorText(reason),
        };
    }
  }

  function setOvernightWindow(window: OvernightWindow) {
    if (window === overnightChoice.peek()) return;
    overnightChoice.value = window;
    void refreshOvernight();
  }

  /** The machines the host section describes: the Stats remote tab's server, else this one (HS2-0TRWE1). */
  const hostTargets = computed(() => statsHostTargets(projects.value, statsProjectId.value));
  const cpu = signal<{ apiPath: string; feed: HostCpuFeed } | undefined>(undefined);
  // Visibility and path changes bound the Stats subscription (HS2-CPFBWP, HS2-A6AYZ7). A remote tab's
  // live CPU comes from its own server through the tab's bridge path, as the sidebar gauge's does.
  const disposeCpu = effect(() => {
    const watching = shellMode.value === 'stats' && (dependencies.pageVisible?.value ?? true);
    const source = dependencies.hostCpu;
    const current = cpu.peek();
    if (!watching || !source) {
      current?.feed.stop();
      return;
    }
    const primary = hostTargets.value[0];
    const apiPath = primary?.kind === 'remote' ? primary.apiPath : source.apiPath();
    if (current?.apiPath === apiPath) {
      current.feed.start();
      return;
    }
    current?.feed.stop();
    const feed = source.createFeed(apiPath);
    feed.start();
    cpu.value = { apiPath, feed };
  });
  // Each shown machine's snapshot follow, by target; the local one re-follows when its channel changes.
  const healthFollows = new Map<string, { channel?: HostHealthChannel; stop: () => void }>();
  function stopHostHealth() {
    for (const follow of healthFollows.values()) follow.stop();
    healthFollows.clear();
  }
  const disposeHostHealth = effect(() => {
    const watching = shellMode.value === 'stats' && (dependencies.pageVisible?.value ?? true);
    const wanted = new Map<string, { channel?: HostHealthChannel; start: () => () => void }>();
    for (const target of watching ? hostTargets.value : []) {
      if (target.kind === 'local') {
        const feed = dependencies.hostHealthFeed;
        const channel = feed?.channel();
        if (feed && channel) wanted.set('local', { channel, start: () => feed.followLatest(channel) });
      } else {
        const remote = dependencies.remoteHostHealth;
        if (remote) wanted.set(statsHostKey(target), { start: () => remote.follow(target.projectId, target.apiPath) });
      }
    }
    for (const [key, follow] of healthFollows) {
      if (wanted.has(key) && wanted.get(key)?.channel === follow.channel) continue;
      follow.stop();
      healthFollows.delete(key);
    }
    for (const [key, next] of wanted)
      if (!healthFollows.has(key)) healthFollows.set(key, { channel: next.channel, stop: next.start() });
  });
  let liveStateChannel: StatsLiveStateChannel | undefined;
  const liveStateSubscriptions = new Map<string, () => void>();
  function stopLiveState() {
    for (const stop of liveStateSubscriptions.values()) stop();
    liveStateSubscriptions.clear();
  }
  const disposeLiveState = effect(() => {
    const watching = shellMode.value === 'stats' && (dependencies.pageVisible?.value ?? true);
    const selected = statsProjectId.value;
    const scope = watching
      ? projects.value.filter((item) => !isRemoteProjectId(item.id) && (selected === undefined || item.id === selected))
      : [];
    const path = scope[0]?.apiPath;
    const channel = path ? dependencies.hostLiveState?.(path) : undefined;
    if (channel !== liveStateChannel) {
      stopLiveState();
      liveStateChannel = channel;
    }
    if (!channel) return;
    // Only follow stores already associated with the open, in-scope local projects. The server's
    // canonical Git connection ID is a 16-digit hex string, so every subscription is exact.
    const wanted = new Map(
      liveStates
        .forProjects(scope.map((item) => item.id))
        .filter(({ store }) => /^[a-f0-9]{16}$/u.test(store))
        .map(({ store }) => [`live_state:${store}`, store]),
    );
    for (const [topic, stop] of liveStateSubscriptions) {
      if (wanted.has(topic)) continue;
      liveStateSubscriptions.delete(topic);
      stop();
    }
    const occupied = new Set(channel.topics);
    for (const [topic, store] of wanted) {
      if (liveStateSubscriptions.has(topic) || (!occupied.has(topic) && occupied.size >= MAX_HOST_TOPICS)) continue;
      let active = true;
      const unsubscribe = channel.subscribe(topic, {
        onLatest({ data }) {
          if (
            !active ||
            !isRecord(data) ||
            data.kind !== 'live_state' ||
            data.store !== store ||
            !parseLiveStoreState.check(data.live)
          )
            return;
          const snapshot = data.live as LiveStoreState;
          if (snapshot.store === store) liveStates.apply(snapshot);
        },
      });
      liveStateSubscriptions.set(topic, () => {
        active = false;
        unsubscribe();
      });
      occupied.add(topic);
    }
  });
  // The store's signal changes only when a newer snapshot applies, so this marks each live update.
  const disposeApplied = effect(() => {
    if (liveStates.states.value.size > 0) appliedAt.value = now();
  });
  const disposeClock = effect(() => {
    const visible = shellMode.value === 'stats';
    if (visible && timer === undefined) {
      clock.value = now();
      // Opening Stats reads the recorded history once (HS2-9AN4DN); nothing re-reads on a timer.
      queueMicrotask(() => {
        void refreshOvernight();
      });
      timer = startTimer(() => {
        clock.value = now();
      }, STATS_GLANCE_TICK_MS);
    } else if (!visible && timer !== undefined) {
      stopTimer(timer);
      timer = undefined;
    }
  });

  /** The stores in Stats' scope (HS2-PZPD83). */
  function scopedStates(): LiveStoreState[] {
    const projectId = statsProjectId.value;
    // All projects means the open project tabs, never every store the server hosts (HS2-JGW031).
    return projectId ? liveStates.forProject(projectId) : liveStates.forProjects(projects.value.map((item) => item.id));
  }

  function projectFor(state: LiveStoreState): string | undefined {
    const open = new Set(projects.value.map((item) => item.id));
    const scoped = statsProjectId.value;
    if (scoped && state.checkouts.includes(scoped) && open.has(scoped)) return scoped;
    return state.checkouts.find((id) => open.has(id));
  }

  function terminalFor(projectId: string): string | undefined {
    const sessions = terminalGroups.value.find((group) => group.projectId === projectId)?.sessions ?? [];
    const session = sessions.find((item) => item.halt) ?? sessions.at(0);
    return session ? `${projectId}:${session.id}` : undefined;
  }

  function rightNow(): StatsRightNowProps {
    const nowMs = Math.max(clock.value, now());
    const states = scopedStates();
    const projectId = statsProjectId.value;
    const project = projectId ? projects.value.find((item) => item.id === projectId) : undefined;
    const analytics: (StatsDashboardState | undefined)[] = projectId
      ? [analyticsByProject.value[projectId]]
      : projects.value.map((item) => analyticsByProject.value[item.id]);
    const reports = analytics.flatMap((state) => (state?.status === 'ready' ? [state.report] : []));
    // Completions show once nothing in scope is still loading; a failed report is excluded, as in
    // Ticket flow and usage, which names it in its own banner.
    const ready = reports.length > 0 && analytics.every((state) => state !== undefined && state.status !== 'loading');
    // Shared stores are counted once, as in Ticket flow and usage.
    const byDay: Record<string, number> = {};
    const counted = new Set<string>();
    for (const report of reports)
      for (const store of report.stores) {
        if (counted.has(store.store_id)) continue;
        counted.add(store.store_id);
        for (const [day, count] of Object.entries(store.ticket_flow.throughput_by_day))
          byDay[day] = (byDay[day] ?? 0) + count;
      }
    return {
      scope: project ? { kind: 'project', name: project.name } : { kind: 'all' },
      stores: states.length,
      tiles: rightNowTiles(states, nowMs),
      rows: rightNowRows(states, nowMs, { projectFor, terminalFor }),
      ...(ready ? { completed: completedSinceUtcMidnight(byDay, nowMs) } : {}),
      ...(appliedAt.value === undefined ? {} : { asOfMs: appliedAt.value }),
    };
  }

  /** The Overnight card's input (HS2-9AN4DN): the read history, extended live, over the window. */
  function overnightCard(): StatsOvernightProps | undefined {
    if (!dependencies.liveHistory) return undefined;
    const nowMs = Math.max(clock.value, now()),
      window = overnightWindow(),
      from = overnightFrom(window, nowMs, standbyEnteredAt()),
      read = overnight.value,
      states = scopedStates(),
      inScope = new Set(states.map((state) => state.store)),
      current = new Map(states.map((state) => [state.store, state]));
    const lanes = (read.list?.stores ?? [])
      .filter((store) => inScope.has(store.store))
      .sort((a, b) => a.name.localeCompare(b.name))
      .map((store) =>
        timelineLane(
          store,
          extendSegments(store.segments, current.get(store.store), read.readAtMs ?? nowMs, nowMs),
          from,
          nowMs,
        ),
      );
    return {
      window,
      standbyAvailable: standbyEnteredAt() !== undefined,
      fromMs: from,
      toMs: nowMs,
      lanes,
      axis: hourTicks(from, nowMs),
      status: read.status,
      ...(read.message === undefined ? {} : { message: read.message }),
    };
  }

  /**
   * One host section's input: the pushed server-host snapshot (HS2-NS0AYR). A remote server's is
   * its tab's, and before that server has answered it is loading, never this machine's numbers
   * (HS2-0TRWE1). Only the first section follows the live CPU feed; further remote sections on the
   * all-projects page show the snapshot CPU (HS2-2396Q3).
   */
  function hostProps(target: StatsHostTarget, primary: boolean): StatsThisMacProps | undefined {
    const feed = primary ? cpu.value?.feed : undefined,
      frame = feed?.state.value.frame,
      live = frame !== undefined && feed?.running() === true ? { liveCpu: frame } : {};
    if (target.kind === 'remote') {
      const remote = dependencies.remoteHostHealth;
      if (!remote) return undefined;
      return {
        state: remote.reading(target.projectId) ?? { loading: true },
        ...live,
        context: REMOTE_HOST_CONTEXT,
        machineName: target.name,
        // A disk choice saves on this app's own server, so a remote's is made on that machine.
        diskChoices: 'elsewhere',
      };
    }
    if (!dependencies.hostHealth) return undefined;
    return {
      state: dependencies.hostHealth.state.value,
      ...live,
      ...(dependencies.hostDiskMessage?.value === undefined ? {} : { diskMessage: dependencies.hostDiskMessage.value }),
    };
  }

  /** The host sections Stats shows, in order: scoped, one machine; all projects, one per server. */
  function hosts(): StatsThisMacProps[] {
    return hostTargets.value.flatMap((target, index) => hostProps(target, index === 0) ?? []);
  }

  /** The first host section: the scoped project's machine, or this server for all projects. */
  function thisMac(): StatsThisMacProps | undefined {
    const [primary] = hostTargets.value;
    return primary ? hostProps(primary, true) : undefined;
  }

  function dispose() {
    disposeCpu();
    cpu.peek()?.feed.stop();
    disposeHostHealth();
    stopHostHealth();
    disposeLiveState();
    stopLiveState();
    disposeApplied();
    disposeClock();
    if (timer !== undefined) stopTimer(timer);
    timer = undefined;
  }

  return {
    rightNow,
    hosts,
    thisMac,
    overnight: overnightCard,
    setOvernightWindow,
    refreshOvernight,
    clock,
    appliedAt,
    dispose,
  };
}

export type StatsGlanceController = ReturnType<typeof createStatsGlanceController>;
