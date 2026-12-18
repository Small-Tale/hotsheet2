// HS2-SXAJFJ profiling harness, loaded into the Vite dev page by `collection-pass-profile.spec.ts`.
// It mounts the production WorkerColumns or JobsList with synthetic data, the way the app
// shell's mount renders them while the view is open, and times app passes the collection
// does not take part in (an AI turn's tool step, HS2-BWXC69): each pass changes one
// unrelated signal, and the mount rebuilds and morphs the whole view.
import { mount, signal } from 'kerfjs';

import type { JobView, TicketRow as WireTicketRow } from '../src/api';
import { JobsList } from '../src/components/jobs-list';
import type { TicketRowProps } from '../src/components/ticket-row';
import { WorkerColumns } from '../src/components/worker-columns';
import { wireJobs } from '../src/interactions/jobs';
import { demoJob } from '../src/ux-demo/jobs-fixtures';
import type { WorkerRow, WorkerTicket, WorkerView } from '../src/worker-view-model';

export interface CollectionPassOptions {
  kind: 'workers' | 'jobs' | 'empty';
  workers?: number;
  ticketsPerWorker?: number;
  jobs?: number;
  passes: number;
}

export interface CollectionPassResult {
  nodes: number;
  firstMs: number;
  passesMs: number[];
}

function wireTicket(index: number): WireTicket {
  const slug = `HS2-P${String(index).padStart(5, '0')}`;
  return {
    connection_id: 'profile',
    native_id: slug,
    qualified_id: `profile:${slug}`,
    id: slug,
    slug,
    title: `Profile ticket ${index} with a realistic, moderately long title`,
    category: 'feature',
    priority: 'default',
    status: 'started',
    started_phase: 'working',
    up_next: false,
    feedback_needed: false,
    tags: ['profile', `group-${index % 7}`],
    blocked_by: [],
    claim_count: 1,
  };
}
type WireTicket = WireTicketRow;

function rowProps(ticket: WireTicket): TicketRowProps {
  return {
    slug: ticket.slug,
    title: ticket.title,
    status: 'started',
    startedPhase: ticket.started_phase ?? undefined,
    priority: 'default',
    category: ticket.category ?? 'feature',
    tags: ticket.tags,
  };
}

function workerView(workers: number, perWorker: number): { view: WorkerView; details: Record<string, WireTicket> } {
  const details: Record<string, WireTicket> = {};
  const rows: WorkerRow[] = [];
  let next = 0;
  for (let w = 0; w < workers; w += 1) {
    const tickets: WorkerTicket[] = [];
    const planned: WorkerRow['planned'] = [];
    for (let t = 0; t < perWorker; t += 1) {
      const ticket = wireTicket((next += 1));
      details[ticket.qualified_id] = ticket;
      const ref = { connection_id: ticket.connection_id, native_id: ticket.native_id };
      // One working ticket per worker; the rest are its planned queue.
      if (t === 0)
        tickets.push({
          ticket: ref,
          slug: ticket.slug,
          assignment_id: `assignment-${ticket.slug}`,
          assignment_phase: 'accepted',
          claim_expires_at: Date.now() / 1000 + 3600,
          started_phase: 'working',
          eta_at: null,
        });
      else
        planned.push({
          entry: {
            operation: `plan-${ticket.slug}`,
            worker: `worker-${w}`,
            generation: 'g',
            ticket: ref,
            slug: ticket.slug,
          },
          reasons: [],
        });
    }
    rows.push({
      id: `worker-${w}`,
      role: 'worker',
      generation: 'g',
      parent: null,
      label: `Worker ${w}`,
      tool: 'Codex',
      connection_kind: 'terminal',
      connection_id: `terminal-${w}`,
      connection_available: true,
      observed_alive: true,
      process_busy: true,
      availability: 'live',
      lease_expires_at: Date.now() / 1000 + 3600,
      tickets,
      planned,
      integration_strategy: null,
    });
  }
  return {
    view: {
      cursor: 'profile',
      project_id: 'profile',
      source_id: 'profile',
      uncovered_sources: [],
      connection_coverage: true,
      workers: rows,
    },
    details,
  };
}

function jobs(count: number): JobView[] {
  return Array.from({ length: count }, (_, index) =>
    demoJob({
      id: `01M6FXNGCHPJB35XDTCDS5V${String(index).padStart(3, '0')}`,
      job_key: `profile-checks-${index}`,
      title: `Profile job ${index}`,
      created_ms: 1_800_000_000_000 + index,
    }),
  );
}

/** Mount the view, then time `passes` unrelated app passes. Each time is the synchronous render and morph. */
export function runCollectionPasses(options: CollectionPassOptions): CollectionPassResult {
  const unrelated = signal(0);
  const host = document.createElement('div');
  document.body.replaceChildren(host);
  const { view, details } = workerView(options.workers ?? 0, options.ticketsPerWorker ?? 0);
  const jobPage = jobs(options.jobs ?? 0);
  const body = () =>
    options.kind === 'workers' ? (
      <WorkerColumns
        views={[view]}
        details={details}
        ticketRow={rowProps}
        loading={false}
        sourceErrors={[]}
        sources={[{ connectionId: 'profile', name: 'Profile tickets', capabilities: { native_store: true } }]}
        layout="grid"
      />
    ) : options.kind === 'jobs' ? (
      <JobsList
        projectId="profile"
        state={{
          loading: false,
          details: {},
          page: { checkout_id: 'profile', cursor: 0, epoch: 'e', jobs: jobPage, unreadable: [] },
        }}
        now={1_800_000_060_000}
      />
    ) : (
      <></>
    );
  // The app wires the Jobs list's delegated row interactions once on its root; do the same here.
  const unwireJobs = wireJobs(host, () => undefined);
  let start = performance.now();
  const dispose = mount(host, () => (
    <main>
      <p data-key="unrelated">Tool step {unrelated.value}</p>
      {body()}
    </main>
  ));
  const firstMs = performance.now() - start;
  const passesMs: number[] = [];
  const marker = host.querySelector('[data-key="unrelated"]');
  for (let pass = 0; pass < options.passes; pass += 1) {
    start = performance.now();
    unrelated.value += 1;
    passesMs.push(performance.now() - start);
    // The pass must have rendered synchronously, or the time above measured nothing.
    if (marker?.textContent !== `Tool step ${unrelated.value}`)
      throw new Error('the pass did not render synchronously');
  }
  const nodes = host.querySelectorAll('*').length;
  dispose();
  unwireJobs();
  host.remove();
  return { nodes, firstMs, passesMs };
}
