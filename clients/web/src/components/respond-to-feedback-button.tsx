import './note-card.css';

import { Button } from '@kerfjs/ui/button';

import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';

/** The full-width "Respond to Feedback" action that opens the reader at a feedback request (HS2-3X404M). */
export function RespondToFeedbackButton({ id }: { id: string }) {
  return (
    <div class="note-card__respond">
      <Button
        emphasis="secondary"
        action={INSPECTOR_AND_EDITOR_ACTIONS.respondToFeedback.value}
        rootAttributes={{ 'data-note-id': id }}
      >
        Respond to Feedback
      </Button>
    </div>
  );
}
