import { describe, expect, it } from 'vitest';

import type { TicketRow } from './api';
import { defined } from './test-defined';
import {
  filterWorkerGroups,
  integrationStrategyLabel,
  isPastWorker,
  mergeWorkerViews,
  parseWorkerTrainDeparture,
  parseWorkerView,
  pastWorkerCount,
  pastWorkerIds,
  qualifiedWorkerTicket,
  sortWorkerGroups,
  togglePastWorkersFor,
  workerCoverage,
  workerGroups,
  workerPreferenceChips,
  workerRequestStatus,
  type WorkerRow,
  type WorkerTicket,
  workerTicketOperationKey,
  type WorkerView,
} from './worker-view-model';

const ref = (native_id: string, connection_id = 'git') => ({ connection_id, native_id });
const ticket = (
  native_id: string,
  phase: NonNullable<WorkerTicket['assignment_phase']> = 'accepted',
  claim_expires_at: number | null = 500,
) => ({
  ticket: ref(native_id),
  slug: `HS2-${native_id}`,
  assignment_id: native_id,
  assignment_phase: phase,
  claim_expires_at,
  started_phase: 'working',
  eta_at: null,
});
const worker = (id: string, overrides: Partial<WorkerRow> = {}): WorkerRow => ({
  id,
  role: 'worker',
  generation: 'g1',
  parent: null,
  label: id,
  tool: 'Codex',
  connection_kind: 'terminal',
  connection_id: id,
  connection_available: true,
  observed_alive: true,
  process_busy: true,
  availability: 'live',
  lease_expires_at: 900,
  tickets: [],
  planned: [],
  ...overrides,
});
const view = (source_id: string, workers: WorkerRow[]): WorkerView => ({
  cursor: source_id,
  project_id: 'demo',
  source_id,
  workers,
  uncovered_sources: [],
  connection_coverage: true,
});

describe('HS2-E9SR7R worker view projection', () => {
  it('HS2-JXQJKR reads starvation ages and remains compatible with an older or empty view', () => {
    const base = view('s', []);
    const starving = [{ slug: 'HS2-READY1', unmatched_since: 1_800_000_000, age_seconds: 1800 }];
    expect(parseWorkerView(base).starving_tickets).toBeUndefined();
    expect(parseWorkerView({ ...base, starving_tickets: starving }).starving_tickets).toEqual(starving);
    expect(parseWorkerView({ ...base, starving_tickets: [] }).starving_tickets).toEqual([]);
    for (const invalid of [
      null,
      {},
      [{ ...starving[0], slug: '' }],
      [{ ...starving[0], unmatched_since: -1 }],
      [{ ...starving[0], age_seconds: -1 }],
      [{ ...starving[0], age_seconds: 1.5 }],
      [{ ...starving[0], age_seconds: '1800' }],
    ]) {
      expect(() => parseWorkerView({ ...base, starving_tickets: invalid })).toThrow();
    }
  });
  it('HS2-0BJ1A3 parses optional cadence and refuses a malformed goal', () => {
    const status = {
      goal_minutes: 360,
      last_green_main_at: 1_800_000_000,
      next_target_at: 1_800_021_600,
      oldest_staging_at: null,
      staging_age_seconds: null,
      ci_failures_since_promotion: 0,
      correction_wall_seconds: null,
      tickets_promoted_in_goal_window: 2,
      ready_batch: null,
      action: 'no_ready_work',
      missed_goal_reason: null,
    };
    expect(parseWorkerView({ ...view('s', []), cadence: status }).cadence).toEqual(status);
    expect(parseWorkerView(view('s', [])).cadence).toBeUndefined();
    expect(() => parseWorkerView({ ...view('s', []), cadence: { ...status, goal_minutes: -1 } })).toThrow();
  });
  it('HS2-15VJSS parses the optional release train strictly, reading absent members as null', () => {
    const train = {
      scheduled: true,
      open_departure: { id: 'schedule-2027-01-04', source: 'schedule', at: 1_800_000_000, coalesced: 2 },
      next_departure_at: 1_800_086_400,
      ready_batch: 'batch-1',
      ready_commit: 'a'.repeat(40),
      pending_tickets: ['HS2-AAAAAA', 'HS2-BBBBBB'],
      blocked: 'red_tip',
      last_train: 'command-1799990000',
    };
    expect(parseWorkerView({ ...view('s', []), train }).train).toEqual(train);
    expect(parseWorkerView({ ...view('s', []), train: { scheduled: false, pending_tickets: [] } }).train).toEqual({
      scheduled: false,
      open_departure: null,
      next_departure_at: null,
      ready_batch: null,
      ready_commit: null,
      pending_tickets: [],
      blocked: null,
      last_train: null,
    });
    expect(parseWorkerView(view('s', [])).train).toBeUndefined();
    for (const bad of [
      { ...train, scheduled: 'yes' },
      { ...train, pending_tickets: 'HS2-AAAAAA' },
      { ...train, pending_tickets: [1] },
      { ...train, blocked: 'late' },
      { ...train, next_departure_at: 1.5 },
      { ...train, open_departure: { ...train.open_departure, source: 'cron' } },
      { ...train, open_departure: { ...train.open_departure, id: '' } },
      [],
    ])
      expect(() => parseWorkerView({ ...view('s', []), train: bad })).toThrow('worker release train');
    expect(parseWorkerTrainDeparture({ id: 'command-1', source: 'command', at: 1 })).toEqual({
      id: 'command-1',
      source: 'command',
      at: 1,
      coalesced: 0,
    });
  });
  it('rejects malformed successful responses instead of showing a false empty state', () => {
    expect(() =>
      parseWorkerView({ cursor: 'c', project_id: 'p', source_id: 's', workers: [], uncovered_sources: [] }),
    ).toThrow('invalid worker view');
    expect(() => parseWorkerView({ ...view('s', []), workers: [{ id: 'a' }] })).toThrow('invalid worker view');
    expect(parseWorkerView(view('s', [worker('a')])).workers[0]?.id).toBe('a');
  });

  it('HS2-NEY1QH parses the integrator strategy and tolerates servers without it', () => {
    const parsed = parseWorkerView(
      view('s', [worker('i', { role: 'integrator', integration_strategy: 'serial' }), worker('w')]),
    );
    expect(parsed.workers.map((row) => row.integration_strategy)).toEqual(['serial', null]);
    expect(() =>
      parseWorkerView(view('s', [{ ...worker('i'), integration_strategy: 7 } as unknown as WorkerRow])),
    ).toThrow('invalid worker view');
    expect(integrationStrategyLabel('serial')).toBe('Serial integration');
    expect(integrationStrategyLabel('ci-staged')).toBe('CI-staged integration');
    // HS2-SHA5NM
    expect(integrationStrategyLabel('pr-review')).toBe('PR review integration');
  });

  it('HS2-6WFCZR parses sparse preferences and matching and tolerates servers without them', () => {
    const raw = {
      ...worker('picky'),
      // The server skips empty filter lists and absent requests.
      preferences: {
        only: ['tag:glance'],
        request: 'HS2-A',
        refusal: { slug: 'HS2-A', reason: 'claimed', at: 't', by: {} },
      },
      matching: {
        worker: 'picky',
        candidates: [{ slug: 'HS2-B', preferred: true, priority: 'high', ticket: ref('B') }],
        idle_reason: null,
        request: { slug: 'HS2-A', ticket: null, reasons: ['claimed'], refusal: null },
      },
    } as unknown as WorkerRow;
    const [picky, plain] = parseWorkerView(view('s', [raw, worker('plain')])).workers;
    expect(picky?.preferences).toEqual({
      prefer: [],
      only: ['tag:glance'],
      avoid: [],
      request: 'HS2-A',
      refusal: { slug: 'HS2-A', reason: 'claimed', detail: null },
    });
    expect(picky?.matching).toEqual({
      candidates: [{ slug: 'HS2-B', preferred: true }],
      idle_reason: null,
      request: { slug: 'HS2-A', reasons: ['claimed'] },
    });
    expect([defined(plain).preferences, defined(plain).matching]).toEqual([null, null]);
    expect(() =>
      parseWorkerView(view('s', [{ ...worker('x'), preferences: { only: 'tag:x' } } as unknown as WorkerRow])),
    ).toThrow('invalid worker view');
    expect(() =>
      parseWorkerView(
        view('s', [{ ...worker('x'), matching: { candidates: [{ slug: 'a' }] } } as unknown as WorkerRow]),
      ),
    ).toThrow('invalid worker view');
    expect(workerPreferenceChips(defined(picky).preferences).map((chip) => chip.label)).toEqual(['only: glance']);
    expect(workerPreferenceChips(null)).toEqual([]);
    expect(workerRequestStatus(defined(picky))).toBe('Request HS2-A refused: claimed');
    expect(
      workerRequestStatus({ ...defined(picky), preferences: { ...defined(picky).preferences!, refusal: null } }),
    ).toBe('Requested HS2-A');
    // A refusal of an earlier request never labels a newer one.
    expect(
      workerRequestStatus({ ...defined(picky), preferences: { ...defined(picky).preferences!, request: 'HS2-NEW' } }),
    ).toBe('Requested HS2-NEW');
    expect(workerRequestStatus(defined(plain))).toBeNull();
  });

  it('deduplicates one worker across sources, keeps the integrator first and its background child adjacent', () => {
    const one = worker('Codex B', {
      tickets: [ticket('one')],
      planned: [
        {
          entry: {
            operation: 'plan-1',
            worker: 'Codex B',
            generation: 'g1',
            ticket: ref('one'),
            slug: 'HS2-one',
          },
          reasons: [],
        },
      ],
    });
    const two = worker('Codex B', { tickets: [ticket('two')] });
    const rows = mergeWorkerViews([
      view('git-one', [one, worker('Integrator', { role: 'integrator' }), worker('Child', { parent: 'Codex B' })]),
      view('git-two', [two]),
    ]);
    expect(rows.map((row) => row.id)).toEqual(['Integrator', 'Codex B', 'Child']);
    expect(rows[1]?.tickets.map((item) => item.ticket.native_id)).toEqual(['one', 'two']);
    expect(rows[1]?.planned).toEqual([]);
  });

  it('HS2-A482J0 shows active integration only in its own source’s live integrator column', () => {
    const integrating = ticket('same', 'integrating', null);
    const previous = { ...integrating, assignment_id: 'old', assignment_phase: 'handoff' } satisfies WorkerTicket;
    const remoteCi = ticket('ship', 'ci', null);
    const working = ticket('active');
    const unresolved = { ...integrating, ticket: ref('same', 'other') };
    const source = worker('Worker', { tickets: [previous, integrating, remoteCi, working] });
    const integrator = worker('Integrator', { role: 'integrator' });
    const otherWorker = worker('Other worker', { tickets: [unresolved] });

    const rows = mergeWorkerViews([view('store-a', [source, integrator]), view('store-b', [otherWorker])]);
    expect(rows.map((row) => row.id)).toEqual(['Integrator', 'Other worker', 'Worker']);
    const groups = (row: WorkerRow) =>
      workerGroups(row).map(({ kind, tickets }) => [kind, tickets.map(({ ref }) => qualifiedWorkerTicket(ref))]);
    expect(groups(defined(rows[0]))).toEqual([['integrating', ['git:same']]]);
    expect(groups(defined(rows[1]))).toEqual([['unresolved', ['other:same']]]);
    expect(groups(defined(rows[2]))).toEqual([
      ['assigned', ['git:active']],
      ['remote-ci', ['git:ship']],
    ]);
    expect(source.tickets).toEqual([previous, integrating, remoteCi, working]);
  });

  it('keeps claims, reservations, handoffs and plans distinct after disconnect', () => {
    const planned = {
      entry: {
        operation: 'p',
        worker: 'A',
        generation: 'g1',
        ticket: ref('future'),
        slug: 'HS2-future',
      },
      reasons: ['dependency open'],
    };
    const live = worker('A', { tickets: [ticket('claim'), ticket('handoff', 'handoff', null)], planned: [planned] });
    expect(workerGroups(live, 100).map((group) => group.kind)).toEqual(['working', 'handoff', 'planned']);
    expect(workerGroups({ ...live, availability: 'disconnected' }, 100).map((group) => group.kind)).toEqual([
      'unresolved',
      'planned',
    ]);
    expect(workerGroups(worker('idle'), 100)).toEqual([]);
  });

  it('retains qualified identities for duplicate native ids in different sources', () => {
    const rows = mergeWorkerViews([
      view('one', [worker('A', { tickets: [ticket('same', 'accepted', 500)] })]),
      view('two', [worker('A', { tickets: [{ ...ticket('same'), ticket: ref('same', 'other') }] })]),
    ]);
    expect(rows[0]?.tickets.map((item) => item.ticket.connection_id)).toEqual(['git', 'other']);
  });

  it('HS2-8SZBJJ shows one card per qualified ticket in a worker column, choosing the most advanced record', () => {
    const op = (id: string | null, phase: WorkerTicket['assignment_phase'], claim: number | null = null) => ({
      ...ticket('same'),
      assignment_id: id,
      assignment_phase: phase,
      claim_expires_at: claim,
    });
    const items = (groups: ReturnType<typeof workerGroups>) =>
      groups.map((group) => [group.kind, group.tickets.map((item) => item.assignment?.assignment_id ?? null)]);
    // A review-returned blocked operation and its handoff correction on an expired worker.
    const expired = worker('A', {
      availability: 'disconnected',
      tickets: [op('same-1', 'blocked'), op('same-2', 'handoff')],
    });
    expect(items(workerGroups(expired, 100))).toEqual([['unresolved', ['same-2']]]);
    // A live claim wins over an offered or accepted operation for the same ticket.
    const claimed = worker('A', { tickets: [op('offer', 'offered'), op(null, null, 500)] });
    expect(items(workerGroups(claimed, 100))).toEqual([['working', [null]]]);
    // An expired claim falls below the operation; handoff outranks a live claim.
    expect(items(workerGroups(claimed, 600))).toEqual([['offered', ['offer']]]);
    expect(items(workerGroups(worker('A', { tickets: [op(null, null, 500), op('h', 'handoff')] }), 100))).toEqual([
      ['handoff', ['h']],
    ]);
    // Equal ranks keep the later assignment, numerically ordered.
    expect(items(workerGroups(worker('A', { tickets: [op('op-10', 'blocked'), op('op-9', 'blocked')] }), 100))).toEqual(
      [['assigned', ['op-10']]],
    );
    // Records merged from two source reads still collapse; another qualified ticket and plans stay.
    const [merged] = mergeWorkerViews([
      view('one', [worker('A', { tickets: [op('same-1', 'blocked')] })]),
      view('two', [
        worker('A', {
          tickets: [op('same-2', 'integrating'), { ...op('other', 'accepted'), ticket: ref('same', 'other') }],
        }),
      ]),
    ]);
    expect(
      workerGroups({ ...defined(merged), role: 'integrator' }, 100).map((group) => [
        group.kind,
        group.tickets.map((item) => qualifiedWorkerTicket(item.ref)),
      ]),
    ).toEqual([
      ['integrating', ['git:same']],
      ['assigned', ['other:same']],
    ]);
  });

  it('retains distinct blocked and offered operations plus a claim for one qualified ticket', () => {
    const offered = { ...ticket('same'), assignment_id: 'offered-op', assignment_phase: 'offered' as const };
    const blocked = { ...ticket('same'), assignment_id: 'blocked-op', assignment_phase: 'blocked' as const };
    const claim = { ...ticket('same'), assignment_id: null, assignment_phase: null, claim_expires_at: 700 };
    const rows = mergeWorkerViews([
      view('one', [worker('A', { tickets: [offered] })]),
      view('two', [worker('A', { tickets: [blocked, claim] })]),
    ]);
    expect(rows[0]?.tickets.map(workerTicketOperationKey)).toEqual([
      'assignment:git:same:offered-op',
      'assignment:git:same:blocked-op',
      'claim:git:same',
    ]);
  });

  it('HS2-D5KXBA keeps only authoritative Started tickets through completion, empty, and refill', () => {
    const assigned = worker('A', {
      availability: 'disconnected',
      tickets: [ticket('one'), ticket('two'), { ...ticket('two'), assignment_id: 'older' }],
      planned: [
        {
          entry: { operation: 'plan', worker: 'A', generation: 'g1', ticket: ref('future'), slug: 'HS2-future' },
          reasons: [],
        },
      ],
    });
    const details = {
      'git:one': { status: 'started' } as TicketRow,
      'git:two': { status: 'completed' } as TicketRow,
      'git:future': { status: 'not_started' } as TicketRow,
    };
    const ids = () =>
      workerGroups(assigned, 100, details).flatMap((group) => group.tickets.map((item) => item.ref.native_id));
    expect(workerGroups(assigned, 100, details).map((group) => [group.kind, group.tickets.length])).toEqual([
      ['unresolved', 1],
    ]);
    expect(ids()).toEqual(['one']);
    details['git:one'].status = 'completed';
    expect(workerGroups(assigned, 100, details)).toEqual([]);
    details['git:two'].status = 'started';
    details['git:future'].status = 'started';
    expect(ids()).toEqual(['two', 'future']);
    delete (details as Record<string, TicketRow | undefined>)['git:two'];
    expect(ids()).toEqual(['future']);
  });

  it('HS2-59B0Z3 keeps only the closed handoff still awaiting shipping or CI', () => {
    const parked = { ...ticket('parked', 'done'), awaiting_shipping: true };
    const waitingCi = { ...ticket('gated', 'ci'), awaiting_shipping: true };
    const finished = ticket('finished', 'done');
    const assigned = worker('A', { tickets: [parked, waitingCi, finished] });
    const details = Object.fromEntries(
      ['parked', 'gated', 'finished'].map((id) => [`git:${id}`, { status: 'completed' } as TicketRow]),
    );
    const groups = (row: WorkerRow) =>
      workerGroups(row, 100, details).map(({ kind, tickets }) => [kind, tickets.map((item) => item.ref.native_id)]);
    expect(groups(assigned)).toEqual([
      ['waiting', ['parked']],
      ['remote-ci', ['gated']],
    ]);
    expect(groups({ ...assigned, availability: 'disconnected' })).toEqual([['unresolved', ['parked', 'gated']]]);
    expect(groups({ ...assigned, tickets: [finished] })).toEqual([]);
  });
});

describe('HS2-YCYXQ3 Workers sort inside worker groups', () => {
  const detail = (native_id: string, title: string, priority: string, updated_at: string): TicketRow => ({
    connection_id: 'git',
    native_id,
    qualified_id: `git:${native_id}`,
    id: native_id,
    slug: `HS2-${native_id}`,
    title,
    category: 'task',
    priority,
    status: 'started',
    up_next: false,
    feedback_needed: false,
    tags: [],
    blocked_by: [],
    claim_count: 0,
    updated_at,
  });
  const plan = (native_id: string) => ({
    entry: {
      operation: `plan-${native_id}`,
      worker: 'A',
      generation: 'g1',
      ticket: ref(native_id),
      slug: `HS2-${native_id}`,
    },
    reasons: [],
  });
  const details = {
    'git:b': detail('b', 'Bravo', 'urgent', '2026-01-01T00:00:01Z'),
    'git:a': detail('a', 'Alpha', 'low', '2026-01-01T00:00:03Z'),
    'git:c': detail('c', 'Charlie', 'high', '2026-01-01T00:00:02Z'),
    'git:p2': detail('p2', 'Zulu plan', 'low', '2026-01-01T00:00:09Z'),
    'git:p1': detail('p1', 'Alpha plan', 'urgent', '2026-01-01T00:00:08Z'),
  };
  const groups = workerGroups(
    worker('A', {
      tickets: [ticket('b'), ticket('missing'), ticket('a'), ticket('c')],
      planned: [plan('p2'), plan('p1')],
    }),
    100,
    { ...details, 'git:missing': undefined },
  );
  const slugs = (sorted: ReturnType<typeof sortWorkerGroups>) =>
    sorted.map((group) => [group.kind, group.tickets.map((item) => item.ref.native_id)]);

  it('orders each group by the chosen sort and direction, keeping groups, plans and unknown details in place', () => {
    // A ticket whose details are unknown is filtered out of the started-only groups.
    const known = workerGroups(
      worker('A', {
        tickets: [ticket('b'), ticket('a'), ticket('c'), ticket('missing')],
        planned: [plan('p2'), plan('p1')],
      }),
      100,
    );
    expect(slugs(sortWorkerGroups(groups, details, 'title', 'ascending'))).toEqual([
      ['working', ['a', 'b', 'c']],
      ['planned', ['p2', 'p1']],
    ]);
    expect(slugs(sortWorkerGroups(groups, details, 'title', 'descending'))).toEqual([
      ['working', ['c', 'b', 'a']],
      ['planned', ['p2', 'p1']],
    ]);
    expect(slugs(sortWorkerGroups(groups, details, 'priority', 'descending'))).toEqual([
      ['working', ['b', 'c', 'a']],
      ['planned', ['p2', 'p1']],
    ]);
    expect(slugs(sortWorkerGroups(groups, details, 'updated', 'descending'))).toEqual([
      ['working', ['a', 'c', 'b']],
      ['planned', ['p2', 'p1']],
    ]);
    // Without details (no detail map yet) every ticket keeps its assignment order after the sort.
    expect(slugs(sortWorkerGroups(known, {}, 'title', 'ascending'))).toEqual(slugs(known));
    // Re-sorting is repeatable and returns new groups without mutating the input.
    const before = slugs(groups);
    sortWorkerGroups(groups, details, 'title', 'descending');
    expect(slugs(groups)).toEqual(before);
  });
});

describe('HS2-N7T4HV Workers search filter', () => {
  it('keeps matched tickets by qualified id, drops emptied groups, and keeps plan order', () => {
    const planned = (native_id: string) => ({
        entry: {
          operation: native_id,
          worker: 'A',
          generation: 'g1',
          ticket: ref(native_id),
          slug: `HS2-${native_id}`,
        },
        reasons: [],
      }),
      groups = workerGroups(
        worker('A', {
          tickets: [ticket('a'), ticket('b'), ticket('h', 'handoff', null)],
          planned: [planned('p2'), planned('p1')],
        }),
        100,
      ),
      shape = (filtered: ReturnType<typeof filterWorkerGroups>) =>
        filtered.map((group) => [group.kind, group.tickets.map((item) => item.ref.native_id)]);
    expect(shape(filterWorkerGroups(groups, new Set(['git:b', 'git:p1', 'git:p2'])))).toEqual([
      ['working', ['b']],
      ['planned', ['p2', 'p1']],
    ]);
    // Another source's ticket with the same native id does not match.
    expect(filterWorkerGroups(groups, new Set(['other:a']))).toEqual([]);
    expect(filterWorkerGroups(groups, new Set())).toEqual([]);
    // Clearing back to every match restores the groups unchanged.
    expect(shape(filterWorkerGroups(groups, new Set(['git:a', 'git:b', 'git:h', 'git:p1', 'git:p2'])))).toEqual(
      shape(groups),
    );
  });
});

describe('HS2-7WE7CQ worker coverage', () => {
  const gap = (connection_id: string, reason: 'unsupported' | 'failed_read' | 'unobserved', name = connection_id) => ({
    connection_id,
    name,
    provider: reason === 'unsupported' ? 'github' : 'git',
    reason,
    details: [],
  });
  const withGaps = (source_id: string, gaps: ReturnType<typeof gap>[]): WorkerView => ({
    ...view(source_id, []),
    uncovered_sources: gaps.map((item) => item.connection_id),
    coverage_gaps: gaps,
  });

  it('parses coverage gaps, tolerates older servers, and refuses an unknown reason', () => {
    const parsed = parseWorkerView(withGaps('s', [gap('github-a', 'unsupported', 'GitHub a/b')]));
    expect(parsed.coverage_gaps).toEqual([gap('github-a', 'unsupported', 'GitHub a/b')]);
    expect(parseWorkerView(view('s', [])).coverage_gaps).toBeUndefined();
    expect(() =>
      parseWorkerView({ ...view('s', []), coverage_gaps: [{ ...gap('x', 'unobserved'), reason: 'missing' }] }),
    ).toThrow('invalid worker view');
  });

  it('lists each source once by name, the most serious reason winning across views', () => {
    const coverage = workerCoverage(
      [
        withGaps('git-a', [gap('github-a', 'unsupported', 'GitHub a/b'), gap('git-b', 'unobserved', 'B tickets')]),
        withGaps('git-c', [gap('git-b', 'failed_read', 'B tickets'), gap('github-a', 'unsupported', 'GitHub a/b')]),
      ],
      [
        { connectionId: 'git-a', name: 'A tickets', capabilities: { native_store: true } },
        { connectionId: 'github-a', name: 'Client name for a/b', capabilities: { native_store: false } },
      ],
      [{ connectionId: 'git-d', name: 'D tickets', message: 'Server unavailable' }],
    );
    expect(coverage.problems).toEqual([
      { connectionId: 'git-b', name: 'B tickets', reason: 'failed_read' },
      { connectionId: 'git-d', name: 'D tickets', reason: 'load_failed', message: 'Server unavailable' },
    ]);
    // The server's name wins over the client's at equal rank; no id-only duplicate.
    expect(coverage.notes).toEqual([{ connectionId: 'github-a', name: 'GitHub a/b', reason: 'unsupported' }]);
    expect(coverage).toMatchObject({ sourcesUnknown: false, connectionUnknown: false });
  });

  it('a load error outranks a gap for the same source, in either order', () => {
    const error = { connectionId: 'git-b', name: 'B tickets', message: 'boom' };
    const coverage = workerCoverage([withGaps('git-a', [gap('git-b', 'unobserved', 'B tickets')])], [], [error]);
    expect(coverage.problems).toEqual([{ ...error, reason: 'load_failed' }]);
    expect(coverage.notes).toEqual([]);
  });

  it('reports non-Git sources before any view loads, and falls back to uncovered ids on older servers', () => {
    const sources = [
      { connectionId: 'git-a', name: 'A tickets', capabilities: { native_store: true } },
      { connectionId: 'jira-eng', name: 'Jira ENG', capabilities: { native_store: false } },
    ];
    expect(workerCoverage([], sources, []).notes).toEqual([
      { connectionId: 'jira-eng', name: 'Jira ENG', reason: 'unsupported' },
    ]);
    const legacy = { ...view('git-a', []), uncovered_sources: ['jira-eng', 'git-z'] };
    expect(workerCoverage([legacy], sources, []).notes).toEqual([
      { connectionId: 'jira-eng', name: 'Jira ENG', reason: 'unsupported' },
      { connectionId: 'git-z', name: 'git-z', reason: 'unobserved' },
    ]);
  });

  it('keeps unloaded sources and unknown connection coverage explicit', () => {
    expect(workerCoverage([], undefined, [])).toEqual({
      problems: [],
      notes: [],
      sourcesUnknown: true,
      connectionUnknown: false,
    });
    expect(workerCoverage([{ ...view('git-a', []), connection_coverage: false }], [], []).connectionUnknown).toBe(true);
  });
});

describe('HS2-CPBSG9 past worker count', () => {
  it('reads a non-negative integer count and ignores anything else without failing the view', () => {
    expect(parseWorkerView({ ...view('s', []), past_workers: 3 }).past_workers).toBe(3);
    expect(parseWorkerView({ ...view('s', []), past_workers: 0 }).past_workers).toBe(0);
    expect(parseWorkerView(view('s', [])).past_workers).toBeUndefined();
    for (const malformed of [-1, 1.5, '2', null, Number.NaN])
      expect(parseWorkerView({ ...view('s', []), past_workers: malformed }).past_workers).toBeUndefined();
  });
});

describe('HS2-CPBSG9 past worker identity', () => {
  const gone = (id: string, overrides: Partial<WorkerRow> = {}) =>
    worker(id, { availability: 'disconnected', connection_available: false, process_busy: null, ...overrides });

  it('mirrors the server rule: an expired session with no live connection, ticket or plan', () => {
    expect(isPastWorker(gone('A'))).toBe(true);
    expect(isPastWorker(gone('A', { connection_available: null }))).toBe(true);
    expect(isPastWorker(gone('A', { role: null }))).toBe(false);
    expect(isPastWorker(gone('A', { connection_available: true }))).toBe(false);
    expect(isPastWorker(gone('A', { availability: 'live' }))).toBe(false);
    expect(isPastWorker(gone('A', { tickets: [ticket('1')] }))).toBe(false);
    expect(isPastWorker(worker('A'))).toBe(false);
  });

  it('marks a worker past only when every source that lists it agrees, even after an integration move', () => {
    const integrating = gone('W', { tickets: [ticket('1', 'integrating')] }),
      integrator = worker('I', { role: 'integrator' });
    // The integrating ticket moves to the integrator's column; the worker stays current.
    expect([...pastWorkerIds([view('one', [integrator, integrating])])]).toEqual([]);
    expect([...pastWorkerIds([view('one', [gone('S')]), view('two', [gone('S')])])]).toEqual(['S']);
    expect([...pastWorkerIds([view('one', [gone('S')]), view('two', [worker('S')])])]).toEqual([]);
    expect([...pastWorkerIds([])]).toEqual([]);
  });

  it('keeps the shown choice per project: press on, press off, and a press elsewhere moves it', () => {
    expect(togglePastWorkersFor(undefined, 'a')).toBe('a');
    expect(togglePastWorkersFor('a', 'a')).toBeUndefined();
    expect(togglePastWorkersFor('a', 'b')).toBe('b');
  });

  it('sums the hidden count over sources, treating an absent count as zero', () => {
    expect(pastWorkerCount([])).toBe(0);
    expect(pastWorkerCount([view('one', [])])).toBe(0);
    expect(
      pastWorkerCount([
        { ...view('one', []), past_workers: 2 },
        { ...view('two', []), past_workers: 1 },
      ]),
    ).toBe(3);
  });
});

describe('HS2-6HP49D worker work focus', () => {
  it('keeps paired authoritative source facts, including explicit unrestricted; older responses remain unknown', () => {
    const scoped = { ...view('s', []), focused_milestones: ['0000000001', '0000000002'], excluded_queue_count: 7 };
    expect(parseWorkerView(scoped)).toMatchObject({
      focused_milestones: scoped.focused_milestones,
      excluded_queue_count: 7,
    });
    expect(
      parseWorkerView({ ...view('s', []), focused_milestones: [], excluded_queue_count: 0 }).focused_milestones,
    ).toEqual([]);
    expect(parseWorkerView(view('s', [])).focused_milestones).toBeUndefined();
    for (const invalid of [
      { focused_milestones: ['bad'] },
      { focused_milestones: [], excluded_queue_count: 1 },
      { focused_milestones: ['0000000001'], excluded_queue_count: -1 },
      { focused_milestones: ['0000000001', '0000000001'], excluded_queue_count: 1 },
    ])
      expect(() => parseWorkerView({ ...view('s', []), ...invalid })).toThrow('worker milestone focus');
  });
});
