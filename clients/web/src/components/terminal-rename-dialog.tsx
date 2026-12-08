import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { TextField } from '@kerfjs/ui/text-field';

import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';

export interface TerminalRenameTarget {
  projectId: string;
  terminalId: string;
  /** The terminal's current tab name, which seeds the field. */
  value: string;
  /**
   * Increments on every open (HS2-MEW525). A Web Awesome input keeps its typed live `value` when
   * only its `value` attribute changes, so a new session replaces the field and it always shows
   * the current name of the terminal being renamed, never a previous rename's text.
   */
  session: number;
  /**
   * The terminal's derived default name, present only while a user rename applies to it
   * (HS2-2Q7KTX). It names what Reset to default restores and enables that action.
   */
  defaultName?: string;
}

export function TerminalRenameDialog({ target }: { target?: TerminalRenameTarget }) {
  const open = Boolean(target);
  // Kerf DialogSurface owns the modal panel, title, Close, and Escape (HS2-9HDSJB); the controlled-open
  // pass opens and closes it from `target`, and a close request clears that state in the same turn
  // (terminal-component-interactions.ts).
  return (
    <div data-key="terminal-rename-dialog">
      <DialogSurface
        label="Rename terminal"
        // Web Awesome's default dialog width (31rem), which this dialog had before the move.
        preferredWidth={remify(496)}
        viewportGutter={remify(16)}
        rootAttributes={{
          'data-key': 'terminal-rename-dialog',
          'data-terminal-rename-dialog': '',
          'data-controlled-open': String(open),
        }}
      >
        <form class="terminal-rename" {...TERMINALS_ACTIONS.renameTerminalForm.attrs}>
          <List gap="l">
            <TextField
              rootAttributes={{ 'data-key': `terminal-rename-${target?.session ?? 0}` }}
              name="terminal-name"
              label="Terminal Name"
              value={target?.value ?? ''}
              hint={target?.defaultName ? `Default name: ${target.defaultName}` : undefined}
              required
              autofocus
            />
            <Row vAlign="middle" gap="xs">
              {target?.defaultName ? (
                <Button emphasis="plain" type="button" action={TERMINALS_ACTIONS.resetTerminalRename.value}>
                  Reset to Default
                </Button>
              ) : undefined}
              <Spacer flex />
              <Button emphasis="plain" type="button" action={TERMINALS_ACTIONS.cancelTerminalRename.value}>
                Cancel
              </Button>
              <Button emphasis="primary" type="submit">
                Rename
              </Button>
            </Row>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}
