import { CatalogExample } from '@kerfjs/ui/catalog';

import { TicketBlockerDialog } from '../components/ticket-blocker-dialog';
import type { DemoModule } from './demo-module';
import { followUpCandidates, followUpSource } from './ticket-link-fixtures';

/** The Info tab's Add Blocker dialog: searching, chosen, already blocking, and a refused cycle (HS2-CHH28E). */
export function TicketBlockerDialogDemo() {
  const source = followUpSource,
    candidate = followUpCandidates[0];
  return (
    <>
      <CatalogExample label="Searching">
        <TicketBlockerDialog state={{ source, existing: [], query: 'stability', candidates: followUpCandidates }} />
      </CatalogExample>
      {candidate ? (
        <>
          <CatalogExample label="Selected">
            <TicketBlockerDialog state={{ source, existing: [], query: '', candidates: [], selected: candidate }} />
          </CatalogExample>
          <CatalogExample label="Already Blocking">
            <TicketBlockerDialog
              state={{ source, existing: [candidate.nativeId], query: '', candidates: [], selected: candidate }}
            />
          </CatalogExample>
          <CatalogExample label="Dependency Cycle">
            <TicketBlockerDialog
              state={{
                source,
                existing: [],
                query: '',
                candidates: [],
                selected: candidate,
                error: `${candidate.slug} already depends on ${source.slug}, so it cannot also block ${source.slug} (dependency cycle)`,
              }}
            />
          </CatalogExample>
        </>
      ) : null}
    </>
  );
}

/**
 * The catalog entry this file renders, split from app-dialogs-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'ticket-blocker-dialog': { catalogExamples: true, Demo: TicketBlockerDialogDemo },
  },
};
