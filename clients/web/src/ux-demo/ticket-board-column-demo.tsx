import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';
import { ListItem } from '@kerfjs/ui/list-item';

import { TicketBoardColumn } from '../components/ticket-board-column';
import { DemoEvent } from './components/demo-event';
import type { DemoModule } from './demo-module';
import { collectionEvent, collectionTickets } from './ticket-collections-demo';

export function TicketBoardColumnDemo() {
  const tickets = collectionTickets.value.filter((ticket) => ticket.status === 'started');
  return (
    <>
      <CatalogExample
        label="Interactive"
        note="The column owns its fixed heading, derived count, independently scrollable ticket region, and shared responsive TicketRow composition."
        viewport={{ width: 'compact', height: 'app' }}
      >
        <TicketBoardColumn id="in-progress-demo" title="In progress" tickets={tickets} />
      </CatalogExample>
      <CatalogExample
        label="Heading and Trailing Items"
        note="The milestone inspector's read-only header (title and count, no Select all) with a plain item after the cards for a ticket whose row could not be read (HS2-MSQQVP)."
        viewport={{ width: 'compact' }}
      >
        <TicketBoardColumn
          id="blocked-demo"
          title="Blocked"
          tickets={tickets.slice(0, 1)}
          totalCount={2}
          header="heading"
          droppable={false}
          trailing={{
            count: 1,
            content: (
              <List gap="xs">
                <ListItem
                  label="Sign the release installer"
                  description="Waiting for the signing certificate"
                  density="compact"
                  multiline
                />
              </List>
            ),
          }}
        />
      </CatalogExample>
      <DemoEvent>{collectionEvent.value}</DemoEvent>
    </>
  );
}

/** The catalog entry this file renders; ticket-collections-demo.tsx wires its rows (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'ticket-board-column': { catalogExamples: true, Demo: TicketBoardColumnDemo } },
};
