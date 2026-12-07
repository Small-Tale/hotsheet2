import { CatalogExample } from '@kerfjs/ui/catalog';
import { signal } from 'kerfjs';

import type { JobsPage } from '../api';
import { JobsList, type JobsListProps } from '../components/jobs-list';
import { TicketJobIndicator } from '../components/ticket-job-indicator';
import { wireJobs } from '../interactions/jobs';
import { createJobsResource, type JobsResource } from '../jobs-resource';
import { ticketJobIndicator } from '../ticket-jobs';
import type { DemoModule } from './demo-module';
import { demoJob } from './jobs-fixtures';

const active = signal<JobsResource | undefined>(undefined);
const now = 1_800_000_010_000;
export function demoJobsProps(): JobsListProps | undefined {
  const resource = active.value;
  return resource ? { projectId: 'demo-jobs', state: resource.state.value, now } : undefined;
}
function TicketJobIndicatorDemo() {
  const indicator = ticketJobIndicator(active.value?.state.value.page?.jobs ?? []);
  return (
    <CatalogExample label="Linked Jobs">{indicator && <TicketJobIndicator indicator={indicator} />}</CatalogExample>
  );
}
function JobsDemo() {
  const resource = active.value;
  if (!resource) return <></>;
  return (
    <>
      <CatalogExample label="List Jobs" viewport={{ width: 'full' }}>
        <JobsList projectId="demo-jobs" state={resource.state.value} now={now} />
      </CatalogExample>
      <CatalogExample label="Started Column Jobs" viewport={{ width: 'sidebar' }}>
        <JobsList projectId="demo-jobs" state={resource.state.value} now={now} presentation="card" />
      </CatalogExample>
      <CatalogExample label="Jobs Read Failed" viewport={{ width: 'sidebar' }}>
        <JobsList
          projectId="demo-jobs"
          state={{ loading: false, error: 'Synthetic transport refusal', details: {} }}
          now={now}
          presentation="card"
        />
      </CatalogExample>
    </>
  );
}
function reset() {
  active.peek()?.dispose();
  let jobs = [
    demoJob(),
    demoJob({
      id: '01M6FXNGCHPJB35XDTCDS5VSN6',
      title: 'A long synthetic Job title that must remain readable at narrow widths',
      status: 'failed',
      liveness: 'finished',
      eta: null,
    }),
    demoJob({
      id: '01M6FXNGCHPJB35XDTCDS5VSN7',
      title: 'Waiting for a producer',
      liveness: 'stalled',
      progress: null,
      eta: null,
      // HS2-JYXWZ1: a Job that never wrote output shows no Output section.
      feed: { first_seq: 1, next_seq: 1 },
    }),
    // HS2-0NYXW7: two commits covered by one CI run read as one row.
    ...['857dc0c', '8c88cd7'].map((sha, index) =>
      demoJob({
        id: `01M6FXNGCHPJB35XDTCDS5VSP${index}`,
        title: `CI on main for ${sha}`,
        kind: { family: 'watch', name: 'github-actions' },
        job_key: 'github:synthetic/repo:main:ci.yml',
        created_ms: 1_800_000_000_000 + index,
        latest: { run_id: '4776', run_attempt: '1' },
        feed: { first_seq: 1, next_seq: 1 },
      }),
    ),
  ];
  const resource = createJobsResource('demo-jobs', 'demo-checkout', {
    jobs: (): Promise<JobsPage> =>
      Promise.resolve({
        checkout_id: 'demo-checkout',
        cursor: 1,
        epoch: 'demo',
        jobs,
        unreadable: [],
      }),
    jobFeed: () =>
      Promise.resolve({
        cursor: 1,
        entries: [{ seq: 1, at_ms: now, stream: 'out', text: 'Synthetic output: 4 of 10 checks passed.' }],
      }),
    cancelJob: (_checkout, id) => {
      jobs = jobs.map((job) =>
        job.id === id ? { ...job, status: 'cancelled', liveness: 'finished', eta: null } : job,
      );
      return Promise.resolve(jobs.find((job) => job.id === id)!);
    },
    dismissJob: (_checkout, id) => {
      jobs = jobs.filter((job) => job.id !== id);
      return Promise.resolve(undefined);
    },
  });
  active.value = resource;
  void resource.refresh();
}
export const demoModule: DemoModule = {
  entries: {
    'ticket-job-indicator': { Demo: TicketJobIndicatorDemo, catalogExamples: true, reset },
    'job-summary': { Demo: JobsDemo, catalogExamples: true, reset },
    'jobs-list': { Demo: JobsDemo, catalogExamples: true, reset },
  },
  wire(root) {
    reset();
    const stop = wireJobs(root, (id) => (id === 'demo-jobs' ? active.peek() : undefined));
    return () => {
      stop();
      active.peek()?.dispose();
      active.value = undefined;
    };
  },
};
