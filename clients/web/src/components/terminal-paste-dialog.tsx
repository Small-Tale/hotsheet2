import './terminal-clipboard-dialogs.css';

import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { ClipboardPaste } from 'lucide';

import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';
import { SHEET_WIDTH, type TerminalClipboardTarget } from './terminal-clipboard-sheet';

/** Paste fallback sheet state, opened when the system clipboard cannot be read (HS2-FRB545). */
export interface TerminalPasteState extends TerminalClipboardTarget {
  open: boolean;
  reason: 'unavailable' | 'denied';
}

/**
 * Phone terminal Paste fallback (HS2-FRB545): when the clipboard cannot be read, the user pastes into a
 * native field with the platform's own Paste callout and sends it to the terminal.
 */
export function TerminalPasteDialog({ state }: { state?: TerminalPasteState }) {
  const open = Boolean(state?.open);
  return (
    <div data-key="terminal-clipboard-dialogs-2">
      <DialogSurface
        label="Paste into terminal"
        preferredWidth={SHEET_WIDTH}
        viewportGutter={remify(16)}
        className="terminal-clipboard-dialog"
        rootAttributes={{
          'data-key': 'terminal-clipboard-dialogs-2',
          ...TERMINALS_TARGETS.terminalPasteDialog.attrs,
          'data-controlled-open': String(open),
        }}
      >
        <form {...TERMINALS_ACTIONS.submitTerminalPaste.attrs}>
          <List gap="m">
            <Text tone="quiet" size="compact">
              {state?.reason === 'unavailable'
                ? 'This browser does not let Hot Sheet read the clipboard.'
                : 'Clipboard access was not allowed.'}{' '}
              Touch and hold in the box, choose Paste, then send it to {state?.title ?? 'the terminal'}.
            </Text>
            <textarea
              class="terminal-clipboard-dialog__text"
              data-key={`terminal-paste-text:${state?.generation ?? 0}`}
              name="terminal-paste-text"
              aria-label="Text to paste"
              wrap="off"
              spellcheck="false"
              autoCapitalize="off"
              autocomplete="off"
              autocorrect="off"
            />
            <Row hAlign="right" vAlign="middle" gap="xs">
              <Button emphasis="plain" type="button" action={TERMINALS_ACTIONS.cancelTerminalPaste.value}>
                Cancel
              </Button>
              <Button
                emphasis="primary"
                type="submit"
                icon={<LucideIcon icon={ClipboardPaste} name="clipboard-paste" />}
              >
                Paste
              </Button>
            </Row>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}
