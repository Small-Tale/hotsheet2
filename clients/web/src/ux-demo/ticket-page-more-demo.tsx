import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketPageMore } from '../components/ticket-page-more';
import type { DemoModule } from './demo-module';

export function TicketPageMoreDemo() {
  return (
    <>
      <CatalogExample label="More Available">
        <TicketPageMore />
      </CatalogExample>
      <CatalogExample label="Loading">
        <TicketPageMore loading />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-chrome-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-page-more': { catalogExamples: true, Demo: TicketPageMoreDemo },
  },
};
