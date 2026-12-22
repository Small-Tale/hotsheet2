import { describe, expect, it } from 'vitest';

import type { TicketRow as WireTicketRow } from '../api';
import { defined } from '../test-defined';
import type { WorkerView } from '../worker-view-model';
import type { TicketRowProps } from './ticket-row';
import { WorkerColumns } from './worker-columns';

const rows: WireTicketRow[] = ['one', 'two'].map((id) => ({
  connection_id: id,
  native_id: 'same',
  qualified_id: `${id}:same`,
  id: 'same',
  slug: 'HS2-SAME',
  title: `${id} ticket`,
  category: 'task',
  priority: 'normal',
  status: 'started',
  up_next: true,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
}));
const worker = (id: string, row: WireTicketRow) => ({
  id,
  role: 'worker' as const,
  generation: 'g1',
  parent: null,
  label: id,
  tool: 'Codex',
  connection_kind: 'terminal',
  connection_id: id,
  connection_available: true,
  observed_alive: true,
  process_busy: false,
  availability: 'live' as const,
  lease_expires_at: 1000,
  tickets: [
    {
      ticket: { connection_id: row.connection_id, native_id: row.native_id },
      slug: row.slug,
      assignment_id: id,
      assignment_phase: 'offered' as const,
      claim_expires_at: null,
      started_phase: null,
      eta_at: null,
    },
  ],
  planned: [],
});
const view: WorkerView = {
  cursor: 'c',
  project_id: 'p',
  source_id: 'one',
  connection_coverage: true,
  uncovered_sources: ['GitHub Issues'],
  workers: [worker('A', defined(rows[0])), worker('B', defined(rows[1]))],
};
const row = (ticket: WireTicketRow): TicketRowProps => ({
  slug: ticket.slug,
  title: ticket.title,
  status: 'started',
  priority: 'default',
  category: 'task',
  tags: [],
});

describe('HS2-E9SR7R Workers composition', () => {
  it('HS2-6HP49D renders only confirmed source work focus and removes it when cleared or unavailable', () => {
    const focused = { ...view, focused_milestones: ['0000000001', '0000000002'], excluded_queue_count: 7 };
    const render = (values: Partial<Parameters<typeof WorkerColumns>[0]> = {}) =>
      String(
        WorkerColumns({
          views: [focused],
          details: {},
          ticketRow: row,
          loading: false,
          layout: 'grid',
          sourceErrors: [],
          sources: [{ connectionId: 'one', name: 'Local tickets', capabilities: { native_store: true } }],
          focusMilestones: [{ id: '0000000001', title: 'Public Beta' }],
          ...values,
        }),
      );
    const html = render();
    expect(html).toContain('data-worker-work-focus="one"');
    expect(html).toContain('AI Work Focus · Local tickets');
    expect(html).toContain('Public Beta, Milestone 0000000002. 7 Up Next tickets are outside focus.');
    expect(render({ views: [{ ...focused, focused_milestones: [], excluded_queue_count: 0 }] })).not.toContain(
      'data-worker-work-focus',
    );
    expect(render({ views: [view] })).not.toContain('data-worker-work-focus');
    expect(
      render({ sourceErrors: [{ connectionId: 'one', name: 'Local tickets', message: 'Unavailable' }] }),
    ).not.toContain('data-worker-work-focus');
  });

  it('HS2-JXQJKR shows the source-qualified starvation list and age, clearing resolved and failed views', () => {
    const starving = { slug: 'HS2-READY1', unmatched_since: 1_800_000_000, age_seconds: 1800 };
    const sources = [
      { connectionId: 'one', name: 'Local tickets', capabilities: { native_store: true } },
      { connectionId: 'two', name: 'Shared tickets', capabilities: { native_store: true } },
    ];
    const first = { ...view, starving_tickets: [starving, { ...starving, slug: 'HS2-READY2', age_seconds: 4500 }] };
    const second = { ...view, source_id: 'two', starving_tickets: [{ ...starving, age_seconds: 2400 }] };
    const render = (overrides: Partial<Parameters<typeof WorkerColumns>[0]> = {}) =>
      String(
        WorkerColumns({
          views: [first, second],
          details: {},
          ticketRow: row,
          loading: false,
          sourceErrors: [],
          sources,
          layout: 'paged',
          ...overrides,
        }),
      );
    const markup = render();
    expect(markup).toContain('data-worker-starvation="one"');
    expect(markup).toContain('data-worker-starvation="two"');
    expect(markup).toContain('Starving Tickets · Local tickets');
    expect(markup).toContain('Starving Ticket · Shared tickets');
    expect(markup).toContain('HS2-READY1 unmatched for 30m');
    expect(markup).toContain('HS2-READY2 unmatched for 1h 15m');
    expect(markup).toContain('HS2-READY1 unmatched for 40m');
    const resolved = render({ views: [{ ...first, starving_tickets: [] }, second] });
    expect(resolved).not.toContain('data-worker-starvation="one"');
    expect(resolved).toContain('data-worker-starvation="two"');
    const failed = render({ sourceErrors: [{ connectionId: 'two', name: 'Shared tickets', message: 'Unavailable' }] });
    expect(failed).toContain('data-worker-starvation="one"');
    expect(failed).not.toContain('data-worker-starvation="two"');
    expect(render({ views: [view] })).not.toContain('data-worker-starvation');
  });
  it('HS2-0BJ1A3 shows the staged-main goal and green promotion action in the real column parent', () => {
    const markup = String(
      WorkerColumns({
        views: [
          {
            ...view,
            cadence: {
              goal_minutes: 360,
              last_green_main_at: null,
              next_target_at: null,
              oldest_staging_at: 1_800_000_000,
              staging_age_seconds: null,
              ci_failures_since_promotion: 0,
              correction_wall_seconds: null,
              tickets_promoted_in_goal_window: 0,
              ready_batch: 'batch-green',
              action: 'promote_green_tip',
              missed_goal_reason: null,
            },
          },
        ],
        details: {},
        ticketRow: row,
        selectedQualifiedId: undefined,
        loading: false,
        sourceErrors: [],
        sources: [],
        layout: 'grid',
      }),
    );
    expect(markup).toContain('Green main goal · 360 min');
    expect(markup).toContain('Green staged CI passed; verify main before promotion');
    expect(markup).toContain('data-cadence-source="one"');
  });
  it('HS2-15VJSS shows a release train per source and offers Depart Now only without an open departure', () => {
    const train = {
      scheduled: false,
      open_departure: null,
      next_departure_at: null,
      ready_batch: 'batch-green',
      ready_commit: '0123456789abcdef0123456789abcdef01234567',
      pending_tickets: ['HS2-AAAAAA', 'HS2-BBBBBB'],
      blocked: null,
      last_train: 'command-1799990000',
    };
    const render = (views: WorkerView[]) =>
      String(
        WorkerColumns({
          views,
          details: {},
          ticketRow: row,
          selectedQualifiedId: undefined,
          loading: false,
          sourceErrors: [],
          sources: [],
          layout: 'grid',
        }),
      );
    const waiting = render([{ ...view, train }]);
    expect(waiting).toContain('data-train-source="one"');
    expect(waiting).toContain('Release Train');
    expect(waiting).toContain('Departs only on command');
    expect(waiting).toContain('Green tip: 0123456');
    expect(waiting).toContain('Pending: HS2-AAAAAA, HS2-BBBBBB');
    expect(waiting).toContain('Last train: command-1799990000');
    expect(waiting).toContain('data-action="depart-release-train"');
    expect(waiting).toContain('Depart Now…');
    const open = render([
      {
        ...view,
        train: {
          ...train,
          ready_commit: null,
          open_departure: { id: 'command-1', source: 'command', at: 1_800_000_000, coalesced: 0 },
          blocked: 'red_tip',
        },
      },
    ]);
    expect(open).toContain('data-train-open="true"');
    expect(open).toContain('data-train-blocked="red_tip"');
    expect(open).toContain('Red staged tip needs correction');
    expect(open).not.toContain('depart-release-train');
    expect(open).not.toContain('Green tip');
    expect(render([view])).not.toContain('data-train-source');
  });
  it('uses the shared ticket summary with qualified card identity and honest source coverage', () => {
    const markup = String(
      WorkerColumns({
        views: [view],
        details: Object.fromEntries(rows.map((item) => [item.qualified_id, item])),
        ticketRow: row,
        selectedQualifiedId: 'two:same',
        loading: false,
        sourceErrors: [],
        sources: [],
        layout: 'grid',
      }),
    );
    expect(markup).toContain('data-component="column-track"');
    // An older server without coverage_gaps still reports the uncovered source (HS2-7WE7CQ).
    expect(markup).toContain('Workers not shown for 1 source');
    expect(markup).toContain("GitHub Issues: not watched by this project's worker pool");
    expect(markup).not.toContain('May Be Missing');
    expect(markup).toContain('data-worker-ticket="one:same"');
    expect(markup).toContain('data-worker-ticket="two:same"');
    expect(markup).toContain('data-ticket-qualified-id="two:same"');
    expect(markup).toContain('data-row-selected="true"');
    expect(markup.match(/data-component="ticket-list-row-container"/g)).toHaveLength(2);
  });

  it('HS2-YCYXQ3 orders the tickets inside a worker group by the Workers sort', () => {
    const titled = (native_id: string, title: string): WireTicketRow => ({
        ...defined(rows[0]),
        native_id,
        qualified_id: `one:${native_id}`,
        id: native_id,
        slug: `HS2-${native_id}`,
        title,
      }),
      tickets = [titled('b', 'Bravo'), titled('a', 'Alpha'), titled('c', 'Charlie')],
      single = {
        ...worker('A', defined(tickets[0])),
        tickets: tickets.map((item) => ({ ...defined(worker('A', item).tickets[0]), assignment_id: item.native_id })),
      },
      order = (sort: 'title' | 'updated', sortDirection: 'ascending' | 'descending') =>
        [
          ...String(
            WorkerColumns({
              views: [{ ...view, workers: [single] }],
              details: Object.fromEntries(tickets.map((item) => [item.qualified_id, item])),
              ticketRow: row,
              loading: false,
              sourceErrors: [],
              sources: [],
              layout: 'grid',
              sort,
              sortDirection,
            }),
          ).matchAll(/data-worker-ticket="one:(\w)"/g),
        ].map((match) => match[1]);
    expect(order('title', 'ascending')).toEqual(['a', 'b', 'c']);
    expect(order('title', 'descending')).toEqual(['c', 'b', 'a']);
  });

  it('HS2-N7T4HV filters worker tickets by search matches and keeps every column', () => {
    const render = (searchMatches?: ReadonlySet<string>, views = [view]) =>
      String(
        WorkerColumns({
          views,
          details: Object.fromEntries(rows.map((item) => [item.qualified_id, item])),
          ticketRow: row,
          loading: false,
          sourceErrors: [],
          sources: [],
          layout: 'grid',
          searchMatches,
        }),
      );
    const all = render();
    expect(all).toContain('data-worker-ticket="one:same"');
    expect(all).toContain('data-worker-ticket="two:same"');
    expect(all).not.toContain('No matching tickets');
    const one = render(new Set(['one:same']));
    expect(one).toContain('data-worker-ticket="one:same"');
    expect(one).not.toContain('data-worker-ticket="two:same"');
    // Worker B stays visible with a quiet no-match state distinct from having no tickets.
    expect(one).toContain('data-worker-column="B"');
    expect(one).toContain('data-worker-no-matches');
    expect(one).toContain('No matching tickets');
    expect(one).not.toContain('No assigned or planned tickets');
    expect(one).toMatch(/Offered · 1/);
    // An idle worker keeps its own empty state during a search.
    const idle = render(new Set(['one:same']), [{ ...view, workers: [{ ...defined(view.workers[0]), tickets: [] }] }]);
    expect(idle).toContain('No assigned or planned tickets');
    expect(idle).not.toContain('data-worker-no-matches');
  });

  it('HS2-N8H97X puts provisional work on the shared orchestration line of the worker’s card', () => {
    const markup = (speculation: WorkerView['speculation']) =>
      String(
        WorkerColumns({
          views: [{ ...view, speculation }],
          details: Object.fromEntries(rows.map((item) => [item.qualified_id, item])),
          ticketRow: row,
          loading: false,
          sourceErrors: [],
          sources: [],
          layout: 'grid',
        }),
      );
    const risky = markup({
      records: [
        { qualified: 'one:same', slug: 'HS2-SAME', state: 'at_risk', gates: [{ slug: 'HS2-BASE', result: 'red' }] },
        {
          qualified: 'two:same',
          slug: 'HS2-SAME',
          state: 'provisional',
          gates: [{ slug: 'HS2-BASE', result: 'pending' }],
        },
      ],
      repair_first: ['HS2-BASE'],
    });
    expect(risky).toContain('At risk · repair HS2-BASE first');
    expect(risky).toContain('Provisional on HS2-BASE · CI running');
    expect(risky.match(/data-row-context-line="true"/g)).toHaveLength(2);
    // Confirmed work, and a view without speculation, carry no line.
    expect(
      markup({
        records: [{ qualified: 'one:same', slug: 'HS2-SAME', state: 'confirmed', gates: [] }],
        repair_first: [],
      }),
    ).not.toContain('data-row-context-line');
    expect(markup(undefined)).not.toContain('data-row-context-line');
  });

  it('HS2-D5KXBA removes a completed card and count while keeping its worker header', () => {
    const completed = { ...defined(rows[0]), status: 'completed' };
    const markup = String(
      WorkerColumns({
        views: [view],
        details: { 'one:same': completed, 'two:same': rows[1] },
        ticketRow: row,
        loading: false,
        sourceErrors: [],
        sources: [],
        layout: 'grid',
      }),
    );
    expect(markup).toContain('data-worker-id="A"');
    expect(markup).toContain('data-worker-id="B"');
    expect(markup).not.toContain('data-worker-ticket="one:same"');
    expect(markup).toContain('No assigned or planned tickets');
    expect(markup).toContain('data-worker-ticket="two:same"');
    expect(markup).toContain('Offered · 1');
    expect(markup).not.toContain('Offered · 2');
  });

  it('HS2-NEY1QH shows the integrator session strategy only on the integrator card', () => {
    const integrator = {
      ...worker('Integrator', defined(rows[0])),
      role: 'integrator' as const,
      integration_strategy: 'serial',
    };
    const markup = String(
      WorkerColumns({
        views: [{ ...view, workers: [integrator, worker('B', defined(rows[1]))] }],
        details: {},
        ticketRow: row,
        loading: false,
        sourceErrors: [],
        sources: [],
        layout: 'grid',
      }),
    );
    expect(markup.match(/data-integration-strategy="serial"/g)).toHaveLength(1);
    expect(markup).toContain('Serial integration');
    const older = String(
      WorkerColumns({
        views: [{ ...view, workers: [{ ...integrator, integration_strategy: null }] }],
        details: {},
        ticketRow: row,
        loading: false,
        sourceErrors: [],
        sources: [],
        layout: 'grid',
      }),
    );
    expect(older).not.toContain('data-integration-strategy');
  });

  it('HS2-6WFCZR shows preference chips, the pending or refused request and the idle reason', () => {
    const picky = {
      ...worker('Picky', defined(rows[0])),
      tickets: [],
      preferences: {
        prefer: ['category:bug'],
        only: ['tag:glance'],
        avoid: ['tier:T2'],
        request: 'HS2-WANT',
        refusal: null,
      },
      matching: {
        candidates: [],
        idle_reason: 'no ready tickets match only tag:glance',
        request: { slug: 'HS2-WANT', reasons: [] },
      },
    };
    const render = (workers: WorkerView['workers']) =>
      String(
        WorkerColumns({
          views: [{ ...view, workers }],
          details: {},
          ticketRow: row,
          loading: false,
          sourceErrors: [],
          sources: [],
          layout: 'grid',
        }),
      );
    const markup = render([picky, worker('B', defined(rows[1]))]);
    expect(markup.match(/data-worker-preference=/g)).toHaveLength(3);
    expect(markup).toContain('data-worker-filter="tag:glance"');
    expect(markup).toContain('only: glance');
    expect(markup).toContain('avoid: T2');
    expect(markup).toContain('prefer: bug');
    expect(markup).toContain('Requested HS2-WANT');
    expect(markup).toContain('Idle: no ready tickets match only tag:glance');
    const refused = render([
      {
        ...picky,
        preferences: {
          ...picky.preferences,
          refusal: { slug: 'HS2-WANT', reason: 'not_ready', detail: 'not in Up Next' },
        },
      },
    ]);
    expect(refused).toContain('Request HS2-WANT refused: not ready (not in Up Next)');
    expect(refused).not.toContain('Requested HS2-WANT');
    // A disconnected worker shows no idle reason; a worker stating nothing shows no chips.
    const quiet = render([{ ...picky, availability: 'disconnected' }, worker('B', defined(rows[1]))]);
    expect(quiet).not.toContain('Idle:');
    expect(render([worker('B', defined(rows[1]))])).not.toContain('data-worker-preference');
  });

  it('pages the phone layout and keeps unknown separate from a genuine zero-worker state', () => {
    const base = { details: {}, ticketRow: row, sourceErrors: [], sources: [], layout: 'paged' as const };
    const loading = String(WorkerColumns({ ...base, views: [], loading: true }));
    const empty = String(WorkerColumns({ ...base, views: [], loading: false }));
    expect(loading).toContain('Loading workers');
    expect(empty).toContain('No workers are registered');
    const unavailable = String(
      WorkerColumns({
        ...base,
        views: [],
        loading: false,
        sources: [{ connectionId: 'jira-eng', name: 'Jira ENG', capabilities: { native_store: false } }],
      }),
    );
    expect(unavailable).toContain('Worker availability is unknown');
  });

  it('HS2-79N4BC keeps worker feedback and System columns visible together', () => {
    const base = {
      views: [],
      details: {},
      ticketRow: row,
      sourceErrors: [],
      sources: [],
      layout: 'paged' as const,
      systems: [
        {
          id: 'local',
          label: 'This Computer',
          projects: [{ projectId: 'demo', name: 'Synthetic project', state: { loading: false, details: {} }, now: 0 }],
        },
      ],
    };
    const pending = String(WorkerColumns({ ...base, loading: true }));
    const empty = String(WorkerColumns({ ...base, loading: false }));
    const unknown = String(
      WorkerColumns({
        ...base,
        loading: false,
        sources: [{ connectionId: 'jira-eng', name: 'Jira ENG', capabilities: { native_store: false } }],
      }),
    );
    for (const [markup, message] of [
      [pending, 'Loading workers…'],
      [empty, 'No workers are registered for this project.'],
      [unknown, 'Worker availability is unknown.'],
    ]) {
      expect(markup).toContain('data-system-column="local"');
      expect(markup).toContain('class="worker-columns__zero" role="status"');
      expect(markup).toContain(message);
    }
    const withWorkers = String(WorkerColumns({ ...base, views: [view], loading: false }));
    expect(withWorkers).toContain('data-system-column="local"');
    expect(withWorkers).not.toContain('worker-columns__zero');
  });

  describe('HS2-7WE7CQ source coverage', () => {
    const render = (props: Partial<Parameters<typeof WorkerColumns>[0]>) =>
      String(
        WorkerColumns({
          views: [],
          details: {},
          ticketRow: row,
          loading: false,
          sourceErrors: [],
          sources: [],
          layout: 'grid',
          ...props,
        }),
      );
    const gapView = (gaps: NonNullable<WorkerView['coverage_gaps']>, connectionCoverage = true): WorkerView => ({
      ...view,
      workers: [],
      connection_coverage: connectionCoverage,
      uncovered_sources: gaps.map((gap) => gap.connection_id),
      coverage_gaps: gaps,
    });
    const github = {
      connectionId: 'github-small-tale-hotsheet2',
      name: 'GitHub Small-Tale/hotsheet2',
      capabilities: { native_store: false },
    };

    it('lists a GitHub source once by name, collapsed, without alarming chrome', () => {
      const markup = render({
        views: [
          gapView([
            {
              connection_id: github.connectionId,
              name: github.name,
              provider: 'github',
              reason: 'unsupported',
              details: [],
            },
          ]),
        ],
        sources: [{ connectionId: 'git-local', name: 'HS2 git tickets', capabilities: { native_store: true } }, github],
      });
      expect(markup.match(/GitHub Small-Tale\/hotsheet2/g)).toHaveLength(1);
      expect(markup).not.toContain('github-small-tale-hotsheet2');
      expect(markup).toContain('Workers not shown for 1 source');
      expect(markup).toContain('worker coordination is not available for this provider');
      expect(markup).toContain('Tickets are unaffected');
      expect(markup).toContain('data-worker-coverage-notes');
      expect(markup).not.toContain('data-worker-coverage-problems');
      expect(markup).not.toMatch(/<details[^>]*\sopen/);
    });

    it('puts real failures in a warning banner and expected gaps in the disclosure', () => {
      const markup = render({
        views: [
          gapView([
            {
              connection_id: 'git-archive',
              name: 'Archive git tickets',
              provider: 'git',
              reason: 'failed_read',
              details: [],
            },
            {
              connection_id: 'git-shared',
              name: 'Shared git tickets',
              provider: 'git',
              reason: 'unobserved',
              details: [],
            },
          ]),
        ],
        sources: [github],
        sourceErrors: [{ connectionId: 'git-other', name: 'Other git tickets', message: 'Server unavailable.' }],
      });
      expect(markup).toContain('data-worker-coverage-problems');
      expect(markup).toContain('Workers Not Shown for Some Sources');
      expect(markup).toContain(
        'Archive git tickets: its settings could not be read. Other git tickets: Server unavailable. Tickets are unaffected.',
      );
      expect(markup).toContain('Workers not shown for 2 sources');
      expect(markup).toContain("Shared git tickets: not watched by this project's worker pool");
      expect(markup).toContain('GitHub Small-Tale/hotsheet2: worker coordination is not available');
      expect(markup).toContain('Worker availability is unknown.');
    });

    it('keeps explicit unknowns visible and shows nothing when coverage is complete', () => {
      expect(render({ sources: undefined })).toContain("Ticket sources haven't loaded, so coverage is unknown.");
      expect(render({ views: [gapView([], false)] })).toContain('Live connection status is unknown for some workers.');
      expect(render({ views: [gapView([], false)] })).toContain('Worker coverage unknown');
      const complete = render({
        views: [gapView([])],
        sources: [{ connectionId: 'git-local', name: 'HS2 git tickets', capabilities: { native_store: true } }],
      });
      expect(complete).not.toContain('data-worker-coverage');
      expect(complete).toContain('No workers are registered for this project.');
    });
  });
});
