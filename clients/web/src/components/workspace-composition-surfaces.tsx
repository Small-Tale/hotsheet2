import '@kerfjs/ui/layout.css';

import { EmptyState } from '@kerfjs/ui/empty-state';
import { List } from '@kerfjs/ui/list';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import type { UnavailableRegionMessage } from '../project-unavailable-shell';
import { MilestoneList, type MilestoneListProps } from './milestone-list';
import { NotificationCenter } from './notification-center';
import { notificationNavigationPanel, type NotificationView } from './notification-navigation';
import { OrchestrationTimelineView, type OrchestrationTimelineViewProps } from './orchestration-timeline-view';
import { projectSidebarPanel, type ProjectSidebarProps } from './project-sidebar';
import { type SettingsCategory, settingsNavigationPanel } from './settings-navigation';
import { inspectorToggle, type NavigationPanelParts, type SidebarPanelParts } from './sidebar-panel';
import {
  terminalOperationsPanel,
  type TerminalOperationsPanelProps,
  TerminalOperationsSidebar,
} from './terminal-operations-sidebar';
import { terminalTicketRailPanel, type TerminalTicketRailProps } from './terminal-ticket-rail';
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
/** The workspace grid's right-rail panel for the same routing, composed by the Workbench (HS2-QQW6CT). */
export function terminalRailSurfacePanel({ rail }: TerminalRailSurfaceProps): NavigationPanelParts {
  return terminalTicketRailPanel(rail);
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

/** The grid sidebar's projects, All projects live numbers, and current page (HS2-EZSQDF). */
export type TerminalOperationsSurfaceProps = TerminalOperationsPanelProps;
export function terminalOperationsSurfacePanel(props: TerminalOperationsSurfaceProps): SidebarPanelParts {
  return terminalOperationsPanel(props);
}

export function TerminalOperationsSurface(props: TerminalOperationsSurfaceProps) {
  return <TerminalOperationsSidebar {...props} />;
}
