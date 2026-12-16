import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { describe, expect, it } from 'vitest';

import { TicketBoard } from './ticket-board';
import { TicketBoardColumn } from './ticket-board-column';
import type { TicketRowProps } from './ticket-row';

const ticket: TicketRowProps = {
  slug: 'HS2-BOARD',
  title: 'Shared board row',
  status: 'started',
  priority: 'high',
  category: 'feature',
  tags: ['client'],
};

describe('TicketBoard', () => {
  it('renders labeled columns, accurate counts, and the same TicketRow component', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'active', title: 'Active', tickets: [ticket] },
          { id: 'done', title: 'Done', tickets: [] },
        ],
      }),
    );
    expect(markup).toContain('data-column-id="active"');
    expect(markup).toContain('data-key="ticket-board"');
    expect(markup).toContain('data-key="ticket-column:active"');
    expect(markup).toContain('data-key="ticket-column-scroll:active"');
    expect(markup).toContain('data-ticket-scroll-owner="column:active"');
    expect(markup).toContain('data-key="ticket:HS2-BOARD"');
    expect(markup).toContain('data-ticket-selection-root="true"');
    expect(markup).toContain('role="listbox"');
    expect(markup).toContain('role="group"');
    expect(markup.match(/data-component="ticket-board-column"/g)).toHaveLength(2);
    expect(markup).toContain('aria-label="1 tickets"');
    expect(markup).toContain('aria-label="0 tickets"');
    expect(markup.match(/data-component="summary-row"/g)).toHaveLength(1);
    expect(markup).toContain('data-presentation="card"');
    expect(markup).not.toContain('No tickets in Done');
    expect(markup).not.toContain('ticket-card');
  });

  it('exposes grid and paged layouts, snapping paged columns on release (HS2-ZYJMDP)', () => {
    const columns = [
      { id: 'active', title: 'Active', tickets: [ticket] },
      { id: 'done', title: 'Done', tickets: [] },
    ];
    const grid = String(TicketBoard({ columns }));
    const paged = String(TicketBoard({ columns, layout: 'paged' }));
    expect(grid).toContain('data-layout="grid"');
    expect(grid).toContain('data-component="column-track" data-layout="scroll"');
    expect(paged).toContain('data-layout="paged"');
    expect(paged).toContain('data-component="column-track" data-layout="paged"');
    expect(paged).toContain('250px');
    expect(paged).toContain('24px');
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-board.css'), 'utf8');
    expect(css).not.toContain('scroll-snap-type');
    expect(css).not.toContain('ticket-board__columns');
    // Kerf owns the horizontal scroll and snap geometry; columns keep their vertical-only scroll.
    expect(css).not.toMatch(/\.ticket-board-column/);
    const columnCss = readFileSync(resolve(import.meta.dirname, 'ticket-board-column.css'), 'utf8');
    expect(columnCss).not.toContain('scroll-snap-align');
  });

  it('leaves columns visually unframed beneath their title and count', () => {
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-board-column.css'), 'utf8');
    const rule = css.match(/\.ticket-board-column \{([^}]*)\}/)?.[1] ?? '';
    expect(rule).not.toMatch(/background|border|padding|border-radius/);
    expect(css).toMatch(/ticket-board-column > header h2[^}]*font: inherit/);
    expect(css).toMatch(/ticket-board-column__header[^}]*height: remify\(32px\)/);
    expect(css).toMatch(
      /ticket-board-column__tickets[^}]*padding: var\(--kui-space-none\) var\(--kui-space-xs\) calc\(var\(--kui-space-m\) \+ var\(--hotsheet-scroll-end-inset, 0px\)\)/,
    );
  });

  it('delegates outer margin and inter-column spacing to ColumnTrack (HS2-VX9E4Z)', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'one', title: 'One', tickets: [] },
          { id: 'two', title: 'Two', tickets: [] },
        ],
      }),
    );
    expect(markup).toContain('250px');
    expect(markup).toContain('data-component="column-track"');
    expect(markup.match(/data-component="ticket-board-column"/g)).toHaveLength(2);
  });

  it('projects one independently scrollable column with a derived count', () => {
    const markup = String(TicketBoardColumn({ id: 'active', title: 'Active', tickets: [ticket] }));
    expect(markup).toContain('data-ticket-drop-status="active"');
    expect(markup).toContain('data-component="ticket-board-column"');
    expect(markup).toContain('aria-label="1 tickets"');
    expect(markup).toContain('data-action="select-ticket-column"');
    expect(markup).toContain('aria-label="Select all Active tickets"');
    expect(markup).toContain('aria-label="Active tickets"');
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-board-column.css'), 'utf8');
    // Vertical-only: a both-axis scroll owner would swallow the paged board's horizontal wheel (HS2-DZY4R7).
    expect(css).toMatch(/ticket-board-column__tickets[^}]*overflow-y: auto/);
    expect(css).not.toContain('webkit-scrollbar');
  });

  it('takes no ticket drop in a milestone lane, which is not a status (HS2-HC6CVE)', () => {
    const markup = String(TicketBoardColumn({ id: 'milestone:m1', title: '1.2', tickets: [ticket], droppable: false }));
    expect(markup).not.toContain('data-ticket-drop-status');
    expect(markup).not.toContain('data-ticket-drop-key');
    expect(markup).toContain('data-column-id="milestone:m1"');
    expect(markup).toContain('aria-label="Select all 1.2 tickets"');
  });

  it('renders the milestone focus strip above a keyed column track (HS2-HC6CVE)', () => {
    const columns = [{ id: 'started', title: 'Started', tickets: [ticket] }];
    const plain = String(TicketBoard({ columns }));
    expect(plain).not.toContain('milestone-focus-strip');
    expect(plain).toContain('data-key="ticket-board-track"');
    const markup = String(
      TicketBoard({
        columns,
        focus: {
          projectId: 'p1',
          view: 'all',
          value: 'milestone:m1',
          choices: [
            { value: 'all', label: 'All' },
            { value: 'pinned', label: 'Pinned' },
            { value: 'milestone:m1', label: '1.2' },
          ],
        },
      }),
    );
    expect(markup).toContain('data-component="milestone-focus-strip"');
    expect(markup).toContain('data-milestone-focus-project="p1"');
    expect(markup).toContain('data-overflow="scroll"');
    expect(markup).toContain('data-action="choose-milestone-focus"');
    expect(markup).toContain('aria-label="Milestone focus"');
    expect(markup).toMatch(/value="milestone:m1"[^>]*checked/);
    expect(markup.indexOf('milestone-focus-strip')).toBeLessThan(markup.indexOf('data-key="ticket-board-track"'));
    // The app sizes only its own wrappers; Kerf's ChoiceChips and ColumnTrack keep their geometry.
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-board.css'), 'utf8');
    expect(css).not.toMatch(/kui-|milestone-focus-strip/);
  });

  it('keeps a column total authoritative while progressively rendering rows', () => {
    const markup = String(TicketBoardColumn({ id: 'archive', title: 'Archive', tickets: [ticket], totalCount: 300 }));
    expect(markup).toContain('aria-label="300 tickets"');
    expect(markup).toContain('data-ticket-progressive-loading="true"');
    expect(markup).toContain('1 of 300 loaded');
  });

  it('places each column continuation after that column final loaded row (HS2-8NBGBX)', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'active', title: 'Active', tickets: [ticket], totalCount: 201, continuation: { loading: false } },
        ],
      }),
    );
    expect(markup).toContain('ticket-page-more');
    expect(markup).toContain('data-action="load-next-ticket-page"');
    expect(markup).toContain('Load more tickets');
    expect(markup.indexOf('data-key="ticket:HS2-BOARD"')).toBeLessThan(markup.indexOf('ticket-page-more'));
    expect(
      String(
        TicketBoard({ columns: [{ id: 'active', title: 'Active', tickets: [], continuation: { loading: true } }] }),
      ),
    ).toContain('Loading…');
  });

  it('paginates each column independently — a short column offers Load more while a long one does not (HS2-8NBGBX)', () => {
    const markup = String(
      TicketBoard({
        columns: [
          {
            id: 'not-started',
            title: 'Not Started',
            tickets: [ticket],
            totalCount: 14,
            continuation: { loading: false },
          },
          { id: 'completed', title: 'Completed', tickets: [ticket], totalCount: 1 },
        ],
      }),
    );
    // The short Not Started column gets its own Load more; the fully-loaded Completed column does not.
    expect(markup.match(/ticket-page-more/g)).toHaveLength(1);
    const notStarted = markup.slice(
      markup.indexOf('data-column-id="not-started"'),
      markup.indexOf('data-column-id="completed"'),
    );
    expect(notStarted).toContain('ticket-page-more');
  });

  it('renders the column drop highlight from its prop (HS2-G8EK08)', () => {
    const idle = String(TicketBoardColumn({ id: 'started', title: 'Started', tickets: [] }));
    expect(idle).toContain('data-ticket-drop-key="column:started"');
    expect(idle).not.toContain('data-dragging-ticket');
    expect(String(TicketBoardColumn({ id: 'started', title: 'Started', tickets: [], dropTarget: true }))).toContain(
      'data-dragging-ticket="true"',
    );
  });

  it('maps the Not Started column id to the wire status used by ticket drops', () => {
    expect(String(TicketBoardColumn({ id: 'not-started', title: 'Not Started', tickets: [] }))).toContain(
      'data-ticket-drop-status="not_started"',
    );
  });

  it('shows one differentiated board-wide placeholder when every column is empty', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'not-started', title: 'Not Started', tickets: [] },
          { id: 'started', title: 'Started', tickets: [] },
        ],
        emptyState: { kind: 'search', query: 'missing' },
      }),
    );
    expect(markup.match(/data-component="empty-state"/g)).toHaveLength(1);
    expect(markup).toContain('No tickets match “missing”');
    expect(markup).not.toContain('No tickets in Started');
  });

  it('can retain empty board headings without premature unresolved-state copy', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'not-started', title: 'Not Started', tickets: [] },
          { id: 'started', title: 'Started', tickets: [] },
        ],
      }),
    );
    expect(markup).toContain('Not Started');
    expect(markup).toContain('Started');
    expect(markup).not.toContain('data-component="empty-state"');
    expect(markup).not.toContain('No tickets');
  });

  it('does not render a placeholder in an individual empty Column', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'not-started', title: 'Not Started', tickets: [ticket] },
          { id: 'verified', title: 'Verified', tickets: [] },
        ],
      }),
    );
    expect(markup).not.toContain('data-component="empty-state"');
    expect(markup).not.toContain('No tickets in Verified');
  });

  it('projects each card confidence through the shared summary (HS2-A0Q6G6)', () => {
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'active', title: 'Active', tickets: [{ ...ticket, latestConfidence: 30 }] },
          {
            id: 'done',
            title: 'Done',
            tickets: [{ ...ticket, slug: 'HS2-DONE', status: 'completed', latestConfidence: 30 }],
          },
        ],
      }),
    );
    expect(markup.match(/data-confidence-badge=/gu)).toHaveLength(1);
    expect(markup).toMatch(/data-ticket-slug="HS2-DONE"[\s\S]*data-band="unverified"/u);
  });

  it('gathers each column’s own members of a group with a per-column count (HS2-HV8S4Y)', () => {
    const card = (slug: string, group?: string): TicketRowProps => ({ ...ticket, slug, group });
    const markup = String(
      TicketBoard({
        columns: [
          { id: 'not-started', title: 'Not Started', tickets: [card('HS2-A'), card('HS2-G1', 'Board'), card('HS2-B')] },
          {
            id: 'started',
            title: 'Started',
            tickets: [card('HS2-G2', 'Board'), card('HS2-C'), card('HS2-G3', 'board')],
            dropGroup: 'board',
          },
          { id: 'completed', title: 'Completed', tickets: [card('HS2-D')] },
        ],
      }),
    );
    expect(markup.match(/data-component="ticket-group"/g)).toHaveLength(2);
    expect(markup).toMatch(/data-ticket-group-scope="not-started"/);
    expect(markup).toMatch(/data-ticket-group-scope="started"/);
    expect(markup).toContain('aria-label="Board, 1 ticket"');
    expect(markup).toContain('aria-label="Board, 2 tickets"');
    expect([...markup.matchAll(/data-ticket-slug="([^"]+)"/g)].map((match) => match[1])).toEqual([
      'HS2-A',
      'HS2-G1',
      'HS2-B',
      'HS2-G2',
      'HS2-G3',
      'HS2-C',
      'HS2-D',
    ]);
    // Only the hovered column's copy of the group is the drop target.
    expect(markup.match(/data-drop-target="true"/g)).toHaveLength(1);
    expect(markup).toMatch(/data-ticket-group-scope="started"[^>]*data-drop-target="true"/);
  });

  it('collapses a group in every column that shows it', () => {
    const card = (slug: string, group?: string): TicketRowProps => ({ ...ticket, slug, group });
    const column = (id: string, slug: string) =>
      String(TicketBoardColumn({ id, title: id, tickets: [card(slug, 'Board')], collapsedGroups: ['board'] }));
    for (const markup of [column('not-started', 'HS2-G1'), column('started', 'HS2-G2')]) {
      expect(markup).toContain('data-collapsed="true"');
      expect(markup).not.toContain('data-ticket-slug=');
      expect(markup).toContain('aria-expanded="false"');
    }
  });
});

describe('TicketBoard read-only signal variant (HS2-MSQQVP)', () => {
  it('heads a column with its title and count only, without the Select all button', () => {
    const markup = String(
      TicketBoardColumn({ id: 'blocked', title: 'Blocked', tickets: [ticket], totalCount: 2, header: 'heading' }),
    );
    expect(markup).toContain('data-header="heading"');
    expect(markup).toContain('<span class="ticket-board-column__title">Blocked</span>');
    expect(markup).toContain('aria-label="2 tickets"');
    expect(markup).not.toContain('data-action="select-ticket-column"');
    expect(markup).not.toContain('Select all');
    expect(markup).not.toMatch(/<button[^>]*ticket-board-column__header/);
    // The default stays the Select all button.
    expect(String(TicketBoardColumn({ id: 'blocked', title: 'Blocked', tickets: [] }))).toContain(
      'aria-label="Select all Blocked tickets"',
    );
    const css = readFileSync(resolve(import.meta.dirname, 'ticket-board-column.css'), 'utf8');
    // Only the button reacts to hover; the heading keeps the default cursor.
    expect(css).toMatch(/button\.ticket-board-column__header:hover/);
    expect(css).toMatch(/ticket-board-column__header\[data-header='heading'\][^}]*cursor: default/);
  });

  it('places trailing items after the cards and outside the listbox', () => {
    const plain = String(TicketBoardColumn({ id: 'blocked', title: 'Blocked', tickets: [ticket] })),
      markup = String(
        TicketBoardColumn({
          id: 'blocked',
          title: 'Blocked',
          tickets: [ticket],
          header: 'heading',
          totalCount: 2,
          trailing: { count: 1, content: TicketBoardColumn({ id: 'trailing-probe', title: 'Probe', tickets: [] }) },
        }),
      );
    expect(plain).not.toContain('trailing-probe');
    // The trailing items are counted, so the column never reads as still loading.
    expect(markup).toContain('aria-label="2 tickets"');
    expect(markup).not.toContain('data-ticket-progressive-loading');
    expect(
      String(
        TicketBoardColumn({ id: 'blocked', title: 'Blocked', tickets: [ticket], totalCount: 2, header: 'heading' }),
      ),
    ).toContain('1 of 2 loaded');
    const card = markup.indexOf('data-key="ticket:HS2-BOARD"'),
      listbox = markup.indexOf('role="listbox"'),
      trailing = markup.indexOf('data-column-id="trailing-probe"');
    expect(card).toBeGreaterThan(listbox);
    expect(trailing).toBeGreaterThan(card);
    // Inside the scroller (whose own tag opens before the slice) every div, the listbox among them, has closed.
    const scroller = markup.slice(markup.indexOf('data-key="ticket-column-scroll:blocked"'), trailing);
    const opened = (scroller.match(/<div\b/g) ?? []).length,
      closed = (scroller.match(/<\/div>/g) ?? []).length;
    expect(opened - closed).toBe(0);
  });

  it('leaves the workspace selection root off and carries root attributes and the track inset', () => {
    const columns = [{ id: 'blocked', title: 'Blocked', tickets: [ticket] }];
    const markup = String(
      TicketBoard({
        columns,
        selectionRoot: false,
        inset: 'none',
        rootAttributes: { 'data-milestone-signals': 'true' },
      }),
    );
    expect(markup).not.toContain('data-ticket-selection-root');
    expect(markup).toContain('data-milestone-signals="true"');
    expect(markup).toContain('data-inset="none"');
    const defaults = String(TicketBoard({ columns }));
    expect(defaults).toContain('data-ticket-selection-root="true"');
    expect(defaults).not.toContain('data-inset="none"');
  });
});

describe('HS2-Z5Y2DS TicketBoardColumn member statuses', () => {
  it('marks a merged column with every status it holds, and only a droppable one', () => {
    const merged = String(
      TicketBoardColumn({
        id: 'completed',
        title: 'Completed',
        tickets: [ticket],
        memberStatuses: ['completed', 'verified'],
      }),
    );
    expect(merged).toContain('data-ticket-drop-status="completed"');
    expect(merged).toContain('data-ticket-column-statuses="completed verified"');
    expect(String(TicketBoardColumn({ id: 'completed', title: 'Completed', tickets: [ticket] }))).not.toContain(
      'data-ticket-column-statuses',
    );
    expect(
      String(
        TicketBoardColumn({
          id: 'completed',
          title: 'Completed',
          tickets: [ticket],
          droppable: false,
          memberStatuses: ['completed', 'verified'],
        }),
      ),
    ).not.toContain('data-ticket-column-statuses');
  });
});
