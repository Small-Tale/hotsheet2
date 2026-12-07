import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketPrioritySelect } from '../components/ticket-priority-select';
import type { DemoModule } from './demo-module';

export function TicketPrioritySelectDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'control' }}>
      <TicketPrioritySelect name="demo-priority" value="urgent" />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from ticket-metadata-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-priority-select': { catalogExamples: true, Demo: TicketPrioritySelectDemo },
  },
};
