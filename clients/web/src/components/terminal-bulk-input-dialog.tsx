import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { deviceClass } from '@kerfjs/ui/device-class';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { TextField } from '@kerfjs/ui/text-field';

import { TERMINALS_ACTIONS, TERMINALS_TARGETS } from '../interaction-attrs/terminals';
import type { TerminalBulkInputState } from '../terminal-bulk-input';

export function TerminalBulkInputDialog({ state }: { state?: TerminalBulkInputState }) {
  // Only a pending or closing dialog needs to observe viewport changes (HS2-HT9ESB).
  if (!state) return null;
  const { open, text, title, error } = state;
  const handset = deviceClass().value.handset;
  return (
    <div data-key="terminal-bulk-input-dialog">
      <DialogSurface
        label="Prepare Terminal Text"
        presentation={handset ? 'bottom-sheet' : 'modal'}
        preferredWidth={remify(672)}
        viewportGutter={remify(16)}
        maxHeight="viewport"
        rootAttributes={{
          'data-key': 'terminal-bulk-input-dialog',
          ...TERMINALS_TARGETS.terminalBulkInputDialog.attrs,
          'data-controlled-open': String(open),
        }}
        footer={
          <Row vAlign="middle" gap="xs" flex wrap>
            <Button type="button" emphasis="plain" action={TERMINALS_ACTIONS.discardTerminalBulkInput.value}>
              Discard
            </Button>
            <Spacer flex />
            <Button
              type="button"
              emphasis="secondary"
              action={TERMINALS_ACTIONS.saveTerminalBulkInput.value}
              disabled={!text}
            >
              Save Draft
            </Button>
            <Button
              type="button"
              emphasis="primary"
              tone="brand"
              action={TERMINALS_ACTIONS.sendTerminalBulkInput.value}
              disabled={!text}
            >
              Send Text
            </Button>
          </Row>
        }
      >
        <TextField
          label={title ? `Text for ${title}` : 'Text for terminal'}
          name={TERMINALS_TARGETS.terminalBulkInputField.value}
          value={text}
          error={error}
          multiline
          rows={8}
          autofocus
          autocomplete="off"
          autocapitalize="off"
          autocorrect="off"
          spellcheck={false}
        />
      </DialogSurface>
    </div>
  );
}
