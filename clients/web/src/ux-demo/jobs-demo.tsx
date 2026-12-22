import { CatalogExample } from '@kerfjs/ui/catalog';
import { signal } from 'kerfjs';

import type { JobsPage } from '../api';
import { jobInspectorPanel } from '../components/job-inspector';
import { JobsList, type JobsListProps } from '../components/jobs-list';
import { SidebarPane } from '../components/sidebar-panel';
import { wireJobs } from '../interactions/jobs';
import { findSelectedJob } from '../job-selection';
import { createJobsResource, type JobsResource } from '../jobs-resource';
import type { DemoModule } from './demo-module';
import { demoJob } from './jobs-fixtures';

/** The demo's in-memory jobs resource, shared by the jobs entries (HS2-3QQK5Q). */
export const jobsDemoResource = signal<JobsResource | undefined>(undefined);
const now = 1_800_000_010_000;
export function demoJobsProps(): JobsListProps | undefined {
  const resource = jobsDemoResource.value;
  return resource ? { projectId: 'demo-jobs', state: resource.state.value, now } : undefined;
}
function demoInspector(resource: JobsResource) {
  const selected = findSelectedJob({ 'demo-jobs': resource.state.value });
  return jobInspectorPanel(selected?.group, { projectId: 'demo-jobs', now, details: selected?.details });
}
export function JobsDemo() {
  const resource = jobsDemoResource.value;
  if (!resource) return <></>;
  return (
    <>
      <CatalogExample label="List Jobs" viewport={{ width: 'full' }}>
        <JobsList projectId="demo-jobs" state={resource.state.value} now={now} />
      </CatalogExample>
      <CatalogExample label="Started Column Jobs" viewport={{ width: 'sidebar' }}>
        <JobsList projectId="demo-jobs" state={resource.state.value} now={now} presentation="card" />
      </CatalogExample>
      {/* HS2-XNTFMT: choosing a Job above selects it; the inspector shows the selected Job. */}
      <CatalogExample label="Job Inspector" viewport={{ width: 'sidebar' }}>
        <SidebarPane side="right" parts={demoInspector(resource)} />
      </CatalogExample>
      <CatalogExample label="Ticket Linked Jobs" viewport={{ width: 'sidebar' }}>
        <JobsList projectId="demo-jobs" state={resource.state.value} now={now} selectable={false} />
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
/** Restore the demo jobs fixture and its resource. */
export function resetJobsDemo() {
  jobsDemoResource.peek()?.dispose();
  let jobs = [
    demoJob(),
    demoJob({
      id: '01M6FXNGCHPJB35XDTCDS5VSN6',
      title: 'A long synthetic Job title that must remain readable at narrow widths',
      kind: { family: 'owned', name: 'project-command' },
      job_key: `project-command:${'a'.repeat(64)}`,
      outcome: { refs: { exit_code: '7', feed_incomplete: 'true' } },
      status: 'failed',
      liveness: 'finished',
      started_ms: now - 2 * 60 * 60 * 1_000,
      eta: null,
    }),
    demoJob({
      id: '01M6FXNGCHPJB35XDTCDS5VSN7',
      title: 'Waiting for a producer',
      liveness: 'stalled',
      progress: null,
      eta: null,
      started_ms: null,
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
        started_ms: now - (3 - index) * 60 * 60 * 1_000,
        // HS2-SG75V9: the newer watch's polls are failing; its details show since when and why.
        latest:
          index === 1
            ? {
                run_id: '4776',
                run_attempt: '1',
                watch: 'retrying',
                unreachable_since: String(1_800_000_000_000 - 3_600_000),
                unreachable_reason: 'offline',
                // HS2-405WN6: the give-up bound's failed-poll count, never shown.
                unreachable_polls: '9',
              }
            : { run_id: '4776', run_attempt: '1' },
        feed: { first_seq: 1, next_seq: 1 },
      }),
    ),
    // HS2-Z6R8JT: commits awaiting the same workflow share a row and an Actions link.
    ...['f283a71', 'bc6226b'].map((sha, index) =>
      demoJob({
        id: `01M6FXNGCHPJB35XDTCDS5VSR${index}`,
        title: `CI on main for ${sha}`,
        kind: { family: 'watch', name: 'github-actions' },
        job_key: 'github:synthetic/repo:main:ci.yml',
        created_ms: 1_800_000_000_010 + index,
        status: 'waiting',
        latest: {},
        steps: [],
        progress: null,
        eta: null,
        feed: { first_seq: 1, next_seq: 1 },
        capabilities: { cancel: false, retry: true, open_url: true },
        url: 'https://github.example.test/synthetic/repo/actions',
      }),
    ),
    // HS2-G7YHVY: a merged run whose long title truncates while its +2 badge stays after it.
    ...['3f1a2b9', '5c6d7e8', '9a0b1c2'].map((sha, index) =>
      demoJob({
        id: `01M6FXNGCHPJB35XDTCDS5VSQ${index}`,
        title: `Release candidate verification on the synthetic long branch name for ${sha}`,
        kind: { family: 'watch', name: 'github-actions' },
        job_key: 'github:synthetic/repo:release:verify.yml',
        created_ms: 1_800_000_000_100 + index,
        latest: { run_id: '4790', run_attempt: '1' },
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
    // HS2-R31A38: stopping watching ends the watch Job; the synthetic run itself is not cancelled.
    stopWatchingJob: (_checkout, id) => {
      const now = Date.now();
      jobs = jobs.map((job) =>
        job.id === id
          ? { ...job, status: 'cancelled', liveness: 'finished', eta: null, stop_watching_requested_ms: now }
          : job,
      );
      return Promise.resolve(jobs.find((job) => job.id === id)!);
    },
    dismissJob: (_checkout, id) => {
      jobs = jobs.filter((job) => job.id !== id);
      return Promise.resolve(undefined);
    },
  });
  jobsDemoResource.value = resource;
  // HS2-XNTFMT: open on the merged CI Job selected, so the inspector shows its details.
  void resource.refresh().then(() => {
    resource.select('01M6FXNGCHPJB35XDTCDS5VSP1');
  });
}
export const demoModule: DemoModule = {
  entries: {
    'jobs-list': { Demo: JobsDemo, catalogExamples: true, reset: resetJobsDemo },
  },
  wire(root) {
    resetJobsDemo();
    const lookup = (id: string) => (id === 'demo-jobs' ? jobsDemoResource.peek() : undefined);
    const stop = wireJobs(root, lookup, undefined, {
      select: (projectId, id) => lookup(projectId)?.select(id),
      selected: () => {
        const resource = jobsDemoResource.peek();
        const found = resource && findSelectedJob({ 'demo-jobs': resource.state.peek() });
        return (
          found && {
            projectId: found.projectId,
            id: found.group.lead.id,
            members: found.group.members.map((member) => member.id),
          }
        );
      },
    });
    return () => {
      stop();
      jobsDemoResource.peek()?.dispose();
      jobsDemoResource.value = undefined;
    };
  },
};
