import { CatalogExample } from '@kerfjs/ui/catalog';

import { NotificationCenter } from '../components/notification-center';
import { TerminalTicketRail } from '../components/terminal-ticket-rail';
import { TicketBoard } from '../components/ticket-board';
import { ticketInspectorPanel } from '../components/ticket-inspector';
import { TicketList } from '../components/ticket-list';
import type { TicketRowProps } from '../components/ticket-row';
import { WorkspaceControls } from '../components/workspace-header';
import type { DemoModule } from './demo-module';
import {
  demoInspectorProps,
  filteredWorkspaceTickets,
  terminalRailDemoTicket,
  workspaceDemoSelection,
  workspaceMode,
  workspaceSearchHelpOpen,
  workspaceSearchModel,
  workspaceSearchOpen,
  workspaceSort,
  workspaceSortDirection,
} from './workspace-components-demo';

export function TerminalTicketRailDemo() {
  const mode = (() => {
    switch (workspaceMode.value) {
      case 'notifications':
        return 'notifications';
      case 'board':
        return 'board';
      case 'settings':
      case 'workers':
      case 'milestones':
      case 'orchestration':
      case 'list':
        return 'list';
      default:
        return workspaceMode.value satisfies never;
    }
  })();
  const content = (() => {
    switch (mode) {
      case 'notifications':
        return <NotificationCenter title="Notifications" pending={[]} history={[]} inset="flush" />;
      case 'board':
        return (
          <TicketBoard
            columns={railDemoColumns(filteredWorkspaceTickets())}
            label="Demo project board"
            layout="paged"
          />
        );
      case 'list':
        return <TicketList tickets={filteredWorkspaceTickets().slice(0, 7)} label="Demo project tickets" />;
      default:
        return mode satisfies never;
    }
  })();
  return (
    <CatalogExample
      label="Interactive"
      viewport={{ width: 'compact', height: 'app', frame: 'solid', overflow: 'hidden', layout: 'grid' }}
    >
      <TerminalTicketRail
        collapseControl
        projects={[
          { id: 'demo', name: 'Demo project' },
          { id: 'docs', name: 'Documentation and release planning' },
          { id: 'site', name: 'Marketing site' },
          { id: 'remote:mini', name: 'Mac mini · Demo project' },
        ]}
        selectedProjectId="demo"
        // Minimized projects leave the switcher's top level for its Minimized Projects submenu, drawn
        // like Restore Project rows (HS2-2609BW, HS2-R64JXA).
        minimizedProjects={[
          { id: 'site', name: 'Marketing site', location: 'local', upNextCount: 3, activeTicketCount: 1 },
          { id: 'remote:mini', name: 'Mac mini · Demo project', location: 'remote', notificationCount: 2 },
        ]}
        views={[
          { id: 'all', label: 'Queue' },
          { id: 'backlog', label: 'Backlog' },
          { id: 'archive', label: 'Archive' },
        ]}
        selectedViewId="all"
        controls={
          <WorkspaceControls
            {...workspaceDemoSelection()}
            mode={mode}
            presentation="rail"
            searchOpen={workspaceSearchOpen.value}
            searchModel={workspaceSearchModel}
            searchHelpOpen={workspaceSearchHelpOpen.value}
            sort={workspaceSort.value}
            sortDirection={workspaceSortDirection.value}
          />
        }
        content={content}
        // Selecting a ticket pushes its detail onto the rail's NavStack; Back pops it (HS2-FY06N4).
        detail={
          terminalRailDemoTicket.value
            ? {
                key: `ticket:${terminalRailDemoTicket.value}`,
                parts: ticketInspectorPanel(demoInspectorProps(terminalRailDemoTicket.value)),
              }
            : undefined
        }
        action={{ kind: 'new-ticket', label: 'Ticket…', size: 'compact' }}
      />
    </CatalogExample>
  );
}

/** The rail's paged columns for the demo tickets: one status column per group, every ticket shown. */
function railDemoColumns(tickets: readonly TicketRowProps[]) {
  return (
    [
      ['not-started', 'Not Started', 'not_started'],
      ['started', 'Started', 'started'],
      ['completed', 'Completed', 'completed'],
      ['verified', 'Verified', 'verified'],
    ] as const
  ).map(([id, title, status]) => {
    const rows = tickets.filter((ticket) => ticket.status === status);
    return { id, title, tickets: rows, totalCount: rows.length };
  });
}

/**
 * The catalog entry this file renders, split from workspace-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'terminal-ticket-rail': { catalogExamples: true, Demo: TerminalTicketRailDemo },
  },
};
