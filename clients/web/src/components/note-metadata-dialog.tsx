import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';

import { INSPECTOR_AND_EDITOR_ACTIONS, INSPECTOR_AND_EDITOR_TARGETS } from '../interaction-attrs/inspector-and-editor';
import type { NoteKind } from './note-card';

export type NoteMetadataMode = 'kind' | 'summary' | 'confidence' | 'response';
/** Sentinel choice that removes an existing response link (HS2-J4G9GB). */
export const NO_RESPONSE_LINK = 'none';
export interface NoteMetadataDialogState {
  noteId: string;
  ticketId: string;
  projectId: string;
  frameId?: string;
  token: string;
  mode: NoteMetadataMode;
  kind: NoteKind;
  summary?: string;
  confidence?: number;
  hasResponses: boolean;
  /** Current response link and the earlier requests this note may answer (HS2-J4G9GB). */
  responseTo?: string;
  responseTargets?: ReadonlyArray<{ value: string; label: string }>;
  /** The picker's current, unsaved choice. */
  responseChoice?: string;
  /** The Change Type picker's current, unsaved choice (HS2-6T8C1D). */
  kindChoice?: NoteKind;
  /** Raw summary or confidence input until the user saves or dismisses. */
  textDraft?: string;
  submitting?: boolean;
  error?: string;
}

const kinds = [
  { value: 'regular', label: 'Note' },
  { value: 'activity', label: 'Activity' },
  { value: 'status', label: 'Status Update' },
  { value: 'feedback_needed', label: 'Feedback Needed' },
];

export function NoteMetadataDialog({
  state,
  activeReaderId,
}: {
  state?: NoteMetadataDialogState;
  activeReaderId?: string;
}) {
  if (!state) return <></>;
  // HS2-XDEJ8N: the controlled draft follows the presentation when a native
  // reader re-enters the top layer from the phone stack.
  const presentationKey = activeReaderId ? `note-metadata-dialog-${activeReaderId}` : 'note-metadata-dialog';
  const title =
    state.mode === 'kind'
      ? 'Change note type'
      : state.mode === 'summary'
        ? 'Edit timeline summary'
        : state.mode === 'response'
          ? 'Link as feedback response'
          : 'Correct confidence';
  return (
    <div data-component="note-metadata-dialog">
      <DialogSurface
        label={title}
        preferredWidth={remify(480)}
        viewportGutter={remify(16)}
        rootAttributes={{
          ...INSPECTOR_AND_EDITOR_TARGETS.noteMetadataDialog.attrs,
          'data-key': presentationKey,
          'data-controlled-open': 'true',
        }}
      >
        <form {...INSPECTOR_AND_EDITOR_ACTIONS.saveNoteMetadata.attrs}>
          <List gap="m">
            {state.mode === 'kind' && (
              <>
                <Select name="note-metadata-kind" label="Type" value={state.kindChoice ?? state.kind} choices={kinds} />
                {state.kind === 'feedback_needed' && !state.hasResponses && (
                  <Text size="compact" tone="danger">
                    Changing this type closes the unanswered feedback request. Save to confirm.
                  </Text>
                )}
              </>
            )}
            {state.mode === 'summary' && (
              <>
                <TextField
                  name="note-metadata-summary"
                  label="Timeline Summary"
                  value={state.textDraft ?? state.summary ?? ''}
                  maxLength={120}
                  autofocus
                />
                <Text size="compact" tone="quiet">
                  Leave this blank to clear the summary.
                </Text>
              </>
            )}
            {state.mode === 'response' && (
              <>
                <Select
                  name="note-metadata-response"
                  label="Feedback Request"
                  value={state.responseChoice ?? state.responseTo ?? NO_RESPONSE_LINK}
                  choices={[{ value: NO_RESPONSE_LINK, label: 'Not a Response' }, ...(state.responseTargets ?? [])]}
                />
                <Text size="compact" tone="quiet">
                  This note answers the selected request. No new note is added.
                </Text>
              </>
            )}
            {state.mode === 'confidence' && (
              <>
                <TextField
                  name="note-metadata-confidence"
                  label="Confidence"
                  type="number"
                  min={0}
                  max={100}
                  step={1}
                  value={state.textDraft ?? (state.confidence === undefined ? '' : String(state.confidence))}
                  autofocus
                />
                <Text size="compact" tone="quiet">
                  Enter 0–100, or leave blank to clear the score.
                </Text>
              </>
            )}
            {state.error ? (
              <Text tone="danger" role="alert">
                {state.error}
              </Text>
            ) : null}
            <Row vAlign="middle" gap="xs">
              <Button
                type="button"
                emphasis="secondary"
                action={INSPECTOR_AND_EDITOR_ACTIONS.cancelNoteMetadata.value}
                disabled={state.submitting}
              >
                Cancel
              </Button>
              <Spacer flex />
              <Button type="submit" tone="brand" disabled={state.submitting}>
                {state.submitting
                  ? 'Saving…'
                  : state.kind === 'feedback_needed' && state.mode === 'kind'
                    ? 'Confirm type change'
                    : 'Save'}
              </Button>
            </Row>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}
