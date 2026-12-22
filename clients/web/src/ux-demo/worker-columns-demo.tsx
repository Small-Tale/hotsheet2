import { delegate, signal } from 'kerfjs';
import { createScope } from 'kerfjs/scope';

import type { TicketRow as WireTicketRow } from '../api';
import type { TicketRowProps } from '../components/ticket-row';
import { WorkerColumns } from '../components/worker-columns';
import { WorkerGitStatusDialog, type WorkerGitStatusDialogState } from '../components/worker-git-status-dialog';
import { syncControlledOpen } from '../controlled-open';
import {
  VIEWS_AND_SAVED_VIEWS_ACTIONS,
  VIEWS_AND_SAVED_VIEWS_TARGETS,
} from '../interaction-attrs/views-and-saved-views';
import type { WorkerGitStatus, WorkerLocation } from '../worker-location';
import type { WorkerCoverageSource, WorkerRow, WorkerTicket, WorkerTrain, WorkerView } from '../worker-view-model';
import { demoJobsProps } from './jobs-demo';
import { collectionTickets } from './ticket-collections-demo';

const demoQueueSource = { connectionId: 'github-small-tale-hotsheet2', name: 'GitHub Small-Tale/hotsheet2' };
const demoQueueSelection = signal('');
const demoQueueUpdated = signal(false);
/** HS2-CPBSG9: the Past Workers specimen's toggle, flipped by the same delegated action as the app. */
const demoShowPast = signal(false);
/** HS2-F27PB6: the Git status dialog a worker card's location opens, with synthetic reads. */
const demoGitStatus = signal<WorkerGitStatusDialogState | undefined>(undefined);
/** Opened from the Phone specimen: the dialog fills the screen as on a phone. */
const demoGitStatusCompact = signal(false);
/** HS2-15VJSS: the command-only specimen's train after Depart Now; the demo records it without asking. */
const demoTrainDeparted = signal(false);

/** HS2-15VJSS: the release train specimens, as the Workers view reports them. */
export type DemoTrainState = 'scheduled' | 'command' | 'red';

function demoTrain(state: DemoTrainState, pending: readonly string[]): WorkerTrain {
  const now = Math.floor(Date.now() / 1000);
  const base: WorkerTrain = {
    scheduled: state !== 'command',
    open_departure: null,
    next_departure_at: state === 'command' ? null : now + 3 * 3600,
    ready_batch: null,
    ready_commit: null,
    pending_tickets: [...pending],
    blocked: null,
    last_train: 'schedule-2026-12-18T17:00',
  };
  if (state === 'scheduled')
    return { ...base, ready_batch: 'demo-batch', ready_commit: '4f2a9c1e0b7d3a5f6e8c9d0a1b2c3d4e5f6a7b8c' };
  if (state === 'red')
    return {
      ...base,
      open_departure: { id: 'schedule-2026-12-19T17:00', source: 'schedule', at: now - 1800, coalesced: 1 },
      blocked: 'red_tip',
    };
  return demoTrainDeparted.value
    ? {
        ...base,
        open_departure: { id: `command-${now}`, source: 'command', at: now, coalesced: 0 },
        blocked: 'no_staged_work',
      }
    : base;
}

/** Synthetic locations: the project checkout, a linked worktree, a deleted worktree, and an unverified report. */
const DEMO_LOCATIONS: Partial<Record<string, WorkerLocation>> = {
  Integrator: { state: 'checkout', folder: 'hotsheet2', path: '.', linked: false, branch: 'main', detached_at: null },
  'Codex B': {
    state: 'checkout',
    folder: 'agent-codex-b',
    path: '.claude/worktrees/agent-codex-b',
    linked: true,
    branch: 'worktree-agent-codex-b',
    detached_at: null,
  },
  'Claude C': { state: 'unknown' },
  'Claude Earlier': { state: 'missing', folder: 'agent-claude-earlier' },
};

function demoGitStatusReport(worker: string): WorkerGitStatus {
  const location = DEMO_LOCATIONS[worker] ?? null;
  const located = location?.state === 'checkout';
  return {
    worker,
    location,
    status: located
      ? {
          branch: location.branch ?? undefined,
          upstream: location.linked ? undefined : 'origin/main',
          ahead: location.linked ? 0 : 1,
          behind: 0,
          staged: 1,
          unstaged: 1,
          untracked: 1,
          conflicted: 0,
          files: location.linked
            ? [
                { path: 'clients/web/src/worker-location.ts', staged: 'added', untracked: false, conflicted: false },
                {
                  path: 'crates/hotsheet-coordination/src/coordination/worker_view.rs',
                  unstaged: 'modified',
                  untracked: false,
                  conflicted: false,
                },
                { path: 'docs/synthetic-notes.md', unstaged: 'untracked', untracked: true, conflicted: false },
              ]
            : [],
        }
      : null,
    files_truncated: false,
    default_branch: located ? 'origin/main' : null,
    default_ahead: located ? (location.linked ? 3 : 1) : null,
    default_behind: located ? (location.linked ? 2 : 0) : null,
  };
}

export function wireWorkerQueueDemo(root: HTMLElement): () => void {
  const lifetime = createScope();
  lifetime.add(
    delegate(root, 'change', VIEWS_AND_SAVED_VIEWS_TARGETS.providerQueueSource.selector, (_event, target) => {
      demoQueueSelection.value = (target as HTMLElement & { value: string }).value;
      demoQueueUpdated.value = false;
    }),
  );
  lifetime.add(
    delegate(root, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.refreshProviderQueue.selector, () => {
      demoQueueUpdated.value = true;
    }),
  );
  lifetime.add(
    delegate(root, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.togglePastWorkers.selector, () => {
      demoShowPast.value = !demoShowPast.value;
    }),
  );
  lifetime.add(
    delegate(root, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.departReleaseTrain.selector, () => {
      demoTrainDeparted.value = true;
    }),
  );
  // HS2-F27PB6: the same actions as the app; the read answers at once with a synthetic report.
  lifetime.add(
    delegate(root, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.openWorkerGitStatus.selector, (_event, target) => {
      const worker = target.closest('[data-worker-id]')?.getAttribute('data-worker-id') ?? '';
      demoGitStatusCompact.value = Boolean(target.closest('[data-layout="paged"]'));
      demoGitStatus.value = {
        projectId: 'demo',
        sourceId: 'demo',
        worker,
        label: worker,
        location: DEMO_LOCATIONS[worker] ?? null,
        loading: false,
        error: '',
        report: demoGitStatusReport(worker),
      };
      queueMicrotask(() => {
        syncControlledOpen(root);
      });
    }),
  );
  lifetime.add(
    delegate(root, 'click', VIEWS_AND_SAVED_VIEWS_ACTIONS.refreshWorkerGitStatus.selector, () => {
      const current = demoGitStatus.value;
      if (current) demoGitStatus.value = { ...current, report: demoGitStatusReport(current.worker) };
    }),
  );
  lifetime.add(
    delegate(root, 'kui-request-close', '[data-worker-git-status]', () => {
      demoGitStatus.value = undefined;
    }),
  );
  return () => {
    lifetime.dispose();
  };
}

function demoTicket(ticket: TicketRowProps): WireTicketRow {
  return {
    connection_id: 'demo',
    native_id: ticket.slug,
    qualified_id: `demo:${ticket.slug}`,
    id: ticket.slug,
    slug: ticket.slug,
    title: ticket.title,
    category: ticket.category,
    priority: ticket.priority,
    status: ticket.status,
    started_phase: ticket.startedPhase,
    up_next: Boolean(ticket.upNext),
    feedback_needed: false,
    tags: ticket.tags,
    blocked_by: [],
    claim_count: 0,
  };
}
function assignment(ticket: WireTicketRow, phase: WorkerTicket['assignment_phase'], claim: boolean): WorkerTicket {
  return {
    ticket: { connection_id: ticket.connection_id, native_id: ticket.native_id },
    slug: ticket.slug,
    assignment_id: `assignment-${ticket.slug}`,
    assignment_phase: phase,
    claim_expires_at: claim ? Date.now() / 1000 + 3600 : null,
    started_phase: ticket.started_phase ?? null,
    eta_at: claim ? new Date(Date.now() + 45 * 60_000).toISOString() : null,
  };
}
function worker(
  id: string,
  role: WorkerRow['role'],
  tickets: WorkerTicket[],
  planned: WorkerRow['planned'],
): WorkerRow {
  return {
    id,
    role,
    generation: 'demo-generation',
    parent: null,
    label: id,
    tool: 'Codex',
    connection_kind: 'terminal',
    connection_id: `terminal-${id}`,
    connection_available: true,
    observed_alive: true,
    process_busy: tickets.some((item) => item.claim_expires_at !== null),
    availability: 'live',
    lease_expires_at: Date.now() / 1000 + 3600,
    tickets,
    planned,
    integration_strategy: role === 'integrator' ? 'serial' : null,
    location: DEMO_LOCATIONS[id] ?? null,
  };
}

/** HS2-CPBSG9: an expired session holding nothing, last seen `ago` seconds before now. */
function pastWorker(id: string, ago: number): WorkerRow {
  return {
    ...worker(id, 'worker', [], []),
    tool: null,
    connection_kind: null,
    connection_available: false,
    observed_alive: null,
    process_busy: null,
    availability: 'disconnected',
    lease_expires_at: Math.floor(Date.now() / 1000) - ago,
  };
}

/** HS2-7WE7CQ: a GitHub source the server names by id and the client by name, plus real gaps. */
const DEMO_SOURCES: WorkerCoverageSource[] = [
  { connectionId: 'demo', name: 'Demo git tickets', capabilities: { native_store: true } },
  { ...demoQueueSource, capabilities: { native_store: false } },
  { connectionId: 'git-archive', name: 'Archive git tickets', capabilities: { native_store: true } },
  { connectionId: 'git-shared', name: 'Shared git tickets', capabilities: { native_store: true } },
];
const DEMO_COVERAGE_GAPS: NonNullable<WorkerView['coverage_gaps']> = [
  {
    connection_id: 'github-small-tale-hotsheet2',
    name: 'GitHub Small-Tale/hotsheet2',
    provider: 'github',
    reason: 'unsupported',
    details: [],
  },
  { connection_id: 'git-archive', name: 'Archive git tickets', provider: 'git', reason: 'failed_read', details: [] },
  { connection_id: 'git-shared', name: 'Shared git tickets', provider: 'git', reason: 'unobserved', details: [] },
];

/** Synthetic approved-shape specimen, also composed inside the real demo shell. */
export function DemoWorkerColumns({
  layout = 'grid',
  coverage = 'complete',
  showWorkers = true,
  batches = false,
  starvation = false,
  workFocus = false,
  past = false,
  train,
}: {
  layout?: 'grid' | 'paged';
  coverage?: 'complete' | 'gaps';
  showWorkers?: boolean;
  /** HS2-S76HW1: a tripped breaker and a red batch in the status region. */
  batches?: boolean;
  /** HS2-JXQJKR: two ready tickets have crossed the strict preference fairness delay. */
  starvation?: boolean;
  workFocus?: boolean;
  /** HS2-CPBSG9: two past workers behind the status strip's toggle. */
  past?: boolean;
  /** HS2-15VJSS: the Release Train block in one of its states. */
  train?: DemoTrainState;
}) {
  const originals = collectionTickets.value.slice(0, 4),
    rows = originals.map(demoTicket);
  const details = Object.fromEntries(
    rows.map((row, index) => [row.qualified_id, index === 2 ? { ...row, status: 'completed' as const } : row]),
  );
  const planned = rows[3]
    ? [
        {
          entry: {
            operation: 'demo-plan',
            worker: 'Codex B',
            generation: 'demo-generation',
            ticket: { connection_id: 'demo', native_id: rows[3].native_id },
            slug: rows[3].slug,
          },
          reasons: [],
        },
      ]
    : [];
  const view: WorkerView = {
    cursor: 'demo',
    project_id: 'demo',
    source_id: 'demo',
    uncovered_sources: coverage === 'gaps' ? DEMO_COVERAGE_GAPS.map((gap) => gap.connection_id) : [],
    ...(coverage === 'gaps' ? { coverage_gaps: DEMO_COVERAGE_GAPS } : {}),
    connection_coverage: true,
    ...(past ? { past_workers: 2 } : {}),
    ...(workFocus ? { focused_milestones: ['0000000001', '0000000002'], excluded_queue_count: 7 } : {}),
    ...(starvation
      ? {
          starving_tickets: [
            { slug: 'HS2-DEMO8', unmatched_since: 1_766_000_000, age_seconds: 2700 },
            { slug: 'HS2-DEMO9', unmatched_since: 1_765_998_000, age_seconds: 4700 },
          ],
        }
      : {}),
    ...(train
      ? {
          train: demoTrain(
            train,
            rows.slice(0, 2).map((row) => row.slug),
          ),
        }
      : {}),
    ...(batches && rows[0] && rows[1]
      ? {
          batches: {
            effective_strategy: 'serial',
            breaker_tripped: { at: 1_766_000_200, reason: 'two consecutive red batches' },
            active: [
              {
                id: 'demo-batch',
                state: 'red' as const,
                opened_at: 1_766_000_000,
                members: [rows[0], rows[1]].map((row) => ({
                  ticket: { connection_id: 'demo', native_id: row.native_id },
                  slug: row.slug,
                })),
                run: '50000000001',
                follow_ups: ['HS2-DEMO9'],
                abort_reason: null,
              },
            ],
          },
        }
      : {}),
    // HS2-N8H97X: Codex B's ticket was built ahead of the integrator's ticket, whose CI failed.
    ...(rows[0] && rows[1]
      ? {
          speculation: {
            records: [
              {
                qualified: `demo:${rows[1].native_id}`,
                slug: rows[1].slug,
                state: 'at_risk',
                gates: [{ slug: rows[0].slug, result: 'red' }],
              },
            ],
            repair_first: [rows[0].slug],
          },
        }
      : {}),
    workers: [
      worker('Integrator', 'integrator', rows[0] ? [assignment(rows[0], 'integrating', true)] : [], []),
      worker(
        'Codex B',
        'worker',
        [
          ...(rows[1] ? [assignment(rows[1], 'accepted', true)] : []),
          ...(rows[2] ? [{ ...assignment(rows[2], 'done', false), awaiting_shipping: true }] : []),
        ],
        planned,
      ),
      {
        // HS2-6WFCZR: a strict worker idling with its reason and a refused request.
        ...worker('Claude C', 'worker', [], []),
        preferences: {
          prefer: ['category:bug'],
          only: ['tag:glance'],
          avoid: ['tier:T2'],
          request: 'HS2-DEMO1',
          refusal: { slug: 'HS2-DEMO1', reason: 'overlap', detail: 'scope docs/README.md is in flight' },
        },
        matching: {
          candidates: [],
          idle_reason: 'no ready tickets match only tag:glance, avoiding tier:T2',
          request: { slug: 'HS2-DEMO1', reasons: [] },
        },
      },
      ...(past && demoShowPast.value ? [pastWorker('Claude Earlier', 7200), pastWorker('Codex Earlier', 86_400)] : []),
    ],
  };
  return (
    <>
      {/* One dialog for every specimen: the default one renders it (HS2-F27PB6). */}
      {layout === 'grid' &&
        coverage === 'complete' &&
        showWorkers &&
        !batches &&
        !starvation &&
        !workFocus &&
        !past &&
        !train && <WorkerGitStatusDialog state={demoGitStatus.value} compact={demoGitStatusCompact.value} />}
      <WorkerColumns
        systems={
          demoJobsProps()
            ? [
                { id: 'local', label: 'This Computer', projects: [{ ...demoJobsProps()!, name: 'Synthetic project' }] },
                {
                  id: 'demo-remote',
                  label: 'Synthetic workstation',
                  projects: [
                    {
                      projectId: 'demo-remote',
                      name: 'Remote project',
                      state: { loading: false, details: {} },
                      now: 0,
                    },
                  ],
                },
              ]
            : []
        }
        views={showWorkers ? [view] : [{ ...view, workers: [] }]}
        focusMilestones={
          workFocus
            ? [
                { id: '0000000001', title: 'Public Beta' },
                { id: '0000000002', title: 'Toolchain 2.0' },
              ]
            : undefined
        }
        showPast={past && demoShowPast.value}
        details={details}
        ticketRow={(row) => originals.find((item) => item.slug === row.slug)!}
        loading={false}
        sourceErrors={[]}
        sources={coverage === 'gaps' ? DEMO_SOURCES : DEMO_SOURCES.slice(0, 1)}
        layout={layout}
        providerQueue={
          coverage === 'gaps'
            ? {
                sources: [demoQueueSource],
                selection: demoQueueSelection.value,
                state: demoQueueSelection.value
                  ? {
                      kind: 'ready',
                      stale: false,
                      snapshot: {
                        items: demoQueueUpdated.value
                          ? []
                          : rows.slice(0, 1).map((row) => ({
                              ...row,
                              connection_id: demoQueueSource.connectionId,
                              qualified_id: `${demoQueueSource.connectionId}:${row.native_id}`,
                            })),
                        truncated: false,
                        watch_ready: demoQueueUpdated.value,
                      },
                    }
                  : { kind: 'idle' },
              }
            : undefined
        }
      />
    </>
  );
}
