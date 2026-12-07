import { Button } from '@kerfjs/ui/button';
import { remify } from '@kerfjs/ui/css-values';
import { Form } from '@kerfjs/ui/form';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { TextField } from '@kerfjs/ui/text-field';

import { TERMINALS_ACTIONS } from '../interaction-attrs/terminals';

export interface TerminalVisibilityNamePrompt {
  mode: 'add' | 'rename';
  groupId?: string;
  value: string;
}

export function TerminalVisibilityNameDialog({ prompt }: { prompt?: TerminalVisibilityNamePrompt }) {
  const adding = prompt?.mode === 'add';
  return (
    <div data-key="terminal-visibility-dialog">
      <DialogSurface
        label={adding ? 'Add Visibility Group' : 'Rename Visibility Group'}
        preferredWidth={remify(448)}
        viewportGutter={remify(16)}
        rootAttributes={{
          'data-key': 'terminal-visibility-dialog',
          'data-terminal-visibility-name-dialog': '',
          'data-controlled-open': String(Boolean(prompt)),
        }}
      >
        {/* Kerf Form (KUI-L303, HS2-FY0D9M): wireForms stops navigation; the submit delegate reads the name. */}
        <Form action={TERMINALS_ACTIONS.submitTerminalVisibilityName.value}>
          <List gap="l">
            <TextField
              name="terminal-visibility-group-name"
              label="Group Name"
              value={prompt?.value ?? ''}
              required
              autofocus
            />
            <Row hAlign="right" vAlign="middle" gap="xs">
              <Button emphasis="plain" type="button" action={TERMINALS_ACTIONS.cancelTerminalVisibilityName.value}>
                Cancel
              </Button>
              <Button emphasis="primary" type="submit">
                {adding ? 'Add' : 'Rename'}
              </Button>
            </Row>
          </List>
        </Form>
      </DialogSurface>
    </div>
  );
}
