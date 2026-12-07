import './terminal-clipboard-dialogs.css';

import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { Copy } from 'lucide';

import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';
import { SHEET_WIDTH, type TerminalClipboardTarget } from './terminal-clipboard-sheet';

/** Copy sheet state (HS2-FRB545). `open` drops on close while the snapshot stays for the hide animation. */
export interface TerminalCopyState extends TerminalClipboardTarget {
  open: boolean;
  text: string;
}

/**
 * Phone terminal Copy sheet (HS2-FRB545): the terminal buffer as native, long-press-selectable text.
 * Copy takes the selection when one exists and otherwise the whole snapshot.
 */
export function TerminalCopyDialog({ state }: { state?: TerminalCopyState }) {
  const open = Boolean(state?.open);
  return (
    <div data-key="terminal-clipboard-dialogs">
      <DialogSurface
        label="Copy Terminal Text"
        preferredWidth={SHEET_WIDTH}
        viewportGutter={remify(16)}
        className="terminal-clipboard-dialog"
        rootAttributes={{
          'data-key': 'terminal-clipboard-dialogs',
          ...TERMINALS_TARGETS.terminalCopyDialog.attrs,
          'data-controlled-open': String(open),
        }}
      >
        <List gap="m">
          <Text tone="quiet" size="compact">
            Touch and hold to select part of {state?.title ?? 'the terminal'}. Copy takes the selection, or all the text
            when nothing is selected.
          </Text>
          <textarea
            class="terminal-clipboard-dialog__text"
            data-key={`terminal-copy-text:${state?.generation ?? 0}`}
            name="terminal-copy-text"
            aria-label="Terminal text"
            readOnly
            wrap="off"
            spellcheck="false"
            autoCapitalize="off"
            autocomplete="off"
          >
            {state?.text ?? ''}
          </textarea>
          <Row hAlign="right" vAlign="middle" gap="xs">
            <Button emphasis="plain" type="button" action={TERMINALS_ACTIONS.closeTerminalCopy.value}>
              Done
            </Button>
            <Button
              emphasis="primary"
              type="button"
              action={TERMINALS_ACTIONS.confirmTerminalCopy.value}
              icon={<LucideIcon icon={Copy} name="copy" />}
            >
              Copy
            </Button>
          </Row>
        </List>
      </DialogSurface>
    </div>
  );
}
