import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketCategorySelect } from '../components/ticket-category-select';
import type { DemoModule } from './demo-module';

export function TicketCategorySelectDemo() {
  return (
    <CatalogExample label="Interactive" viewport={{ width: 'control' }}>
      <TicketCategorySelect name="demo-category" value="feature" />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from ticket-metadata-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-category-select': { catalogExamples: true, Demo: TicketCategorySelectDemo },
  },
};
