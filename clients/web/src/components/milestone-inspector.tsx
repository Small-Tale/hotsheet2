import { Badge } from '@kerfjs/ui/badge';
import { ContentItem } from '@kerfjs/ui/content-item';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { Text } from '@kerfjs/ui/text';
import { ToolbarButton, ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { CalendarDays, Ellipsis, Filter, FlagOff, MoveRight, Pencil, RotateCcw, Trash2 } from 'lucide';

import type { MilestoneSignal, MilestoneSummary, TicketRow as WireTicketRow } from '../api';
import { MILESTONE_ACTIONS, MILESTONE_SIGNALS_TARGET } from '../interaction-attrs/milestones';
import {
  milestoneDate,
  milestoneHealth,
  milestoneProgressText,
  milestoneSignals,
  type SignalTicket,
  signalTickets,
} from '../milestone-display';
import { inspectorToggle, type SidebarPanelParts } from './sidebar-panel';
import { TicketBoard } from './ticket-board';
import type { TicketBoardColumnProps } from './ticket-board-column';
import { TicketRow, type TicketRowProps } from './ticket-row';

/** The shared ticket cards for a signal section, when the inspected milestone's rows have loaded (HS2-TB9YAR). */
export interface MilestoneInspectorCards {
  rows?: Readonly<Record<string, WireTicketRow>>;
  row: (ticket: WireTicketRow) => TicketRowProps;
  /**
   * The rows are still loading (HS2-F4GWJY): a signal ticket without a row waits for its card,
   * counted by the column's loading status, rather than painting a plain item the card replaces.
   */
  loading?: boolean;
}

/**
 * The shared ticket card's props for a signal ticket whose row has loaded (HS2-TB9YAR). The reasons
 * ride its context line; Up Next, dragging and groups belong to the ticket views, not the inspector.
 */
function signalCardProps(entry: SignalTicket, cards: MilestoneInspectorCards | undefined): TicketRowProps | undefined {
  const { key, detail, tone } = entry,
    wire = cards?.rows?.[key];
  if (!wire) return undefined;
  return {
    ...cards.row(wire),
    qualifiedId: key,
    group: undefined,
    groupName: undefined,
    selected: false,
    upNextEligible: false,
    draggable: false,
    contextLine: { state: detail, stateTone: tone },
  };
}

function signalCard(entry: SignalTicket, cards: MilestoneInspectorCards | undefined) {
  const { ticket, key, codes, detail } = entry,
    card = signalCardProps(entry, cards);
  if (card)
    // The shared ticket card the list, Columns and Workers show.
    return <TicketRow {...card} presentation="column" />;
  // For a ticket its source could not read, the signal keeps its identity as a plain item at the end
  // of its column (HS2-MSQQVP); while the rows load it waits instead (HS2-F4GWJY).
  return (
    <ListItem
      action={MILESTONE_ACTIONS.openTicket.value}
      label={ticket.title}
      description={detail}
      density="compact"
      multiline
      rootAttributes={{
        'data-key': `${key}:${codes.join(',')}`,
        'data-ticket-qualified-id': key,
        'data-ticket-connection-id': ticket.connection_id,
        'data-ticket-id': ticket.id,
        'data-milestone-ticket-slug': ticket.slug,
        'data-milestone-ticket-title': ticket.title,
      }}
    />
  );
}

/**
 * One signal column (HS2-MSQQVP): the shared ticket cards, then the tickets without a loaded row as
 * plain items; the header counts both. While the rows load, a ticket without a row is pending and
 * the column's loading status counts it (HS2-F4GWJY). Undefined when the category has no signals.
 */
export function signalColumn(
  id: string,
  title: string,
  signals: readonly MilestoneSignal[],
  cards?: MilestoneInspectorCards,
): TicketBoardColumnProps | undefined {
  const entries = signalTickets(signals);
  if (!entries.length) return undefined;
  const tickets = entries.flatMap((entry) => signalCardProps(entry, cards) ?? []),
    unloaded = cards?.loading ? [] : entries.filter((entry) => !cards?.rows?.[entry.key]);
  return {
    id,
    title,
    tickets,
    totalCount: entries.length,
    header: 'heading',
    droppable: false,
    trailing: unloaded.length
      ? {
          count: unloaded.length,
          content: (
            <List gap="xs" rootAttributes={{ 'data-key': `${id}:unloaded` }}>
              {unloaded.map((entry) => signalCard(entry, cards))}
            </List>
          ),
        }
      : undefined,
  };
}

/**
 * The signal columns (HS2-MSQQVP): the grid ticket sidebar's paged column board, one column per
 * category, swiped sideways while the inspector itself scrolls vertically. A lone column fills the
 * width with nothing peeking. The columns sit on the inspector's own surface, with no sunken panel.
 */
function signalBoard(columns: TicketBoardColumnProps[]) {
  if (!columns.length) return undefined;
  return (
    <TicketBoard
      columns={columns}
      label="Milestone Signals"
      layout={columns.length > 1 ? 'paged' : 'grid'}
      inset="none"
      selectionRoot={false}
      rootAttributes={MILESTONE_SIGNALS_TARGET.attrs}
    />
  );
}

function stats({
  not_started,
  started,
  awaiting_ci,
  finished,
  completed,
  verified,
  dropped,
}: MilestoneSummary['rollup']['progress']) {
  const items = [
    { label: 'Not Started', count: not_started },
    { label: 'Started', count: started - awaiting_ci },
    { label: 'Waiting for CI', count: awaiting_ci, hide: awaiting_ci === 0 },
    { label: completed === undefined ? 'Finished' : 'Completed', count: completed ?? finished },
    { label: 'Verified', count: verified, hide: verified === undefined },
    { label: 'Dropped', count: dropped },
  ];
  return (
    <ContentItem frame="framed">
      <Grid columns={3} gap="xs">
        {items
          .filter(({ hide }) => !hide)
          .map(({ label, count }) => (
            <List gap="2xs" rootAttributes={{ 'data-key': label }}>
              <Text size="medium" weight="strong" flush>
                {count}
              </Text>
              <Text size="compact" tone="quiet" flush>
                {label}
              </Text>
            </List>
          ))}
      </Grid>
    </ContentItem>
  );
}

function commands(milestone: MilestoneSummary): PopupMenuEntry[] {
  return [
    milestone.state === 'closed'
      ? {
          label: 'Reopen Milestone',
          action: MILESTONE_ACTIONS.reopen.value,
          icon: <LucideIcon icon={RotateCcw} name="rotate-ccw" />,
        }
      : {
          label: 'Close Milestone…',
          action: MILESTONE_ACTIONS.close.value,
          tone: 'danger',
          icon: <LucideIcon icon={FlagOff} name="flag-off" />,
        },
    ...(milestone.state === 'closed' && milestone.rollup.open_members.length
      ? [
          {
            label: 'Move Open Tickets to…',
            action: MILESTONE_ACTIONS.move.value,
            icon: <LucideIcon icon={MoveRight} name="move-right" />,
          },
        ]
      : []),
    {
      label: 'Delete Milestone…',
      action: MILESTONE_ACTIONS.delete.value,
      tone: 'danger',
      icon: <LucideIcon icon={Trash2} name="trash-2" />,
    },
  ];
}

export function milestoneInspectorPanel(
  milestone?: MilestoneSummary,
  cards?: MilestoneInspectorCards,
): SidebarPanelParts {
  const label = 'Milestone Inspector',
    toolbar = { label: 'Milestone Inspector Toolbar', dividerSides: '' as const },
    toggle = inspectorToggle(label);
  if (!milestone)
    return {
      label,
      toolbar,
      toggle,
      content: (
        <List fill hAlign="center" vAlign="middle">
          <EmptyState title="Select a Milestone to See Its Details" />
        </List>
      ),
      pane: {},
    };
  const { id, title, due_on, state, rollup } = milestone,
    { progress } = rollup,
    { blocked, atRisk, clarity } = milestoneSignals(milestone),
    health = milestoneHealth(milestone),
    editable = state === 'open' || state === 'closed';
  return {
    label,
    toggle,
    toolbar: {
      ...toolbar,
      leading: (
        <ToolbarControlGroup label="Milestone Actions">
          <ToolbarButton
            action={MILESTONE_ACTIONS.showTickets.value}
            ariaLabel="Show Tickets"
            icon={<LucideIcon icon={Filter} name="filter" />}
            rootAttributes={{ 'data-milestone-command-id': id }}
          />
          {editable && (
            <ToolbarButton
              action={MILESTONE_ACTIONS.edit.value}
              ariaLabel="Edit Milestone…"
              icon={<LucideIcon icon={Pencil} name="pencil" />}
              rootAttributes={{ 'data-milestone-command-id': id }}
            />
          )}
          {editable && (
            <PopupMenu
              label="More Milestone Actions"
              caret={false}
              icon={<LucideIcon icon={Ellipsis} name="ellipsis" />}
              rootAttributes={{ 'data-milestone-command-id': id }}
              items={commands(milestone)}
            />
          )}
        </ToolbarControlGroup>
      ),
    },
    content: (
      <List gap="m" controlInsets="tb">
        <List gap="2xs" textInsets="rl">
          <Text variant="h2" size="xlarge" weight="strong" wrap="anywhere" flush>
            {title}
          </Text>
          {Boolean(milestone.description) && (
            <Text tone="quiet" flush>
              {milestone.description}
            </Text>
          )}
          {Boolean(milestone.integration_branch) && (
            <Text size="compact" tone="quiet" wrap="anywhere" flush>
              Integration branch: {milestone.integration_branch}
            </Text>
          )}
        </List>
        {editable && (
          <ListActionRow
            label={due_on ? `Due ${milestoneDate(due_on)}` : 'Set Due Date…'}
            icon={<LucideIcon icon={CalendarDays} name="calendar-days" />}
            action={MILESTONE_ACTIONS.editDue.value}
            trailingAction={MILESTONE_ACTIONS.editDue.value}
            trailingActionLabel="Edit Due Date…"
            trailingActionIcon={<LucideIcon icon={Pencil} name="pencil" />}
            rootAttributes={{ 'data-milestone-command-id': id }}
          />
        )}
        {milestone.conflict && (
          <StateBanner
            title="Milestone File Is Conflicted"
            copyLayout="stacked"
            detail={milestone.conflict.detail}
            tone="warning"
          />
        )}
        {state === 'unknown' && (
          <StateBanner title="Milestone Is Missing from This Project’s Registry" tone="warning" />
        )}
        {progress.unavailable.length > 0 && <StateBanner title="Some Ticket Sources Are Unavailable" tone="warning" />}
        {stats(progress)}
        {signalBoard(
          [
            signalColumn('signal-blocked', 'Blocked', blocked, cards),
            signalColumn('signal-at-risk', 'At Risk', atRisk, cards),
            signalColumn('signal-needs-answers', 'Needs Answers', clarity, cards),
          ].filter((column) => column !== undefined),
        )}
      </List>
    ),
    footer: (
      <List controlInsets="trl" gap="none">
        <Row controlInsets="rl" gap="xs" vAlign="middle" wrap>
          <Badge tone={health.badge} shape="pill">
            {health.label}
          </Badge>
          <Spacer flex />
          <Text variant="span" size="compact" tone="quiet">
            {milestoneProgressText(progress)}
          </Text>
        </Row>
        <ProgressBar
          ariaLabel={`${title} progress`}
          value={progress.finished}
          max={Math.max(progress.members, 1)}
          valueText={milestoneProgressText(progress)}
          size="compact"
          tone={health.progress}
        />
      </List>
    ),
    pane: {},
  };
}
