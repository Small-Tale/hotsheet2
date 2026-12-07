import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketCloseDialog } from '../components/ticket-close-dialog';
import type { DemoModule } from './demo-module';

export function TicketCloseDialogDemo() {
  return (
    <CatalogExample label="Interactive">
      <TicketCloseDialog
        state={{
          source: {
            id: 'source',
            slug: 'HS2-29MDFH',
            title: 'Repeated UI stability diagnostics',
            projectId: 'kerf',
            projectName: 'Kerf',
            connectionId: 'kerf-git',
            nativeId: 'source',
            qualifiedId: 'kerf-git:source',
          },
          reason: 'duplicate',
          query: 'UI stability',
          candidates: [
            {
              id: 'target',
              slug: 'HS2-8WG3W9',
              title: 'UI stability diagnostics detected render thrashing',
              projectId: 'hotsheet2',
              projectName: 'Hot Sheet 2',
              connectionId: 'hs2-git',
              nativeId: 'target',
              qualifiedId: 'hs2-git:target',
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
    'ticket-close-dialog': { catalogExamples: true, Demo: TicketCloseDialogDemo },
  },
};
