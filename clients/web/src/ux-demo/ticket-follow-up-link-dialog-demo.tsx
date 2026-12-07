import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketFollowUpLinkDialog } from '../components/ticket-follow-up-link-dialog';
import type { DemoModule } from './demo-module';
import { followUpCandidates, followUpSource } from './ticket-link-fixtures';

/** The Inspector's Link Existing Ticket as Follow-Up dialog in its search and selected states (HS2-MCGCPQ). */
export function TicketFollowUpLinkDialogDemo() {
  return (
    <>
      <CatalogExample label="Searching">
        <TicketFollowUpLinkDialog
          state={{ source: followUpSource, existing: [], query: 'stability', candidates: followUpCandidates }}
        />
      </CatalogExample>
      <CatalogExample label="Already Linked">
        <TicketFollowUpLinkDialog
          state={{
            source: followUpSource,
            existing: ['hotsheet2::hs2-git%3Ameasure'],
            query: '',
            candidates: [],
            selected: followUpCandidates[0],
          }}
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-follow-up-link-dialog': { catalogExamples: true, Demo: TicketFollowUpLinkDialogDemo },
  },
};
