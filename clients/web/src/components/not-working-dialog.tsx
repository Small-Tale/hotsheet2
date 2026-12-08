import './native-textarea.css';
import './not-working-dialog.css';

import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { FieldLabel, Text } from '@kerfjs/ui/text';

import { TICKET_SELECTION_ACTIONS, TICKET_SELECTION_TARGETS } from '../interaction-attrs/ticket-selection';
import { type PendingAttachment, PendingAttachmentPicker } from './pending-attachment-picker';

export interface NotWorkingDialogProps {
  slug: string;
  mode?: 'not-working' | 'reopen';
  open?: boolean;
  note: string;
  attachments: readonly PendingAttachment[];
  notesEnabled?: boolean;
  attachmentsEnabled?: boolean;
  submitting?: boolean;
  /** Recovery failure keeps submission blocked until recovery or explicit removal. */
  recoveryBlocked?: boolean;
  error?: string;
}

export function NotWorkingDialog({
  slug,
  mode = 'not-working',
  open,
  note,
  attachments,
  notesEnabled = true,
  attachmentsEnabled = true,
  submitting = false,
  recoveryBlocked = false,
  error = '',
}: NotWorkingDialogProps) {
  const empty = (!notesEnabled || note.trim().length === 0) && attachments.length === 0;
  const reopening = mode === 'reopen',
    title = reopening ? `Reopen Ticket — ${slug}` : `Not Working — ${slug}`,
    prompt = reopening ? 'What needs another attempt?' : 'What’s wrong?',
    submitLabel = reopening ? 'Reopen Ticket' : 'Report Not Working';
  return (
    // Kerf DialogSurface owns the modal panel, title, Close, and Escape (HS2-9HDSJB); the controlled-open
    // pass opens and closes it from `open`. A close request refuses while submitting and otherwise
    // closes the report in the same turn (interactions/ticket-selection.ts).
    <div class="not-working-dialog" data-key="not-working-dialog">
      <DialogSurface
        label={title}
        preferredWidth={remify(512)}
        viewportGutter={remify(16)}
        rootAttributes={{
          'data-key': 'not-working-dialog',
          ...TICKET_SELECTION_TARGETS.notWorkingDialog.attrs,
          'data-controlled-open': String(Boolean(open)),
        }}
      >
        <form {...TICKET_SELECTION_ACTIONS.submitNotWorking.attrs}>
          <List gap="m">
            {notesEnabled ? (
              <div class="not-working-dialog__note">
                <FieldLabel id="not-working-note-label">{prompt}</FieldLabel>
                <textarea
                  class="native-textarea"
                  name="not-working-note"
                  aria-labelledby="not-working-note-label"
                  rows={5}
                  disabled={submitting}
                  placeholder="Describe what failed or what needs another attempt…"
                  autofocus
                >
                  {note}
                </textarea>
              </div>
            ) : (
              <Text flush size="compact" tone="quiet">
                This ticket provider does not support notes. Add an attachment to report the problem.
              </Text>
            )}
            <PendingAttachmentPicker attachments={attachments} enabled={attachmentsEnabled && !submitting} />
            {!attachmentsEnabled && (
              <Text flush size="compact" tone="quiet">
                This ticket provider does not support attachments.
              </Text>
            )}
            <div class="not-working-dialog__error" role="alert">
              {error && (
                <Text flush size="compact" tone="danger">
                  {error}
                </Text>
              )}
            </div>
            <Row hAlign="right" vAlign="middle" gap="xs">
              <Button
                type="button"
                emphasis="plain"
                action={TICKET_SELECTION_ACTIONS.cancelNotWorking.value}
                disabled={submitting}
              >
                Cancel
              </Button>
              <Button type="submit" tone={'danger'} disabled={submitting || empty || recoveryBlocked}>
                {submitting ? 'Submitting…' : submitLabel}
              </Button>
            </Row>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}
