import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketLinkChoiceDialog } from '../components/ticket-link-choice-dialog';
import type { DemoModule } from './demo-module';

export function TicketLinkChoiceDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <TicketLinkChoiceDialog
        choice={{
          kind: 'choose',
          reference: { raw: 'HS2-DEMO01', slug: 'HS2-DEMO01' },
          matches: [
            {
              projectId: 'hotsheet2',
              projectName: 'Hot Sheet 2',
              ticketId: '01',
              qualifiedId: 'hs2-git:01',
              connectionId: 'hs2-git',
              slug: 'HS2-DEMO01',
              title: 'Use real project tickets',
              status: 'started',
            },
            {
              projectId: 'kerf',
              projectName: 'Kerf',
              ticketId: 'k1',
              qualifiedId: 'kerf-git:k1',
              connectionId: 'kerf-git',
              slug: 'HS2-DEMO01',
              title: 'Mirror the ticket reference in Kerf',
              status: 'not_started',
            },
          ],
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-link-choice-dialog': { catalogExamples: true, Demo: TicketLinkChoiceDialogDemo },
  },
};
