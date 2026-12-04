import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { Spacer } from '@kerfjs/ui/spacer';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';
import { TextField } from '@kerfjs/ui/text-field';
import { X } from 'lucide';

import type { MilestoneSummary } from '../api';
import type { MilestoneDialogKind, MilestoneDialogState } from '../features/milestone-workspace';
import { MILESTONE_ACTIONS, MILESTONE_DIALOG_TARGET } from '../interaction-attrs/milestones';

const titles: Record<MilestoneDialogKind, string> = {
  new: 'New Milestone',
  edit: 'Edit Milestone',
  due: 'Edit Due Date',
  close: 'Close Milestone',
  move: 'Move Open Tickets',
  delete: 'Delete Milestone',
};

const submitLabels: Record<MilestoneDialogKind, string> = {
  new: 'Create Milestone',
  edit: 'Save Changes',
  due: 'Save Due Date',
  close: 'Close Milestone',
  move: 'Move Tickets',
  delete: 'Delete Milestone',
};

export function MilestoneDialog({
  state,
  milestones,
  compact = false,
}: {
  state?: MilestoneDialogState;
  milestones: readonly MilestoneSummary[];
  compact?: boolean;
}) {
  if (!state) return <></>;
  const { kind, milestone, busy } = state,
    editor = kind === 'new' || kind === 'edit',
    closing = kind === 'close',
    moving = kind === 'move',
    deleting = kind === 'delete',
    openMembers = milestone?.rollup.open_members ?? [],
    destinations = milestones
      .filter((entry) => entry.id !== milestone?.id && entry.state === 'open')
      .map((entry) => ({ value: entry.id, label: entry.duplicate ? `${entry.title} (${entry.id})` : entry.title }));
  return (
    <DialogSurface
      label={titles[kind]}
      size="medium"
      presentation={compact ? 'bottom-sheet' : 'modal'}
      alert={deleting}
      describedBy={deleting ? 'milestone-delete-description' : undefined}
      rootAttributes={{
        'data-key': `milestone-dialog-${state.session}`,
        ...MILESTONE_DIALOG_TARGET.attrs,
        'data-controlled-open': 'true',
      }}
    >
      <form data-action={MILESTONE_ACTIONS.submit.value}>
        <List gap="m">
          {editor && (
            <TextField name="title" label="Title" value={milestone?.title ?? ''} required disabled={busy} autofocus />
          )}
          {(editor || kind === 'due') && (
            <Row gap="xs" vAlign="bottom">
              <List flex>
                <TextField
                  name="due_on"
                  label="Due Date"
                  type="date"
                  rootAttributes={{ 'data-key': `milestone-due-${state.dueReset ?? 0}` }}
                  value={state.dueReset ? '' : (milestone?.due_on ?? '')}
                  disabled={busy}
                  autofocus={!editor}
                />
              </List>
              <Button
                type="button"
                action={MILESTONE_ACTIONS.clearDue.value}
                emphasis="secondary"
                ariaLabel="Clear Due Date"
                icon={<LucideIcon icon={X} name="x" />}
                disabled={busy}
              />
            </Row>
          )}
          {editor && (
            <TextField
              name="description"
              label="Description (Optional)"
              value={milestone?.description ?? ''}
              multiline
              rows={3}
              disabled={busy}
            />
          )}
          {editor && (
            <TextField
              name="integration_branch"
              label="Integration Branch (Optional)"
              value={milestone?.integration_branch ?? ''}
              disabled={busy}
            />
          )}
          {closing && (
            <>
              <Text flush>
                Close <strong>{milestone?.title}</strong>? Completed releases and work you no longer plan both stay in
                Closed Milestones.
              </Text>
              <Select
                label="Close Reason"
                name="reason"
                value="completed"
                choices={[
                  { value: 'completed', label: 'Completed' },
                  { value: 'not_planned', label: 'Not Planned' },
                ]}
                disabled={busy}
              />
            </>
          )}
          {(closing || moving) && openMembers.length > 0 && (
            <>
              <Text flush>
                {openMembers.length === 1
                  ? 'One ticket is still open.'
                  : `${openMembers.length} tickets are still open.`}
              </Text>
              <ul>
                {openMembers.map((member) => (
                  <li data-key={`${member.connection_id}:${member.id}`}>{member.title}</li>
                ))}
              </ul>
            </>
          )}
          {moving &&
            (destinations.length ? (
              <Select
                name="to"
                label="Destination Milestone"
                choices={destinations}
                value={destinations[0].value}
                disabled={busy}
              />
            ) : (
              <Text flush tone="quiet">
                Create or reopen another milestone to move these tickets.
              </Text>
            ))}
          {deleting && (
            <Text id="milestone-delete-description" flush>
              Delete <strong>{milestone?.title}</strong>? Its tickets keep their status and lose their milestone
              assignment.
            </Text>
          )}
          {Boolean(state.error) && (
            <StateBanner title="Milestone Change Failed" copyLayout="stacked" detail={state.error} tone="danger" />
          )}
          <Row hAlign="right" vAlign="middle" gap="xs" wrap>
            {kind === 'edit' && milestone?.state === 'open' && (
              <>
                <Button
                  type="button"
                  action={MILESTONE_ACTIONS.close.value}
                  emphasis="secondary"
                  tone="danger"
                  disabled={busy}
                  rootAttributes={{ 'data-milestone-command-id': milestone.id }}
                >
                  Close Milestone…
                </Button>
                <Spacer flex />
              </>
            )}
            <Button type="button" action={MILESTONE_ACTIONS.cancel.value} emphasis="secondary" disabled={busy}>
              {moving ? 'Keep Tickets Here' : 'Cancel'}
            </Button>
            <Button
              type="submit"
              tone={closing || deleting ? 'danger' : 'brand'}
              disabled={busy || (moving && !destinations.length)}
            >
              {submitLabels[kind]}
            </Button>
          </Row>
        </List>
      </form>
    </DialogSurface>
  );
}
