import './ticket-board-column.css';

import { Badge } from '@kerfjs/ui/badge';
import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';
import type { SafeHtml } from 'kerfjs/jsx-runtime';

import { boardColumnStatus } from '../board-pagination';
import { TICKET_SELECTION_ACTIONS } from '../interaction-attrs/ticket-selection';
import { columnTicketDropKey } from '../ticket-drop-target';
import { selectedTicketGroupCount, ticketGroupSegments } from '../ticket-groups';
import { eachKeyPart, internSegmentRows, segmentEachKey, ticketRowItemKey } from '../ticket-row-items';
import { JobsList, type JobsListProps } from './jobs-list';
import { TicketGroup } from './ticket-group';
import { TicketPageMore } from './ticket-page-more';
import { type TicketRowProps, ticketRows } from './ticket-row';

export interface TicketBoardColumnProps {
  jobs?: JobsListProps;
  id: string;
  title: string;
  tickets: TicketRowProps[];
  totalCount?: number;
  countPartial?: boolean;
  selectionRoot?: boolean;
  continuation?: { loading: boolean };
  /** Keys of the groups collapsed in this view; a collapsed group collapses in every column. */
  collapsedGroups?: readonly string[];
  /** Key of the group in this column that a dragged ticket is over (HS2-PRXD39). */
  dropGroup?: string;
  /** Whether a dragged ticket is over this column itself (HS2-G8EK08), rather than over one of its groups. */
  dropTarget?: boolean;
  /**
   * Whether a dropped ticket takes this column's status. Milestone lanes (HS2-HC6CVE) are not status
   * columns, so they set false and accept no ticket drop.
   */
  droppable?: boolean;
  /**
   * `select` (default): the header is the "Select all" button. `heading`: the title and count only,
   * for a surface with no ticket selection to extend, such as the milestone inspector (HS2-MSQQVP).
   */
  header?: 'select' | 'heading';
  /**
   * Plain items after the column's cards, outside its listbox: the milestone inspector's signal
   * tickets whose rows could not be read (HS2-MSQQVP). `count` is how many of `totalCount` they are,
   * so they never read as tickets still loading.
   */
  trailing?: { count: number; content: SafeHtml };
  /**
   * HS2-49RW6Q: a key unique among the collections one mount renders (the workspace board, the
   * terminal rail's board). With it the column's cards render through keyed `each()` lists and an app
   * render that changed no ticket leaves them untouched; without it they render as plain mapped markup.
   */
  listKey?: string;
  /**
   * HS2-Z5Y2DS: every status the column holds when that is more than its drop status (the merged
   * Completed column holds completed and verified); a drop never moves such a ticket out of it.
   */
  memberStatuses?: readonly string[];
}

export function TicketBoardColumn({
  jobs,
  id,
  title,
  tickets,
  totalCount = tickets.length,
  countPartial = false,
  selectionRoot = true,
  continuation,
  collapsedGroups = [],
  dropGroup,
  dropTarget = false,
  droppable = true,
  header = 'select',
  trailing,
  listKey,
  memberStatuses,
}: TicketBoardColumnProps) {
  const segments = ticketGroupSegments(tickets),
    collectionKey = listKey === undefined ? undefined : `${listKey}:column:${id}`;
  // The final props of every card, so an interned card (HS2-49RW6Q) keeps its object only while
  // nothing it renders, including its group's selection presentation, has changed.
  const segmentRows = internSegmentRows(
    collectionKey,
    segments.map((segment) => {
      const selectionPresentation =
        segment.kind === 'group' && selectedTicketGroupCount(segment.items) === segment.items.length
          ? ('group' as const)
          : undefined;
      return segment.items.map((ticket): TicketRowProps => ({
        ...ticket,
        presentation: 'column',
        selectionPresentation,
      }));
    }),
  );
  const eachKey = (part: string) => segmentEachKey(collectionKey, part);
  const dropStatus = id === 'not-started' ? 'not_started' : id,
    heading = (
      <>
        <span class="ticket-board-column__title">{title}</span>
        <span class="ticket-board-column__count" title={countPartial ? `At least ${totalCount} tickets` : undefined}>
          <Badge size="compact" label={`${countPartial ? 'At least ' : ''}${totalCount} tickets`}>
            {totalCount}
          </Badge>
        </span>
      </>
    );
  return (
    <section
      class="ticket-board-column"
      data-key={`ticket-column:${id}`}
      data-component="ticket-board-column"
      data-column-id={id}
      data-ticket-drop-status={droppable ? dropStatus : undefined}
      data-ticket-column-statuses={droppable && memberStatuses ? memberStatuses.join(' ') : undefined}
      data-ticket-drop-key={droppable ? columnTicketDropKey(id) : undefined}
      data-dragging-ticket={dropTarget ? 'true' : undefined}
      aria-label={`${title} Column`}
    >
      <header>
        <h2 id={`ticket-column-${id}`}>
          {header === 'heading' ? (
            <span class="ticket-board-column__header" data-header="heading">
              {heading}
            </span>
          ) : (
            <button
              type="button"
              class="ticket-board-column__header"
              {...TICKET_SELECTION_ACTIONS.selectTicketColumn.attrs}
              aria-label={`Select all ${title} tickets`}
            >
              {heading}
            </button>
          )}
        </h2>
      </header>
      <div
        class="ticket-board-column__tickets"
        data-key={`ticket-column-scroll:${id}`}
        data-ticket-scroll-owner={`column:${id}`}
        data-ticket-selection-root={selectionRoot ? 'true' : undefined}
      >
        {jobs && <JobsList {...jobs} presentation="card" />}
        <div role="listbox" aria-label={`${title} tickets`} aria-multiselectable="true">
          <List gap="xs" rootAttributes={{ role: 'none' }}>
            {/* Each column gathers only its own members of a group, where the group's first ticket in
            this column sorts, so one group can appear in several columns (HS2-HV8S4Y). */}
            {segments.map((segment, segmentIndex) => {
              if (segment.kind === 'ungrouped') {
                const [first] = segment.items;
                return first
                  ? ticketRows(
                      segmentRows[segmentIndex] ?? [],
                      eachKey(`segment/${eachKeyPart(ticketRowItemKey(first))}`),
                    )
                  : null;
              }
              const selectedCount = selectedTicketGroupCount(segment.items);
              return (
                <TicketGroup
                  group={segment.group}
                  name={segment.name}
                  count={segment.items.length}
                  selectedCount={selectedCount}
                  scope={id}
                  presentation="column"
                  collapsed={collapsedGroups.includes(segment.key)}
                  dropTarget={dropGroup === segment.key}
                  memberKeys={segment.items.map((ticket) => ticket.qualifiedId ?? ticket.slug)}
                  draggable={boardColumnStatus(id) !== undefined}
                >
                  {ticketRows(segmentRows[segmentIndex] ?? [], eachKey(`group/${eachKeyPart(segment.key)}`))}
                </TicketGroup>
              );
            })}
            {continuation ? (
              <TicketPageMore loading={continuation.loading} />
            ) : (
              totalCount > tickets.length + (trailing?.count ?? 0) && (
                <Row hAlign="center" controlInsets="tb">
                  <Text variant="p" tone="quiet" size="compact" role="status" data-ticket-progressive-loading="true">
                    {tickets.length} of {countPartial ? 'at least ' : ''}
                    {totalCount} loaded
                  </Text>
                </Row>
              )
            )}
          </List>
        </div>
        {trailing?.content}
      </div>
    </section>
  );
}
