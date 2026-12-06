import { Badge } from '@kerfjs/ui/badge';
import { ContentItem } from '@kerfjs/ui/content-item';
import { EmptyState } from '@kerfjs/ui/empty-state';
import { Grid } from '@kerfjs/ui/grid';
import { List } from '@kerfjs/ui/list';
import { ListActionRow } from '@kerfjs/ui/list-action-row';
import { ListHeader } from '@kerfjs/ui/list-header';
import { ListItem } from '@kerfjs/ui/list-item';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { PopupMenu, type PopupMenuEntry } from '@kerfjs/ui/popup-menu';
import { ProgressBar } from '@kerfjs/ui/progress-bar';
import { Row } from '@kerfjs/ui/row';
import { Spacer } from '@kerfjs/ui/spacer';
import { StateBanner } from '@kerfjs/ui/state-banner';
import { SunkenPanel } from '@kerfjs/ui/sunken-panel';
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
import { TicketRow, type TicketRowProps } from './ticket-row';

/** The shared ticket cards for a signal section, when the inspected milestone's rows have loaded (HS2-TB9YAR). */
export interface MilestoneInspectorCards {
  rows?: Readonly<Record<string, WireTicketRow>>;
  row: (ticket: WireTicketRow) => TicketRowProps;
}

function signalCard(entry: SignalTicket, cards: MilestoneInspectorCards | undefined) {
  const { ticket, key, codes, detail, tone } = entry,
    wire = cards?.rows?.[key];
  if (wire)
    // The shared ticket card the list, Columns and Workers show; the reasons ride its context line.
    // Up Next and dragging belong to the ticket views, not the inspector.
    return (
      <TicketRow
        {...cards.row(wire)}
        qualifiedId={key}
        presentation="column"
        selected={false}
        upNextEligible={false}
        draggable={false}
        orchestration={{ state: detail, stateTone: tone }}
      />
    );
  // Before the rows load, or for a ticket its source could not read, the signal keeps its identity.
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

function signalSection(title: string, signals: readonly MilestoneSignal[], cards?: MilestoneInspectorCards) {
  const entries = signalTickets(signals);
  if (!entries.length) return undefined;
  const countLabel = `${entries.length} ${title.toLowerCase()}`;
  if (!cards?.rows)
    return (
      <List gap="xs" rootAttributes={{ 'data-key': title }}>
        <ListHeader label={title} count={entries.length} countLabel={countLabel} />
        {entries.map((entry) => signalCard(entry, cards))}
      </List>
    );
  // The shared cards sit on a lowered panel under their header, as a ticket group's members do, so
  // the surface-coloured cards read as cards on the inspector (HS2-TB9YAR).
  // The panel keeps the inspector's 8px side inset, aligned with the framed counts above it.
  return (
    <List controlInsets="rl" rootAttributes={{ 'data-key': title }}>
      <SunkenPanel>
        <ListHeader label={title} count={entries.length} countLabel={countLabel} leadingEdge="summary-row" />
        <List
          gap="xs"
          selectionMode="single"
          ariaLabel={`${title} Tickets`}
          rootAttributes={{ 'data-key': `${title}:cards`, ...MILESTONE_SIGNALS_TARGET.attrs }}
        >
          {entries.map((entry) => signalCard(entry, cards))}
        </List>
      </SunkenPanel>
    </List>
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
        {signalSection('Blocked', blocked, cards)}
        {signalSection('At Risk', atRisk, cards)}
        {signalSection('Needs Answers', clarity, cards)}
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
