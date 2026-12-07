import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';

import type { TicketRow as WireTicketRow } from '../api';
import { MilestoneDialog } from '../components/milestone-dialog';
import { milestoneInspectorPanel } from '../components/milestone-inspector';
import { SidebarPane } from '../components/sidebar-panel';
import type { TicketRowProps } from '../components/ticket-row';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { milestonesDemo } from './milestones-demo';

const { event, installer, listing, workspace } = milestonesDemo;

/** The inspector's member rows, as the ticket list endpoint returns them (HS2-TB9YAR). */
const memberRows: Record<string, WireTicketRow> = {
  [`${installer.connection_id}:${installer.id}`]: {
    connection_id: installer.connection_id,
    id: installer.id,
    native_id: installer.id,
    qualified_id: `${installer.connection_id}:${installer.id}`,
    slug: installer.slug,
    title: installer.title,
    status: 'started',
    priority: 'high',
    category: 'task',
    tags: ['release'],
  } as WireTicketRow,
};

/** The production row mapping reduced to what the demo's fixture carries. */
const demoRow = (ticket: WireTicketRow): TicketRowProps => ({
  slug: ticket.slug,
  title: ticket.title,
  status: ticket.status as TicketRowProps['status'],
  priority: ticket.priority as TicketRowProps['priority'],
  category: ticket.category ?? 'issue',
  tags: ticket.tags,
});

function MilestoneInspectorDemo() {
  const inspected = listing.value.milestones[0];
  return (
    <>
      <CatalogExample label="Milestone Inspector" viewport={{ width: 'full' }}>
        <List gap="m">
          <SidebarPane side="right" parts={milestoneInspectorPanel(inspected, { rows: memberRows, row: demoRow })} />
          <MilestoneDialog state={workspace.dialog.value} milestones={listing.value.milestones} />
          <DemoEvent>{event.value}</DemoEvent>
        </List>
      </CatalogExample>
      <CatalogExample label="Member Rows Loading" viewport={{ width: 'full' }}>
        <SidebarPane side="right" parts={milestoneInspectorPanel(inspected, { row: demoRow })} />
      </CatalogExample>
    </>
  );
}

/** The catalog entry this file renders; milestones-demo.tsx wires its actions (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: {
    'milestone-inspector': { catalogExamples: true, Demo: MilestoneInspectorDemo, reset: milestonesDemo.reset },
  },
};
