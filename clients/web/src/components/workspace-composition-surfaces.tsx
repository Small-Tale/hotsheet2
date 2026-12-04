import '@kerfjs/ui/layout.css';

import { Button } from '@kerfjs/ui/button';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import { Pane } from '@kerfjs/ui/pane';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import { featureOn } from '../feature-areas';
import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';
import type { UnavailableRegionMessage } from '../project-unavailable-shell';
import { ConfidenceCalibration, type ConfidenceCalibrationState } from './confidence-calibration';
import { MilestoneList, type MilestoneListProps } from './milestone-list';
import { NotificationCenter } from './notification-center';
import { NotificationNavigation, notificationNavigationPanel, type NotificationView } from './notification-navigation';
import { OrchestrationTimelineView, type OrchestrationTimelineViewProps } from './orchestration-timeline-view';
import { ProjectSidebar, projectSidebarPanel, type ProjectSidebarProps } from './project-sidebar';
import { type CompactionPreviewState, RepositorySize, type RepositorySizeState } from './repository-size';
import { type SettingsCategory, SettingsNavigation, settingsNavigationPanel } from './settings-navigation';
import { inspectorToggle, type NavigationPanelParts, type SidebarPanelParts } from './sidebar-panel';
import { StatsDashboard, type StatsDashboardProps } from './stats-dashboard';
import { StatsOvernight, type StatsOvernightProps } from './stats-overnight';
import { StatsRightNow, type StatsRightNowProps } from './stats-right-now';
import { StatsThisMac, type StatsThisMacProps } from './stats-this-mac';
import { SystemsView, type SystemsViewProps } from './systems-view';
import { TerminalDashboard, type TerminalDashboardProps } from './terminal-dashboard';
import { TerminalDrawer, type TerminalDrawerProps } from './terminal-drawer';
import {
  terminalOperationsPanel,
  type TerminalOperationsPanelProps,
  TerminalOperationsSidebar,
} from './terminal-operations-sidebar';
import { TerminalTicketRail, terminalTicketRailPanel, type TerminalTicketRailProps } from './terminal-ticket-rail';
import { TicketBoard } from './ticket-board';
import { TicketList } from './ticket-list';
import { WorkerColumns, type WorkerColumnsProps } from './worker-columns';

type NotificationCenterProps = Parameters<typeof NotificationCenter>[0];
type TicketBoardProps = Parameters<typeof TicketBoard>[0];
type TicketListProps = Parameters<typeof TicketList>[0];

export type SidebarSurfaceProps =
  | {
      kind: 'settings';
      selected: SettingsCategory;
      orchestration?: boolean;
      /** Pairing requests waiting for approval, counted on the Devices category (HS2-BZHMEV). */
      pairingRequests?: number;
    }
  | {
      kind: 'notifications';
      selected: NotificationView;
      counts: { pending: number; day: number; week: number };
      /** The app-wide notification pause (HS2-QYA9SC). */
      paused?: boolean;
    }
  | { kind: 'project'; sidebar: ProjectSidebarProps };

export function SidebarSurface(props: SidebarSurfaceProps) {
  if (props.kind === 'settings')
    return (
      <SettingsNavigation
        selected={props.selected}
        orchestration={props.orchestration}
        pairingRequests={props.pairingRequests}
        collapseControl
      />
    );
  if (props.kind === 'notifications')
    return (
      <NotificationNavigation selected={props.selected} counts={props.counts} paused={props.paused} collapseControl />
    );
  return <ProjectSidebar {...props.sidebar} />;
}

/** The shell's left-rail panel for the same routing, composed by the Workbench (HS2-RWGQWN). */
export function sidebarSurfacePanel(props: SidebarSurfaceProps): SidebarPanelParts {
  if (props.kind === 'settings')
    return settingsNavigationPanel({
      selected: props.selected,
      orchestration: props.orchestration,
      pairingRequests: props.pairingRequests,
    });
  if (props.kind === 'notifications')
    return notificationNavigationPanel({ selected: props.selected, counts: props.counts, paused: props.paused });
  return projectSidebarPanel(props.sidebar);
}

export type WorkspaceSurfaceProps =
  | { kind: 'notifications'; notifications: NotificationCenterProps }
  | { kind: 'settings'; content: SafeHtml }
  | { kind: 'errors'; list: TicketListProps }
  | { kind: 'board'; board: TicketBoardProps }
  | { kind: 'workers'; workers: WorkerColumnsProps }
  | { kind: 'milestones'; milestones: MilestoneListProps }
  | { kind: 'orchestration'; orchestration: OrchestrationTimelineViewProps }
  | { kind: 'list'; list: TicketListProps; more?: SafeHtml };

export function WorkspaceSurface(props: WorkspaceSurfaceProps) {
  if (props.kind === 'notifications') return <NotificationCenter {...props.notifications} />;
  if (props.kind === 'settings') return props.content;
  if (props.kind === 'errors') return <TicketList {...props.list} />;
  if (props.kind === 'board') return <TicketBoard {...props.board} />;
  if (props.kind === 'workers') return <WorkerColumns {...props.workers} />;
  if (props.kind === 'milestones') return <MilestoneList {...props.milestones} />;
  if (props.kind === 'orchestration') return <OrchestrationTimelineView {...props.orchestration} />;
  return (
    <>
      <TicketList {...props.list} />
      {props.more}
    </>
  );
}

export interface TerminalRailSurfaceProps {
  rail: TerminalTicketRailProps;
}
export function TerminalRailSurface({ rail }: TerminalRailSurfaceProps) {
  return <TerminalTicketRail {...rail} />;
}
/** The workspace grid's right-rail panel for the same routing, composed by the Workbench (HS2-QQW6CT). */
export function terminalRailSurfacePanel({ rail }: TerminalRailSurfaceProps): NavigationPanelParts {
  return terminalTicketRailPanel(rail);
}

export type GlobalWorkspaceSurfaceProps =
  | { kind: 'terminals'; dashboard: TerminalDashboardProps }
  /** The Systems screen's selected machine (HS2-DR0ZSQ). */
  | { kind: 'systems'; systems: SystemsViewProps }
  | {
      kind: 'stats';
      projectName?: string;
      analytics: StatsDashboardProps['projects'];
      /** Live glance numbers above the ticket flow (HS2-ERTNJ7). */
      rightNow?: StatsRightNowProps;
      /** The server host's health cards (HS2-NS0AYR). */
      thisMac?: StatsThisMacProps;
      /** The Overnight swimlanes (HS2-9AN4DN). */
      overnight?: StatsOvernightProps;
      calibration?: ConfidenceCalibrationState;
      /** Git object and attachment sizes against GitHub's limits (HS2-QF44T7). */
      repositorySize?: RepositorySizeState;
      compaction?: CompactionPreviewState;
    };

export function GlobalWorkspaceSurface(props: GlobalWorkspaceSurfaceProps) {
  if (props.kind === 'terminals') return <TerminalDashboard {...props.dashboard} />;
  if (props.kind === 'systems') return <SystemsView {...props.systems} />;
  if (props.projectName)
    return (
      // Per-project statistics (HS2-Q1WCCY): Kerf's Pane owns the scroll and outer inset, and a
      // layout content stack separates the title from the report (HS2-3V3JY6).
      <Pane element="section" label={`${props.projectName} Project Statistics`} deepInset>
        <div class="kui-content">
          <Text variant="h1" size="xlarge" flush>
            {props.projectName} project statistics
          </Text>
          {props.rightNow && <StatsRightNow {...props.rightNow} />}
          {props.overnight && <StatsOvernight {...props.overnight} />}
          {props.thisMac && <StatsThisMac {...props.thisMac} />}
          <StatsDashboard projects={props.analytics} />
          {featureOn('confidence') && <ConfidenceCalibration state={props.calibration ?? { status: 'loading' }} />}
          <RepositorySize state={props.repositorySize ?? { status: 'loading' }} compaction={props.compaction} />
        </div>
      </Pane>
    );
  return (
    <Pane element="section" label="Cross-Project Stats" deepInset>
      <div class="kui-content">
        <Text variant="h1" size="xlarge" flush>
          Cross-project statistics
        </Text>
        {props.rightNow && <StatsRightNow {...props.rightNow} />}
        {props.overnight && <StatsOvernight {...props.overnight} />}
        {props.thisMac && <StatsThisMac {...props.thisMac} />}
        <StatsDashboard projects={props.analytics} crossProject />
      </div>
    </Pane>
  );
}

function placeholderPanel(
  label: string,
  toggle: SidebarPanelParts['toggle'],
  message: string,
  { detail, rootAttributes }: { detail?: string; rootAttributes: Record<`data-${string}`, string> },
): SidebarPanelParts {
  return {
    label,
    toolbar: { label: `${label} toolbar`, dividerSides: '' },
    toggle,
    content: (
      <List fill hAlign="center" vAlign="middle" rootAttributes={rootAttributes}>
        <EmptyState title={message} detail={detail} />
      </List>
    ),
    pane: {},
  };
}

function statsPlaceholderPanel(label: string, toggle: SidebarPanelParts['toggle'], message: string): SidebarPanelParts {
  return placeholderPanel(label, toggle, message, { rootAttributes: { 'data-stats-placeholder': 'true' } });
}

/**
 * The cross-project stats view keeps both rails where the user left them (HS2-MGQDY2): switching to
 * Stats never hides or shows a sidebar on its own, so each rail shows an empty state until the
 * dashboard supplies its own rail content.
 */
export function statsSidebarPanel(): SidebarPanelParts {
  return statsPlaceholderPanel(
    'Stats sidebar',
    { action: 'toggle-project-sidebar', name: 'stats sidebar' },
    'Stats filters will appear here',
  );
}
export function statsInspectorPanel(): SidebarPanelParts {
  return statsPlaceholderPanel(
    'Stats details',
    inspectorToggle('stats details'),
    'Select a statistic to see its details',
  );
}

/**
 * A selected project that is not ready keeps the project sidebar's rail, empty, with the same toggle
 * the working sidebar uses, so the layout never jumps between tabs (HS2-H0QGK7).
 */
export function unavailableSidebarPanel(message: UnavailableRegionMessage): SidebarPanelParts {
  return placeholderPanel(
    'Project Sidebar',
    { action: 'toggle-project-sidebar', name: 'Project Sidebar' },
    message.title,
    {
      detail: message.detail,
      rootAttributes: { 'data-project-unavailable-region': 'sidebar' },
    },
  );
}
/** The inspector rail's empty state while the selected project is not ready (HS2-H0QGK7). */
export function unavailableInspectorPanel(message: UnavailableRegionMessage): SidebarPanelParts {
  return placeholderPanel('Ticket Inspector', inspectorToggle(), message.title, {
    detail: message.detail,
    rootAttributes: { 'data-project-unavailable-region': 'inspector' },
  });
}

/**
 * The terminal drawer's content while the selected project is not ready (HS2-H0QGK7): an empty state
 * with the drawer's own Hide action, since the project's terminal toolbar is not available.
 */
export function UnavailableTerminalDrawer({ message }: { message: UnavailableRegionMessage }) {
  return (
    <List fill hAlign="center" vAlign="middle" rootAttributes={{ 'data-project-unavailable-region': 'drawer' }}>
      <EmptyState
        title={message.title}
        detail={message.detail}
        action={
          <Button size="compact" action={TERMINALS_ACTIONS.toggleTerminalDrawer.value}>
            Hide Terminal Drawer
          </Button>
        }
      />
    </List>
  );
}

export interface ProjectTerminalDrawerSurfaceProps {
  drawer?: TerminalDrawerProps;
}
export function ProjectTerminalDrawerSurface({ drawer }: ProjectTerminalDrawerSurfaceProps) {
  return drawer ? <TerminalDrawer {...drawer} /> : <></>;
}

/** The grid sidebar's projects, All projects live numbers, and current page (HS2-EZSQDF). */
export type TerminalOperationsSurfaceProps = TerminalOperationsPanelProps;
export function TerminalOperationsSurface(props: TerminalOperationsSurfaceProps) {
  return <TerminalOperationsSidebar {...props} />;
}
export function terminalOperationsSurfacePanel(props: TerminalOperationsSurfaceProps): SidebarPanelParts {
  return terminalOperationsPanel(props);
}
