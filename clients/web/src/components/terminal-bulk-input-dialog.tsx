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
  const text = state?.text ?? '';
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
          'data-controlled-open': String(Boolean(state?.open)),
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
          label={state?.title ? `Text for ${state.title}` : 'Text for terminal'}
          name={TERMINALS_TARGETS.terminalBulkInputField.value}
          value={text}
          error={state?.error}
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
