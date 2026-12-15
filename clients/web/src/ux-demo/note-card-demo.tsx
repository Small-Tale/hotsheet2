import { CatalogExample } from '@kerfjs/ui/catalog';
import { List } from '@kerfjs/ui/list';

import { NoteCard } from '../components/note-card';
import {
  editingNoteId,
  noteDemoNotes,
  noteDraft,
  readerFeedbackChoiceSelections,
  SIDEBAR_FEEDBACK_NOTE,
} from './content-components-demo';
import type { DemoModule } from './demo-module';

export function NoteCardDemo() {
  const longCode = `\`\`\`text\n${'unbroken-path-segment/'.repeat(32)}\n\`\`\``;
  return (
    <>
      <CatalogExample label="Every Note Kind" viewport={{ layout: 'flex-column' }}>
        <List gap="xs">
          {noteDemoNotes.value.map((note) => (
            <NoteCard
              {...note}
              editing={editingNoteId.value === note.id}
              draft={editingNoteId.value === note.id ? noteDraft.value : undefined}
            />
          ))}
        </List>
      </CatalogExample>
      <CatalogExample label='density="compact"' note="The TicketNotes list inset." viewport={{ layout: 'flex-column' }}>
        <List gap="xs">
          {noteDemoNotes.value
            .filter((note) => note.kind === 'regular' || note.kind === 'activity')
            .slice(0, 2)
            .map((note) => (
              <NoteCard {...note} id={`compact-${note.id}`} density="compact" editable={false} deletable={false} />
            ))}
        </List>
      </CatalogExample>
      <CatalogExample label="AI Feedback" viewport={{ layout: 'flex-column' }}>
        <NoteCard
          id="rated-note"
          kind="activity"
          author="Codex"
          time="Now"
          body="Updated the filter and verified the compact layout."
          aiFeedback={[
            { id: 'helpful-rating', kind: 'regular', author: 'You', time: 'Now', body: 'Keep the short summary.' },
          ]}
        />
      </CatalogExample>
      <CatalogExample
        label="Sidebar Feedback Choices (HS2-08EAH1)"
        note="The inspector's compact prompt: selectable groups, plain prose, and Respond to Feedback."
        viewport={{ layout: 'flex-column', width: 'compact' }}
      >
        <NoteCard
          {...SIDEBAR_FEEDBACK_NOTE}
          density="compact"
          respondToFeedback
          selectedChoices={readerFeedbackChoiceSelections.value[SIDEBAR_FEEDBACK_NOTE.id]}
        />
      </CatalogExample>
      <CatalogExample label="Unsent Response After Request Changes (HS2-VBFSZJ)" viewport={{ layout: 'flex-column' }}>
        <List gap="xs">
          <NoteCard
            id="changed-response"
            kind="regular"
            author="Hot Sheet"
            time="Now"
            body="Captured request context"
            readerMode
            editing
            responseDraft
            draft="An unsent reply"
          />
          <NoteCard
            id="removed-response"
            kind="regular"
            author="Hot Sheet"
            time="Now"
            title="Unsent response to removed request"
            body="Captured request context"
            readerMode
            editing
            responseDraft
            responseRemoved
            draft="An unsent reply"
          />
        </List>
      </CatalogExample>
      <CatalogExample label="Long Note Code" viewport={{ layout: 'flex-column' }}>
        <List gap="xs">
          <NoteCard id="long-regular" kind="regular" author="Codex" time="Now" body={longCode} />
          <NoteCard id="long-feedback" kind="feedback_needed" author="Codex" time="Now" body={longCode} readerMode />
        </List>
      </CatalogExample>
      <CatalogExample label="Stored Note Actions" viewport={{ layout: 'flex-column' }}>
        <NoteCard
          id="repairable-note"
          kind="regular"
          author="Codex"
          time="Now"
          body="FEEDBACK NEEDED: choose a synthetic option"
          repairable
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
    'note-card': { catalogExamples: true, Demo: NoteCardDemo },
  },
};
