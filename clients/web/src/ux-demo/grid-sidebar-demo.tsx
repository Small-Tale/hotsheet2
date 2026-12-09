import { Button } from '@kerfjs/ui/button';
import { CatalogExample } from '@kerfjs/ui/catalog';
import { Select } from '@kerfjs/ui/select';
import { wirePagedViews } from '@kerfjs/ui/wire-paged-views';
import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { LiveWord } from '../api';
import {
  GRID_SIDEBAR_PAGE_LABELS,
  GRID_SIDEBAR_PAGED_VIEW_ID,
  GRID_SIDEBAR_PAGES,
  type GridSidebarPage,
  parseGridSidebarPage,
  TerminalOperationsSidebar,
  type TerminalProjectSummary,
} from '../components/terminal-operations-sidebar';
import { allFeaturesOn, FEATURE_AREAS, featureSettings, featureSettingsView } from '../feature-areas';
import type { GridSidebarLive } from '../grid-sidebar-live';
import type { HostGaugeReadings } from '../host-gauges';
import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';
import { projectLiveSummary } from '../project-live-summary';
import type { DemoModule, FormControl } from './demo-module';
import { DemoSettingsForm } from './demo-settings-form';
import { hostGaugeDemoReadings, remoteHostGaugeDemoReadings } from './host-gauge-fixtures';
import { demoAllowances } from './host-stats-page-demo';
import { DEMO_LIVE_NOW_MS, demoLiveState } from './live-section-fixtures';
import { DEMO_HOST_CALLOUTS } from './project-sidebar-demo';
import { syncSettingsControls } from './settings-controls';

const MINUTE = 60_000;

/** The Gauges page's host readout AI usage (HS2-Y3E10H): the same synthetic summary the Project sidebar demo uses. */
const GRID_SIDEBAR_DEMO_HOST_SUMMARY = projectLiveSummary([demoLiveState('quiet')], DEMO_LIVE_NOW_MS);

/** A synthetic live reading (HS2-E1AQE8); every name and number is made up. */
export function gridSidebarDemoLive(state: LiveWord, overrides: Partial<GridSidebarLive> = {}): GridSidebarLive {
  return {
    state,
    tokensPerMinute: 0,
    tokensPeakPerMinute: 2600,
    ticketsUpdatedPerHour: 0,
    ticketsPeakPerHour: 14,
    waiting: 0,
    workersLive: 0,
    workersExpected: 0,
    ...overrides,
  };
}

/** The catalog's sidebar projects (synthetic): one active, one stopped, one that may be stuck. */
export const GRID_SIDEBAR_DEMO_PROJECTS: readonly TerminalProjectSummary[] = [
  {
    id: 'hotsheet2',
    name: 'HotSheet2',
    completedToday: 1,
    inProgress: 6,
    trend: [1, 1, 3, 2, 5, 4, 1],
    live: gridSidebarDemoLive('active', {
      tokensPerMinute: 1240,
      ticketsUpdatedPerHour: 9,
      workersLive: 2,
      workersExpected: 2,
      progressAgeMs: 2 * MINUTE,
      claim: { slug: 'HS2-R76MMW', phase: 'initial_testing' },
    }),
  },
  {
    id: 'best-in-manila',
    name: 'Best-in-Manila',
    completedToday: 0,
    inProgress: 0,
    trend: [0, 0, 0, 0, 0, 0, 0],
    live: gridSidebarDemoLive('stopped', {
      tokensPeakPerMinute: 3100,
      ticketsPeakPerHour: 18,
      stoppedAgeMs: 2 * 60 * MINUTE,
    }),
  },
  {
    id: 'kerf',
    name: 'Kerf',
    completedToday: 1,
    inProgress: 1,
    trend: [1, 0, 2, 0, 0, 5, 1],
    live: gridSidebarDemoLive('may_be_stuck', {
      tokensPerMinute: 40,
      tokensPeakPerMinute: 1800,
      ticketsPeakPerHour: 8,
      waiting: 2,
      workersLive: 1,
      workersExpected: 2,
      progressAgeMs: 34 * MINUTE,
      claim: { slug: 'KF-4K2P', phase: 'working' },
    }),
  },
];

/** The All projects reading: the sums of the projects above. */
export const GRID_SIDEBAR_DEMO_ALL: GridSidebarLive = gridSidebarDemoLive('may_be_stuck', {
  tokensPerMinute: 1280,
  tokensPeakPerMinute: 7500,
  ticketsUpdatedPerHour: 9,
  ticketsPeakPerHour: 40,
  waiting: 2,
  workersLive: 3,
  workersExpected: 4,
  progressAgeMs: 2 * MINUTE,
});

type DemoLiveSource = 'received' | 'none';
/** Whether the selected host has reported (HS2-0WVTWP); Host Stats is offered only once it has. */
type DemoHostReport = 'received' | 'none';
/** The selected host before its first report: what the runtime's host readings hold then. */
const DEMO_UNREPORTED_HOST: HostGaugeReadings = {
  hostName: 'This Computer',
  hasReport: false,
  cpu: { status: 'unavailable' },
  memory: { status: 'unavailable' },
  cpuTrend: [],
};
type DemoStatistics = 'on' | 'off';
/** Which catalog projects are minimized tabs (HS2-RNW1YT). */
type DemoMinimized = 'none' | 'one' | 'two';
const DEMO_MINIMIZED_IDS: Readonly<Record<DemoMinimized, readonly string[]>> = {
  none: [],
  one: ['best-in-manila'],
  two: ['hotsheet2', 'best-in-manila'],
};
const DEFAULTS = {
  page: 'completion' as GridSidebarPage,
  live: 'received' as DemoLiveSource,
  hostReport: 'received' as DemoHostReport,
  statistics: 'on' as DemoStatistics,
  minimized: 'none' as DemoMinimized,
};
export const gridSidebarDemoSettings = {
  page: signal<GridSidebarPage>(DEFAULTS.page),
  live: signal<DemoLiveSource>(DEFAULTS.live),
  hostReport: signal<DemoHostReport>(DEFAULTS.hostReport),
  statistics: signal<DemoStatistics>(DEFAULTS.statistics),
  minimized: signal<DemoMinimized>(DEFAULTS.minimized),
  /** The Minimized Projects header's state; the production header toggles it. */
  minimizedExpanded: signal(false),
};

/**
 * Turn both statistics features off or back on in the catalog (every feature is on there), so the
 * openers show their plain-summary state and the triage rows their display rows (HS2-CB0QBX, HS2-YJQWXX).
 */
function applyDemoStatistics(statistics: DemoStatistics): void {
  gridSidebarDemoSettings.statistics.value = statistics;
  featureSettings.value =
    statistics === 'on'
      ? allFeaturesOn()
      : featureSettingsView({
          ...Object.fromEntries(FEATURE_AREAS.map((area) => [area.id, true])),
          'project-stats': false,
          'cross-project-stats': false,
        });
}

export function resetGridSidebarDemo(root?: ParentNode): void {
  gridSidebarDemoSettings.page.value = DEFAULTS.page;
  gridSidebarDemoSettings.live.value = DEFAULTS.live;
  gridSidebarDemoSettings.hostReport.value = DEFAULTS.hostReport;
  gridSidebarDemoSettings.minimized.value = DEFAULTS.minimized;
  gridSidebarDemoSettings.minimizedExpanded.value = false;
  if (gridSidebarDemoSettings.statistics.value !== DEFAULTS.statistics) applyDemoStatistics(DEFAULTS.statistics);
  if (root) syncSettingsControls(root, 'grid-sidebar', { values: { ...DEFAULTS } });
}

/** The production sidebar at sidebar width on the chosen page. */
export function TerminalOperationsSidebarDemo() {
  const received = gridSidebarDemoSettings.live.value === 'received';
  const reported = gridSidebarDemoSettings.hostReport.value === 'received';
  // Live state received: this computer; otherwise a remote host (HS2-0WVTWP shows both Host Stats headers).
  const host = !reported ? DEMO_UNREPORTED_HOST : received ? hostGaugeDemoReadings : remoteHostGaugeDemoReadings;
  const projects = received
    ? GRID_SIDEBAR_DEMO_PROJECTS
    : GRID_SIDEBAR_DEMO_PROJECTS.map(({ id, name, completedToday, inProgress, trend }) => ({
        id,
        name,
        completedToday,
        inProgress,
        trend,
      }));
  return (
    <CatalogExample
      label="Interactive"
      note="Choose the page, whether live state and the host report have arrived, whether the statistics features are on, and which projects are minimized in settings. Host Stats is offered only once the host reports. Hover a gauge or state glyph for its value, duration, or cause."
      viewport={{ width: 'sidebar' }}
    >
      <TerminalOperationsSidebar
        projects={projects}
        {...(received ? { allLive: GRID_SIDEBAR_DEMO_ALL } : {})}
        host={host}
        {...(received && GRID_SIDEBAR_DEMO_HOST_SUMMARY ? { hostSummary: GRID_SIDEBAR_DEMO_HOST_SUMMARY } : {})}
        hostCallouts={received ? DEMO_HOST_CALLOUTS : []}
        hostIsRemote={!received}
        allowances={demoAllowances('normal')}
        page={gridSidebarDemoSettings.page.value}
        minimizedProjectIds={DEMO_MINIMIZED_IDS[gridSidebarDemoSettings.minimized.value]}
        minimizedExpanded={gridSidebarDemoSettings.minimizedExpanded.value}
      />
    </CatalogExample>
  );
}

export function TerminalOperationsSidebarSettings() {
  return (
    <DemoSettingsForm settings="grid-sidebar">
      <Select
        name="page"
        label="Page"
        value={gridSidebarDemoSettings.page.value}
        choices={GRID_SIDEBAR_PAGES.map((page) => ({ value: page, label: GRID_SIDEBAR_PAGE_LABELS[page] }))}
      />
      <Select
        name="live"
        label="Live State"
        value={gridSidebarDemoSettings.live.value}
        choices={[
          { value: 'received', label: 'Received' },
          { value: 'none', label: 'Not Yet Received' },
        ]}
      />
      <Select
        name="hostReport"
        label="Host Report"
        value={gridSidebarDemoSettings.hostReport.value}
        choices={[
          { value: 'received', label: 'Received' },
          { value: 'none', label: 'Not Yet Received' },
        ]}
      />
      <Select
        name="statistics"
        label="Statistics Features"
        value={gridSidebarDemoSettings.statistics.value}
        choices={[
          { value: 'on', label: 'On' },
          { value: 'off', label: 'Off' },
        ]}
      />
      <Select
        name="minimized"
        label="Minimized Projects"
        value={gridSidebarDemoSettings.minimized.value}
        choices={[
          { value: 'none', label: 'None' },
          { value: 'one', label: 'One' },
          { value: 'two', label: 'Two' },
        ]}
      />
      <Button type="button" action={'reset-settings'}>
        Reset
      </Button>
    </DemoSettingsForm>
  );
}

/** Install this file's demo interactions on the catalog root. */
function wireGridSidebarDemo(root: HTMLElement): () => void {
  const scope = createScope();
  scope.add(
    delegate(root, 'change', '[data-settings="grid-sidebar"] [name]', (_event, target) => {
      const control = target as FormControl;
      const name = control.getAttribute('name');
      if (name === 'page') gridSidebarDemoSettings.page.value = control.value as GridSidebarPage;
      if (name === 'live') gridSidebarDemoSettings.live.value = control.value as DemoLiveSource;
      if (name === 'hostReport') gridSidebarDemoSettings.hostReport.value = control.value as DemoHostReport;
      if (name === 'statistics') applyDemoStatistics(control.value as DemoStatistics);
      if (name === 'minimized') gridSidebarDemoSettings.minimized.value = control.value as DemoMinimized;
    }),
  );
  // The production Minimized Projects header (HS2-RNW1YT).
  scope.add(
    delegate(root, 'click', NAVIGATION_AND_TABS_ACTIONS.toggleGridSidebarMinimizedProjects.selector, () => {
      gridSidebarDemoSettings.minimizedExpanded.value = !gridSidebarDemoSettings.minimizedExpanded.value;
    }),
  );
  // The production pager wiring: swipes, trackpad scrolls, dots, and arrow keys change the page, which
  // the Page setting mirrors (HS2-EZSQDF). AppShell's Workspace Grid mode shares this page.
  scope.add(
    wirePagedViews(root, {
      onPageChange: (page, view) => {
        if (view !== GRID_SIDEBAR_PAGED_VIEW_ID) return;
        gridSidebarDemoSettings.page.value = parseGridSidebarPage(page);
        syncSettingsControls(root, 'grid-sidebar', { values: { page: gridSidebarDemoSettings.page.value } });
      },
    }),
  );
  return () => {
    scope.dispose();
  };
}

/** The catalog entries this file renders. */
export const demoModule: DemoModule = {
  entries: {
    'terminal-operations-sidebar': {
      catalogExamples: true,
      Demo: TerminalOperationsSidebarDemo,
      Settings: TerminalOperationsSidebarSettings,
      reset: resetGridSidebarDemo,
    },
  },
  wire: wireGridSidebarDemo,
};
