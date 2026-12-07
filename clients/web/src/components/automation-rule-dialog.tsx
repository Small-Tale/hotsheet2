import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';

import type { AiToolDescriptor } from '../api';
import {
  AUTOMATION_TERMINAL_UNAVAILABLE,
  type AutomationCommandChoice,
  MAX_AUTOMATION_INSTRUCTIONS,
  MAX_AUTOMATION_RULE_NAME,
} from '../automation-rules';
import type { AutomationRuleDialogState } from '../features/automation-rules-settings';
import { AUTOMATION_ACTIONS, AUTOMATION_TARGETS } from '../interaction-attrs/automation';

export interface AutomationRuleDialogProps {
  state?: AutomationRuleDialogState;
  /** The project's saved commands a session rule can start. */
  commands?: readonly AutomationCommandChoice[];
  /** The installed AI tools a rule can name instead of the project default. */
  aiTools?: readonly Pick<AiToolDescriptor, 'id' | 'display_name'>[];
  /** A bottom sheet on a narrow viewport, a modal otherwise. */
  compact?: boolean;
}

/**
 * Edit Automation Rule / New Automation Rule (HS2-Q60S9A): Name, When a New Ticket Matches, Then
 * (Triage with AI, or Start an AI Session with a Command), the action's fields, and AI Tool. It
 * writes only on Save Changes (HS2-RE1PS6); a refusal shows here and keeps the fields.
 */
export function AutomationRuleDialog({
  state,
  commands = [],
  aiTools = [],
  compact = false,
}: AutomationRuleDialogProps) {
  if (!state) return <></>;
  const { draft, busy = false, session } = state,
    editing = state.ruleId !== undefined,
    commandChoices = commands.map((command) => ({ value: command.id, label: command.title })),
    missingCommand = draft.commandId && !commands.some((command) => command.id === draft.commandId),
    toolKnown = !draft.aiTool || aiTools.some((tool) => tool.id === draft.aiTool),
    key = (field: string) => ({ 'data-key': `automation-${field}-${String(session)}` });
  return (
    <DialogSurface
      label={editing ? 'Edit Automation Rule' : 'New Automation Rule'}
      size="medium"
      presentation={compact ? 'bottom-sheet' : 'modal'}
      rootAttributes={{
        'data-key': `automation-rule-dialog-${String(session)}`,
        ...AUTOMATION_TARGETS.dialog.attrs,
        'data-controlled-open': 'true',
      }}
    >
      <form {...AUTOMATION_ACTIONS.submitAutomationRule.attrs} noValidate>
        <List gap="m">
          <TextField
            name="automation-name"
            label="Name"
            value={draft.name}
            required
            maxLength={MAX_AUTOMATION_RULE_NAME}
            disabled={busy}
            autofocus
            rootAttributes={key('name')}
          />
          <TextField
            name="automation-when"
            label="When a New Ticket Matches"
            value={draft.when}
            placeholder="tag:ux-review"
            hint="The same search as the ticket list. Leave empty for every new ticket."
            disabled={busy}
            rootAttributes={key('when')}
          />
          <Select
            name="automation-then"
            label="Then"
            value={draft.kind}
            disabled={busy}
            rootAttributes={key('then')}
            choices={[
              { value: 'triage', label: 'Triage with AI' },
              { value: 'session', label: 'Start an AI Session with a Command' },
            ]}
          />
          {draft.kind === 'triage' ? (
            <TextField
              name="automation-instructions"
              label="Instructions"
              multiline
              rows={4}
              value={draft.instructions}
              maxLength={MAX_AUTOMATION_INSTRUCTIONS}
              hint="What the AI should do with each matching ticket, such as setting priority, tags, or Up Next."
              disabled={busy}
              rootAttributes={key('instructions')}
            />
          ) : (
            <>
              <Select
                name="automation-command"
                label="Command"
                value={draft.commandId}
                disabled={busy || commandChoices.length === 0}
                hint={commandChoices.length === 0 ? 'Add a command in Settings › Commands first.' : undefined}
                rootAttributes={key('command')}
                choices={[
                  ...commandChoices,
                  ...(missingCommand ? [{ value: draft.commandId, label: 'Missing command' }] : []),
                ]}
              />
              <Select
                name="automation-session"
                label="Session"
                value={draft.mode}
                disabled={busy}
                hint={draft.mode === 'terminal' ? AUTOMATION_TERMINAL_UNAVAILABLE : undefined}
                rootAttributes={key('session')}
                choices={[
                  { value: 'background', label: 'Background' },
                  {
                    value: 'terminal',
                    label: 'New Terminal',
                    // HS2-DFC0T3: the server cannot open a rule's terminal yet (HS2-NEHY0F).
                    disabled: draft.mode !== 'terminal',
                    disabledReason: AUTOMATION_TERMINAL_UNAVAILABLE,
                  },
                ]}
              />
            </>
          )}
          <Select
            name="automation-ai-tool"
            label="AI Tool"
            value={draft.aiTool}
            disabled={busy}
            rootAttributes={key('ai-tool')}
            choices={[
              { value: '', label: 'Project Default' },
              ...aiTools.map((tool) => ({ value: tool.id, label: tool.display_name })),
              ...(toolKnown ? [] : [{ value: draft.aiTool, label: `${draft.aiTool} (not installed)` }]),
            ]}
          />
          {!!state.error && (
            <Text tone="danger" size="compact" role="alert" flush>
              {state.error}
            </Text>
          )}
          <Row hAlign="right" vAlign="middle" gap="xs" wrap>
            {editing && (
              <Button
                type="button"
                emphasis="secondary"
                tone="danger"
                disabled={busy}
                action={AUTOMATION_ACTIONS.deleteAutomationRuleFromDialog.value}
              >
                Delete Rule…
              </Button>
            )}
            <Spacer flex />
            <Button
              type="button"
              emphasis="secondary"
              disabled={busy}
              action={AUTOMATION_ACTIONS.cancelAutomationRule.value}
            >
              Cancel
            </Button>
            <Button type="submit" tone="brand" disabled={busy} loading={busy}>
              Save Changes
            </Button>
          </Row>
        </List>
      </form>
    </DialogSurface>
  );
}
