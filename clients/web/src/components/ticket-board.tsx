import './ticket-board.css';

import { ColumnTrack, type ColumnTrackStart } from '@kerfjs/ui/column-track';
import { px } from '@kerfjs/ui/css-values';

import { VIEWS_AND_SAVED_VIEWS_TARGETS } from '../interaction-attrs/views-and-saved-views';
import { MilestoneFocusStrip, type MilestoneFocusStripProps } from './milestone-focus-strip';
import { TicketBoardColumn, type TicketBoardColumnProps } from './ticket-board-column';
import { TicketEmptyState, type TicketEmptyStateProps } from './ticket-empty-state';

export type TicketColumnProps = TicketBoardColumnProps;

/**
 * `grid` fits every column side by side (scrolling horizontally only below the per-column minimum);
 * `paged` shows one near-full-width column at a time with the next one peeking, and snaps to the
 * nearest column with an animated scroll when a horizontal scroll or swipe is released (HS2-ZYJMDP).
 */
export type TicketBoardLayout = 'grid' | 'paged';

export interface TicketBoardProps {
  columns: TicketColumnProps[];
  label?: string;
  emptyState?: TicketEmptyStateProps;
  layout?: TicketBoardLayout;
  start?: ColumnTrackStart;
  /** The Queue Columns View milestone focus strip above the columns (HS2-HC6CVE). */
  focus?: MilestoneFocusStripProps;
}

export function TicketBoard({
  columns,
  label = 'Ticket board',
  emptyState,
  layout = 'grid',
  start,
  focus,
}: TicketBoardProps) {
  // A layout switch remounts the board so a paged scroll offset never strands the grid mid-column.
  const empty = columns.every(
    (column) =>
      (column.totalCount ?? column.tickets.length) === 0 &&
      !column.jobs?.state.page?.jobs.length &&
      !column.jobs?.state.page?.unreadable.length &&
      !column.jobs?.state.error &&
      !(column.jobs?.state.loading && !column.jobs.state.page),
  );
  return (
    <section
      class="ticket-board"
      data-key={layout === 'grid' ? 'ticket-board' : `ticket-board:${layout}`}
      data-component="ticket-board"
      data-layout={layout}
      {...VIEWS_AND_SAVED_VIEWS_TARGETS.ticketSelectionRoot.attrs}
      role="group"
      aria-label={label}
    >
      {focus && <MilestoneFocusStrip {...focus} />}
      {/* Keyed, so the track keeps its node and scroll when the focus strip appears or leaves. */}
      <div class="ticket-board__track" data-key="ticket-board-track">
        <ColumnTrack
          layout={layout === 'grid' ? 'scroll' : 'paged'}
          start={start}
          minColumnWidth={px(250)}
          peek={px(24)}
        >
          {/* Each column carries its own continuation so every column paginates independently (HS2-8NBGBX). */}
          {columns.map((column) => (
            <TicketBoardColumn {...column} selectionRoot={false} />
          ))}
        </ColumnTrack>
        {empty && emptyState && (
          <div class="ticket-board__empty">
            <TicketEmptyState {...emptyState} />
          </div>
        )}
      </div>
    </section>
  );
}
