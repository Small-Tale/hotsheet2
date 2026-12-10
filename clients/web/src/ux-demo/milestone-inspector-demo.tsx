import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';

import type { MilestoneSummary, TicketRow as WireTicketRow } from '../api';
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

/** Synthetic members for the signal-columns specimen (HS2-MSQQVP); the last one's row is never read. */
const columnMembers = [
  { slug: 'LP-2', title: 'Write the upgrade guide', status: 'not_started', priority: 'default' },
  { slug: 'LP-3', title: 'Record the launch video', status: 'started', priority: 'high' },
  { slug: 'LP-4', title: 'Translate the release notes', status: 'not_started', priority: 'low' },
  { slug: 'LP-5', title: 'Archive the beta feedback board', status: 'not_started', priority: 'default' },
].map(({ slug, title, status, priority }) => ({
  member: { connection_id: installer.connection_id, id: slug.toLowerCase(), slug, title },
  row: {
    connection_id: installer.connection_id,
    id: slug.toLowerCase(),
    native_id: slug.toLowerCase(),
    qualified_id: `${installer.connection_id}:${slug.toLowerCase()}`,
    slug,
    title,
    status,
    priority,
    category: 'task',
    tags: [],
  } as unknown as WireTicketRow,
}));
const [guide, video, translate, archive] = columnMembers;
const columnRows: Record<string, WireTicketRow> = Object.fromEntries(
  [...columnMembers.slice(0, 3).map(({ row }) => row), memberRows[`${installer.connection_id}:${installer.id}`]].map(
    (row) => [row.qualified_id, row],
  ),
);

/** A milestone with Blocked, At Risk and Needs Answers signals, one of them on an unreadable ticket. */
function columnsMilestone(base: MilestoneSummary): MilestoneSummary {
  return {
    ...base,
    id: 'signal-columns',
    title: 'Signal Columns',
    rollup: {
      ...base.rollup,
      risk: [
        { ticket: installer, code: 'blocked', detail: 'Waiting for the signing certificate' },
        { ticket: archive.member, code: 'blocked', detail: 'Waiting on 1 unfinished ticket' },
        { ticket: video.member, code: 'stale', detail: 'No update for 72 hours' },
        { ticket: guide.member, code: 'overdue', detail: 'Due 2026-11-25' },
      ],
      clarity: [
        { ticket: translate.member, code: 'feedback_needed', detail: 'Waiting on an answer to FEEDBACK NEEDED' },
      ],
    },
  };
}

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
      <CatalogExample
        label="Signal Columns"
        note="Blocked, At Risk and Needs Answers as swipeable columns with title and count headers; a ticket whose row could not be read is a plain item at the end of its column (HS2-MSQQVP)."
        viewport={{ width: 'full' }}
      >
        <SidebarPane
          side="right"
          parts={milestoneInspectorPanel(columnsMilestone(inspected), { rows: columnRows, row: demoRow })}
        />
      </CatalogExample>
      <CatalogExample
        label="Member Rows Loading"
        note="While the member rows load, each column keeps its title and count and shows its loading status; no plain item paints before the cards (HS2-F4GWJY)."
        viewport={{ width: 'full' }}
      >
        <SidebarPane side="right" parts={milestoneInspectorPanel(inspected, { row: demoRow, loading: true })} />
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
