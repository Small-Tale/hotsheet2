import { wirePagedViews } from '@kerfjs/ui/wire-paged-views';
import { type Signal, signal } from 'kerfjs';

import { type CheckoutTicketCounts, type LiveStoreState, type TicketRow as WireTicketRow } from '../api';
import type { AiAllowanceSummaryProps } from '../components/ai-allowance-summary';
import {
  GRID_SIDEBAR_PAGE_STORAGE_KEY,
  GRID_SIDEBAR_PAGED_VIEW_ID,
  type GridSidebarPage,
  parseGridSidebarPage,
  sourceCompletions,
} from '../components/terminal-operations-sidebar';
import { type TerminalOperationsSurfaceProps } from '../components/workspace-composition-surfaces';
import { gridSidebarLive } from '../grid-sidebar-live';
import type { HostGaugeReadings } from '../host-gauges';
import { type Project } from '../interactions/types';
import { type LiveStateStore, liveStoreIdentity } from '../live-state';
import { type HostCallout, projectLiveSummary } from '../project-live-summary';
import { isRemoteProjectId } from '../remote-projects/identity';
import { ticketCompletionTrend } from '../ticket-completion-trend';

/** Live application bindings createTerminalOperationsSurface reads (HS2-K0VC2C). */
export interface TerminalOperationsSurfaceDependencies {
  partialSourcesByProject: Signal<Record<string, boolean>>;
  projects: Signal<Project[]>;
  projectTicketCounts: (projectId: string) => CheckoutTicketCounts;
  selectedProjectId: Signal<string>;
  ticketRowsByProject: Signal<Record<string, WireTicketRow[]>>;
  tickets: Signal<WireTicketRow[]>;
  /** The pushed per-store live state for the gauge and triage pages (HS2-JTTQMY, HS2-EZSQDF). */
  liveStates?: Pick<LiveStateStore, 'forProject'>;
  hostGauges?: (project: Project) => HostGaugeReadings | undefined;
  /** The selected host's threshold callouts for the Host Stats page (HS2-0WVTWP). */
  hostCallouts?: (project: Project) => readonly HostCallout[];
  /** The selected host's AI provider allowances for the Host Stats page (HS2-0WVTWP). */
  providerAllowances?: (project: Project) => AiAllowanceSummaryProps | undefined;
  /** Per-viewer storage for the grid sidebar's chosen page (HS2-EZSQDF); `localStorage` in the app. */
  storage?: Pick<Storage, 'getItem' | 'setItem'>;
  /** Minimized project tabs, grouped after the open projects (HS2-RNW1YT). */
  minimizedProjectIds?: Signal<string[]>;
}

/** Re-render cadence for decaying rates: whole minutes, matching the token rate's window. */
const GLANCE_CLOCK_MS = 60_000;

/**
 * Projects the terminal operations dashboard's per-project completion and progress summary, and
 * (HS2-EZSQDF) the live gauge and triage numbers from the pushed live state. Rates decay with time,
 * so a local minute clock re-renders them; it never issues a request. Extracted from the
 * application runtime (HS2-K0VC2C).
 */
export function createTerminalOperationsSurface(dependencies: TerminalOperationsSurfaceDependencies) {
  const {
    partialSourcesByProject,
    projects,
    projectTicketCounts,
    selectedProjectId,
    ticketRowsByProject,
    tickets,
    liveStates,
    storage,
    minimizedProjectIds,
  } = dependencies;
  /** The Minimized Projects group starts collapsed in each session (HS2-RNW1YT). */
  const minimizedExpanded = signal(false);
  /** The grid sidebar's page: the viewer's last choice, Completion by default (HS2-EZSQDF). */
  const gridSidebarPage = signal<GridSidebarPage>(parseGridSidebarPage(readStoredPage(storage)));
  const glanceClock = signal(Date.now());
  let clockTimer: ReturnType<typeof setTimeout> | undefined;
  /** Tick at each minute boundary while a live store exists; a display timer only. */
  function scheduleGlanceClock() {
    if (clockTimer !== undefined || !liveStates) return;
    const now = Date.now();
    clockTimer = setTimeout(
      () => {
        clockTimer = undefined;
        glanceClock.value = Date.now();
        if (projects.peek().some((project) => liveStates.forProject(project.id).length > 0)) scheduleGlanceClock();
      },
      GLANCE_CLOCK_MS - (now % GLANCE_CLOCK_MS),
    );
  }
  function terminalOperationsSurfaceProps(): TerminalOperationsSurfaceProps {
    const now = Math.max(glanceClock.value, Date.now());
    const hosted = new Map<string, LiveStoreState>();
    const summaries = projects.value.map((item) => {
      const rows = item.id === selectedProjectId.value ? tickets.value : (ticketRowsByProject.value[item.id] ?? []),
        counts = projectTicketCounts(item.id),
        trend = counts.completion_trend ?? ticketCompletionTrend(rows),
        stores = liveStates?.forProject(item.id) ?? [],
        sources = sourceCompletions(counts.sources);
      // One store hosted by two machines has two URL ids but one instance id (HS2-23AEMM).
      for (const state of stores) hosted.set(liveStoreIdentity(state), state);
      const live = gridSidebarLive(stores, now);
      return {
        id: item.id,
        name: item.name,
        completedToday: counts.completed_today,
        inProgress: counts.started,
        trend,
        partial: partialSourcesByProject.value[item.id] ?? false,
        ...(live ? { live } : {}),
        ...(stores.length ? { storeKeys: [...new Set(stores.map(liveStoreIdentity))].sort() } : {}),
        ...(sources.length ? { sources } : {}),
      };
    });
    if (hosted.size > 0) scheduleGlanceClock();
    // A store linked by several open projects counts once in All projects.
    const allLive = gridSidebarLive([...hosted.values()], now);
    const page = gridSidebarPage.value;
    const current = projects.value.find((item) => item.id === selectedProjectId.value);
    // HS2-0WVTWP: every page reads the selected host, since its report decides whether Host Stats is offered.
    const host = current ? dependencies.hostGauges?.(current) : undefined;
    const hostPage = host && (page === 'gauges' || page === 'host-stats');
    // HS2-Y3E10H: the host readout's AI usage covers the same de-duplicated stores as All projects.
    const hostSummary = hostPage ? projectLiveSummary([...hosted.values()], now) : undefined;
    const allowances =
      current && host && page === 'host-stats' ? dependencies.providerAllowances?.(current) : undefined;
    const hostStats =
      current && host && page === 'host-stats'
        ? {
            hostCallouts: dependencies.hostCallouts?.(current) ?? [],
            hostIsRemote: isRemoteProjectId(current.id),
            ...(allowances ? { allowances } : {}),
          }
        : {};
    const minimized = minimizedProjectIds?.value ?? [];
    return {
      projects: summaries,
      ...(allLive ? { allLive } : {}),
      page,
      ...(minimized.length ? { minimizedProjectIds: minimized, minimizedExpanded: minimizedExpanded.value } : {}),
      ...(host ? { host } : {}),
      ...(hostSummary ? { hostSummary } : {}),
      ...hostStats,
    };
  }
  /** Record a person's page change: re-render on it and remember it for this viewer. */
  function selectGridSidebarPage(page: string) {
    const next = parseGridSidebarPage(page);
    gridSidebarPage.value = next;
    try {
      storage?.setItem(GRID_SIDEBAR_PAGE_STORAGE_KEY, next);
    } catch {
      // Storage can be unavailable (private mode, quota); the page still changes for this session.
    }
  }
  /**
   * Wire the grid sidebar's Kerf PagedView under `root` (swipe, trackpad scroll, dot click, arrow
   * keys); Kerf owns the mechanics and this surface owns the page. Returns a disposer.
   */
  function wire(root: HTMLElement): () => void {
    return wirePagedViews(root, {
      onPageChange: (page, view) => {
        if (view === GRID_SIDEBAR_PAGED_VIEW_ID) selectGridSidebarPage(page);
      },
    });
  }
  /** Expand or collapse the Minimized Projects group on every sidebar page (HS2-RNW1YT). */
  function toggleMinimizedProjects() {
    minimizedExpanded.value = !minimizedExpanded.value;
  }
  function dispose() {
    if (clockTimer !== undefined) clearTimeout(clockTimer);
    clockTimer = undefined;
  }
  return {
    terminalOperationsSurfaceProps,
    gridSidebarPage,
    selectGridSidebarPage,
    minimizedExpanded,
    toggleMinimizedProjects,
    wire,
    dispose,
  };
}

function readStoredPage(storage: Pick<Storage, 'getItem'> | undefined): string | null {
  try {
    return storage?.getItem(GRID_SIDEBAR_PAGE_STORAGE_KEY) ?? null;
  } catch {
    return null;
  }
}
