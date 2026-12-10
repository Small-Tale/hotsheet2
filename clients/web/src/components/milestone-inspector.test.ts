import { describe, expect, it } from 'vitest';

import type { MilestoneMember, MilestoneSignal, MilestoneSummary, TicketRow as WireTicketRow } from '../api';
import { type MilestoneInspectorCards, milestoneInspectorPanel, signalColumn } from './milestone-inspector';
import type { TicketRowProps } from './ticket-row';

const member = (id: string, title: string): MilestoneMember => ({ connection_id: 'git', id, slug: `HS-${id}`, title });
const blocked = member('1', 'Sign the installer'),
  stale = member('2', 'Record the launch video'),
  unread = member('3', 'Archive the beta board'),
  question = member('4', 'Translate the notes');

function milestone(risk: MilestoneSignal[], clarity: MilestoneSignal[] = []): MilestoneSummary {
  return {
    id: 'beta',
    title: 'Public Beta',
    state: 'open',
    named: true,
    duplicate: false,
    rollup: {
      progress: {
        members: 4,
        not_started: 3,
        started: 1,
        awaiting_ci: 0,
        finished: 0,
        dropped: 0,
        unavailable: [],
      },
      health: 'at_risk',
      overdue: false,
      risk,
      clarity,
      open_members: [],
    },
  };
}

const wire = (ticket: MilestoneMember) =>
  ({
    connection_id: ticket.connection_id,
    id: ticket.id,
    native_id: ticket.id,
    qualified_id: `${ticket.connection_id}:${ticket.id}`,
    slug: ticket.slug,
    title: ticket.title,
    status: 'not_started',
    priority: 'default',
    category: 'task',
    tags: [],
  }) as unknown as WireTicketRow;

const row = (ticket: WireTicketRow): TicketRowProps => ({
  slug: ticket.slug,
  title: ticket.title,
  status: 'not_started',
  priority: 'default',
  category: 'task',
  tags: [],
  // A grouped workspace row; the inspector keeps its cards flat.
  group: 'release',
  groupName: 'Release',
});

const loaded = (tickets: MilestoneMember[]) => ({
  rows: Object.fromEntries(tickets.map((ticket) => [`${ticket.connection_id}:${ticket.id}`, wire(ticket)])),
  row,
});

const signals = (target?: MilestoneSummary, cards: MilestoneInspectorCards = loaded([blocked, stale, question])) =>
  String(milestoneInspectorPanel(target, cards).content);

const column = (markup: string, id: string) => {
  const start = markup.indexOf(`data-column-id="${id}"`);
  if (start < 0) return '';
  const next = markup.indexOf('data-component="ticket-board-column"', start);
  return markup.slice(start, next < 0 ? undefined : next);
};

describe('milestone inspector signal columns (HS2-MSQQVP)', () => {
  const full = milestone(
    [
      { ticket: blocked, code: 'blocked', detail: 'Waiting on 1 unfinished ticket' },
      { ticket: unread, code: 'blocked', detail: 'Waiting for the certificate' },
      { ticket: stale, code: 'stale', detail: 'No update for 72 hours' },
    ],
    [{ ticket: question, code: 'feedback_needed', detail: 'Waiting on an answer to FEEDBACK NEEDED' }],
  );

  it('shows Blocked, At Risk and Needs Answers as paged board columns with title and count headers', () => {
    const markup = signals(full);
    expect(markup).toContain('data-component="ticket-board"');
    expect(markup).toContain('aria-label="Milestone Signals"');
    expect(markup).toContain('data-layout="paged"');
    expect(markup).toContain('data-inset="none"');
    expect(markup.match(/data-component="ticket-board-column"/g)).toHaveLength(3);
    expect(markup.indexOf('data-column-id="signal-blocked"')).toBeLessThan(
      markup.indexOf('data-column-id="signal-at-risk"'),
    );
    expect(markup.indexOf('data-column-id="signal-at-risk"')).toBeLessThan(
      markup.indexOf('data-column-id="signal-needs-answers"'),
    );
    // Title and count only: no Select all, no drop target, no workspace selection root.
    expect(markup.match(/data-header="heading"/g)).toHaveLength(3);
    expect(markup).not.toContain('select-ticket-column');
    expect(markup).not.toContain('data-ticket-drop-status');
    expect(markup).not.toContain('data-ticket-selection-root');
    // The cards keep the signal target so they open the reader instead of selecting (HS2-TB9YAR).
    expect(markup).toContain('data-milestone-signals="true"');
    // No sunken panel and no separate list header any more.
    expect(markup).not.toContain('sunken-panel');
    expect(markup).not.toContain('kui-list-header');
    expect(column(markup, 'signal-blocked')).toContain('aria-label="2 tickets"');
    expect(column(markup, 'signal-at-risk')).toContain('aria-label="1 tickets"');
    expect(column(markup, 'signal-needs-answers')).toContain('aria-label="1 tickets"');
    // The signal's reason rides the shared card's context line; groups stay out of the inspector.
    expect(column(markup, 'signal-at-risk')).toContain('No update for 72 hours');
    expect(markup).not.toContain('data-component="ticket-group"');
  });

  it('puts a ticket whose row was not read at the end of its column as a plain item', () => {
    const blockedColumn = column(signals(full), 'signal-blocked');
    const card = blockedColumn.indexOf(`data-ticket-slug="${blocked.slug}"`),
      plain = blockedColumn.indexOf(`data-milestone-ticket-slug="${unread.slug}"`);
    expect(card).toBeGreaterThan(-1);
    expect(plain).toBeGreaterThan(card);
    expect(blockedColumn).toContain('data-key="signal-blocked:unloaded"');
    expect(blockedColumn).toContain('data-action="open-milestone-ticket"');
    expect(blockedColumn).toContain('Waiting for the certificate');
    // The plain item is not a listbox option.
    expect(blockedColumn.slice(plain - 400, plain)).not.toContain('role="option"');
    const column3 = signalColumn('signal-blocked', 'Blocked', full.rollup.risk.slice(0, 2), loaded([blocked]));
    expect(column3?.tickets.map((ticket) => ticket.slug)).toEqual([blocked.slug]);
    expect(column3?.totalCount).toBe(2);
    expect(column3?.trailing?.count).toBe(1);
    // Counted trailing items never show as tickets still loading.
    expect(blockedColumn).not.toContain('data-ticket-progressive-loading');
    expect(column3?.header).toBe('heading');
    expect(column3?.droppable).toBe(false);
  });

  it('shows every signal as a plain item when no rows were read', () => {
    const markup = signals(full, { row });
    expect(markup.match(/data-component="ticket-board-column"/g)).toHaveLength(3);
    expect(markup).not.toContain('data-component="ticket-list-row-container"');
    expect(markup.match(/data-action="open-milestone-ticket"/g)).toHaveLength(4);
    expect(column(markup, 'signal-blocked')).toContain('aria-label="2 tickets"');
    // Without any card wiring at all the columns still render.
    expect(String(milestoneInspectorPanel(full).content).match(/data-header="heading"/g)).toHaveLength(3);
  });

  it('HS2-F4GWJY paints no plain item while the member rows load, then the cards once they arrive', () => {
    // Nothing read yet: each column keeps its title and count and shows its loading status.
    const pending = signals(full, { row, loading: true });
    expect(pending.match(/data-component="ticket-board-column"/g)).toHaveLength(3);
    expect(pending).not.toContain('data-action="open-milestone-ticket"');
    expect(pending).not.toContain('data-milestone-ticket-slug');
    expect(pending).not.toContain('data-component="ticket-list-row-container"');
    expect(column(pending, 'signal-blocked')).toContain('aria-label="2 tickets"');
    expect(column(pending, 'signal-blocked')).toContain('data-ticket-progressive-loading="true"');
    expect(column(pending, 'signal-blocked')).toMatch(/0<!--.*?--> of <!--.*?-->2<!--.*?--> loaded|0 of 2 loaded/u);
    // Cached rows during a refresh: the known card shows, the ticket without a row still waits.
    const refreshing = signalColumn('signal-blocked', 'Blocked', full.rollup.risk.slice(0, 2), {
      ...loaded([blocked]),
      loading: true,
    });
    expect(refreshing?.tickets.map((ticket) => ticket.slug)).toEqual([blocked.slug]);
    expect(refreshing?.totalCount).toBe(2);
    expect(refreshing?.trailing).toBeUndefined();
    // Settled: the cards, and a ticket whose row was not read becomes the plain item.
    const settled = signalColumn('signal-blocked', 'Blocked', full.rollup.risk.slice(0, 2), loaded([blocked]));
    expect(settled?.trailing?.count).toBe(1);
    const done = signals(full, { ...loaded([blocked, stale, unread, question]), loading: false });
    expect(done).not.toContain('data-action="open-milestone-ticket"');
    expect(done).not.toContain('data-ticket-progressive-loading');
    expect(done.match(/data-component="ticket-list-row-container"/g)).toHaveLength(4);
  });

  it('fills the width with one column and nothing peeking when only one category has signals', () => {
    const markup = signals(milestone([{ ticket: stale, code: 'stale', detail: 'No update for 72 hours' }]));
    expect(markup.match(/data-component="ticket-board-column"/g)).toHaveLength(1);
    expect(markup).toContain('data-column-id="signal-at-risk"');
    expect(markup).toContain('data-component="column-track" data-layout="scroll"');
    expect(markup).not.toContain('data-layout="paged"');
  });

  it('renders no board when the milestone has no signals, then again once one arrives', () => {
    expect(signals(milestone([]))).not.toContain('data-component="ticket-board"');
    expect(signals(milestone([]))).toContain('data-key="Not Started"');
    expect(signals(milestone([{ ticket: blocked, code: 'blocked', detail: 'Waiting' }]))).toContain(
      'data-column-id="signal-blocked"',
    );
    expect(signalColumn('signal-blocked', 'Blocked', [])).toBeUndefined();
  });
});
