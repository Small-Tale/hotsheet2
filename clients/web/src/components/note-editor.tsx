import './native-textarea.css';
import './note-card.css';

import { Button } from '@kerfjs/ui/button';
import { Row } from '@kerfjs/ui/row';

import { INSPECTOR_AND_EDITOR_ACTIONS } from '../interaction-attrs/inspector-and-editor';

/**
 * A note's body editor (HS2-3X404M): the textarea plus, for a reader feedback editor, its "No response
 * needed" and Respond/Submit actions. `NoteCard` renders it while editing, and hosts that answer a
 * feedback request outside a note card (the marked ticket description in `TicketInfoPanel`) compose it
 * instead of borrowing NoteCard's classes. `id` is the note (or details-feedback) id the actions target.
 */
export function NoteEditor({
  id,
  source,
  response = false,
  actions = false,
  placeholder,
  dismissible = true,
  navFocus = false,
}: {
  id: string;
  source: string;
  /** Answering a feedback request: response semantics, label, and the "No response needed" action. */
  response?: boolean;
  /** Show the explicit submit actions (reader feedback editors). */
  actions?: boolean;
  placeholder?: string;
  dismissible?: boolean;
  /**
   * An explicit edit the person is typing into. A layout crossing redraws the reader, so the field is
   * the redrawn surface's preferred initial focus: `data-nav-focus` when it becomes a pushed phone view
   * (Kerf NavStack) and `autofocus` when it becomes the wide reader dialog (Kerf DialogSurface). Focus
   * then stays in the edit instead of landing on the view heading or the dialog panel, and the edit's
   * blur still saves it (HS2-H9ZB5N).
   */
  navFocus?: boolean;
}) {
  return (
    <div class="note-card__editor">
      <textarea
        class="native-textarea"
        name="note-body"
        data-note-id={id}
        data-note-response={response ? 'true' : undefined}
        data-nav-focus={navFocus ? '' : undefined}
        autofocus={navFocus}
        aria-label={response ? 'Feedback response' : 'Note body'}
        placeholder={placeholder}
      >
        {source}
      </textarea>
      {actions && (
        <Row hAlign="right" vAlign="middle" gap="xs">
          {response && dismissible && (
            <Button
              size="compact"
              emphasis="secondary"
              action={INSPECTOR_AND_EDITOR_ACTIONS.dismissFeedback.value}
              title="Clear this feedback request without replying"
              rootAttributes={{ 'data-note-id': id }}
            >
              No Response Needed
            </Button>
          )}
          <Button
            size="compact"
            emphasis="primary"
            action={INSPECTOR_AND_EDITOR_ACTIONS.saveNoteEdit.value}
            rootAttributes={{ 'data-note-id': id, 'data-note-response': response ? 'true' : undefined }}
          >
            {response ? 'Respond' : 'Submit'}
          </Button>
        </Row>
      )}
    </div>
  );
}
