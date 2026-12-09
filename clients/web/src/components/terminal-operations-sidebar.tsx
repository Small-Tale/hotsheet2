import '@kerfjs/ui/layout.css';

import { Badge } from '@kerfjs/ui/badge';
import { List } from '@kerfjs/ui/list';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PagedView } from '@kerfjs/ui/paged-view';

import type { SourceCompletion } from '../api';
import { featureOn, statsOpenerEnabled } from '../feature-areas';
import { type GridSidebarLive, liveStateTitle, liveWordColor, triageOrder } from '../grid-sidebar-live';
import type { HostGaugeReadings } from '../host-gauges';
import { NAVIGATION_AND_TABS_ACTIONS } from '../interaction-attrs/navigation-and-tabs';
import { LIVE_STATE_ICONS } from '../live-state-icons';
import type { HostCallout, ProjectLiveSummary } from '../project-live-summary';
import { MINIMIZED_PROJECTS_LABEL, partitionMinimizedProjects } from '../project-minimization';
import type { AiAllowanceSummaryProps } from './ai-allowance-summary';
import { GridSidebarGauges } from './grid-sidebar-gauges';
import { GridSidebarGroup } from './grid-sidebar-group';
import { GridSidebarTriageRow, statsOpenerProps } from './grid-sidebar-triage-row';
import { HostResourceSummary } from './host-resource-summary';
import { HostStatsPage } from './host-stats-page';
import { aggregateAlignedChartValues, chartDomainMaximum, ProjectSummary } from './project-summary';
import { SidebarPane, type SidebarPanelParts } from './sidebar-panel';

export interface TerminalProjectSummary {
  id: string;
  name: string;
  completedToday: number;
  inProgress: number;
  trend: number[];
  partial?: boolean;
  /** The project's live numbers for the gauge and triage pages (HS2-E1AQE8). */
  live?: GridSidebarLive;
  /**
   * The live store keys the project reads, sorted (HS2-AZX4H6). Two tabs of one project, such as
   * a local and a remote-host tab, report the same set and count once in All projects.
   */
  storeKeys?: readonly string[];
  /**
   * Each source's completion share (HS2-AP1ZCS). When present, All projects counts every source
   * once, so projects sharing only some sources do not count the shared ones twice.
   */
  sources?: readonly SourceCompletion[];
}

/** The valid source shares of server counts; anything malformed is left out (HS2-AP1ZCS). */
export function sourceCompletions(value: unknown): SourceCompletion[] {
  if (!Array.isArray(value)) return [];
  const count = (item: unknown) => typeof item === 'number' && Number.isFinite(item) && item >= 0;
  return value.filter(
    (item): item is SourceCompletion =>
      typeof item === 'object' &&
      item !== null &&
      typeof (item as SourceCompletion).source === 'string' &&
      count((item as SourceCompletion).started) &&
      count((item as SourceCompletion).completed_today) &&
      Array.isArray((item as SourceCompletion).completion_trend) &&
      (item as SourceCompletion).completion_trend.every(count),
  );
}

export function aggregateTerminalProjectSummaries(projects: readonly TerminalProjectSummary[]): TerminalProjectSummary {
  // HS2-AP1ZCS: a project that reports source shares adds each source once across projects.
  // HS2-AZX4H6: otherwise count each ticket-store set once, as the live numbers already do; a
  // project without live store keys counts as its own.
  const counted = new Set<string>(),
    countedSources = new Set<string>(),
    parts: { completedToday: number; inProgress: number; trend: readonly number[] }[] = [];
  for (const project of projects) {
    if (project.sources?.length) {
      for (const share of project.sources) {
        if (countedSources.has(share.source)) continue;
        countedSources.add(share.source);
        parts.push({ completedToday: share.completed_today, inProgress: share.started, trend: share.completion_trend });
      }
      continue;
    }
    if (project.storeKeys?.length) {
      const key = project.storeKeys.join('\n');
      if (counted.has(key)) continue;
      counted.add(key);
    }
    parts.push(project);
  }
  const trend = aggregateAlignedChartValues(parts.map((part) => part.trend));
  return {
    id: 'all',
    name: 'All projects',
    completedToday: parts.reduce((sum, part) => sum + part.completedToday, 0),
    inProgress: parts.reduce((sum, part) => sum + part.inProgress, 0),
    trend,
    ...(projects.some((project) => project.partial) ? { partial: true } : {}),
  };
}

/**
 * The grid sidebar's pages (HS2-E1AQE8, docs/34-glance-surfaces.md §34.7); Completion is the default. Host Stats
 * (HS2-0WVTWP) shows only while the selected host has a report; see `gridSidebarPages`.
 */
export const GRID_SIDEBAR_PAGES = ['completion', 'gauges', 'triage', 'host-stats'] as const;
export type GridSidebarPage = (typeof GRID_SIDEBAR_PAGES)[number];
/** The grid sidebar PagedView's DOM id, which `wirePagedViews` reports with each page change. */
export const GRID_SIDEBAR_PAGED_VIEW_ID = 'grid-sidebar-pages';
/** Where the chosen page persists per viewer (HS2-EZSQDF). */
export const GRID_SIDEBAR_PAGE_STORAGE_KEY = 'hotsheet.terminals.sidebar-page';

/** A stored or reported page id, or Completion when it is missing or unknown. */
export function parseGridSidebarPage(value: string | null | undefined): GridSidebarPage {
  return GRID_SIDEBAR_PAGES.find((page) => page === value) ?? 'completion';
}
export const GRID_SIDEBAR_PAGE_LABELS: Readonly<Record<GridSidebarPage, string>> = {
  completion: 'Completion',
  gauges: 'Gauges',
  triage: 'Triage',
  'host-stats': 'Host Stats',
};

export interface TerminalOperationsPanelProps {
  projects: readonly TerminalProjectSummary[];
  /** Live numbers across every open project, for the All projects group of the gauge and triage pages. */
  allLive?: GridSidebarLive;
  /** The page to show; Completion by default. */
  page?: GridSidebarPage;
  host?: HostGaugeReadings;
  /**
   * The live summary behind the Gauges page's host readout (HS2-Y3E10H): the AI usage dial covers every
   * open project's stores, the same scope as All projects (one project's stores when only one is open).
   */
  hostSummary?: ProjectLiveSummary;
  /**
   * Minimized project tabs (HS2-RNW1YT): their groups move after the open projects under a
   * collapsed Minimized Projects header. All projects still counts them.
   */
  minimizedProjectIds?: readonly string[];
  /** Whether the Minimized Projects group is expanded; collapsed by default. */
  minimizedExpanded?: boolean;
  /** The selected host's threshold callouts for Host Stats (HS2-0WVTWP), as the Project sidebar passes them. */
  hostCallouts?: readonly HostCallout[];
  /** The selected project's server runs on another machine (HS2-0WVTWP). */
  hostIsRemote?: boolean;
  /** The selected host's AI provider allowances for Host Stats (HS2-0WVTWP, HS2-DWH09K). */
  allowances?: AiAllowanceSummaryProps;
}

/**
 * The pages the grid sidebar offers (HS2-0WVTWP): Host Stats joins Completion, Gauges, and Triage only while the
 * Live activity feature is on (HS2-0F8V45) and the selected host has a report, the Project sidebar's rule.
 */
export function gridSidebarPages({ host }: Pick<TerminalOperationsPanelProps, 'host'>): GridSidebarPage[] {
  return GRID_SIDEBAR_PAGES.filter((page) => page !== 'host-stats' || (featureOn('live-activity') && host?.hasReport));
}

/** The page the pager shows: the chosen one while it is offered, otherwise Completion (HS2-0WVTWP). */
export function visibleGridSidebarPage(
  pages: readonly GridSidebarPage[],
  page: GridSidebarPage | undefined,
): GridSidebarPage {
  return page && pages.includes(page) ? page : 'completion';
}

/** Today's completion charts: the unchanged first page. */
function completionBody(group: TerminalProjectSummary, aggregate: TerminalProjectSummary | undefined) {
  return (
    <ProjectSummary
      completedToday={group.completedToday}
      inProgress={group.inProgress}
      trend={group.trend}
      partial={group.partial}
      projectId={group.id}
      size="compact"
      chartTone={group.id === 'all' ? 'success' : 'brand'}
      chartMaximum={aggregate ? chartDomainMaximum(aggregate.trend) : undefined}
      backgroundTrend={group.id === 'all' ? undefined : aggregate?.trend}
      interactive={statsOpenerEnabled(group.id)}
    />
  );
}

/** The triage page's All projects body: Needs you only when non-zero, then workers live. */
function triageSummaryBody(live: GridSidebarLive | undefined) {
  if (!live) return <GridSidebarTriageRow projectId="all" name="All projects" />;
  const title = liveStateTitle('All projects', live);
  const waitingTitle = `${live.waiting} ticket${live.waiting === 1 ? '' : 's'} waiting on you`;
  const opener = statsOpenerProps('all');
  return (
    <>
      {live.waiting > 0 ? (
        <ListItem
          rootAttributes={{ 'data-project-id': 'all', 'data-triage-summary': 'waiting' }}
          icon={
            <LucideIcon
              icon={LIVE_STATE_ICONS.waiting_on_you.icon}
              name={LIVE_STATE_ICONS.waiting_on_you.name}
              color={liveWordColor('waiting_on_you')}
            />
          }
          label="Needs you"
          trailing={
            <Badge tone="danger" appearance="solid" label={`${live.waiting} waiting on you`}>
              {live.waiting}
            </Badge>
          }
          title={waitingTitle}
          {...(statsOpenerEnabled('all') ? { action: NAVIGATION_AND_TABS_ACTIONS.openProjectStats.value } : {})}
        />
      ) : (
        <></>
      )}
      <ListItem
        rootAttributes={{ 'data-project-id': 'all', 'data-triage-summary': 'workers' }}
        icon={
          <LucideIcon
            icon={LIVE_STATE_ICONS.active.icon}
            name={LIVE_STATE_ICONS.active.name}
            color={liveWordColor(live.workersLive > 0 ? 'active' : 'stopped')}
          />
        }
        label={`${live.workersLive} of ${live.workersExpected}`}
        title={title}
        {...opener(title)}
      />
    </>
  );
}

/**
 * One page's groups (HS2-E1AQE8). Every page renders the same `GridSidebarGroup` per project (header,
 * divider under All projects, body), so only the body differs: a completion chart, a gauge pair, or a
 * triage row. Triage orders projects by need; the other pages keep the open-project order.
 */
export function gridSidebarPageContent(
  page: GridSidebarPage,
  {
    projects,
    allLive,
    host,
    hostSummary,
    hostCallouts,
    hostIsRemote,
    allowances,
    minimizedProjectIds = [],
    minimizedExpanded = false,
  }: TerminalOperationsPanelProps,
) {
  // HS2-0WVTWP: the Project sidebar's Host Stats page with the same props, never a copy.
  if (page === 'host-stats')
    return host ? (
      <HostStatsPage
        readings={host}
        summary={hostSummary}
        callouts={hostCallouts}
        hostIsRemote={hostIsRemote}
        allowances={allowances}
      />
    ) : (
      <></>
    );
  const aggregate = projects.length > 1 ? aggregateTerminalProjectSummaries(projects) : undefined;
  // HS2-RNW1YT: open projects keep their order; minimized ones follow under their own header.
  const { open, minimized } = partitionMinimizedProjects(
    page === 'triage' ? triageOrder(projects) : projects,
    (project) => project.id,
    minimizedProjectIds,
  );
  const groups: TerminalProjectSummary[] = aggregate ? [{ ...aggregate, live: allLive }, ...open] : [...open];
  const minimizedRegion = `grid-sidebar-minimized-${page}`;
  // Project gauges read against the All projects scale so their needles compare (HS2-VFQM4D), as the
  // completion charts share the aggregate's maximum (HS2-C9JM65).
  const sharedScale =
    aggregate && allLive
      ? { tokensPeakPerMinute: allLive.tokensPeakPerMinute, ticketsPeakPerHour: allLive.ticketsPeakPerHour }
      : undefined;
  const projectGroup = (group: TerminalProjectSummary) => (
    <GridSidebarGroup projectId={group.id} name={group.name} divider={group.id === 'all'}>
      {page === 'completion' ? (
        completionBody(group, aggregate)
      ) : page === 'gauges' ? (
        <GridSidebarGauges
          projectId={group.id}
          name={group.name}
          live={group.live}
          showState={group.id !== 'all'}
          scale={group.id === 'all' ? undefined : sharedScale}
        />
      ) : group.id === 'all' ? (
        triageSummaryBody(group.live)
      ) : (
        <GridSidebarTriageRow projectId={group.id} name={group.name} live={group.live} />
      )}
    </GridSidebarGroup>
  );
  return (
    <List gap="m" controlInsets="trbl" rootAttributes={{ 'data-grid-sidebar-page': page }}>
      {/* HS2-Y3E10H: the Project sidebar's compact host readout, not a copy; per-disk and per-interface
          detail belongs to Host Stats. */}
      {page === 'gauges' && host && <HostResourceSummary readings={host} summary={hostSummary} />}
      {groups.map(projectGroup)}
      {minimized.length > 0 && (
        <ListHeader
          label={MINIMIZED_PROJECTS_LABEL}
          inline
          toggle
          action={NAVIGATION_AND_TABS_ACTIONS.toggleGridSidebarMinimizedProjects.value}
          expanded={minimizedExpanded}
          count={minimized.length}
          countLabel={`${minimized.length} minimized project${minimized.length === 1 ? '' : 's'}`}
          controls={minimizedRegion}
          rootAttributes={{ 'data-grid-sidebar-minimized': '' }}
        />
      )}
      {minimized.length > 0 && minimizedExpanded && (
        <List id={minimizedRegion} gap="m" rootAttributes={{ 'data-grid-sidebar-minimized-groups': '' }}>
          {minimized.map(projectGroup)}
        </List>
      )}
    </List>
  );
}

/** The operations sidebar's panel parts for the Workbench's left rail (HS2-RWGQWN). */
export function terminalOperationsPanel(props: TerminalOperationsPanelProps): SidebarPanelParts {
  const pages = gridSidebarPages(props);
  return {
    label: 'Terminal operations sidebar',
    toolbar: { label: 'Operations sidebar toolbar', dividerSides: '' },
    toggle: { action: 'toggle-project-sidebar', name: 'Operations Sidebar' },
    // The pages fill the pane; each scrolls under Kerf's bottom-floating page dots (HS2-EZSQDF).
    content: (
      <PagedView
        id={GRID_SIDEBAR_PAGED_VIEW_ID}
        label="Sidebar pages"
        page={visibleGridSidebarPage(pages, props.page)}
        pages={pages.map((page) => ({
          id: page,
          label: GRID_SIDEBAR_PAGE_LABELS[page],
          content: gridSidebarPageContent(page, props),
        }))}
      />
    ),
    pane: { contentElement: 'section', contentLabel: 'Terminal operations sidebar' },
  };
}

export function TerminalOperationsSidebar(props: TerminalOperationsPanelProps) {
  return <SidebarPane parts={terminalOperationsPanel(props)} className="terminal-operations-sidebar" collapseControl />;
}
