import { CatalogExample } from '@kerfjs/ui/catalog';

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
      <DemoEvent>{collectionEvent.value}</DemoEvent>
    </>
  );
}

/** The catalog entry this file renders; ticket-collections-demo.tsx wires its rows (HS2-3QQK5Q). */
export const demoModule: DemoModule = {
  entries: { 'ticket-board-column': { catalogExamples: true, Demo: TicketBoardColumnDemo } },
};
