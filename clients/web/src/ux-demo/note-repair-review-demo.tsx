import { CatalogExample } from '@kerfjs/ui/catalog';

import { NoteRepairReview } from '../components/note-repair-review';
import type { DemoModule } from './demo-module';

export function NoteRepairReviewDemo() {
  return (
    <CatalogExample label="Reviewed AI Proposal" viewport={{ layout: 'flex-column' }}>
      <NoteRepairReview
        noteId="synthetic-note"
        report={{
          ticket_id: 'synthetic-ticket',
          findings: [
            {
              id: 'explicit_regular_feedback_marker',
              note_id: 'synthetic-note',
              description: 'A regular note contains a feedback request marker.',
              proposed_operation: 'note_kind feedback_needed',
            },
          ],
        }}
        before="FEEDBACK NEEDED: choose a synthetic option"
        beforeKind="regular"
        response="{}"
        preview={{
          proposal: { note_id: 'synthetic-note', kind: 'feedback_needed', explanation: 'Correct the note type.' },
          unavailable: [],
          patch: { note_id: 'synthetic-note', note_kind: 'feedback_needed' },
          changed: true,
        }}
      />
    </CatalogExample>
  );
}

/**
 * The catalog entry this file renders, split from content-components-demo.tsx by HS2-3QQK5Q.
 * Any wiring it relies on stays there with the shared demo state.
 */
export const demoModule: DemoModule = {
  entries: {
    'note-repair-review': { catalogExamples: true, Demo: NoteRepairReviewDemo },
  },
};
