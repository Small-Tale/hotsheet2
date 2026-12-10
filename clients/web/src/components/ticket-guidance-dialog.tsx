import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { RotateCcw } from 'lucide';

import type { SettingScope } from '../api';
import type { TicketGuidanceDialogState } from '../features/ticket-guidance-settings';
import { TICKET_GUIDANCE_ACTIONS, TICKET_GUIDANCE_TARGETS } from '../interaction-attrs/ticket-guidance';
import { settingScopeLabel } from '../setting-scopes';
import { MAX_TICKET_GUIDANCE_TAG, MAX_TICKET_GUIDANCE_TEXT } from '../ticket-guidance';

export interface TicketGuidanceDialogProps {
  state?: TicketGuidanceDialogState;
  /** This machine's name for `Only on …` and `All projects on …`. */
  machine?: string;
  /** A bottom sheet on a narrow viewport, a modal otherwise. */
  compact?: boolean;
}

/** What Save To's choice means for who gets the guidance. */
function scopeHint(scope: SettingScope): string {
  switch (scope) {
    case 'shared':
      return 'Committed with the project; teammates get it after they pull.';
    case 'local':
      return 'Kept on this machine for this project; not committed.';
    case 'global':
      return 'Applies to every project on this machine unless a project sets its own.';
    default:
      return scope satisfies never;
  }
}

/**
 * Edit Guidance / Add Tag Guidance (HS2-6HNKGA, Design v1): the Tag (when adding), a multi-line Guidance
 * field, Save To (the three writable scopes, starting at the entry's own scope), and the read-only built-in
 * guidance a category's text replaces. It writes only on Save Guidance / Add Guidance (Design v1 choice A,
 * HS2-RE1PS6); typing only updates the draft, and a duplicate tag keeps Add Guidance disabled.
 */
export function TicketGuidanceDialog({ state, machine, compact = false }: TicketGuidanceDialogProps) {
  if (!state) return <></>;
  const { draft, busy = false, session } = state,
    adding = state.key === undefined,
    name = adding ? 'Tag' : state.label,
    title = adding ? 'Add Tag Guidance' : `Edit ${name ?? ''} Guidance`,
    key = (field: string) => ({ 'data-key': `ticket-guidance-${field}-${String(session)}` }),
    blocked = adding && (!draft.tag.trim() || !draft.text.trim() || state.problem !== undefined);
  return (
    <DialogSurface
      label={title}
      size="medium"
      presentation={compact ? 'bottom-sheet' : 'modal'}
      rootAttributes={{
        'data-key': `ticket-guidance-dialog-${String(session)}`,
        ...TICKET_GUIDANCE_TARGETS.dialog.attrs,
        'data-controlled-open': 'true',
      }}
    >
      <form {...TICKET_GUIDANCE_ACTIONS.submitTicketGuidance.attrs} noValidate>
        <List gap="m">
          {adding && (
            <TextField
              name="ticket-guidance-tag"
              label="Tag"
              value={draft.tag}
              required
              maxLength={MAX_TICKET_GUIDANCE_TAG}
              commitDelay={200}
              disabled={busy}
              autofocus
              autocapitalize="off"
              autocorrect="off"
              spellcheck={false}
              {...(state.problem ? { error: state.problem } : {})}
              rootAttributes={key('tag')}
            />
          )}
          <TextField
            name="ticket-guidance-text"
            label="Guidance"
            multiline
            rows={4}
            maxRows={10}
            value={draft.text}
            maxLength={MAX_TICKET_GUIDANCE_TEXT}
            commitDelay={200}
            placeholder={adding ? 'What an AI tool should do for tickets with this tag' : undefined}
            hint={
              adding
                ? undefined
                : `Added to every ${name ?? ''} ticket an AI tool reads. Leave empty to add no guidance.`
            }
            disabled={busy}
            autofocus={!adding}
            rootAttributes={key('text')}
          />
          <Select
            name="ticket-guidance-scope"
            label="Save To"
            value={draft.scope}
            hint={scopeHint(draft.scope)}
            disabled={busy}
            rootAttributes={key('scope')}
            choices={state.scopes.map((scope) => ({ value: scope, label: settingScopeLabel(scope, machine) }))}
          />
          {state.builtIn !== undefined && (
            <TextField
              name="ticket-guidance-built-in"
              label="Built-In Guidance It Replaces"
              multiline
              rows={3}
              maxRows={6}
              value={state.builtIn}
              readOnly
              rootAttributes={key('built-in')}
            />
          )}
          {!!state.error && (
            <Text tone="danger" size="compact" role="alert" flush>
              {state.error}
            </Text>
          )}
          <Row hAlign="right" vAlign="middle" gap="xs" wrap>
            {state.resetTo !== undefined && (
              <Button
                type="button"
                emphasis="plain"
                disabled={busy}
                icon={<LucideIcon icon={RotateCcw} name="rotate-ccw" />}
                action={TICKET_GUIDANCE_ACTIONS.resetTicketGuidanceFromDialog.value}
              >
                {`Reset to ${state.resetTo}`}
              </Button>
            )}
            <Spacer flex />
            <Button
              type="button"
              emphasis="secondary"
              disabled={busy}
              action={TICKET_GUIDANCE_ACTIONS.cancelTicketGuidance.value}
            >
              Cancel
            </Button>
            <Button type="submit" tone="brand" disabled={busy || blocked} loading={busy}>
              {adding ? 'Add Guidance' : 'Save Guidance'}
            </Button>
          </Row>
        </List>
      </form>
    </DialogSurface>
  );
}
