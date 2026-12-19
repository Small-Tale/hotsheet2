import './ticket-list.css';

import { List } from '@kerfjs/ui/list';
import { Row } from '@kerfjs/ui/row';
import { Text } from '@kerfjs/ui/text';

import type { CorruptTicket } from '../api';
import { TICKET_GROUP_TARGETS } from '../interaction-attrs/ticket-groups';
import { VIEWS_AND_SAVED_VIEWS_TARGETS } from '../interaction-attrs/views-and-saved-views';
import { selectedTicketGroupCount, ticketGroupSegments } from '../ticket-groups';
import { eachKeyPart, internSegmentRows, segmentEachKey, ticketRowItemKey } from '../ticket-row-items';
import { corruptTicketKey, type CorruptTicketRecoveryState, CorruptTicketRow } from './corrupt-ticket-row';
import { JobsList, type JobsListProps } from './jobs-list';
import { TicketEmptyState, type TicketEmptyStateProps } from './ticket-empty-state';
import { TicketGroup } from './ticket-group';
import { type TicketRowListEdge, type TicketRowProps, ticketRows } from './ticket-row';

/** The rounded-corner edge of the item at `index` in a section of `count` rows. */
export function listEdge(index: number, count: number): TicketRowListEdge | undefined {
  if (count === 1) return 'only';
  if (index === 0) return 'start';
  return index === count - 1 ? 'end' : undefined;
}

export interface TicketListProps {
  jobs?: JobsListProps;
  tickets: TicketRowProps[];
  totalCount?: number;
  corruptTickets?: CorruptTicket[];
  corruptRecovery?: Record<string, CorruptTicketRecoveryState>;
  selectedCorruptKey?: string;
  label?: string;
  emptyState?: TicketEmptyStateProps;
  /** Keys of the groups collapsed in this view (HS2-WZ3JGZ). */
  collapsedGroups?: readonly string[];
  /** Key of the group a dragged ticket is over (HS2-PRXD39). */
  dropGroup?: string;
  /**
   * HS2-49RW6Q: a key unique among the collections one mount renders (the workspace list, the
   * terminal rail's list). With it the rows render through keyed `each()` lists and an app render
   * that changed no ticket leaves them untouched; without it they render as plain mapped markup.
   */
  listKey?: string;
}

export function TicketList({
  jobs,
  tickets,
  totalCount = tickets.length,
  corruptTickets = [],
  corruptRecovery = {},
  selectedCorruptKey,
  label = 'Tickets',
  emptyState,
  collapsedGroups = [],
  dropGroup,
  listKey,
}: TicketListProps) {
  const empty = tickets.length === 0 && corruptTickets.length === 0;
  // A list with groups splits into segments: each run of ungrouped tickets is its own rounded
  // card, and each group sits directly on the workspace with its own card of members, so no list
  // surface shows behind a group's rounded corners (HS2-WZ3JGZ).
  const segments = ticketGroupSegments(tickets),
    grouped = segments.some((segment) => segment.kind === 'group');
  // The final props of every row, so an interned row (HS2-49RW6Q) keeps its object only while
  // nothing it renders, including its list edge and group selection, has changed.
  const segmentRows = internSegmentRows(
    listKey,
    segments.map((segment) => {
      const selectionPresentation =
        segment.kind === 'group' && selectedTicketGroupCount(segment.items) === segment.items.length
          ? ('group' as const)
          : undefined;
      return segment.items.map((ticket, index): TicketRowProps => ({
        ...ticket,
        presentation: 'list',
        listEdge: listEdge(index, segment.items.length),
        selectionPresentation,
      }));
    }),
  );
  const eachKey = (part: string) => segmentEachKey(listKey, part);
  const loadingMore = totalCount > tickets.length;
  const loadingRow = (
    <Row hAlign="center" controlInsets="tb">
      <Text variant="p" tone="quiet" size="compact" role="status" data-ticket-progressive-loading="true">
        Loading more tickets…
      </Text>
    </Row>
  );
  return (
    <section
      class="ticket-list"
      data-key="ticket-list"
      data-component="ticket-list"
      data-empty={empty ? 'true' : undefined}
      data-grouped={grouped ? 'true' : undefined}
      data-rendered-count={tickets.length}
      data-total-count={totalCount}
    >
      {jobs && <JobsList {...jobs} />}
      {corruptTickets.length > 0 && (
        <div class="ticket-list__diagnostics" aria-label="Unreadable tickets">
          {corruptTickets.map((ticket, index) => (
            <CorruptTicketRow
              ticket={ticket}
              listEdge={listEdge(index, corruptTickets.length)}
              recovery={corruptRecovery[corruptTicketKey(ticket)]}
              selected={selectedCorruptKey === corruptTicketKey(ticket)}
            />
          ))}
        </div>
      )}
      <div
        class="ticket-list__tickets"
        {...VIEWS_AND_SAVED_VIEWS_TARGETS.ticketSelectionRoot.attrs}
        role="listbox"
        aria-label={label}
        aria-multiselectable="true"
        // Dropping a grouped ticket on the list outside every group removes its group (HS2-PRXD39).
        {...(grouped ? TICKET_GROUP_TARGETS.ungroupDropZone.attrs : {})}
      >
        {grouped ? (
          <>
            {segments.map((segment, segmentIndex) => {
              if (segment.kind === 'group') {
                const selectedCount = selectedTicketGroupCount(segment.items);
                return (
                  <TicketGroup
                    group={segment.group}
                    name={segment.name}
                    count={segment.items.length}
                    selectedCount={selectedCount}
                    scope="list"
                    collapsed={collapsedGroups.includes(segment.key)}
                    dropTarget={dropGroup === segment.key}
                    memberKeys={segment.items.map((ticket) => ticket.qualifiedId ?? ticket.slug)}
                  >
                    <List gap="none" rootAttributes={{ role: 'none' }}>
                      {ticketRows(segmentRows[segmentIndex] ?? [], eachKey(`group/${eachKeyPart(segment.key)}`))}
                    </List>
                  </TicketGroup>
                );
              }
              const [first] = segment.items;
              if (!first) return null;
              return (
                <div class="ticket-list__segment" data-key={`ticket-list-segment:${first.qualifiedId ?? first.slug}`}>
                  <List gap="none" rootAttributes={{ role: 'none' }}>
                    {ticketRows(
                      segmentRows[segmentIndex] ?? [],
                      eachKey(`segment/${eachKeyPart(ticketRowItemKey(first))}`),
                    )}
                  </List>
                </div>
              );
            })}
            {loadingMore && loadingRow}
          </>
        ) : (
          <List gap="none" rootAttributes={{ role: 'none' }}>
            {empty && emptyState ? (
              <TicketEmptyState {...emptyState} />
            ) : (
              ticketRows(segmentRows[0] ?? [], eachKey('rows'))
            )}
            {loadingMore && loadingRow}
          </List>
        )}
      </div>
    </section>
  );
}
