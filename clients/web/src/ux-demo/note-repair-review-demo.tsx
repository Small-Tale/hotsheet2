import { CatalogExample } from '@kerfjs/ui/catalog';

import { NoteRepairReview } from '../components/note-repair-review';
import type { DemoModule } from './demo-module';

const base = {
  noteId: 'synthetic-note',
  tool: 'Codex',
  projectName: 'Synthetic project',
  before: 'FEEDBACK NEEDED: choose a synthetic option',
  beforeKind: 'regular',
};
const kindChange = {
  proposal: { note_id: 'synthetic-note', kind: 'feedback_needed' as const, explanation: 'Correct the note type.' },
  unavailable: [],
  patch: { note_id: 'synthetic-note', note_kind: 'feedback_needed' },
  changed: true,
};

/** The conversation's question about a proposed repair, in each state it can ask in (HS2-YP9WXV). */
export function NoteRepairReviewDemo() {
  return (
    <>
      <CatalogExample label="Proposed Changes" viewport={{ width: 'wide' }}>
        <NoteRepairReview {...base} preview={kindChange} />
      </CatalogExample>
      <CatalogExample label="Rewritten Text" viewport={{ width: 'wide' }}>
        <NoteRepairReview
          {...base}
          preview={{
            ...kindChange,
            proposal: {
              note_id: 'synthetic-note',
              text: 'FEEDBACK NEEDED: choose a synthetic option.\n\nCHOICE: Which option?\n- Option A\n- Option B',
            },
          }}
        />
      </CatalogExample>
      <CatalogExample label="Cannot Apply" viewport={{ width: 'wide' }}>
        <NoteRepairReview
          {...base}
          preview={{
            proposal: { note_id: 'synthetic-note', summary: 'Synthetic summary' },
            unavailable: ['Editing an existing note summary is not supported yet.'],
            patch: {},
            changed: false,
          }}
        />
      </CatalogExample>
      <CatalogExample label="No Proposal" viewport={{ width: 'wide' }}>
        <NoteRepairReview {...base} issue="The AI did not return a JSON note repair proposal." />
      </CatalogExample>
      <CatalogExample label="Ticket Changed" viewport={{ width: 'wide' }}>
        <NoteRepairReview {...base} preview={kindChange} stale />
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
    'note-repair-review': { catalogExamples: true, Demo: NoteRepairReviewDemo },
  },
};
