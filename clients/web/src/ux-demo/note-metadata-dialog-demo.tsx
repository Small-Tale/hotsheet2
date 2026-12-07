import { CatalogExample } from '@kerfjs/ui/catalog';

import { NoteMetadataDialog } from '../components/note-metadata-dialog';
import type { DemoModule } from './demo-module';

export function NoteMetadataDialogDemo() {
  const note = {
    noteId: 'synthetic-note',
    ticketId: 'synthetic-ticket',
    projectId: 'synthetic-project',
    token: 'synthetic-token',
    hasResponses: false,
  };
  return (
    <>
      <CatalogExample label="Timeline Summary Correction">
        <NoteMetadataDialog
          activeReaderId="synthetic-reader"
          state={{
            ...note,
            mode: 'summary',
            kind: 'activity',
            summary: 'Verified the synthetic result',
            textDraft: 'Verified the result after restarting',
          }}
        />
      </CatalogExample>
      <CatalogExample label="Pending Type Change">
        <NoteMetadataDialog
          activeReaderId="synthetic-reader"
          state={{
            ...note,
            mode: 'kind',
            kind: 'regular',
            kindChoice: 'feedback_needed',
          }}
        />
      </CatalogExample>
      <CatalogExample label="Confidence Correction">
        <NoteMetadataDialog
          activeReaderId="synthetic-reader"
          state={{ ...note, mode: 'confidence', kind: 'activity', confidence: 80, textDraft: '73' }}
        />
      </CatalogExample>
      <CatalogExample label="Pending Feedback Response Link">
        <NoteMetadataDialog
          activeReaderId="synthetic-reader"
          state={{
            ...note,
            mode: 'response',
            kind: 'regular',
            responseTo: 'synthetic-request-a',
            responseChoice: 'synthetic-request-b',
            responseTargets: [
              { value: 'synthetic-request-a', label: 'Which layout works?' },
              { value: 'synthetic-request-b', label: 'Which color works?' },
            ],
          }}
        />
      </CatalogExample>
    </>
  );
}

/**
 * The catalog entry this file renders, split from content-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'note-metadata-dialog': { catalogExamples: true, Demo: NoteMetadataDialogDemo },
  },
};
