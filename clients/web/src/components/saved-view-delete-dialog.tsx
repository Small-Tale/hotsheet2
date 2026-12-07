import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';

import {
  VIEWS_AND_SAVED_VIEWS_ACTIONS,
  VIEWS_AND_SAVED_VIEWS_TARGETS,
} from '../interaction-attrs/views-and-saved-views';

export function SavedViewDeleteDialog({
  open,
  name,
  busy = false,
  error = '',
}: {
  open: boolean;
  name: string;
  busy?: boolean;
  error?: string;
}) {
  return (
    <div data-key="saved-view-dialog-2">
      <DialogSurface
        label="Delete View?"
        preferredWidth={remify(512)}
        viewportGutter={remify(16)}
        rootAttributes={{
          'data-key': 'saved-view-dialog-2',
          ...VIEWS_AND_SAVED_VIEWS_TARGETS.savedViewDeleteDialog.attrs,
          'data-controlled-open': String(open),
        }}
      >
        <List gap="l">
          <Text tone="quiet">
            Delete <strong>{name}</strong> for everyone using this ticket store? Tickets are not affected.
          </Text>
          {error ? (
            <Text flush tone="danger" role="alert">
              {error}
            </Text>
          ) : undefined}
          <footer>
            <Row hAlign="right" vAlign="middle" gap="xs">
              <Button
                emphasis="plain"
                type="button"
                action={VIEWS_AND_SAVED_VIEWS_ACTIONS.cancelDeleteSavedView.value}
                disabled={busy || undefined}
              >
                Cancel
              </Button>
              <Button
                tone={'danger'}
                type="button"
                action={VIEWS_AND_SAVED_VIEWS_ACTIONS.confirmDeleteSavedView.value}
                disabled={busy || undefined}
              >
                {busy ? 'Deleting…' : 'Delete View'}
              </Button>
            </Row>
          </footer>
        </List>
      </DialogSurface>
    </div>
  );
}
