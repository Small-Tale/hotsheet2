import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketBoard, type TicketColumnProps } from '../components/ticket-board';
import {
  focusedMilestoneLanes,
  focusMilestones,
  matchesMilestoneFocus,
  milestoneFocusChoices,
  milestoneLanes,
} from '../milestone-focus';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { demoFocusMilestones } from './milestone-focus-strip-demo';
import { collectionEvent, collectionTickets } from './ticket-collections-demo';

/** Synthetic milestone links for the board's focus and lane examples (HS2-HC6CVE). */
const demoTicketMilestones: Readonly<Record<string, string | undefined>> = {
  'HS2-R76MMW': 'later',
  'HS2-K00QPZ': 'next',
  'HS2-RPVFA4': 'later',
  'HS2-SG1BKJ': 'beta-3',
  'HS2-DEMO01': 'next',
};
const demoPins = focusMilestones(demoFocusMilestones, ['later', 'next'], 'all');

export function TicketBoardDemo() {
  const tickets = collectionTickets.value;
  const laneTickets = tickets.map((ticket) => ({ ...ticket, milestone: demoTicketMilestones[ticket.slug] }));
  const laneColumn = ({ id, title, tickets: members }: { id: string; title: string; tickets: typeof laneTickets }) => ({
    id,
    title,
    tickets: members,
    droppable: false,
  });
  const columns: TicketColumnProps[] = [
    {
      id: 'backlog',
      title: 'Backlog',
      tickets: tickets.filter((ticket) => ticket.status === 'backlog' || ticket.status === 'not_started'),
    },
    { id: 'in-progress', title: 'In progress', tickets: tickets.filter((ticket) => ticket.status === 'started') },
    {
      id: 'done',
      title: 'Done',
      tickets: tickets.filter((ticket) => ticket.status === 'completed' || ticket.status === 'verified'),
    },
  ];
  return (
    <>
      <CatalogExample
        label="Interactive"
        note="Each narrow column activates TicketRow’s own card presentation; no TicketCard component or parallel summary markup is involved."
        viewport={{ width: 'full', height: 'app' }}
      >
        <TicketBoard columns={columns} label="Example status board" />
      </CatalogExample>
      <CatalogExample
        label="Paged Layout"
        note="Phone widths show one column at a time and snap to the nearest column when a swipe is released."
        viewport={{ width: 'compact', height: 'app' }}
      >
        <TicketBoard columns={columns} layout="paged" label="Paged status board" />
      </CatalogExample>
      <CatalogExample
        label="Milestone Focus"
        note="Queue in Columns View: the focus strip above the status columns under Pinned shows only tickets in a pinned milestone (HS2-HC6CVE, HS2-P7VXRC)."
        viewport={{ width: 'full', height: 'app' }}
      >
        <TicketBoard
          columns={columns.map((column) => ({
            ...column,
            tickets: column.tickets.filter((ticket) =>
              matchesMilestoneFocus({ milestone: demoTicketMilestones[ticket.slug] }, 'pinned', demoPins),
            ),
          }))}
          focus={{
            projectId: 'ticket-board-demo',
            view: 'all',
            value: 'pinned',
            choices: milestoneFocusChoices(demoPins),
          }}
          label="Focused status board"
        />
      </CatalogExample>
      <CatalogExample
        label="Milestone Lanes"
        note="Every ticket view in List View: the focus strip, then one lane per shown milestone (the three open milestones due soonest plus pins), latest due date first, then Other Milestones with every other ticket (HS2-FTX6RC)."
        viewport={{ width: 'full', height: 'app' }}
      >
        <TicketBoard
          columns={milestoneLanes(laneTickets, demoPins.shown).map(laneColumn)}
          focus={{
            projectId: 'ticket-board-lanes-demo',
            view: 'backlog',
            value: 'all',
            choices: milestoneFocusChoices(demoPins),
          }}
          label="Milestone lanes"
        />
      </CatalogExample>
      <CatalogExample
        label="Focused Milestone Lanes"
        note="A milestone choice keeps only that milestone's lane; Pinned keeps the pinned milestones' lanes, and Other Milestones shows only under All (HS2-FTX6RC)."
        viewport={{ width: 'full', height: 'app' }}
      >
        <TicketBoard
          columns={focusedMilestoneLanes(milestoneLanes(laneTickets, demoPins.shown), 'pinned', demoPins).map(
            laneColumn,
          )}
          focus={{
            projectId: 'ticket-board-focused-lanes-demo',
            view: 'trash',
            value: 'pinned',
            choices: milestoneFocusChoices(demoPins),
          }}
          label="Focused milestone lanes"
        />
      </CatalogExample>
      <CatalogExample label="Empty Search" viewport={{ width: 'full', height: 'tall' }}>
        <TicketBoard
          columns={columns.map((column) => ({ ...column, tickets: [] }))}
          emptyState={{ kind: 'search', query: 'parser' }}
          label="Empty search board"
        />
      </CatalogExample>
      <DemoEvent>{collectionEvent.value}</DemoEvent>
    </>
  );
}

/** The catalog entry this file renders; ticket-collections-demo.tsx wires its rows (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'ticket-board': { catalogExamples: true, Demo: TicketBoardDemo } },
};
