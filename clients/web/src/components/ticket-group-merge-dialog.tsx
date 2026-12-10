import { Button } from '@kerfjs/ui/button';
import { List } from '@kerfjs/ui/list';
import { ListInsetControl } from '@kerfjs/ui/list-inset-control';
import { ListInsetText } from '@kerfjs/ui/list-inset-text';
import { Row } from '@kerfjs/ui/row';
import { Select } from '@kerfjs/ui/select';
import { DialogSurface } from '@kerfjs/ui/surface-scaffold';
import { Text } from '@kerfjs/ui/text';

import { TICKET_GROUP_SETTINGS_ACTIONS } from '../interaction-attrs/ticket-groups';

export interface TicketGroupMergeSource {
  id: string;
  name: string;
  count: number;
}

export interface TicketGroupMergeDialogState {
  /**
   * The groups whose members move, each removed afterwards. Merge into… moves one group; Merge Groups…
   * (HS2-4RBNTY) lists every selected group, and the chosen destination among them stays.
   */
  groups: readonly TicketGroupMergeSource[];
  /** The groups the members can join, by id and display name. */
  destinations: readonly { id: string; name: string; duplicate?: boolean }[];
  /** The chosen destination's id. */
  into: string;
  /** Increments per open so the Select never shows a previous session's choice. */
  session: number;
  busy?: boolean;
  /** A failed merge's message. */
  error?: string;
}

const ticketCount = (count: number) => `${count} ticket${count === 1 ? '' : 's'}`;

/** The groups a merge actually moves: every listed group except the chosen destination. */
export function ticketGroupMergeSources(state: Pick<TicketGroupMergeDialogState, 'groups' | 'into'>) {
  return state.groups.filter((group) => group.id !== state.into);
}

/** What Merge Groups… does with the `others` selected groups that are not the destination (HS2-4RBNTY). */
function mergeSelectionCopy(others: number, moving: number): string {
  const them = others === 1 ? 'the other selected group' : `the other ${others} selected groups`;
  const removal = others === 1 ? 'It will be removed.' : 'They will be removed.';
  return moving > 0
    ? `Move ${ticketCount(moving)} from ${them} into the group you choose. ${removal}`
    : `${them.charAt(0).toUpperCase()}${them.slice(1)} ${others === 1 ? 'has' : 'have'} no tickets. ${removal}`;
}

/**
 * Project Settings › Ticket groups › Merge into… (HS2-GXKX1Q, Design v5): move every ticket of one
 * group into a chosen group, then remove the source group. Merge Groups… (HS2-4RBNTY) merges several
 * selected groups into the one chosen among them. A destination name several groups share also shows
 * its short id, as the settings list does.
 */
export function TicketGroupMergeDialog({ state }: { state?: TicketGroupMergeDialogState }) {
  if (!state) return <></>;
  const [only] = state.groups,
    single = state.groups.length === 1,
    moving = ticketGroupMergeSources(state).reduce((sum, group) => sum + group.count, 0);
  return (
    <div data-key="ticket-group-merge-dialog">
      <DialogSurface
        label={single ? 'Merge group' : 'Merge groups'}
        size="small"
        // The prose sits on the title's text edge and the Select on the control edge (Design v5).
        bodyInset="none"
        rootAttributes={{
          'data-key': 'ticket-group-merge-dialog',
          'data-dialog-component': 'ticket-group-merge-dialog',
          'data-controlled-open': 'true',
        }}
      >
        <form {...TICKET_GROUP_SETTINGS_ACTIONS.submitGroupMerge.attrs} data-group-id={single ? only.id : undefined}>
          <List gap="m">
            <ListInsetText sides="trl">
              {single ? (
                <Text flush>
                  Move {ticketCount(only.count)} from <strong>{only.name}</strong> into another group. The source group
                  will be removed.
                </Text>
              ) : (
                <Text flush>{mergeSelectionCopy(state.groups.length - 1, moving)}</Text>
              )}
            </ListInsetText>
            <ListInsetControl>
              <Select
                rootAttributes={{ 'data-key': `ticket-group-merge-into-${state.session}` }}
                name="ticket-group-merge-into"
                label={single ? 'Destination Group' : 'Merge Into'}
                value={state.into}
                disabled={state.busy}
                choices={state.destinations.map((group) => ({
                  value: group.id,
                  label: group.duplicate ? `${group.name} (${group.id.slice(0, 7)})` : group.name,
                }))}
              />
            </ListInsetControl>
            {Boolean(state.error) && (
              <ListInsetText sides="rl">
                <Text flush tone="danger" role="alert">
                  {state.error}
                </Text>
              </ListInsetText>
            )}
            <ListInsetControl>
              <Row hAlign="right" vAlign="middle" gap="xs" wrap>
                <Button
                  type="button"
                  action={TICKET_GROUP_SETTINGS_ACTIONS.cancelGroupMerge.value}
                  emphasis="secondary"
                  disabled={state.busy}
                >
                  Cancel
                </Button>
                <Button type="submit" tone="brand" disabled={!state.into || state.busy}>
                  Merge Groups
                </Button>
              </Row>
            </ListInsetControl>
          </List>
        </form>
      </DialogSurface>
    </div>
  );
}
